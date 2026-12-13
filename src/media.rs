//! Portable playback pacing; decoding lives in `platform`.

use crate::platform;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

/// The ASCII grid samples ~4 px per cell, so this covers a 6K display and bounds memory.
const MAX_SIDE: u32 = 2048;

/// One decoded picture. `time` = presentation time (video) or display duration (GIF), seconds.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Channel order of `data`: BGRA (video) or RGBA (images).
    pub bgra: bool,
    pub data: Vec<u8>,
    pub time: f64,
}

pub const VIDEO_EXTS: &[&str] = &["mp4", "mov", "m4v"];
pub const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "webp", "tif", "tiff", "gif", "bmp"];

fn ext(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

pub fn is_supported(path: &Path) -> bool {
    let e = ext(path);
    VIDEO_EXTS.contains(&e.as_str()) || IMAGE_EXTS.contains(&e.as_str())
}

/// Pause-aware playback clock.
struct Clock {
    base: Duration,
    since: Option<Instant>,
}

impl Clock {
    fn now(&self) -> f64 {
        (self.base + self.since.map_or(Duration::ZERO, |s| s.elapsed())).as_secs_f64()
    }
    /// Wall-clock instant at which the clock will read `t` (None while paused).
    fn instant_at(&self, t: f64) -> Option<Instant> {
        self.since?;
        Some(Instant::now() + Duration::from_secs_f64((t - self.now()).max(0.0)))
    }
}

enum Source {
    Still { frame: Frame },
    Gif { frames: Vec<Frame>, total: f64, index: usize },
    Video { rx: Receiver<Frame>, shown: Frame, next: Option<Frame> },
}

pub struct Player {
    source: Source,
    clock: Clock,
    /// The current frame hasn't been handed out yet.
    fresh: bool,
}

impl Player {
    pub fn open(path: &Path) -> Result<Self, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !is_supported(path) {
            return Err(format!("unsupported file type: {name}"));
        }
        let source = if VIDEO_EXTS.contains(&ext(path).as_str()) {
            let rx = platform::spawn_video(path);
            let shown = match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(f) => f,
                Err(RecvTimeoutError::Timeout) => return Err(format!("{name} took too long to decode")),
                Err(RecvTimeoutError::Disconnected) => return Err(format!("couldn't read {name}")),
            };
            Source::Video { rx, shown, next: None }
        } else {
            let mut frames = platform::decode_image(path, MAX_SIDE)?;
            if frames.len() == 1 {
                Source::Still { frame: frames.remove(0) }
            } else {
                let total = frames.iter().map(|f| f.time).sum();
                Source::Gif { frames, total, index: 0 }
            }
        };
        let clock = Clock { base: Duration::ZERO, since: Some(Instant::now()) };
        Ok(Self { source, clock, fresh: true })
    }

    /// The frame on screen right now, without advancing.
    pub fn current(&self) -> &Frame {
        match &self.source {
            Source::Still { frame } => frame,
            Source::Gif { frames, index, .. } => &frames[*index],
            Source::Video { shown, .. } => shown,
        }
    }

    /// Advance to wall-clock time; returns a frame only when it differs from the last one returned.
    pub fn poll(&mut self) -> Option<&Frame> {
        let t = self.clock.now();
        let changed = match &mut self.source {
            Source::Still { .. } => false,
            Source::Gif { frames, total, index } => {
                let new = gif_index(frames, *total, t);
                std::mem::replace(index, new) != new
            }
            Source::Video { rx, shown, next } => {
                let mut changed = false;
                loop {
                    if next.is_none() {
                        match rx.try_recv() {
                            Ok(f) => *next = Some(f),
                            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                        }
                    }
                    // Show the newest frame that is due; drop late ones.
                    if next.as_ref().is_some_and(|f| f.time <= t) {
                        *shown = next.take().unwrap();
                        changed = true;
                    } else {
                        break;
                    }
                }
                changed
            }
        };
        if changed || std::mem::take(&mut self.fresh) {
            Some(self.current())
        } else {
            None
        }
    }

    /// When the next frame is due (None = nothing will change on its own).
    pub fn next_deadline(&self) -> Option<Instant> {
        match &self.source {
            Source::Still { .. } => None,
            Source::Gif { frames, total, .. } => {
                let t = self.clock.now();
                let loop_start = t - t.rem_euclid(*total);
                let mut end = loop_start;
                for f in frames {
                    end += f.time;
                    if end > t {
                        break;
                    }
                }
                self.clock.instant_at(end)
            }
            Source::Video { next, .. } => match next {
                Some(f) => self.clock.instant_at(f.time),
                // Decoder hasn't caught up: check back shortly.
                None => self.clock.since.map(|_| Instant::now() + Duration::from_millis(8)),
            },
        }
    }

    pub fn pause(&mut self) {
        if let Some(since) = self.clock.since.take() {
            self.clock.base += since.elapsed();
        }
    }

    pub fn resume(&mut self) {
        self.clock.since.get_or_insert_with(Instant::now);
    }
}

fn gif_index(frames: &[Frame], total: f64, t: f64) -> usize {
    let mut t = t.rem_euclid(total.max(1e-3));
    for (i, f) in frames.iter().enumerate() {
        if t < f.time {
            return i;
        }
        t -= f.time;
    }
    frames.len() - 1
}
