//! Portable playback pacing; decoding lives in `platform`.

use crate::look::{self, Look};
use crate::platform;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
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

/// A video frame this far behind the clock means playback stalled (the display slept, the GPU
/// surface was lost, the decoder restarted a loop), not that we're a few frames late.
const STALL: f64 = 0.25;

/// How long to wait before trying a file again that failed `tries` times in a row (macOS can
/// refuse one for a moment, say around sleep); None after about a minute: it's really broken.
pub fn retry_wait(tries: u32) -> Option<Duration> {
    (tries < 6).then(|| Duration::from_secs(1 << tries))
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
    /// Make the clock read `t` from now on, keeping it paused if it is.
    fn rebase(&mut self, t: f64) {
        self.base = Duration::from_secs_f64(t.max(0.0));
        if self.since.is_some() {
            self.since = Some(Instant::now());
        }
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
    /// `asked`: the longest side the decoder was asked for (it shrinks, never enlarges).
    Video { rx: Receiver<Frame>, shown: Frame, next: Option<Frame>, asked: u32 },
}

pub struct Player {
    source: Source,
    clock: Clock,
    /// The current frame hasn't been handed out yet.
    fresh: bool,
    /// Framing and tone. A video starts from its first frame's and is refined by `scan`.
    pub look: Look,
    /// A video's look over its whole length, arriving from a background read.
    scan: Option<Scan>,
    path: PathBuf,
    /// The same video decoding at another size (`asked`), taken over once its first frame is in.
    refit: Option<(Receiver<Frame>, u32)>,
}

/// A video's frames are read this small for its look...
const SCAN_SIDE: u32 = 160;
/// ...one every this many seconds...
const SCAN_EVERY: f64 = 0.4;
/// ...for at most this many (so the first ~80 s).
const SCAN_FRAMES: usize = 200;

/// A video's whole-length look, set once its scan finishes.
type Scan = Arc<OnceLock<Look>>;

/// One scan per video file, shared by everything that opens it (the wallpaper and the panel's
/// preview of it, which reopens each time the panel does).
// shortcut: keyed by path, so a video edited in place keeps its first scan until restart; key by
// modified time too if that matters.
static SCANS: Mutex<BTreeMap<PathBuf, Scan>> = Mutex::new(BTreeMap::new());

/// Read a video's look across its length on a background thread, or join the one already going.
fn scan(path: &Path) -> Scan {
    let mut scans = SCANS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(scan) = scans.get(path) {
        return scan.clone();
    }
    let result = Scan::default();
    scans.insert(path.to_owned(), result.clone());
    drop(scans);
    let (out, path) = (result.clone(), path.to_owned());
    let spawned = std::thread::Builder::new().name("glyphpaper-scan".into()).spawn(move || {
        let mut looks = vec![];
        let mut next = 0.0;
        let _ = platform::scan_video(&path, SCAN_SIDE, &mut |f: Frame| {
            if f.time >= next {
                looks.push(look::analyze(&f));
                next = f.time + SCAN_EVERY;
            }
            looks.len() < SCAN_FRAMES
        });
        if !looks.is_empty() {
            let _ = out.set(look::combine(&looks));
        }
    });
    if let Err(e) = spawned {
        eprintln!("glyphpaper: video scan: {e}");
    }
    result
}

impl Player {
    /// Decode a video at `side` px on its longest side (what the screen's cells need, up to
    /// the usual cap) when that's well off what it decodes now: fewer pixels to copy and
    /// upload every frame, or enough again after the font got smaller. Never waits: the video
    /// plays on as it is until the resized one is ready, then restarts.
    pub fn fit_video(&mut self, side: u32) {
        let Source::Video { shown, asked, .. } = &self.source else { return };
        let side = side.clamp(64, VIDEO_SIDE);
        if !worth_refit(shown.width.max(shown.height), *asked, side) {
            self.refit = None;
        } else if self.refit.as_ref().is_none_or(|(_, asked)| worth_refit(*asked, *asked, side)) {
            self.refit = Some((platform::spawn_video(&self.path, side), side));
        }
    }

    /// Switch to the resized video if its first frame is in. Returns whether it did.
    fn take_refit(&mut self) -> bool {
        let Some((rx, _)) = &self.refit else { return false };
        match rx.try_recv() {
            Ok(shown) => {
                let (rx, asked) = self.refit.take().unwrap();
                self.source = Source::Video { rx, shown, next: None, asked };
                // A paused clock (covered desktop) stays paused.
                self.clock.rebase(0.0);
                self.fresh = true;
                true
            }
            Err(TryRecvError::Empty) => false,
            // It couldn't be decoded again: keep what plays.
            Err(TryRecvError::Disconnected) => {
                self.refit = None;
                false
            }
        }
    }

    /// Opens `path`, decoding at most `max_side` px on the longest side.
    pub fn open(path: &Path, max_side: u32) -> Result<Self, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !is_supported(path) {
            return Err(format!("unsupported file type: {name}"));
        }
        let source = if VIDEO_EXTS.contains(&ext(path).as_str()) {
            let asked = max_side.min(VIDEO_SIDE);
            let rx = platform::spawn_video(path, asked);
            let shown = match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(f) => f,
                Err(RecvTimeoutError::Timeout) => return Err(format!("{name} took too long to decode")),
                Err(RecvTimeoutError::Disconnected) => return Err(format!("couldn't read {name}")),
            };
            Source::Video { rx, shown, next: None, asked }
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
        let (look, scan) = match &source {
            Source::Still { frame } => (look::analyze(frame), None),
            // Every frame is in memory: read up to 24 spread across the loop.
            Source::Gif { frames, .. } => {
                let step = frames.len().div_ceil(24);
                let looks: Vec<Look> = frames.iter().step_by(step).map(look::analyze).collect();
                (look::combine(&looks), None)
            }
            Source::Video { shown, .. } => (look::analyze(shown), Some(scan(path))),
        };
        Ok(Self { source, clock, fresh: true, look, scan, path: path.to_owned(), refit: None })
    }

    /// The video's whole-length look, once, when its background read finishes.
    pub fn refined_look(&mut self) -> Option<Look> {
        let look = *self.scan.as_ref()?.get()?;
        self.scan = None;
        self.look = look;
        Some(look)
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
        self.take_refit();
        let mut t = self.clock.now();
        let changed = match &mut self.source {
            Source::Still { .. } => false,
            Source::Gif { frames, total, index } => {
                let new = gif_index(frames, *total, t);
                std::mem::replace(index, new) != new
            }
            Source::Video { rx, shown, next, .. } => {
                let mut changed = false;
                // After a stall every queued frame is late, and dropping late frames would play
                // them all at decode speed (a 3-4x fast-forward). Resume from the next frame instead.
                if next.is_none() {
                    *next = rx.try_recv().ok();
                }
                if let Some(f) = next.as_ref().filter(|f| t - f.time > STALL) {
                    t = f.time;
                    self.clock.rebase(t);
                }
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
        if self.take_refit() {
            return Some(Instant::now());
        }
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

/// Whether a video decoded at `now` px on its longest side, from a request for `asked`,
/// should be reopened for `side`: when that's well off, but never to ask a clip that's
/// already at its own size for more (which would restart it for nothing).
fn worth_refit(now: u32, asked: u32, side: u32) -> bool {
    let own_size = now + 1 < asked; // +1: the decoder rounds scaled sizes to even pixels
    !(own_size && side >= now) && (side as f32 / now.max(1) as f32 - 1.0).abs() >= 0.25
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
    fn refits_a_video_only_when_it_changes_something() {
        // Decoded at the 1280 cap: shrink when far less is needed, not for a near miss.
        assert!(worth_refit(1280, 1280, 400));
        assert!(!worth_refit(1280, 1280, 1100));
        // A 320 px clip asked for 1280 is at its own size: asking for more restarts it for nothing.
        assert!(!worth_refit(320, 1280, 640));
        assert!(worth_refit(320, 1280, 128));
        // Scaled down to 640 for a 641 request is not "its own size".
        assert!(worth_refit(640, 641, 900));
    }

    #[test]
    fn video_deadline_sees_decoded_frames_without_a_draw() {
        let (tx, rx) = std::sync::mpsc::sync_channel(3);
        let clock = Clock { base: Duration::ZERO, since: Some(Instant::now()) };
        let mut player = Player { source: Source::Video { rx, shown: frame(0.0), next: None, asked: 1280 }, clock, fresh: false, look: Look::default(), scan: None, path: Default::default(), refit: None };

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

    fn video_player(clock: Clock) -> (std::sync::mpsc::SyncSender<Frame>, Player) {
        let (tx, rx) = std::sync::mpsc::sync_channel(8);
        let source = Source::Video { rx, shown: frame(0.0), next: None, asked: 1280 };
        (tx, Player { source, clock, fresh: false, look: Look::default(), scan: None, path: Default::default(), refit: None })
    }

    #[test]
    fn a_stalled_video_resumes_at_normal_speed_instead_of_racing_to_catch_up() {
        // The clock ran 5 s while nothing was drawn (display asleep, surface lost) and the
        // decoder parked 6 frames in. They're all "late"; playing through them at decode
        // speed is the 3-4x fast-forward. The next frame in sequence is shown, and time goes on from it.
        let clock = Clock { base: Duration::from_secs(5), since: Some(Instant::now()) };
        let (tx, mut player) = video_player(clock);
        for i in 1..=6 {
            tx.send(frame(i as f64 * 0.04)).unwrap();
        }
        let shown = player.poll().expect("a frame is due").time;
        assert!((shown - 0.04).abs() < 1e-9, "showed frame at {shown} s, not the next one in sequence");
        assert!(player.clock.now() < 0.1, "clock is back with the video, at {} s", player.clock.now());
        assert!(player.poll().is_none(), "the rest wait for their own time");
    }

    #[test]
    fn a_paused_stalled_video_stays_paused_after_resyncing() {
        let clock = Clock { base: Duration::from_secs(5), since: None };
        let (tx, mut player) = video_player(clock);
        tx.send(frame(0.04)).unwrap();
        player.poll();
        assert!(player.clock.since.is_none());
        assert!((player.clock.now() - 0.04).abs() < 1e-9);
    }

    #[test]
    fn a_video_a_little_behind_catches_up_by_dropping_frames() {
        // A short hiccup (a loop restart, a busy frame) is made up by skipping, not by a jump in time.
        let clock = Clock { base: Duration::from_millis(1000), since: Some(Instant::now()) };
        let (tx, mut player) = video_player(clock);
        for t in [0.90, 0.95, 1.0] {
            tx.send(frame(t)).unwrap();
        }
        assert!((player.poll().unwrap().time - 1.0).abs() < 1e-9, "shows the newest frame that is due");
        assert!(player.clock.now() >= 1.0, "the clock was not moved");
    }

    #[test]
    fn a_resized_video_takes_over_only_once_it_has_a_frame() {
        let clock = Clock { base: Duration::from_secs(3), since: None }; // covered desktop
        let (_old, mut player) = video_player(clock);
        let (tx, rx) = std::sync::mpsc::sync_channel(3);
        player.refit = Some((rx, 400));
        player.poll();
        assert!(player.refit.is_some(), "still waiting, still showing the old one");
        assert!((player.clock.now() - 3.0).abs() < 1e-9);

        tx.send(Frame { width: 400, ..frame(0.0) }).unwrap();
        assert_eq!(player.poll().expect("the resized frame is new").width, 400);
        assert!(player.refit.is_none() && player.clock.since.is_none(), "restarted, still paused");
        assert_eq!(player.clock.now(), 0.0);

        // The file can't be decoded again: the video goes on as it was.
        let (tx, rx) = std::sync::mpsc::sync_channel(3);
        player.refit = Some((rx, 800));
        drop(tx);
        player.poll();
        assert!(player.refit.is_none() && player.current().width == 400);
    }

    #[test]
    fn a_video_is_scanned_once_however_often_it_is_opened() {
        let (a, b) = (Path::new("/nonexistent/glyphpaper-a.mp4"), Path::new("/nonexistent/glyphpaper-b.mp4"));
        assert!(Arc::ptr_eq(&scan(a), &scan(a)), "the second open joins the first scan");
        assert!(!Arc::ptr_eq(&scan(a), &scan(b)), "other files get their own");
    }

    #[test]
    fn gif_deadline_is_due_once_the_shown_frame_is_over() {
        // Two 100 ms frames; the clock reads 150 ms.
        let clock = Clock { base: Duration::from_millis(150), since: Some(Instant::now()) };
        let source = Source::Gif { frames: vec![frame(0.1), frame(0.1)], total: 0.2, index: 0 };
        let mut player = Player { source, clock, fresh: false, look: Look::default(), scan: None, path: Default::default(), refit: None };
        // Frame 0 is still on screen but over: draw now.
        assert!(player.next_deadline().unwrap() <= Instant::now());
        // Frame 1 is on screen: next change at 200 ms, ~50 ms from now.
        assert!(player.poll().is_some());
        let next = player.next_deadline().unwrap();
        assert!(next > Instant::now() + Duration::from_millis(30));
        assert!(next <= Instant::now() + Duration::from_millis(50));
    }
}
