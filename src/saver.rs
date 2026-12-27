//! Glyphpaper as a macOS screen saver: a small C API the Swift `ScreenSaverView` in
//! `saver/` drives. Each display's saver shows that display's current wallpaper with its
//! settings, read from the app's config when the saver starts.
//!
//! Drawing is on demand: `draw` returns how long until the next frame is needed, so a
//! photo costs nothing once its opening transition is over and a video draws only when
//! its next frame is due.
#![allow(unsafe_code)]

use crate::gpu::{Ascii, Gpu, SURFACE_FORMAT, Transition};
use crate::media::{MAX_SIDE, Player};
use crate::platform;
use crate::store::{Entry, Settings, Store};
use egui_wgpu::wgpu;
use std::ffi::{CStr, CString, c_char, c_void};
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime};

/// One device for every display's saver (and the System Settings preview).
fn gpu() -> &'static Gpu {
    static GPU: OnceLock<Gpu> = OnceLock::new();
    GPU.get_or_init(Gpu::new)
}

/// Shown when no display has a wallpaper set.
const NOTHING_SET: &str = "$ glyphpaper: set a wallpaper first";
/// Where the "nothing set" transition stops: prompt typed, cursor blinking.
const PROMPT_ONLY: f32 = 0.34;

pub struct Saver {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    ascii: Ascii,
    scale: f32,
    player: Option<Player>,
    settings: Settings,
    /// Glyphpaper's folder and this display's id in its config.
    dir: PathBuf,
    id: String,
    /// The config file's modification time when last read, and the file shown from it.
    stamp: Option<SystemTime>,
    media: Option<PathBuf>,
    /// The running transition: the quick opening one, or a change of wallpaper.
    kind: u32,
    seed: u32,
    secs: f32,
    start: Option<Instant>,
}

/// The opening transition is short: the saver should show the picture right away.
const OPENING_SECS: f32 = 1.0;

/// This display's settings and current file (or any display's, on one without), then the
/// rest of its list and the other displays' files to fall back on: the saver host is
/// sandboxed, and if one file won't play there another will, rather than a black screen.
fn pick(store: &Store, id: &str) -> (Settings, Option<PathBuf>, Vec<(PathBuf, String)>) {
    let live = |e: &&Entry| e.media.is_some();
    let Some(entry) = store.screens.get(id).filter(live).or_else(|| store.screens.values().find(live)) else {
        return (Settings::default(), None, vec![]);
    };
    // A display's files, the one on screen first.
    let files = |e: &Entry| -> Vec<(PathBuf, String)> {
        let (at, n) = (e.current().unwrap_or(0), e.playlist.len());
        let list = (0..n).map(|k| &e.playlist[(at + k) % n]).map(|i| (i.path.clone(), i.name.clone()));
        if n == 0 { e.media.clone().map(|m| (m, String::new())).into_iter().collect() } else { list.collect() }
    };
    let mut candidates = files(entry);
    for other in store.screens.values().filter(|e| !std::ptr::eq(*e, entry)) {
        for file in files(other) {
            if !candidates.iter().any(|c| c.0 == file.0) {
                candidates.push(file);
            }
        }
    }
    (entry.settings.clone(), entry.media.clone(), candidates)
}

/// Open the first candidate that plays, decoding only as large as `ascii` needs.
fn open_first(ascii: &Ascii, candidates: Vec<(PathBuf, String)>) -> Result<(Player, String), String> {
    let mut first_error = None;
    for (path, name) in candidates {
        match Player::open(&path, MAX_SIDE) {
            Ok(mut p) => {
                ascii.fit(&mut p);
                return Ok((p, name));
            }
            Err(e) => {
                fail(format!("{name}: {e}"));
                first_error.get_or_insert(format!("$ glyphpaper: couldn't play {name} here: {e}"));
            }
        }
    }
    Err(first_error.unwrap_or_else(|| NOTHING_SET.to_owned()))
}

fn modified(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir.join("config.json")).and_then(|m| m.modified()).ok()
}

fn new_seed() -> u32 {
    std::collections::hash_map::RandomState::new().hash_one(Instant::now()) as u32
}

impl Saver {
    /// # Safety
    /// `layer` must be a live `CAMetalLayer` that outlives the returned saver.
    unsafe fn new(layer: *mut c_void, size: [u32; 2], scale: f32, display: u32, dir: PathBuf) -> Result<Self, String> {
        let gpu = gpu();
        // SAFETY: the caller guarantees `layer` is a CAMetalLayer that outlives the surface.
        let surface = unsafe { gpu.instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer)) }
            .map_err(|e| e.to_string())?;
        let config = gpu.configure(&surface, size, false);
        let stamp = modified(&dir);
        let store = Store::load(dir.clone());
        // Which settings are this display's depends on the others: identical ones share an id.
        let displays = platform::displays();
        let id = displays.iter().position(|d| d.native == display).map_or_else(
            || platform::display(display).id, // the System Settings preview
            |i| store.keys(&displays).swap_remove(i),
        );
        let (settings, media, candidates) = pick(&store, &id);
        let ascii = Ascii::new(gpu, &settings, [config.width, config.height], scale)?;
        let mut me = Self {
            surface,
            config,
            ascii,
            scale,
            player: None,
            settings,
            dir,
            id,
            stamp,
            media,
            kind: 0,
            seed: new_seed(),
            secs: OPENING_SECS,
            start: None,
        };
        me.show(candidates);
        // Open by decoding out of black: glyphs appear at once and settle within a second.
        // (Without a picture, the "terminal" one types why.)
        me.kind = if me.player.is_some() { 0 } else { 1 };
        me.secs = OPENING_SECS;
        Ok(me)
    }

    /// Show the first playable candidate (or say why none is), with a transition from
    /// what's on screen now.
    fn show(&mut self, candidates: Vec<(PathBuf, String)>) {
        let gpu = gpu();
        self.ascii.snapshot_old(gpu);
        match open_first(&self.ascii, candidates) {
            Ok((p, name)) => {
                self.ascii.set_look(p.look);
                self.ascii.upload(gpu, p.current());
                self.ascii.set_prompt(gpu, &format!("$ glyphpaper {name}"));
                self.player = Some(p);
            }
            Err(why) => {
                self.ascii.set_prompt(gpu, &why);
                self.player = None;
            }
        }
        self.seed = new_seed();
        // Nothing plays: the terminal one, which types why (the decode one would stall halfway).
        self.kind = if self.player.is_some() { self.seed & 1 } else { 1 };
        self.secs = self.settings.transition_secs.max(0.1);
        self.start = None;
    }

    /// Follow the app: when its config changed this display's file or settings (a timed
    /// change, or the user), switch to them. Returns whether anything changed.
    fn check(&mut self) -> bool {
        let stamp = modified(&self.dir);
        if stamp == self.stamp {
            return false;
        }
        self.stamp = stamp;
        let (settings, media, candidates) = pick(&Store::load(self.dir.clone()), &self.id);
        let mut changed = false;
        if settings != self.settings {
            let size = [self.config.width, self.config.height];
            match self.ascii.configure(gpu(), &settings, size, self.scale) {
                Ok(()) => self.refit(),
                Err(e) => fail(e),
            }
            self.settings = settings;
            changed = true;
        }
        if media != self.media {
            self.media = media;
            self.show(candidates);
            changed = true;
        }
        changed
    }

    fn resize(&mut self, size: [u32; 2], scale: f32) {
        let gpu = gpu();
        self.scale = scale;
        self.config = gpu.configure(&self.surface, size, false);
        match self.ascii.resize(gpu, [self.config.width, self.config.height], scale) {
            Ok(()) => self.refit(),
            Err(e) => fail(format!("resize: {e}")),
        }
    }

    /// Decode the video only as big as the (new) cells need.
    fn refit(&mut self) {
        if let Some(p) = &mut self.player {
            self.ascii.fit(p);
        }
    }

    /// Draw a frame; returns seconds until the next one is needed (infinite: none until a resize).
    fn draw(&mut self) -> f64 {
        let gpu = gpu();
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            other => {
                fail(format!("no drawable: {}", match other {
                    wgpu::CurrentSurfaceTexture::Outdated => "outdated",
                    wgpu::CurrentSurfaceTexture::Lost => "lost",
                    wgpu::CurrentSurfaceTexture::Timeout => "timeout",
                    wgpu::CurrentSurfaceTexture::Occluded => "occluded",
                    _ => "other",
                }));
                self.surface.configure(&gpu.device, &self.config);
                return 0.1;
            }
        };
        if let Some(p) = &mut self.player {
            if let Some(picture) = p.poll() {
                self.ascii.upload(gpu, picture);
            }
            if let Some(look) = p.refined_look() {
                self.ascii.set_look(look);
            }
        }
        let mut progress = self.start.get_or_insert_with(Instant::now).elapsed().as_secs_f32() / self.secs;
        if self.player.is_none() {
            progress = progress.min(PROMPT_ONLY);
        }
        let transition = (progress < 1.0).then_some(Transition { kind: self.kind, seed: self.seed, progress });
        let view = frame.texture.create_view(&Default::default());
        self.ascii.render(gpu, &view, SURFACE_FORMAT, transition);
        gpu.queue.present(frame);

        match &mut self.player {
            None => 0.25, // the cursor blinks twice a second
            Some(_) if transition.is_some() => 0.0,
            Some(p) => p.next_deadline().map_or(f64::INFINITY, |t| t.saturating_duration_since(Instant::now()).as_secs_f64()),
        }
    }
}

/// Why the last call failed, for the Swift side to log (the saver host has no stderr).
static LAST_ERROR: std::sync::Mutex<Option<CString>> = std::sync::Mutex::new(None);

fn fail(e: impl std::fmt::Display) {
    if let Ok(mut last) = LAST_ERROR.lock() {
        *last = CString::new(e.to_string().replace('\0', " ")).ok();
    }
}

fn panic_text(p: Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into())
}

/// The last error as a C string (empty if none); valid until the next failing call.
#[unsafe(no_mangle)]
pub extern "C" fn glyphpaper_saver_error() -> *const c_char {
    static EMPTY: &CStr = c"";
    match LAST_ERROR.lock() {
        Ok(last) => last.as_ref().map_or(EMPTY.as_ptr(), |e| e.as_ptr()),
        Err(_) => EMPTY.as_ptr(),
    }
}

fn path_from(s: *const c_char) -> Option<PathBuf> {
    if s.is_null() {
        return None;
    }
    // SAFETY: non-null, and the caller passes a NUL-terminated string.
    Some(PathBuf::from(unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()))
}

/// A saver drawing into `layer` (a `CAMetalLayer`) at `width` x `height` px, for display
/// `display` (a `CGDirectDisplayID`). `scale` is pixels per point for the glyph size.
/// `data_dir` is Glyphpaper's folder: the saver host is sandboxed, so `$HOME` there is
/// its container, not the user's home. Returns null on failure (logged).
///
/// # Safety
/// `layer` must be a live `CAMetalLayer` that outlives the saver, `data_dir` a valid C
/// string, and every call for one saver must come from the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyphpaper_saver_new(
    layer: *mut c_void,
    width: u32,
    height: u32,
    scale: f32,
    display: u32,
    data_dir: *const c_char,
) -> *mut Saver {
    let Some(dir) = path_from(data_dir) else {
        fail("no data folder");
        return std::ptr::null_mut();
    };
    if layer.is_null() {
        fail("no layer");
        return std::ptr::null_mut();
    }
    // A panic must not unwind into Swift.
    let made = std::panic::catch_unwind(|| unsafe { Saver::new(layer, [width, height], scale, display, dir) });
    match made {
        Ok(Ok(s)) => Box::into_raw(Box::new(s)),
        Ok(Err(e)) => {
            fail(e);
            std::ptr::null_mut()
        }
        Err(p) => {
            fail(panic_text(p));
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `saver` must come from `glyphpaper_saver_new` and not be freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyphpaper_saver_resize(saver: *mut Saver, width: u32, height: u32, scale: f32) {
    // SAFETY: the caller guarantees a live saver, used from one thread.
    if let Some(s) = unsafe { saver.as_mut() } {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.resize([width, height], scale)));
    }
}

/// Draws a frame; returns seconds until the next one is due (`INFINITY`: none until a resize).
///
/// # Safety
/// `saver` must come from `glyphpaper_saver_new` and not be freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyphpaper_saver_draw(saver: *mut Saver) -> f64 {
    // SAFETY: the caller guarantees a live saver, used from one thread.
    let Some(s) = (unsafe { saver.as_mut() }) else { return f64::INFINITY };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.draw())).unwrap_or_else(|p| {
        fail(panic_text(p));
        f64::NAN // tells Swift to log it and stop
    })
}

/// Re-reads Glyphpaper's config if it changed, and switches to this display's new file or
/// settings. Returns true when there's something new to draw. Cheap when nothing changed
/// (one file-time check): call it every second or so.
///
/// # Safety
/// `saver` must come from `glyphpaper_saver_new` and not be freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyphpaper_saver_check(saver: *mut Saver) -> bool {
    // SAFETY: the caller guarantees a live saver, used from one thread.
    let Some(s) = (unsafe { saver.as_mut() }) else { return false };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.check())).unwrap_or_else(|p| {
        fail(panic_text(p));
        false
    })
}

/// Stops decoding and frees the saver.
///
/// # Safety
/// `saver` must come from `glyphpaper_saver_new` (or be null), and isn't used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn glyphpaper_saver_free(saver: *mut Saver) {
    if !saver.is_null() {
        // SAFETY: made by Box::into_raw in glyphpaper_saver_new, freed once.
        drop(unsafe { Box::from_raw(saver) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Item;

    #[test]
    fn picks_this_displays_file_then_its_list_then_another_display() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-saver-{}", std::process::id()));
        let mut store = Store::load(dir.clone());
        let item = |n: &str| Item { path: PathBuf::from(format!("/m/{n}")), name: n.into() };
        let e = store.entry("benq");
        e.playlist = vec![item("a"), item("b"), item("c")];
        e.media = Some("/m/b".into());
        e.settings.font_size = 9.0;
        // On screen now first, then the rest of the list in order after it.
        let (settings, media, candidates) = pick(&store, "benq");
        assert_eq!(settings.font_size, 9.0);
        assert_eq!(media, Some(PathBuf::from("/m/b")));
        let names: Vec<&str> = candidates.iter().map(|c| c.1.as_str()).collect();
        assert_eq!(names, ["b", "c", "a"]);
        // Then another display's files, without repeats, in case none of these play here.
        let other = store.entry("dell");
        other.playlist = vec![item("d"), item("a")];
        other.media = Some("/m/d".into());
        let names: Vec<String> = pick(&store, "benq").2.into_iter().map(|c| c.1).collect();
        assert_eq!(names, ["b", "c", "a", "d"]);
        store.screens.remove("dell");
        // A display with nothing set shows another display's wallpaper.
        assert_eq!(pick(&store, "laptop").1, Some(PathBuf::from("/m/b")));
        // Nothing set anywhere: nothing to show.
        store.entry("benq").media = None;
        assert_eq!(pick(&store, "laptop").1, None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
