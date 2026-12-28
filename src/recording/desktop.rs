//! Windows Graphics Capture. Always dequeue and release a frame, even when
//! skipping it for the requested frame rate. Otherwise a fast display fills
//! the two-slot frame pool and stops delivering updates.
use super::{Region, Source, error, stats::STATS};
use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        mpsc::{self, Receiver, TrySendError},
    },
    time::{Duration, Instant},
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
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
    _waits: ShortWaits,
}

/// Windows wakes a thread that waits for a set time only every 15.6 ms unless
/// a program asks for more. A wait of one 60 fps frame then lasts two, and a
/// pointer that moves over a still screen is drawn half as often as it should
/// be. This asks for waits to the millisecond, for as long as it lives.
struct ShortWaits;

impl ShortWaits {
    fn new() -> Self {
        unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) };
        Self
    }
}

impl Drop for ShortWaits {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Media::timeEndPeriod(1) };
    }
}

impl Desktop {
    pub(super) fn stop(self) -> Result<()> {
        let stopped = self.session.Close();
        SPARE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.pool.Close()?;
        stopped
    }
}

pub(super) fn start(
    id: u32,
    source: Source,
    fps: u32,
    order: Order,
) -> std::result::Result<(Desktop, Receiver<Timed>, Source), String> {
    let (desktop, frames) = open(id, source, fps, order).map_err(error)?;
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

/// A frame and the moment the display showed it.
pub(super) type Timed = (Instant, xcap::Frame);

/// The time a display frame carries, in units of 100 nanoseconds.
const SECOND: i64 = 10_000_000;

/// Picks, from the frames a display offers, the ones a recording at `fps`
/// keeps: the first frame of each period, by the display's own clock. A frame
/// that comes a little early still counts for its period, so a display that
/// offers exactly `fps` frames loses none to jitter. A quarter of a period is
/// early enough: half would make a display twice as fast as the recording
/// switch between its odd and its even frames.
pub(super) struct Pace {
    interval: i64,
    due: i64,
}

impl Pace {
    pub(super) fn new(fps: u32) -> Self {
        Self {
            interval: SECOND / i64::from(fps),
            due: i64::MIN / 2,
        }
    }

    pub(super) fn keeps(&mut self, at: i64) -> bool {
        if at < self.due - self.interval / 4 {
            return false;
        }
        // After a pause, such as a screen that did not change, start over.
        self.due = if at > self.due + self.interval {
            at + self.interval
        } else {
            self.due + self.interval
        };
        true
    }
}

const MILLISECOND: i64 = SECOND / 1000;

/// Steadies the times Windows stamps on a display's frames.
///
/// The stamps are taken on the clock the desktop is composed on. On a display
/// with another refresh rate, such as one of 144 Hz beside one of 175 Hz, they
/// fall on the other display's ticks: two pictures at one time, then none
/// for three ticks, each up to 10 ms from when it was shown. A recording that
/// picks and places its pictures by such times repeats one and leaves one out
/// several times a second.
///
/// So each of the last few frames says when the newest was shown: its own
/// stamp, carried forward at the rate the stamps come at. The middle of those
/// is the time, never far from the stamp itself. Stamps that come evenly are
/// left as they are, and the first one after a pause starts over.
pub(super) struct Steady {
    recent: VecDeque<i64>,
    at: i64,
}

impl Steady {
    /// How many stamps the rate is taken over.
    const RATE_OVER: usize = 32;
    /// How many of them are asked for the time of the newest.
    const ASKED: usize = 7;
    /// Longer than this since the last frame and the screen stood still, or
    /// changes too seldom to have a rate.
    const PAUSE: i64 = 50 * MILLISECOND;
    /// How far a time may be put before its stamp, and after it.
    const BEFORE: i64 = 12 * MILLISECOND;
    const AFTER: i64 = 6 * MILLISECOND;

    pub(super) fn new() -> Self {
        Self {
            recent: VecDeque::with_capacity(Self::RATE_OVER + 1),
            at: 0,
        }
    }

    /// The stamps' average step, once there are two.
    fn step(&self) -> Option<f64> {
        let steps = self
            .recent
            .len()
            .checked_sub(1)
            .filter(|steps| *steps > 0)?;
        Some((self.recent[steps] - self.recent[0]) as f64 / steps as f64)
    }

    pub(super) fn time(&mut self, stamp: i64) -> i64 {
        let since = self.recent.back().map(|last| stamp - last);
        if since.is_none_or(|since| !(0..=Self::PAUSE).contains(&since)) {
            self.recent.clear();
            self.recent.push_back(stamp);
            self.at = stamp;
            return stamp;
        }
        self.recent.push_back(stamp);
        if self.recent.len() > Self::RATE_OVER {
            self.recent.pop_front();
        }
        let step = self.step().unwrap_or_default();
        let mut said = [0.; Self::ASKED];
        let asked = self.recent.len().min(Self::ASKED);
        for (age, (said, stamp)) in said.iter_mut().zip(self.recent.iter().rev()).enumerate() {
            *said = *stamp as f64 + age as f64 * step;
        }
        let said = &mut said[..asked];
        said.sort_by(f64::total_cmp);
        let middle = (said[(asked - 1) / 2] + said[asked / 2]) / 2.;
        // Never back in time: `stamp + AFTER` is not before the last time.
        self.at = (middle.round() as i64)
            .max(self.at)
            .clamp(stamp - Self::BEFORE, stamp + Self::AFTER);
        self.at
    }
}

/// The order of a pixel's bytes in the frames handed on.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Order {
    /// As the display gives them: blue, green, red. Costs nothing.
    Bgra,
    /// Red, green, blue: another pass over every pixel.
    Rgba,
}

/// Buffers of frames that are done with. A frame of a large display is tens of
/// megabytes, and fresh memory of that size costs more than the copy into it.
static SPARE: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

/// Gives a frame's memory back for a frame to come.
pub(super) fn recycle(buffer: Vec<u8>) {
    let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    if spare.len() < 4 {
        spare.push(buffer);
    }
}

fn buffer(size: usize) -> Vec<u8> {
    let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    while let Some(mut buffer) = spare.pop() {
        if buffer.capacity() >= size {
            buffer.clear();
            return buffer;
        }
    }
    Vec::with_capacity(size)
}

fn open(id: u32, source: Source, fps: u32, order: Order) -> Result<(Desktop, Receiver<Timed>)> {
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
    // Windows 11 offers at most about 60 frames a second unless asked, and on
    // a faster display it rounds that down to a whole number of refreshes: 58
    // of 175. Ask for every frame and choose here. Older systems refuse.
    let _ = session.SetMinUpdateInterval(TimeSpan {
        Duration: SECOND / 1000,
    });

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
    // Room for a frame or two while the encoder is briefly busy.
    let (tx, rx) = mpsc::sync_channel(3);
    let state = Mutex::new((
        Steady::new(),
        Pace::new(fps),
        None::<(i64, Instant)>,
        Some(tx),
    ));
    pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
        move |pool, _| {
            let frame = pool.ok()?.TryGetNextFrame()?;
            STATS.offered.add();
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            let (steady, pace, clock, sender) = &mut *state;
            let now = Instant::now();
            let at = steady.time(frame.SystemRelativeTime()?.Duration);
            if let Some(tx) = sender
                && pace.keeps(at)
            {
                // The display's clock, as time this program can compare.
                let (first, began) = *clock.get_or_insert((at, now));
                let shown = began + Duration::from_nanos((at - first).max(0) as u64 * 100);
                let read = read(&frame, source, &context, &staging, order);
                STATS.copy.since(now);
                match read {
                    Ok(image) => {
                        if let Err(full) = tx.try_send((shown, image)) {
                            STATS.discarded.add();
                            let (TrySendError::Full(frame) | TrySendError::Disconnected(frame)) =
                                full;
                            recycle(frame.1.raw);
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
    Ok((
        Desktop {
            session,
            pool,
            _waits: ShortWaits::new(),
        },
        rx,
    ))
}

fn read(
    frame: &Direct3D11CaptureFrame,
    source: Source,
    context: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    order: Order,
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
    let mut pixels = buffer(row * height as usize);
    // The region was checked against the original display at launch. The
    // staging resource has exactly height rows of at least width BGRA pixels.
    // The callback mutex serializes use of the immediate context and texture.
    unsafe {
        let texture: ID3D11Texture2D = access.GetInterface()?;
        context.CopySubresourceRegion(staging, 0, 0, 0, 0, &texture, 0, Some(&region));
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let data = mapped.pData.cast::<u8>();
        let pitch = mapped.RowPitch as usize;
        if pitch == row {
            pixels.extend_from_slice(std::slice::from_raw_parts(data, row * height as usize));
        } else {
            for y in 0..height as usize {
                pixels.extend_from_slice(std::slice::from_raw_parts(data.add(y * pitch), row));
            }
        }
        context.Unmap(staging, 0);
    }
    if order == Order::Rgba {
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }
    Ok(xcap::Frame::new(width, height, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(fps: u32, offered: impl Iterator<Item = i64>) -> Vec<i64> {
        let mut pace = Pace::new(fps);
        offered.filter(|at| pace.keeps(*at)).collect()
    }

    #[test]
    fn a_display_as_fast_as_the_recording_loses_no_frame_to_jitter() {
        // 60 frames a second, each up to 3 ms early or late.
        let jitter = [0, 30_000, -30_000, 20_000, -25_000, 0, 30_000, -30_000];
        let offered = (0..600).map(|i| 1_000_000 + i * SECOND / 60 + jitter[i as usize % 8]);
        assert_eq!(kept(60, offered).len(), 600);
    }

    #[test]
    fn a_faster_display_gives_evenly_spaced_frames() {
        // 175 Hz recorded at 60: every third refresh, and sometimes the second.
        let kept = kept(60, (0..1750).map(|i| i * SECOND / 175));
        assert!(kept.len().abs_diff(600) <= 1, "{} frames", kept.len());
        for pair in kept.windows(2) {
            let refreshes = (pair[1] - pair[0]) as f64 / (SECOND as f64 / 175.);
            assert!((1.9..3.1).contains(&refreshes), "{refreshes} refreshes");
        }
    }

    /// What Windows stamped on 480 pictures of a 144 Hz display beside one
    /// of 175 Hz, as steps in the faster display's ticks: two pictures at one
    /// time, then none for three ticks. The pictures themselves came evenly.
    const BESIDE_A_FASTER_DISPLAY: &str = "\
        0113011130112111130111301130111301112111301113011121113011130111211130111301121111\
        3011130113011130111211130111301112111301113011130113101130111301131011301121111301\
        1130113011130111211130111301112111301113011121113011130112111130111301130111301113\
        0113011130111301131011211112111310113011211113011130113011130111211130111301112111\
        3011130111211130111211112111301113011211113011121113011130111211131011301113011211\
        112111121113101130112111130111301130111301112111301113011121113011130";

    fn beside_a_faster_display() -> Vec<i64> {
        let mut at = 5 * SECOND;
        let steps = BESIDE_A_FASTER_DISPLAY.bytes().filter(u8::is_ascii_digit);
        steps
            .map(|ticks| {
                at += i64::from(ticks - b'0') * SECOND / 175;
                at
            })
            .collect()
    }

    /// How many pictures lie between the ones a recording keeps.
    fn steps(fps: u32, stamps: &[i64]) -> Vec<usize> {
        let (mut steady, mut pace) = (Steady::new(), Pace::new(fps));
        let kept: Vec<_> = (0..stamps.len())
            .filter(|i| pace.keeps(steady.time(stamps[*i])))
            .collect();
        kept.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }

    #[test]
    fn a_display_beside_a_faster_one_gives_evenly_spaced_frames() {
        // 144 pictures a second recorded at 60: every second or third one.
        let steps = steps(60, &beside_a_faster_display());
        assert!(steps.len().abs_diff(199) <= 2, "{} frames", steps.len());
        // The first few come before the rate of the stamps is known.
        for step in &steps[8..] {
            assert!((2..=3).contains(step), "{step} pictures on: {steps:?}");
        }
    }

    #[test]
    fn even_stamps_are_left_as_they_are() {
        let mut steady = Steady::new();
        for i in 0..1750 {
            let stamp = 7 * SECOND + i * SECOND / 175;
            assert_eq!(steady.time(stamp), stamp);
        }
    }

    #[test]
    fn a_steadied_time_stays_near_its_stamp() {
        // Changes that come unevenly, as while typing, are no rate to follow.
        let mut steady = Steady::new();
        let (mut stamp, mut before) = (SECOND, 0);
        for i in 0..2000_i64 {
            stamp += (3 + (i * 7919) % 37) * SECOND / 1000;
            let at = steady.time(stamp);
            assert!(
                (stamp - 12 * SECOND / 1000..=stamp + 6 * SECOND / 1000).contains(&at),
                "{} ms from its stamp",
                (at - stamp) as f64 / 10_000.
            );
            assert!(at >= before, "time went back");
            before = at;
        }
    }

    #[test]
    fn the_first_change_after_a_pause_keeps_its_own_time() {
        let mut steady = Steady::new();
        let stamps = beside_a_faster_display();
        for stamp in &stamps[..100] {
            steady.time(*stamp);
        }
        let later = stamps[99] + SECOND / 2;
        assert_eq!(steady.time(later), later);
    }

    #[test]
    fn a_display_twice_as_fast_gives_every_other_frame() {
        // 60 Hz recorded at 30, each frame up to 2 ms early or late.
        let jitter = [0, 20_000, -20_000, 10_000, -15_000];
        let offered: Vec<_> = (0..600)
            .map(|i| i * SECOND / 60 + jitter[i as usize % 5])
            .collect();
        let kept = kept(30, offered.iter().copied());
        assert_eq!(kept.len(), 300);
        for (n, at) in kept.iter().enumerate() {
            assert_eq!(*at, offered[n * 2]);
        }
    }

    #[test]
    fn recording_goes_on_after_a_screen_that_did_not_change() {
        let offered = [0, SECOND / 60, 5 * SECOND, 5 * SECOND + SECOND / 60];
        assert_eq!(kept(60, offered.into_iter()).len(), 4);
    }
}
