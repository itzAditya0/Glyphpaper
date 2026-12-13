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
    start: Instant,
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
    shown: bool,
    redraw: bool,
    /// When to (re)write the real-wallpaper still.
    pub still_due: Option<Instant>,
}

impl Screen {
    pub fn new(
        el: &ActiveEventLoop,
        gpu: &Gpu,
        monitor: &MonitorHandle,
        settings: &Settings,
        player: Player,
    ) -> Result<Self, String> {
        let attrs = Window::default_attributes()
            .with_title("Glyphpaper")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_position(monitor.position())
            .with_inner_size(monitor.size());
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        platform::make_desktop_window(&window);
        let surface = gpu.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let config = gpu.configure(&surface, [size.width, size.height], false);
        let ascii = Ascii::new(gpu, settings, [config.width, config.height], window.scale_factor() as f32)?;
        let native = platform::native_id(monitor);
        Ok(Self {
            id: platform::display_id(native),
            native,
            window,
            surface,
            config,
            ascii,
            player,
            running: None,
            occluded: false,
            shown: false,
            redraw: true,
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
        self.running = Some(Running { kind: seed & 1, seed, start: Instant::now(), secs: secs.max(0.1) });
        self.still_due = None;
        self.redraw = true;
    }

    /// Swap in new media, transitioning from what's on screen now.
    pub fn replace(&mut self, gpu: &Gpu, player: Player, settings: &Settings, label: &str) -> Result<(), String> {
        self.ascii.snapshot_old(gpu);
        self.player = player;
        self.apply_settings(gpu, settings)?;
        self.begin_transition(gpu, label, settings.transition_secs);
        Ok(())
    }

    pub fn apply_settings(&mut self, gpu: &Gpu, settings: &Settings) -> Result<(), String> {
        let size = [self.config.width, self.config.height];
        self.ascii.configure(gpu, settings, size, self.window.scale_factor() as f32)?;
        self.redraw = true;
        self.still_due = Some(Instant::now() + Duration::from_secs(1));
        Ok(())
    }

    pub fn resized(&mut self, gpu: &Gpu) {
        let size = self.window.inner_size();
        self.config = gpu.configure(&self.surface, [size.width, size.height], false);
        let scale = self.window.scale_factor() as f32;
        if let Err(e) = self.ascii.resize(gpu, [self.config.width, self.config.height], scale) {
            eprintln!("glyphpaper: resize: {e}");
        }
        self.redraw = true;
        self.still_due = Some(Instant::now() + Duration::from_secs(1));
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        if occluded {
            self.player.pause();
        } else {
            self.player.resume();
            self.redraw = true;
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        if !self.shown || self.redraw || (self.running.is_some() && !self.occluded) {
            return Some(Instant::now());
        }
        if self.occluded { None } else { self.player.next_deadline() }
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    pub fn draw(&mut self, gpu: &Gpu) {
        if let Some(frame) = self.player.poll() {
            self.ascii.upload(gpu, frame);
        }
        let mut transition = None;
        if let Some(r) = &self.running {
            let progress = r.start.elapsed().as_secs_f32() / r.secs;
            if progress < 1.0 {
                transition = Some(Transition { kind: r.kind, seed: r.seed, progress });
            } else {
                self.running = None;
                self.still_due = Some(Instant::now());
            }
        }
        let Some(frame) = gpu.acquire(&self.surface, &self.config) else { return };
        let view = frame.texture.create_view(&Default::default());
        self.ascii.render(gpu, &view, SURFACE_FORMAT, transition);
        gpu.queue.present(frame);
        self.redraw = false;
        if !self.shown {
            // Shown only once there's a picture, so setting a wallpaper never flashes black.
            self.window.set_visible(true);
            self.shown = true;
        }
    }
}
