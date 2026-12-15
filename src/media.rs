//! Portable playback pacing; decoding lives in `platform`.

use crate::look::{self, Look};
use crate::platform;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

/// The ASCII grid samples ~4 px per cell, so this covers a 6K display and bounds memory.
pub const MAX_SIDE: u32 = 2048;
/// Video pays per frame: 1280 px still gives ~4 samples per cell at the default 10 pt.
const VIDEO_SIDE: u32 = 1280;

/// One decoded picture. `time` = presentation time (video) or display duration (GIF), seconds.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Channel order of `data`: BGRA (video) or RGBA (images).
    pub bgra: bool,
    /// Clockwise quarter turns to show it upright (video rotation tag; images come upright).
    pub turns: u8,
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
    /// Framing and tone, from the first frame.
    pub look: Look,
}

impl Player {
    /// Opens `path`, decoding at most `max_side` px on the longest side.
    pub fn open(path: &Path, max_side: u32) -> Result<Self, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !is_supported(path) {
            return Err(format!("unsupported file type: {name}"));
        }
        let source = if VIDEO_EXTS.contains(&ext(path).as_str()) {
            let rx = platform::spawn_video(path, max_side.min(VIDEO_SIDE));
            let shown = match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(f) => f,
                Err(RecvTimeoutError::Timeout) => return Err(format!("{name} took too long to decode")),
                Err(RecvTimeoutError::Disconnected) => return Err(format!("couldn't read {name}")),
            };
            Source::Video { rx, shown, next: None }
        } else {
            let mut frames = platform::decode_image(path, max_side)?;
            if frames.len() == 1 {
                Source::Still { frame: frames.remove(0) }
            } else {
                let total = frames.iter().map(|f| f.time).sum();
                Source::Gif { frames, total, index: 0 }
            }
        };
        let clock = Clock { base: Duration::ZERO, since: Some(Instant::now()) };
        let mut me = Self { source, clock, fresh: true, look: Look::default() };
        me.look = look::analyze(me.current(), matches!(me.source, Source::Still { .. }));
        Ok(me)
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
    pub fn next_deadline(&mut self) -> Option<Instant> {
        match &mut self.source {
            Source::Still { .. } => None,
            Source::Gif { frames, total, index } => {
                let t = self.clock.now();
                // Due once the clock has left the frame on screen. (Returning the next
                // boundary instead would move ahead every time we woke up for it.)
                if gif_index(frames, *total, t) != *index {
                    return self.clock.since.map(|_| Instant::now());
                }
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
            Source::Video { rx, next, .. } => {
                // Peek here, not only in poll(): poll runs on draw, and we only draw when due.
                if next.is_none() {
                    match rx.try_recv() {
                        Ok(f) => *next = Some(f),
                        Err(TryRecvError::Disconnected) => return None, // decoder gave up
                        Err(TryRecvError::Empty) => {}
                    }
                }
                match next {
                    Some(f) => self.clock.instant_at(f.time),
                    // Decoder hasn't caught up: check back shortly.
                    None => self.clock.since.map(|_| Instant::now() + Duration::from_millis(8)),
                }
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(time: f64) -> Frame {
        Frame { width: 1, height: 1, bgra: false, turns: 0, data: vec![0; 4], time }
    }

    #[test]
    fn video_deadline_sees_decoded_frames_without_a_draw() {
        let (tx, rx) = std::sync::mpsc::sync_channel(3);
        let clock = Clock { base: Duration::ZERO, since: Some(Instant::now()) };
        let mut player = Player { source: Source::Video { rx, shown: frame(0.0), next: None }, clock, fresh: false, look: Look::default() };

        // Nothing decoded yet: re-check soon rather than never.
        let soon = player.next_deadline().unwrap();
        assert!(soon <= Instant::now() + Duration::from_millis(8));

        // A frame due in 0.5 s is found by the deadline itself (poll hasn't run).
        tx.send(frame(0.5)).unwrap();
        let due = player.next_deadline().unwrap();
        assert!(due > Instant::now() + Duration::from_millis(400));

        // Once that frame is consumed and the decoder is gone, nothing more is coming.
        drop(tx);
        if let Source::Video { next, .. } = &mut player.source {
            *next = None;
        }
        assert_eq!(player.next_deadline(), None);
    }

    #[test]
    fn gif_deadline_is_due_once_the_shown_frame_is_over() {
        // Two 100 ms frames; the clock reads 150 ms.
        let clock = Clock { base: Duration::from_millis(150), since: Some(Instant::now()) };
        let source = Source::Gif { frames: vec![frame(0.1), frame(0.1)], total: 0.2, index: 0 };
        let mut player = Player { source, clock, fresh: false, look: Look::default() };
        // Frame 0 is still on screen but over: draw now.
        assert!(player.next_deadline().unwrap() <= Instant::now());
        // Frame 1 is on screen: next change at 200 ms, ~50 ms from now.
        assert!(player.poll().is_some());
        let next = player.next_deadline().unwrap();
        assert!(next > Instant::now() + Duration::from_millis(30));
        assert!(next <= Instant::now() + Duration::from_millis(50));
    }
}
