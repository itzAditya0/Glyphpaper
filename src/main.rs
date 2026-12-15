//! Glyphpaper: photos, videos and GIFs as live ASCII wallpapers.
#![deny(unsafe_code)]

mod atlas;
mod gpu;
mod look;
mod media;
mod panel;
mod platform;
mod screens;
mod store;

use egui_winit::winit;
use panel::{Action, MonitorInfo, Panel};
use screens::Screen;
use std::path::Path;
use std::time::{Duration, Instant};
use store::Store;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::monitor::MonitorHandle;
use winit::window::WindowId;

const MONITOR_POLL: Duration = Duration::from_secs(2);

enum UserEvent {
    Tray(TrayIconEvent),
}

struct App {
    gpu: gpu::Gpu,
    store: Store,
    screens: Vec<Screen>,
    panel: Option<Panel>,
    tray: Option<tray_icon::TrayIcon>,
    next_poll: Instant,
}

fn main() {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }
    let event_loop = builder.build().expect("event loop");
    let proxy = event_loop.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(UserEvent::Tray(e));
    }));
    let mut app = App {
        gpu: gpu::Gpu::new(),
        store: Store::load(Store::default_dir()),
        screens: vec![],
        panel: None,
        tray: None,
        next_poll: Instant::now(),
    };
    event_loop.run_app(&mut app).expect("event loop");
}

impl App {
    fn monitors(el: &ActiveEventLoop) -> Vec<(String, MonitorHandle)> {
        el.available_monitors()
            .map(|m| (platform::display_id(platform::native_id(&m)), m))
            .collect()
    }

    fn monitor_infos(&self, el: &ActiveEventLoop) -> Vec<MonitorInfo> {
        Self::monitors(el)
            .into_iter()
            .map(|(id, m)| MonitorInfo {
                live: self.screens.iter().any(|s| s.id == id),
                name: platform::screen_name(platform::native_id(&m)).or_else(|| m.name()).unwrap_or_else(|| "display".into()),
                size: [m.size().width.max(1), m.size().height.max(1)],
                scale: m.scale_factor() as f32,
                id,
            })
            .collect()
    }

    /// Match wallpaper windows to the connected monitors: restore, follow, or drop them.
    fn sync_screens(&mut self, el: &ActiveEventLoop) {
        let monitors = Self::monitors(el);
        self.screens.retain(|s| monitors.iter().any(|(id, _)| *id == s.id));
        for (id, monitor) in &monitors {
            if let Some(screen) = self.screens.iter().find(|s| &s.id == id) {
                screen.fit_to(monitor);
                continue;
            }
            let Some(entry) = self.store.screens.get(id) else { continue };
            let Some(media) = entry.media.clone() else { continue };
            let settings = entry.settings.clone();
            // No transition on restore: the real wallpaper already shows this picture.
            match media::Player::open(&media, media::MAX_SIDE).and_then(|p| Screen::new(el, &self.gpu, monitor, &settings, p)) {
                Ok(screen) => self.screens.push(screen),
                Err(e) => {
                    // Don't retry a broken file every poll; the still stays as the real wallpaper.
                    self.store.entry(id).media = None;
                    self.store.save();
                    self.report(format!("couldn't bring back the live wallpaper: {e}"));
                }
            }
        }
    }

    fn apply(&mut self, el: &ActiveEventLoop, id: &str, path: &Path) -> Result<(), String> {
        let (_, monitor) = Self::monitors(el)
            .into_iter()
            .find(|(m, _)| m == id)
            .ok_or("that display is no longer connected")?;
        let media = self.store.import_media(id, path)?;
        let player = media::Player::open(&media, media::MAX_SIDE).inspect_err(|_| self.store.remove_owned(Some(&media)))?;
        let settings = self.store.settings(id);
        let label = path.file_name().unwrap_or_default().to_string_lossy().into_owned();

        if let Some(screen) = self.screens.iter_mut().find(|s| s.id == id) {
            screen.replace(&self.gpu, player, &settings, &label)?;
        } else {
            let native = platform::native_id(&monitor);
            let current = platform::current_wallpaper(native);
            let mut screen = Screen::new(el, &self.gpu, &monitor, &settings, player)?;
            // Transition from the wallpaper macOS shows right now.
            let picture = current
                .as_deref()
                .and_then(platform::wallpaper_picture)
                .and_then(|p| platform::decode_image(&p, 1024).ok())
                .and_then(|frames| frames.into_iter().next());
            if let Some(frame) = picture {
                screen.ascii.old_from_frame(&self.gpu, &frame);
            }
            screen.begin_transition(&self.gpu, &label, settings.transition_secs);
            self.screens.push(screen);
            if self.store.entry(id).original_wallpaper.is_none()
                && let Some(original) = current.filter(|p| !self.store.is_still(p))
            {
                let copy = self.store.copy_original(id, &original);
                let entry = self.store.entry(id);
                entry.original_wallpaper = Some(original);
                if let Some(old) = copy.and_then(|c| entry.original_copy.replace(c)) {
                    self.store.remove_owned(Some(&old));
                }
            }
        }
        let old = self.store.entry(id).media.replace(media);
        self.store.remove_owned(old.as_deref());
        self.store.save();
        Ok(())
    }

    fn stop(&mut self, id: &str) -> Result<(), String> {
        let native = self.screens.iter().find(|s| s.id == id).map(|s| s.native);
        self.screens.retain(|s| s.id != id);
        let media = self.store.entry(id).media.take();
        self.store.remove_owned(media.as_deref());
        let result = match native {
            // Not live on this screen, so macOS already shows something else.
            None => Ok(()),
            Some(native) => self.store.restore_target(id).and_then(|target| {
                let Some(target) = target else { return Ok(()) };
                platform::set_wallpaper(native, &target)?;
                self.store.finish_restore(id, &target);
                Ok(())
            }),
        };
        self.store.save();
        result.map_err(|e| format!("couldn't put back your old wallpaper ({e}); pick one in System Settings"))
    }

    /// Write the finished frame as a PNG and make it the real macOS wallpaper.
    fn export_still(&mut self, i: usize) {
        let screen = &mut self.screens[i];
        screen.still_due = None;
        let [w, h] = screen.ascii.size();
        // shortcut: renders + encodes on the main thread (~100 ms hitch once per change); thread it if noticed.
        let rgba = screen.export(&self.gpu);
        let path = self.store.new_still_path(&screen.id);
        let result = store::write_png(&path, w, h, &rgba).and_then(|_| platform::set_wallpaper(screen.native, &path));
        if let Err(e) = result {
            self.store.remove_owned(Some(&path));
            self.report(format!("couldn't update the lock-screen picture: {e}"));
            return;
        }
        let id = screen.id.clone();
        let old = self.store.entry(&id).still.replace(path);
        self.store.remove_owned(old.as_deref());
        self.store.save();
    }

    /// Errors go to the panel: a menu-bar app has no visible stderr.
    fn report(&mut self, e: String) {
        match &mut self.panel {
            Some(p) => p.error = Some(e),
            None => eprintln!("glyphpaper: {e}"),
        }
    }

    fn handle(&mut self, el: &ActiveEventLoop, actions: Vec<Action>) {
        for action in actions {
            let result = match action {
                Action::Set { id, path } => self.apply(el, &id, &path).map(|_| {
                    if let Some(p) = &mut self.panel {
                        p.pending.remove(&id);
                    }
                }),
                Action::Stop(id) => self.stop(&id),
                Action::Settings { id, settings } => {
                    self.store.entry(&id).settings = settings.clone();
                    self.store.save();
                    match self.screens.iter_mut().find(|s| s.id == id) {
                        Some(s) => s.apply_settings(&self.gpu, &settings),
                        None => Ok(()),
                    }
                }
                Action::Login(on) => platform::set_login_item(on),
                Action::Quit => {
                    el.exit();
                    Ok(())
                }
            };
            if let Err(e) = result {
                self.report(e);
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        if cause != StartCause::Init {
            return;
        }
        // tray-icon needs the main thread with the loop already running.
        let icon = tray_icon::Icon::from_rgba(atlas::icon('@', 44), 44, 44).ok();
        let mut tray = tray_icon::TrayIconBuilder::new().with_tooltip("Glyphpaper");
        if let Some(icon) = icon {
            tray = tray.with_icon_templated(icon);
        }
        self.tray = tray.build().inspect_err(|e| eprintln!("glyphpaper: tray icon: {e}")).ok();
        self.panel = Panel::new(el, &self.gpu).inspect_err(|e| eprintln!("glyphpaper: panel: {e}")).ok();
        self.sync_screens(el);
        self.next_poll = Instant::now() + MONITOR_POLL;
        // First run: open the panel so the app isn't just an icon you might miss.
        if self.store.screens.values().all(|e| e.media.is_none())
            && let Some(p) = &mut self.panel
        {
            p.toggle(None);
        }
    }

    fn resumed(&mut self, _: &ActiveEventLoop) {}

    fn user_event(&mut self, _: &ActiveEventLoop, event: UserEvent) {
        let UserEvent::Tray(TrayIconEvent::Click {
            rect,
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }) = event
        else {
            return;
        };
        if let Some(p) = &mut self.panel {
            p.toggle(Some(rect));
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.panel.as_ref().is_some_and(|p| p.window_id() == id) {
            if matches!(event, WindowEvent::RedrawRequested) {
                let monitors = self.monitor_infos(el);
                let actions = self.panel.as_mut().unwrap().redraw(&self.gpu, &monitors, &self.store);
                self.handle(el, actions);
            } else {
                self.panel.as_mut().unwrap().on_event(&self.gpu, &event);
            }
            return;
        }
        let Some(screen) = self.screens.iter_mut().find(|s| s.window_id() == id) else { return };
        match event {
            WindowEvent::RedrawRequested => screen.draw(&self.gpu),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => screen.resized(&self.gpu),
            WindowEvent::Occluded(occluded) => screen.set_occluded(occluded),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_poll {
            self.sync_screens(el);
            self.next_poll = now + MONITOR_POLL;
        }
        for i in 0..self.screens.len() {
            if self.screens[i].still_due.is_some_and(|t| t <= now) {
                self.export_still(i);
            }
        }
        let mut wake = self.next_poll;
        for screen in &mut self.screens {
            for t in [screen.next_deadline(), screen.still_due].into_iter().flatten() {
                // Fresh clock: "due now" deadlines are built after `now`, so `t <= now` would
                // miss them and WaitUntil(t) would spin without ever drawing.
                if t <= Instant::now() {
                    screen.request_redraw();
                } else {
                    wake = wake.min(t);
                }
            }
        }
        if let Some(t) = self.panel.as_ref().and_then(|p| p.next_repaint()) {
            if t <= Instant::now() {
                self.panel.as_ref().unwrap().request_redraw();
            } else {
                wake = wake.min(t);
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(wake));
    }
}
