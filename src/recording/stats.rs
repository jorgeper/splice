//! Counts and times for each stage of a video recording, so a recording that
//! is not smooth can be traced to where its frames went. Cheap enough to
//! leave on: a handful of atomic additions per frame.
use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Instant,
};

#[derive(Default)]
pub(crate) struct Count(AtomicU64);

impl Count {
    pub(crate) fn add(&self) {
        self.0.fetch_add(1, Relaxed);
    }
    fn take(&self) -> u64 {
        self.0.swap(0, Relaxed)
    }
}

/// How long a step took: how often, in total and at worst, in microseconds.
#[derive(Default)]
pub(crate) struct Timing {
    count: AtomicU64,
    total: AtomicU64,
    worst: AtomicU64,
}

impl Timing {
    pub(crate) fn since(&self, start: Instant) {
        let micros = start.elapsed().as_micros() as u64;
        self.count.fetch_add(1, Relaxed);
        self.total.fetch_add(micros, Relaxed);
        self.worst.fetch_max(micros, Relaxed);
    }
    fn take(&self) -> serde_json::Value {
        let count = self.count.swap(0, Relaxed);
        let total = self.total.swap(0, Relaxed);
        serde_json::json!({
            "count": count,
            "average_ms": if count == 0 { 0. } else { total as f64 / count as f64 / 1000. },
            "worst_ms": self.worst.swap(0, Relaxed) as f64 / 1000.,
        })
    }
}

#[derive(Default)]
pub(crate) struct Stats {
    /// Frames the display offered.
    pub(crate) offered: Count,
    /// Frames passed over because the frame rate asks for fewer.
    pub(crate) passed_over: Count,
    /// Copying a frame out of the graphics card.
    pub(crate) copy: Timing,
    /// Frames copied and then thrown away because the next stage was busy.
    pub(crate) discarded: Count,
    /// Frames that reached the loop that writes to the encoder.
    pub(crate) received: Count,
    /// Cutting the area, copying it and drawing the pointer.
    pub(crate) prepare: Timing,
    /// Writing one frame to the encoder.
    pub(crate) write: Timing,
    /// Frames written to the encoder, new or repeated.
    pub(crate) written: Count,
    /// Frames written a second time because no new picture came for them.
    pub(crate) repeated: Count,
    /// Pictures left out because the frame for their time was written already.
    pub(crate) surplus: Count,
    /// Frames the encoder repeated or dropped to keep the frame rate.
    pub(crate) encoder_repeated: AtomicU64,
    pub(crate) encoder_dropped: AtomicU64,
}

pub(crate) static STATS: Stats = Stats {
    offered: Count(AtomicU64::new(0)),
    passed_over: Count(AtomicU64::new(0)),
    copy: Timing::new(),
    discarded: Count(AtomicU64::new(0)),
    received: Count(AtomicU64::new(0)),
    prepare: Timing::new(),
    write: Timing::new(),
    written: Count(AtomicU64::new(0)),
    repeated: Count(AtomicU64::new(0)),
    surplus: Count(AtomicU64::new(0)),
    encoder_repeated: AtomicU64::new(0),
    encoder_dropped: AtomicU64::new(0),
};

impl Timing {
    const fn new() -> Self {
        Self {
            count: AtomicU64::new(0),
            total: AtomicU64::new(0),
            worst: AtomicU64::new(0),
        }
    }
}

impl Stats {
    /// Reads every number and sets it back to zero. Only the test that
    /// measures a recording reads them, and that one runs on Windows.
    #[cfg_attr(not(all(test, windows)), allow(dead_code))]
    pub(crate) fn take(&self) -> serde_json::Value {
        serde_json::json!({
            "offered": self.offered.take(),
            "passed_over": self.passed_over.take(),
            "copy": self.copy.take(),
            "discarded": self.discarded.take(),
            "received": self.received.take(),
            "prepare": self.prepare.take(),
            "write": self.write.take(),
            "written": self.written.take(),
            "repeated": self.repeated.take(),
            "surplus": self.surplus.take(),
            "encoder_repeated": self.encoder_repeated.swap(0, Relaxed),
            "encoder_dropped": self.encoder_dropped.swap(0, Relaxed),
        })
    }
}
