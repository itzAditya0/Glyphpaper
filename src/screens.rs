//! One live wallpaper per monitor: a desktop-level window, its surface, renderer and player.

use crate::gpu::{Ascii, Gpu, SURFACE_FORMAT, Transition};
use crate::media::Player;
use crate::platform;
use crate::store::Settings;
use egui_wgpu::wgpu;
use egui_winit::winit::event_loop::ActiveEventLoop;
use egui_winit::winit::monitor::MonitorHandle;
use egui_winit::winit::window::{Window, WindowId};
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Running {
    kind: u32,
    seed: u32,
    /// Set at the first presented frame, so a window that appears late still shows all of it.
    start: Option<Instant>,
    secs: f32,
}

pub struct Screen {
    pub id: String,
    pub native: u32,
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub ascii: Ascii,
    player: Player,
    running: Option<Running>,
    occluded: bool,
    paused: bool,
    redraw: bool,
    /// After a failed acquire, wait until then instead of spinning.
    retry_at: Instant,
    /// When to (re)write the real-wallpaper still.
    pub still_due: Option<Instant>,
}

impl Screen {
    pub fn new(
        el: &ActiveEventLoop,
        gpu: &Gpu,
        id: &str,
        monitor: &MonitorHandle,
        settings: &Settings,
        player: Player,
    ) -> Result<Self, String> {
        let attrs = Window::default_attributes()
            .with_title("Glyphpaper")
            .with_decorations(false)
            .with_resizable(false)
            // Transparent until the first frame lands, so the old wallpaper shows instead of a
            // black flash. (Hidden would be worse: macOS reports it occluded and we'd never draw.)
            .with_transparent(true)
            .with_position(monitor.position())
            .with_inner_size(monitor.size());
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        platform::make_desktop_window(&window);
        let surface = gpu.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let config = gpu.configure(&surface, [size.width, size.height], false);
        let mut ascii = Ascii::new(gpu, settings, [config.width, config.height], window.scale_factor() as f32)?;
        ascii.set_look(player.look);
        let mut player = player;
        ascii.fit(&mut player);
        Ok(Self {
            id: id.to_owned(),
            native: platform::native_id(monitor),
            window,
            surface,
            config,
            ascii,
            player,
            running: None,
            occluded: false,
            paused: false,
            redraw: true,
            retry_at: Instant::now(),
            still_due: None,
        })
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    /// Keep the window on its monitor after a resolution or arrangement change.
    pub fn fit_to(&self, monitor: &MonitorHandle) {
        if self.window.outer_position().ok() != Some(monitor.position()) {
            self.window.set_outer_position(monitor.position());
        }
        if self.window.inner_size() != monitor.size() {
            let _ = self.window.request_inner_size(monitor.size());
        }
    }

    /// Start a transition from whatever `ascii.old` holds to the current player.
    pub fn begin_transition(&mut self, gpu: &Gpu, label: &str, secs: f32) {
        let seed = std::collections::hash_map::RandomState::new().hash_one(Instant::now()) as u32;
        self.ascii.set_prompt(gpu, &format!("$ glyphpaper set {label}"));
        self.running = Some(Running { kind: seed & 1, seed, start: None, secs: secs.max(0.1) });
        self.still_due = None;
        self.redraw = true;
    }

    /// Swap in new media, transitioning from what's on screen now.
    pub fn replace(&mut self, gpu: &Gpu, player: Player, settings: &Settings, label: &str) -> Result<(), String> {
        self.ascii.snapshot_old(gpu);
        self.ascii.set_look(player.look);
        self.player = player;
        self.play_or_pause();
        self.apply_settings(gpu, settings)?;
        self.begin_transition(gpu, label, settings.transition_secs);
        Ok(())
    }

    pub fn apply_settings(&mut self, gpu: &Gpu, settings: &Settings) -> Result<(), String> {
        let size = [self.config.width, self.config.height];
        self.ascii.configure(gpu, settings, size, self.window.scale_factor() as f32)?;
        self.ascii.fit(&mut self.player);
        self.redraw = true;
        self.still_due = Some(Instant::now() + Duration::from_secs(1));
        Ok(())
    }

    pub fn resized(&mut self, gpu: &Gpu) {
        let size = self.window.inner_size();
        let scale = self.window.scale_factor() as f32;
        // macOS sends one at creation; re-exporting the still for it would reset the wallpaper.
        if [size.width, size.height] == self.ascii.size() && scale == self.ascii.scale() {
            return;
        }
        self.config = gpu.configure(&self.surface, [size.width, size.height], false);
        if let Err(e) = self.ascii.resize(gpu, [self.config.width, self.config.height], scale) {
            eprintln!("glyphpaper: resize: {e}");
        }
        self.ascii.fit(&mut self.player);
        self.redraw = true;
        self.still_due = Some(Instant::now() + Duration::from_secs(1));
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        self.play_or_pause();
        self.redraw |= !occluded;
    }

    /// Hold the current frame. A transition still finishes.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.play_or_pause();
    }

    fn play_or_pause(&mut self) {
        if self.occluded || self.paused {
            self.player.pause();
        } else {
            self.player.resume();
        }
    }

    pub fn next_deadline(&mut self) -> Option<Instant> {
        if self.occluded {
            return None;
        }
        let due = if self.redraw || self.running.is_some() { Some(Instant::now()) } else { self.player.next_deadline() };
        due.map(|t| t.max(self.retry_at))
    }

    /// The finished picture as RGBA, for the real-wallpaper still.
    pub fn export(&mut self, gpu: &Gpu) -> Vec<u8> {
        // The window may not have drawn yet (occluded, or just created), so upload explicitly.
        self.ascii.upload(gpu, self.player.current());
        self.ascii.export(gpu)
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    pub fn draw(&mut self, gpu: &Gpu) {
        // Acquire first: a video frame uploaded but never submitted stays in wgpu's staging memory.
        let Some(frame) = gpu.acquire(&self.surface, &self.config) else {
            self.retry_at = Instant::now() + Duration::from_millis(100);
            return;
        };
        if let Some(picture) = self.player.poll() {
            self.ascii.upload(gpu, picture);
        }
        if let Some(look) = self.player.refined_look() {
            self.ascii.set_look(look);
            // The lock-screen still should match; once the transition is over, re-export.
            if self.running.is_none() {
                self.still_due = Some(Instant::now() + Duration::from_secs(1));
            }
        }
        let mut transition = None;
        if let Some(r) = &mut self.running {
            let progress = r.start.get_or_insert_with(Instant::now).elapsed().as_secs_f32() / r.secs;
            if progress < 1.0 {
                transition = Some(Transition { kind: r.kind, seed: r.seed, progress });
            } else {
                self.running = None;
                self.still_due = Some(Instant::now());
            }
        }
        let view = frame.texture.create_view(&Default::default());
        self.ascii.render(gpu, &view, SURFACE_FORMAT, transition);
        gpu.queue.present(frame);
        self.redraw = false;
    }
}
