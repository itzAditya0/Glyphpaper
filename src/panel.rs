//! The menu-bar panel: egui on frosted glass, styled like a terminal.

use crate::gpu::{Ascii, Gpu, OFFSCREEN_FORMAT, SURFACE_FORMAT};
use crate::install::{self, SaverState};
use crate::look::Shape;
use crate::media::{self, Player};
use crate::platform;
use crate::store::{Color, Settings, Store};
use egui::collapsing_header::CollapsingState;
use egui::{Align, Color32, CornerRadius, FontFamily, FontId, Key, Layout, RichText, Sense, Stroke, TextStyle, TextWrapMode, vec2};
use egui_wgpu::wgpu;
use egui_winit::winit::dpi::{LogicalSize, PhysicalPosition};
use egui_winit::winit::event::WindowEvent;
use egui_winit::winit::event_loop::ActiveEventLoop;
use egui_winit::winit::window::{Window, WindowId, WindowLevel};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WIDTH: f32 = 380.0;
const MARGIN: f32 = 18.0;
/// What sits below the settings: launch at login, the buttons, and quit.
const FOOTER: f32 = 82.0;
/// The preview is ~340 pt wide; decoding more than this would be wasted.
const PREVIEW_SIDE: u32 = 640;
/// Tallest the preview card gets; a portrait display would otherwise push the buttons off screen.
const PREVIEW_MAX_H: f32 = 240.0;

pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub live: bool,
    /// Physical pixels.
    pub size: [u32; 2],
    pub scale: f32,
}

pub enum Action {
    /// Show this file now (and keep it in the list).
    Set { id: String, path: PathBuf },
    /// Add files to the list without changing what's on screen (unless nothing is).
    Add { id: String, paths: Vec<PathBuf> },
    /// Show list item `index` now.
    Pick { id: String, index: usize },
    Remove { id: String, index: usize },
    Rotation { id: String, mins: u32, shuffle: bool },
    Stop(String),
    Settings { id: String, settings: Settings },
    /// Fold the panel's settings away, or show them.
    HideSettings(bool),
    Login(bool),
    /// Make Glyphpaper the screen saver (installing or updating it), or put back the old one.
    Saver(bool),
    Quit,
}

struct Preview {
    path: PathBuf,
    settings: Settings,
    size: [u32; 2],
    player: Player,
    ascii: Ascii,
    texture: wgpu::Texture,
    id: egui::TextureId,
    dirty: bool,
}

pub struct Panel {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    ctx: egui::Context,
    state: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    accent: Color32,
    selected: Option<String>,
    pub pending: HashMap<String, PathBuf>,
    pub error: Option<String>,
    preview: Option<Preview>,
    fonts: Vec<String>,
    login: bool,
    in_bundle: bool,
    /// Checked each time the panel opens, and after a change.
    pub saver: install::SaverState,
    /// A screen saver change is being applied (it takes a few seconds).
    pub saver_busy: bool,
    repaint_at: Option<Instant>,
    close: bool,
    /// Lost focus to a click elsewhere: close once the mouse is up, unless a file got dropped.
    closing: bool,
    /// Logical height the content wants; the window follows it.
    content_h: f32,
    /// The settings are opening or closing.
    folding: bool,
    /// Playback is held (from the menu, the command or on battery).
    pub paused: bool,
    /// Files dropped since the last frame: one previews, several go straight to the list.
    dropped: Vec<PathBuf>,
    /// Show the minutes field even when the interval matches a preset.
    custom_rotation: bool,
}

impl Panel {
    pub fn new(el: &ActiveEventLoop, gpu: &Gpu) -> Result<Self, String> {
        let attrs = Window::default_attributes()
            .with_title("Glyphpaper")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(WIDTH, 640.0));
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        // No-op off macOS; if the blur is unavailable the panel just renders on dark glass-less black.
        let _ = window_vibrancy::apply_vibrancy(
            &*window,
            window_vibrancy::NSVisualEffectMaterial::HudWindow,
            Some(window_vibrancy::NSVisualEffectState::Active),
            Some(14.0),
        );
        let surface = gpu.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        platform::raise_metal_layer(&window);
        let size = window.inner_size();
        let config = gpu.configure(&surface, [size.width, size.height], true);

        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let renderer = egui_wgpu::Renderer::new(&gpu.device, SURFACE_FORMAT, Default::default());

        let in_bundle = std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"));
        Ok(Self {
            window,
            surface,
            config,
            ctx,
            state,
            renderer,
            accent: Color32::from_rgb(10, 132, 255),
            selected: None,
            pending: HashMap::new(),
            error: None,
            preview: None,
            fonts: platform::monospace_families(),
            login: false,
            in_bundle,
            saver: install::SaverState::Unavailable,
            saver_busy: false,
            repaint_at: None,
            close: false,
            closing: false,
            content_h: 0.0,
            folding: false,
            paused: false,
            dropped: vec![],
            custom_rotation: false,
        })
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    fn visible(&self) -> bool {
        self.window.is_visible().unwrap_or(false)
    }

    /// Open under the tray icon (or wherever the window is when there's no anchor), or close.
    pub fn toggle(&mut self, anchor: Option<tray_icon::Rect>) {
        if self.visible() {
            self.hide();
            return;
        }
        let [r, g, b] = platform::accent_color();
        self.accent = Color32::from_rgb(r, g, b);
        apply_theme(&self.ctx, self.accent);
        self.login = platform::login_item_enabled();
        if !self.saver_busy {
            self.saver = install::state();
        }
        if let Some(rect) = anchor {
            let w = self.window.outer_size().width as f64;
            let x = rect.position.x + rect.size.width as f64 / 2.0 - w / 2.0;
            let y = rect.position.y + rect.size.height as f64 + 6.0;
            self.window.set_outer_position(PhysicalPosition::new(x.max(8.0), y));
        }
        self.window.set_visible(true);
        self.window.focus_window();
        self.window.request_redraw();
    }

    fn hide(&mut self) {
        self.closing = false;
        self.window.set_visible(false);
        if let Some(p) = self.preview.take() {
            self.renderer.free_texture(&p.id);
        }
    }

    pub fn next_repaint(&self) -> Option<Instant> {
        self.repaint_at.filter(|_| self.visible())
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    pub fn on_event(&mut self, event: &WindowEvent) {
        let response = self.state.on_window_event(&self.window, event);
        match event {
            // Pressing in Finder to drag a file here also takes focus: wait for the button.
            WindowEvent::Focused(focused) => {
                self.closing = !focused;
                self.window.request_redraw();
            }
            WindowEvent::DroppedFile(path) => {
                self.closing = false;
                self.dropped.push(path.clone());
                self.window.request_redraw();
            }
            WindowEvent::CloseRequested => self.hide(),
            _ => {}
        }
        if response.repaint {
            self.window.request_redraw();
        }
    }

    fn choose(&mut self, path: PathBuf) {
        let Some(id) = self.selected.clone() else { return };
        if media::is_supported(&path) {
            self.pending.insert(id, path);
            self.error = None;
        } else {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.error = Some(format!("can't use {name}: pick a photo, video or gif"));
        }
    }

    pub fn redraw(&mut self, gpu: &Gpu, monitors: &[MonitorInfo], store: &Store) -> Vec<Action> {
        if self.closing && !platform::mouse_buttons_down() {
            self.hide();
            return vec![];
        }
        if !self.selected.as_ref().is_some_and(|id| monitors.iter().any(|m| &m.id == id)) {
            self.selected = monitors.first().map(|m| m.id.clone());
        }
        let monitor = monitors.iter().find(|m| Some(&m.id) == self.selected.as_ref());
        let ppp = self.window.scale_factor() as f32;
        let mut preview_due = None;
        if let Some(m) = monitor {
            let path = self.pending.get(&m.id).cloned().or_else(|| store.screens.get(&m.id)?.media.clone());
            preview_due = self.sync_preview(gpu, path.as_deref(), &store.settings(&m.id), m, ppp);
        }

        let mut actions = vec![];
        let dropped = std::mem::take(&mut self.dropped);
        match (dropped.len(), &self.selected) {
            (0, _) | (_, None) => {}
            (1, _) => self.choose(dropped.into_iter().next().unwrap()),
            (_, Some(id)) => actions.push(Action::Add { id: id.clone(), paths: dropped }),
        }
        // As tall as the screen, so the window can change height without a new surface.
        let mut size = self.window.inner_size();
        size.height = self.window.current_monitor().map_or(size.height, |m| m.size().height.max(size.height));
        if [size.width, size.height] != [self.config.width, self.config.height] {
            self.config = gpu.configure(&self.surface, [size.width, size.height], true);
        }
        let mut raw = self.state.take_egui_input(&self.window);
        if self.folding {
            // The window grows after this frame is laid out: don't clip to its height now.
            raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(WIDTH, size.height as f32 / ppp)));
        }
        let ctx = self.ctx.clone();
        let mut output = ctx.run_ui(raw, |ui| self.ui(ui, monitors, store, &mut actions));
        self.state.handle_platform_output(&self.window, output.platform_output);

        let height = self.window.inner_size().to_logical::<f32>(self.window.scale_factor()).height;
        if (self.content_h - height).abs() >= 1.0 {
            let _ = self.window.request_inner_size(LogicalSize::new(WIDTH, self.content_h));
            self.window.request_redraw();
        }

        let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                self.renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
            }
        }
        if let Some(frame) = gpu.acquire(&self.surface, &self.config) {
            let view = frame.texture.create_view(&Default::default());
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.config.width, self.config.height],
                pixels_per_point: output.pixels_per_point,
            };
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let extra = self.renderer.update_buffers(&gpu.device, &gpu.queue, &mut enc, &jobs, &screen);
            {
                let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("panel"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                self.renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
            }
            gpu.queue.submit(extra.into_iter().chain([enc.finish()]));
            gpu.queue.present(frame);
        }
        for id in &output.textures_delta.free {
            self.renderer.free_texture(id);
        }
        output.textures_delta.clear(); // egui's debug builds panic if this is dropped as if unapplied
        if std::mem::take(&mut self.close) {
            self.hide();
        }
        let now = Instant::now();
        let egui_due = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .filter(|d| *d < Duration::from_secs(60))
            .map(|d| now + d);
        let blink = now + Duration::from_millis(500);
        // While closing, poll the mouse: the release happens in another app, so no event comes.
        let closing = self.closing.then(|| now + Duration::from_millis(50));
        self.repaint_at = [egui_due, preview_due, Some(blink), closing].into_iter().flatten().min();
        actions
    }

    /// Keep the preview showing `path` with `settings`; returns when it next needs a frame.
    fn sync_preview(&mut self, gpu: &Gpu, path: Option<&Path>, settings: &Settings, m: &MonitorInfo, ppp: f32) -> Option<Instant> {
        let Some(path) = path else {
            if let Some(p) = self.preview.take() {
                self.renderer.free_texture(&p.id);
            }
            return None;
        };
        let w = ((WIDTH - MARGIN * 2.0) * ppp) as u32;
        let size = [w, (w as f32 * m.size[1] as f32 / m.size[0] as f32).round() as u32];
        // Same characters-per-screen as the real wallpaper, just smaller.
        let scale = m.scale * w as f32 / m.size[0] as f32;
        let reuse = self.preview.as_ref().is_some_and(|p| p.path == path && p.size == size);
        if !reuse {
            if let Some(p) = self.preview.take() {
                self.renderer.free_texture(&p.id);
            }
            let made = Player::open(path, PREVIEW_SIDE).and_then(|player| {
                let mut ascii = Ascii::new(gpu, settings, size, scale)?;
                ascii.set_look(player.look);
                let texture = gpu.texture(
                    "preview",
                    size,
                    OFFSCREEN_FORMAT,
                    wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                );
                let view = texture.create_view(&Default::default());
                let id = self.renderer.register_native_texture(&gpu.device, &view, wgpu::FilterMode::Linear);
                Ok(Preview { path: path.to_owned(), settings: settings.clone(), size, player, ascii, texture, id, dirty: true })
            });
            match made {
                Ok(p) => self.preview = Some(p),
                Err(e) => {
                    self.error = Some(e);
                    self.pending.retain(|_, p| p != path);
                    return None;
                }
            }
        }
        let p = self.preview.as_mut()?;
        if p.settings != *settings {
            if let Err(e) = p.ascii.configure(gpu, settings, size, scale) {
                self.error = Some(e);
            }
            p.settings = settings.clone();
            p.dirty = true;
        }
        if let Some(frame) = p.player.poll() {
            p.ascii.upload(gpu, frame);
            p.dirty = true;
        }
        if let Some(look) = p.player.refined_look() {
            p.ascii.set_look(look);
            p.dirty = true;
        }
        if std::mem::take(&mut p.dirty) {
            let view = p.texture.create_view(&Default::default());
            p.ascii.render(gpu, &view, OFFSCREEN_FORMAT, None);
        }
        p.player.next_deadline()
    }

    fn ui(&mut self, ui: &mut egui::Ui, monitors: &[MonitorInfo], store: &Store, actions: &mut Vec<Action>) {
        let accent = self.accent;
        let mut full = ui.max_rect();
        let background = ui.painter().add(egui::Shape::Noop);
        // Lay out for the room on the screen, not the window's current height, which follows.
        full.set_height(platform::room_below(&self.window).min(4000.0));
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(full));
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.close = true;
        }

        let frame = egui::Frame::NONE.inner_margin(MARGIN).show(ui, |ui| {
            // header
            ui.horizontal(|ui| {
                ui.label(RichText::new("glyphpaper").size(17.0).strong());
                let on = ((ui.input(|i| i.time) * 2.0) as u64).is_multiple_of(2);
                ui.label(RichText::new(if on { "█" } else { " " }).size(17.0).color(accent));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("×").size(16.0)).frame(false)).clicked() {
                        self.close = true;
                    }
                });
            });
            ui.label(RichText::new("ascii wallpapers, live").small().weak());
            ui.add_space(10.0);

            // screen tabs
            ui.horizontal_wrapped(|ui| {
                for m in monitors {
                    let selected = self.selected.as_ref() == Some(&m.id);
                    let dot = if m.live { "●" } else { "○" };
                    let text = RichText::new(format!("{dot} {}", m.name.to_lowercase()));
                    if ui.add(egui::Button::selectable(selected, text)).clicked() {
                        self.selected = Some(m.id.clone());
                        self.error = None;
                    }
                }
            });
            ui.add_space(8.0);

            let Some(m) = monitors.iter().find(|m| Some(&m.id) == self.selected.as_ref()) else {
                ui.label("no displays found");
                return;
            };
            let live = m.live;
            let pending = self.pending.get(&m.id).cloned();

            // preview card: click to choose, drop to replace
            let full_w = ui.available_width();
            let h = (full_w * m.size[1] as f32 / m.size[0] as f32).min(PREVIEW_MAX_H);
            let w = h * m.size[0] as f32 / m.size[1] as f32;
            let (strip, _) = ui.allocate_exact_size(vec2(full_w, h), Sense::hover());
            let rect = egui::Rect::from_center_size(strip.center(), vec2(w, h));
            let resp = ui.interact(rect, ui.make_persistent_id("preview"), Sense::click());
            let hovering_file = ui.input(|i| !i.raw.hovered_files.is_empty());
            let stroke = if hovering_file || resp.hovered() { accent } else { Color32::from_white_alpha(35) };
            ui.painter().rect(rect, 10.0, Color32::from_black_alpha(170), Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
            if let Some(p) = &self.preview {
                egui::Image::new((p.id, rect.size()))
                    .corner_radius(CornerRadius::same(9))
                    .paint_at(ui, rect.shrink(1.0));
            } else {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "drop a photo, video or gif\nor click to choose",
                    FontId::new(12.0, FontFamily::Monospace),
                    Color32::from_white_alpha(140),
                );
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                let exts: Vec<&str> = media::IMAGE_EXTS.iter().chain(media::VIDEO_EXTS).copied().collect();
                if let Some(path) = rfd::FileDialog::new().add_filter("photos, videos, gifs", &exts).pick_file() {
                    self.choose(path);
                }
                // The dialog took focus; take it back so that doesn't count as a click elsewhere.
                self.window.focus_window();
            }

            // file line
            let file = pending.as_ref().or(store.screens.get(&m.id).and_then(|e| e.media.as_ref()));
            let (name, state) = match (&pending, file) {
                (Some(p), _) => (file_name(p), "not set yet"),
                (None, Some(p)) if live => {
                    let entry = store.screens.get(&m.id);
                    let item = entry.and_then(|e| e.playlist.iter().find(|i| &i.path == p));
                    (item.map_or_else(|| file_name(p), |i| i.name.clone()), if self.paused { "paused" } else { "live" })
                }
                _ => ("no file".to_owned(), ""),
            };
            let path = file.filter(|_| !state.is_empty()).map(|p| p.display().to_string());
            file_line(ui, accent, &name, path, state);
            if let Some(e) = &self.error {
                ui.add(egui::Label::new(RichText::new(format!("! {e}")).color(accent.lerp_to_gamma(Color32::WHITE, 0.3))).wrap());
            }
            ui.add_space(8.0);

            // wallpapers on this screen
            let entry = store.screens.get(&m.id).cloned().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(RichText::new(">").color(accent));
                ui.label(RichText::new("wallpapers").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new("+ add").small()).on_hover_text("add photos, videos or gifs to this screen").clicked() {
                        let exts: Vec<&str> = media::IMAGE_EXTS.iter().chain(media::VIDEO_EXTS).copied().collect();
                        if let Some(paths) = rfd::FileDialog::new().add_filter("photos, videos, gifs", &exts).pick_files() {
                            actions.push(Action::Add { id: m.id.clone(), paths });
                        }
                        self.window.focus_window();
                    }
                });
            });
            if entry.playlist.is_empty() {
                ui.label(RichText::new("  none yet: set one, or add several to rotate").small().weak());
            }
            let current = entry.current().filter(|_| live);
            egui::ScrollArea::vertical().max_height(132.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, item) in entry.playlist.iter().enumerate() {
                    playlist_row(ui, accent, i, &item.name, current == Some(i), |a| {
                        actions.push(match a {
                            RowAction::Pick => Action::Pick { id: m.id.clone(), index: i },
                            RowAction::Remove => Action::Remove { id: m.id.clone(), index: i },
                        })
                    });
                }
            });
            if entry.playlist.len() > 1 {
                let (mut mins, mut shuffle) = (entry.rotate_mins, entry.shuffle);
                row(ui, "change", |ui| {
                    let label = |m: u32| ROTATIONS.iter().find(|r| r.0 == m).map(|r| r.1.to_owned());
                    let custom = self.custom_rotation || label(mins).is_none();
                    egui::ComboBox::from_id_salt("rotate")
                        .selected_text(if custom { "custom".to_owned() } else { label(mins).unwrap() })
                        .width(118.0)
                        .show_ui(ui, |ui| {
                            for &(m, name) in ROTATIONS {
                                if ui.selectable_label(!custom && mins == m, name).clicked() {
                                    mins = m;
                                    self.custom_rotation = false;
                                }
                            }
                            if ui.selectable_label(custom, "custom").clicked() {
                                self.custom_rotation = true;
                                mins = mins.max(1);
                            }
                        });
                    if custom {
                        ui.add(egui::DragValue::new(&mut mins).range(1..=10080).suffix(" min"));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(egui::Button::selectable(shuffle, "shuffle")).clicked() {
                            shuffle = !shuffle;
                        }
                    });
                });
                if let Some(due) = entry.rotate_due().filter(|_| live) {
                    let left = due.saturating_sub(crate::store::unix_now());
                    ui.label(RichText::new(format!("  next in {}", duration(left))).small().weak());
                }
                if (mins, shuffle) != (entry.rotate_mins, entry.shuffle) {
                    actions.push(Action::Rotation { id: m.id.clone(), mins, shuffle });
                }
            }
            ui.add_space(8.0);

            // settings
            let hidden = store.prefs.settings_hidden;
            let clicked = section(ui, "settings", accent, hidden);
            if clicked {
                actions.push(Action::HideSettings(!hidden));
            }
            let mut fold = CollapsingState::load_with_default_open(ui.ctx(), ui.make_persistent_id("settings"), !hidden);
            fold.set_open(!hidden);
            let shown = fold.openness(ui.ctx());
            self.folding = clicked || (shown > 0.0 && shown < 1.0);
            fold.show_body_unindented(ui, |ui| {
                ui.set_opacity(shown);
                let room = ui.available_height() - FOOTER;
                egui::ScrollArea::vertical().id_salt("settings").max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                    let before = store.settings(&m.id);
                    let mut s = before.clone();
                    row(ui, "font", |ui| {
                        egui::ComboBox::from_id_salt("font")
                            .selected_text(&s.font)
                            .width(ui.available_width())
                            .height(260.0)
                            .show_ui(ui, |ui| {
                                for f in &self.fonts {
                                    ui.selectable_value(&mut s.font, f.clone(), f);
                                }
                            });
                    });
                    row(ui, "size", |ui| block_slider(ui, &mut s.font_size, 6.0..=24.0, accent, |v| format!("{v:.0} pt")));
                    row(ui, "contrast", |ui| block_slider(ui, &mut s.contrast, 0.5..=2.5, accent, |v| format!("{v:.2}")));
                    row(ui, "bright", |ui| block_slider(ui, &mut s.brightness, -0.5..=0.5, accent, |v| format!("{v:+.2}")));
                    row(ui, "speed", |ui| block_slider(ui, &mut s.transition_secs, 0.5..=6.0, accent, |v| format!("{v:.1} s")));
                    row(ui, "shape", |ui| {
                        for (shape, name) in [(Shape::Auto, "auto"), (Shape::Fill, "fill"), (Shape::Fit, "fit")] {
                            if ui.add(egui::Button::selectable(s.shape == shape, name)).clicked() {
                                s.shape = shape;
                            }
                        }
                    });
                    row(ui, "tone", |ui| {
                        if ui.add(egui::Button::selectable(s.auto, "auto")).clicked() {
                            s.auto = true;
                        }
                        if ui.add(egui::Button::selectable(!s.auto, "manual")).clicked() {
                            s.auto = false;
                        }
                    });
                    row(ui, "color", |ui| {
                        let name = |c| COLORS.iter().find(|x| x.0 == c).map_or("", |x| x.1);
                        egui::ComboBox::from_id_salt("color").selected_text(name(s.color)).width(ui.available_width()).show_ui(ui, |ui| {
                            for &(color, name) in COLORS {
                                ui.selectable_value(&mut s.color, color, name);
                            }
                        });
                    });
                    row(ui, "glow", |ui| {
                        if ui.add(egui::Button::selectable(!s.crt, "off")).clicked() {
                            s.crt = false;
                        }
                        if ui.add(egui::Button::selectable(s.crt, "crt")).clicked() {
                            s.crt = true;
                        }
                    });
                    s.font_size = s.font_size.round();
                    if s != before {
                        actions.push(Action::Settings { id: m.id.clone(), settings: s });
                    }
                    row(ui, "saver", |ui| {
                        let enabled = self.saver != SaverState::Unavailable && !self.saver_busy;
                        let on = matches!(self.saver, SaverState::On | SaverState::Outdated);
                        let hover = "your wallpapers as the screen saver: each display shows its own";
                        let off_button = ui.add_enabled(enabled, egui::Button::selectable(!on, "off"));
                        let on_button = ui.add_enabled(enabled, egui::Button::selectable(on, "on"));
                        if off_button.on_disabled_hover_text("needs Glyphpaper.app on an Apple silicon Mac").clicked() && on {
                            actions.push(Action::Saver(false));
                        }
                        if on_button.on_hover_text(hover).clicked() && !on {
                            actions.push(Action::Saver(true));
                        }
                        if self.saver_busy {
                            ui.label(RichText::new("applying…").small().weak());
                        } else if self.saver == SaverState::Outdated && ui.add(egui::Button::new("update").small()).clicked() {
                            actions.push(Action::Saver(true));
                        }
                    });
                });
            });
            ui.add_space(12.0);

            // actions
            ui.horizontal(|ui| {
                let mut login = self.login;
                let toggle = ui
                    .add_enabled(self.in_bundle, egui::Checkbox::new(&mut login, "launch at login"))
                    .on_disabled_hover_text("available when running Glyphpaper.app");
                if toggle.changed() {
                    self.login = login;
                    actions.push(Action::Login(login));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let set = match pending.is_some() {
                        true => egui::Button::new(RichText::new("[ set ]").color(Color32::BLACK).strong()).fill(accent),
                        false => egui::Button::new("[ set ]"),
                    };
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.add_enabled(pending.is_some(), set).clicked() || (enter && pending.is_some()) {
                        actions.push(Action::Set { id: m.id.clone(), path: pending.clone().unwrap() });
                    }
                    if ui.add_enabled(live, egui::Button::new("[ stop ]")).clicked() {
                        actions.push(Action::Stop(m.id.clone()));
                    }
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("quit").small().weak()).frame(false)).clicked() {
                    actions.push(Action::Quit);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).small().weak());
                });
            });
        });
        self.content_h = frame.response.rect.height().ceil();
        full.set_height(self.content_h);
        // A light tint over the blur keeps text readable on bright wallpapers.
        ui.painter().set(
            background,
            egui::epaint::RectShape::new(
                full.shrink(0.5),
                14.0,
                Color32::from_black_alpha(90),
                Stroke::new(1.0, Color32::from_white_alpha(28)),
                egui::StrokeKind::Inside,
            ),
        );
    }
}

/// Rotation presets: minutes (0 = never) and how the menu says it.
const ROTATIONS: &[(u32, &str)] = &[
    (0, "never"),
    (5, "every 5 min"),
    (15, "every 15 min"),
    (30, "every 30 min"),
    (60, "every hour"),
    (360, "every 6 hours"),
    (1440, "every day"),
];

const COLORS: &[(Color, &str)] = &[
    (Color::Picture, "from the picture"),
    (Color::Green, "green phosphor"),
    (Color::Amber, "amber"),
    (Color::White, "white"),
    (Color::Accent, "macOS accent color"),
];

fn duration(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{} min", secs.div_ceil(60)),
        3600..86400 => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d {}h", secs / 86400, secs % 86400 / 3600),
    }
}

enum RowAction {
    Pick,
    Remove,
}

/// `● 2  french exit.jpeg            ×`: click the name to show it, × to take it off the list.
fn playlist_row(ui: &mut egui::Ui, accent: Color32, i: usize, name: &str, current: bool, mut act: impl FnMut(RowAction)) {
    ui.horizontal(|ui| {
        let dot = RichText::new(if current { "●" } else { " " }).color(accent);
        ui.label(dot);
        ui.label(RichText::new(format!("{:>2}", i + 1)).monospace().weak());
        let w = (ui.available_width() - 26.0).max(40.0);
        ui.allocate_ui_with_layout(vec2(w, 18.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_width(w);
            let text = RichText::new(name).monospace();
            let text = if current { text.color(Color32::WHITE) } else { text.color(Color32::from_white_alpha(170)) };
            let r = ui.add(egui::Label::new(text).truncate().sense(Sense::click()));
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !current {
                act(RowAction::Pick);
            }
        });
        if ui.add(egui::Button::new(RichText::new("×").weak()).frame(false)).on_hover_text("remove from this screen").clicked() {
            act(RowAction::Remove);
        }
    });
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// `> name ... state`. A long name is cut with an ellipsis (full path on hover); left as-is it
/// widened the whole panel past the window edge and pushed [ set ] and the font menu off screen.
fn file_line(ui: &mut egui::Ui, accent: Color32, name: &str, path: Option<String>, state: &str) {
    egui::containers::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            ui.label(RichText::new(">").color(accent));
            let label = ui.label(RichText::new(name).monospace());
            if let Some(path) = path {
                label.on_hover_ui(|ui| {
                    ui.add(egui::Label::new(path).wrap());
                });
            }
        },
        |ui| {
            ui.label(RichText::new(state).small().weak());
        },
    );
}

/// A heading that folds its section away. Returns whether it was clicked.
fn section(ui: &mut egui::Ui, title: &str, accent: Color32, hidden: bool) -> bool {
    let mark = RichText::new(if hidden { ">" } else { "▾" }).color(accent);
    let button = ui.add(egui::Button::new((mark, RichText::new(title).strong())).gap(ui.spacing().item_spacing.x).frame(false));
    ui.add_space(2.0);
    button.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if hidden { "show" } else { "hide" }).clicked()
}

fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(72.0, 18.0), Sense::hover());
        let font = TextStyle::Body.resolve(ui.style());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, font, Color32::from_white_alpha(120));
        add(ui);
    });
}

/// A slider drawn as a bar of blocks: ▕██████░░░░▏ 10 pt
fn block_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    accent: Color32,
    text: impl Fn(f32) -> String,
) {
    let (lo, hi) = (*range.start(), *range.end());
    let (full, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::click_and_drag());
    let rect = full.with_max_x(full.right() - 62.0);
    // Presses on the value text don't jump the bar to max.
    let on_bar = ui.input(|i| i.pointer.press_origin()).is_some_and(|o| o.x <= rect.right());
    if let Some(pos) = resp.interact_pointer_pos().filter(|_| on_bar) {
        *value = lo + ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) * (hi - lo);
    }
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    const BLOCKS: usize = 22;
    let filled = (t * BLOCKS as f32).round() as usize;
    let gap = 2.0;
    let bw = (rect.width() - gap * (BLOCKS - 1) as f32) / BLOCKS as f32;
    let dim = if resp.hovered() { 60 } else { 34 };
    for i in 0..BLOCKS {
        let x = rect.left() + i as f32 * (bw + gap);
        let block = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 2.0), vec2(bw, rect.height() - 4.0));
        let color = if i < filled { accent } else { Color32::from_white_alpha(dim) };
        ui.painter().rect_filled(block, 1.5, color);
    }
    let font = TextStyle::Monospace.resolve(ui.style());
    ui.painter().text(full.right_center(), egui::Align2::RIGHT_CENTER, text(*value), font, Color32::from_white_alpha(230));
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some((bytes, index)) = platform::ui_font() {
        let mut data = egui::FontData::from_owned(bytes);
        data.index = index;
        fonts.font_data.insert("system-mono".into(), Arc::new(data));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().insert(0, "system-mono".into());
        }
    }
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context, accent: Color32) {
    let white = Color32::from_white_alpha;
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = Color32::from_rgba_premultiplied(18, 18, 20, 245);
    v.window_stroke = Stroke::new(1.0, white(30));
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.popup_shadow = egui::Shadow::NONE;
    v.override_text_color = Some(white(230));
    v.extreme_bg_color = Color32::from_black_alpha(110);
    v.selection.bg_fill = accent.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, accent);
    let widgets = &mut v.widgets;
    for (w, fill, stroke) in [
        (&mut widgets.noninteractive, 0, 22),
        (&mut widgets.inactive, 16, 34),
        (&mut widgets.hovered, 30, 70),
        (&mut widgets.active, 44, 110),
        (&mut widgets.open, 30, 70),
    ] {
        w.bg_fill = white(fill);
        w.weak_bg_fill = white(fill);
        w.bg_stroke = Stroke::new(1.0, white(stroke));
        w.corner_radius = CornerRadius::same(6);
        w.expansion = 0.0;
    }
    widgets.hovered.bg_stroke = Stroke::new(1.0, accent.gamma_multiply(0.8));
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.visuals = v.clone();
        style.animation_time = 0.22;
        style.spacing.item_spacing = vec2(8.0, 7.0);
        style.spacing.button_padding = vec2(10.0, 4.0);
        // Never let text grow a row past the fixed-width window; cut it instead.
        style.wrap_mode = Some(TextWrapMode::Truncate);
        style.text_styles = [
            (TextStyle::Heading, FontId::new(16.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
            (TextStyle::Small, FontId::new(10.5, FontFamily::Proportional)),
        ]
        .into();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long file name used to widen the panel and push [ set ] past the window's right edge.
    #[test]
    fn long_file_name_keeps_controls_on_screen() {
        let ctx = egui::Context::default();
        apply_theme(&ctx, Color32::from_rgb(10, 132, 255));
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(WIDTH, 640.0));
        let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let (mut set, mut combo) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        let mut output = ctx.run_ui(raw, |ui| {
            egui::Frame::NONE.inner_margin(MARGIN).show(ui, |ui| {
                let name = "Screenshot 2026-12-14 at 10.23.45 PM (wallpaper final v2).png";
                file_line(ui, Color32::WHITE, name, Some(name.into()), "not set yet");
                row(ui, "font", |ui| {
                    combo = egui::ComboBox::from_id_salt("font")
                        .selected_text("Menlo")
                        .width(ui.available_width())
                        .show_ui(ui, |_| {})
                        .response
                        .rect;
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut false, "launch at login");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| set = ui.button("[ set ]").rect);
                });
            });
        });
        output.textures_delta.clear();
        assert!(set.right() <= WIDTH - MARGIN + 0.5, "[ set ] at {set:?}");
        assert!(combo.right() <= WIDTH - MARGIN + 0.5, "font menu at {combo:?}");
    }
}
