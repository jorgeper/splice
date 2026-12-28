//! Windows Graphics Capture. Always dequeue and release a frame, even when
//! skipping it for the requested frame rate. Otherwise a fast display fills
//! the two-slot frame pool and stops delivering updates.
use super::{Region, Source, error, stats::STATS};
use std::{
    sync::{
        Mutex,
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice,
            },
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Interface, Result, factory},
};

pub(super) struct Desktop {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
}

impl Desktop {
    pub(super) fn stop(self) -> Result<()> {
        let stopped = self.session.Close();
        self.pool.Close()?;
        stopped
    }
}

pub(super) fn start(
    id: u32,
    source: Source,
    fps: u32,
) -> std::result::Result<(Desktop, Receiver<xcap::Frame>, Source), String> {
    let (desktop, frames) = open(id, source, fps).map_err(error)?;
    // Frames arrive already cropped. Keep the cursor in desktop coordinates.
    let Region {
        x,
        y,
        width,
        height,
    } = source.region;
    let cropped = Source {
        dimensions: (width, height),
        region: Region {
            x: 0,
            y: 0,
            width,
            height,
        },
        origin: (source.origin.0 + x as i32, source.origin.1 + y as i32),
    };
    Ok((desktop, frames, cropped))
}

fn open(id: u32, source: Source, fps: u32) -> Result<(Desktop, Receiver<xcap::Frame>)> {
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let item: GraphicsCaptureItem =
        unsafe { interop.CreateForMonitor(HMONITOR(id as usize as _))? };
    let size = item.Size()?;
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device = device.ok_or_else(windows::core::Error::empty)?;
    let direct: IDirect3DDevice =
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)? }.cast()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &direct,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )?;
    let session = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsCursorCaptureEnabled(false);
    let _ = session.SetIsBorderRequired(false);

    let region = source.region;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: region.width,
        Height: region.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let mut staging = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging))? };
    let staging = staging.ok_or_else(windows::core::Error::empty)?;
    let context = unsafe { device.GetImmediateContext()? };
    let (tx, rx) = mpsc::sync_channel(1);
    let interval = Duration::from_secs_f64(1. / f64::from(fps));
    let state = Mutex::new((Instant::now(), Some(tx)));
    pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
        move |pool, _| {
            let frame = pool.ok()?.TryGetNextFrame()?;
            STATS.offered.add();
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            let (deadline, sender) = &mut *state;
            let now = Instant::now();
            if let Some(tx) = sender
                && now + Duration::from_millis(1) >= *deadline
            {
                *deadline = (*deadline + interval).max(now);
                let read = read(&frame, source, &context, &staging);
                STATS.copy.since(now);
                match read {
                    Ok(image) => {
                        if tx.try_send(image).is_err() {
                            STATS.discarded.add();
                        }
                    }
                    // Disconnect the reader so it cannot silently repeat a stale frame.
                    Err(_) => *sender = None,
                }
            } else {
                STATS.passed_over.add();
            }
            frame.Close()
        },
    ))?;
    session.StartCapture()?;
    Ok((Desktop { session, pool }, rx))
}

fn read(
    frame: &Direct3D11CaptureFrame,
    source: Source,
    context: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
) -> Result<xcap::Frame> {
    let size = frame.ContentSize()?;
    let Region {
        x,
        y,
        width,
        height,
    } = source.region;
    if (size.Width as u32, size.Height as u32) != source.dimensions {
        return Err(windows::core::Error::empty());
    }
    let region = D3D11_BOX {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
        front: 0,
        back: 1,
    };
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    let row = width as usize * 4;
    let mut pixels = vec![0u8; row * height as usize];
    // The region was checked against the original display at launch. The
    // staging resource has exactly height rows of at least width BGRA pixels.
    // The callback mutex serializes use of the immediate context and texture.
    unsafe {
        let texture: ID3D11Texture2D = access.GetInterface()?;
        context.CopySubresourceRegion(staging, 0, 0, 0, 0, &texture, 0, Some(&region));
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        for (y, dst) in pixels.chunks_exact_mut(row).enumerate() {
            let src = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
            dst.copy_from_slice(std::slice::from_raw_parts(src, row));
        }
        context.Unmap(staging, 0);
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Ok(xcap::Frame::new(width, height, pixels))
}
