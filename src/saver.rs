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
use crate::store::{Settings, Store};
use egui_wgpu::wgpu;
use std::ffi::{CStr, CString, c_char, c_void};
use std::hash::BuildHasher;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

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
    player: Option<Player>,
    settings: Settings,
    /// The opening transition: from black, decoding into the wallpaper.
    kind: u32,
    seed: u32,
    start: Option<Instant>,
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
        let store = Store::load(dir);
        // This display's wallpaper; on a display without one, any display's.
        let id = platform::display_id(display);
        let live = |e: &&crate::store::Entry| e.media.is_some();
        let entry = store.screens.get(&id).filter(live).or_else(|| store.screens.values().find(live));
        let settings = entry.map(|e| e.settings.clone()).unwrap_or_default();
        let mut ascii = Ascii::new(gpu, &settings, [config.width, config.height], scale)?;
        // What's on screen now first, then the rest of that display's list: if one won't
        // play here (the saver host is sandboxed), another will rather than a black screen.
        let mut candidates: Vec<(PathBuf, String)> = vec![];
        if let Some(e) = entry {
            let at = e.current().unwrap_or(0);
            let n = e.playlist.len();
            candidates.extend((0..n).map(|k| &e.playlist[(at + k) % n]).map(|i| (i.path.clone(), i.name.clone())));
            if candidates.is_empty() {
                candidates.extend(e.media.clone().map(|m| (m, String::new())));
            }
        }
        let mut failed = None;
        let mut player = None;
        for (path, name) in candidates {
            match Player::open(&path, MAX_SIDE) {
                Ok(mut p) => {
                    let f = p.current();
                    let side = ascii.side_needed([f.width, f.height], f.turns, &p.look);
                    p.fit_video(side);
                    player = Some((p, name));
                    break;
                }
                Err(e) => {
                    fail(format!("{name}: {e}"));
                    failed.get_or_insert(format!("$ glyphpaper: couldn't play {name} here: {e}"));
                }
            }
        }
        let seed = std::collections::hash_map::RandomState::new().hash_one(Instant::now()) as u32;
        let kind = match &player {
            Some((p, name)) => {
                ascii.set_look(p.look);
                ascii.upload(gpu, p.current());
                ascii.set_prompt(gpu, &format!("$ glyphpaper {name}"));
                seed & 1
            }
            None => {
                ascii.set_prompt(gpu, failed.as_deref().unwrap_or(NOTHING_SET));
                1
            }
        };
        let player = player.map(|(p, _)| p);
        Ok(Self { surface, config, ascii, player, settings, kind, seed, start: None })
    }

    fn resize(&mut self, size: [u32; 2], scale: f32) {
        let gpu = gpu();
        self.config = gpu.configure(&self.surface, size, false);
        if let Err(e) = self.ascii.resize(gpu, [self.config.width, self.config.height], scale) {
            eprintln!("glyphpaper saver: resize: {e}");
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
        let secs = self.settings.transition_secs.max(0.1);
        let mut progress = self.start.get_or_insert_with(Instant::now).elapsed().as_secs_f32() / secs;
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
