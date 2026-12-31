//! Glyphpaper: photos, videos and GIFs as live ASCII wallpapers.
#![deny(unsafe_code)]

mod control;
mod install;
mod panel;
mod screens;

use glyphpaper::{atlas, gpu, look, media, platform, store};

use control::{Call, Pause, Request, Verb};
use egui_winit::winit;
use panel::{Action, MonitorInfo, Panel};
use screens::Screen;
use std::collections::BTreeMap;
use std::hash::BuildHasher;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use store::{Color, Item, Store};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::monitor::MonitorHandle;
use winit::window::WindowId;

const MONITOR_POLL: Duration = Duration::from_secs(2);

enum UserEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    Command(Call),
}

struct App {
    gpu: gpu::Gpu,
    store: Store,
    screens: Vec<Screen>,
    panel: Option<Panel>,
    tray: Option<tray_icon::TrayIcon>,
    menu: TrayMenu,
    pause: Pause,
    accent: [u8; 3],
    next_poll: Instant,
    /// Displays whose wallpaper wouldn't open: when to try again, and how often it failed.
    retry: BTreeMap<String, (Instant, u32)>,
    /// A screen saver change running on its own thread (it restarts WallpaperAgent).
    saver_job: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
}

/// The menu a right click on @ opens; its items change with what they'd do.
struct TrayMenu {
    pause: MenuItem,
    next: MenuItem,
    battery: CheckMenuItem,
    /// Paused, and whether there's a next wallpaper, as the items say now.
    says: (bool, bool),
}

impl TrayMenu {
    fn new(pause_on_battery: bool) -> Self {
        Self {
            pause: MenuItem::with_id("pause", "Pause", true, None),
            next: MenuItem::with_id("next", "Next Wallpaper", false, None),
            battery: CheckMenuItem::with_id("battery", "Pause on Battery", true, pause_on_battery, None),
            says: (false, false),
        }
    }

    fn say(&mut self, paused: bool, next: bool) {
        if self.says != (paused, next) {
            self.says = (paused, next);
            self.pause.set_text(if paused { "Resume" } else { "Pause" });
            self.next.set_enabled(next);
        }
    }

    fn build(&self) -> Result<Menu, tray_icon::menu::Error> {
        let menu = Menu::new();
        let quit = MenuItem::with_id("quit", "Quit Glyphpaper", true, None);
        let line = PredefinedMenuItem::separator();
        menu.append_items(&[&self.pause, &self.next, &self.battery, &line, &quit])?;
        Ok(menu)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        std::process::exit(control::run(&args));
    }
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
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = proxy.send_event(UserEvent::Menu(e));
    })));
    let store = Store::load(Store::default_dir());
    let proxy = event_loop.create_proxy();
    if let Err(e) = control::listen(store.dir(), move |call| drop(proxy.send_event(UserEvent::Command(call)))) {
        eprintln!("glyphpaper: no Terminal commands: {e}");
    }
    let mut app = App {
        gpu: gpu::Gpu::new(),
        menu: TrayMenu::new(store.prefs.pause_on_battery),
        store,
        pause: Pause::default(),
        accent: platform::accent_color(),
        screens: vec![],
        panel: None,
        tray: None,
        next_poll: Instant::now(),
        retry: BTreeMap::new(),
        saver_job: None,
    };
    event_loop.run_app(&mut app).expect("event loop");
}

impl App {
    fn monitors(&mut self, el: &ActiveEventLoop) -> Vec<(String, MonitorHandle)> {
        let monitors: Vec<_> = el.available_monitors().collect();
        let displays: Vec<_> = monitors.iter().map(|m| platform::display(platform::native_id(m))).collect();
        self.store.claim(&displays).into_iter().zip(monitors).collect()
    }

    fn monitor_infos(&mut self, el: &ActiveEventLoop) -> Vec<MonitorInfo> {
        self.monitors(el)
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
        let monitors = self.monitors(el);
        self.screens.retain(|s| monitors.iter().any(|(id, m)| *id == s.id && platform::native_id(m) == s.native));
        // A display that comes back gets a fresh start.
        self.retry.retain(|id, _| monitors.iter().any(|(m, _)| m == id));
        for (id, monitor) in &monitors {
            if let Some(screen) = self.screens.iter().find(|s| &s.id == id) {
                screen.fit_to(monitor);
                self.retry.remove(id);
                continue;
            }
            let tries = self.retry.get(id).map_or(0, |r| r.1);
            if self.retry.get(id).is_some_and(|r| Instant::now() < r.0) {
                continue;
            }
            let Some(wait) = media::retry_wait(tries) else { continue };
            let Some(entry) = self.store.screens.get(id) else { continue };
            let Some(media) = entry.media.clone() else { continue };
            let settings = entry.settings.clone();
            // No transition on restore: the real wallpaper already shows this picture.
            match media::Player::open(&media, media::MAX_SIDE).and_then(|p| Screen::new(el, &self.gpu, id, monitor, &settings, p)) {
                Ok(screen) => {
                    self.screens.push(screen);
                    if tries > 0
                        && let Some(p) = &mut self.panel
                    {
                        p.error = None;
                    }
                }
                Err(e) => {
                    // The still stays as the real wallpaper meanwhile.
                    self.retry.insert(id.clone(), (Instant::now() + wait, tries + 1));
                    self.report(format!("couldn't bring back the live wallpaper: {e}"));
                }
            }
        }
    }

    /// Copy the user's files in and add them to the screen's list, unless they're there already;
    /// returns their indices.
    /// If some can't be used, also the last one's reason; the rest still get added.
    fn import(&mut self, id: &str, files: &[Item]) -> (Vec<usize>, Result<(), String>) {
        let (mut added, mut result) = (vec![], Ok(()));
        for Item { path, name } in files {
            if !media::is_supported(path) {
                result = Err(format!("can't use {name}: pick a photo, video or gif"));
                continue;
            }
            if let Some(i) = self.store.find(id, path) {
                added.push(i);
                continue;
            }
            match self.store.import_media(id, path) {
                Ok(copy) => {
                    let entry = self.store.entry(id);
                    entry.playlist.push(Item { path: copy, name: name.clone() });
                    added.push(entry.playlist.len() - 1);
                }
                Err(e) => result = Err(e),
            }
        }
        self.store.save();
        (added, result)
    }

    /// Show playlist item `index` on screen `id`, transitioning from what's there now.
    fn show(&mut self, el: &ActiveEventLoop, id: &str, index: usize) -> Result<(), String> {
        let (_, monitor) = self
            .monitors(el)
            .into_iter()
            .find(|(m, _)| m == id)
            .ok_or("that display is no longer connected")?;
        let item = self.store.entry(id).playlist.get(index).cloned().ok_or("that wallpaper is gone")?;
        let player = media::Player::open(&item.path, media::MAX_SIDE)?;
        let settings = self.store.settings(id);
        let label = item.name;

        if let Some(screen) = self.screens.iter_mut().find(|s| s.id == id) {
            screen.replace(&self.gpu, player, &settings, &label)?;
        } else {
            let native = platform::native_id(&monitor);
            let current = platform::current_wallpaper(native);
            let mut screen = Screen::new(el, &self.gpu, id, &monitor, &settings, player)?;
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
            if let Some(original) = current {
                self.store.keep_original(id, original);
            }
        }
        let entry = self.store.entry(id);
        entry.media = Some(item.path);
        entry.shown_at = store::unix_now();
        self.store.save();
        Ok(())
    }

    /// Add files and show the first; a new one that won't open is dropped from the list again.
    fn set(&mut self, el: &ActiveEventLoop, id: &str, files: &[Item], show: bool) -> Result<(), String> {
        let had = self.store.entry(id).playlist.len();
        let (added, result) = self.import(id, files);
        if let Some(&first) = added.first().filter(|_| show) {
            self.show(el, id, first).inspect_err(|_| {
                if first >= had {
                    let item = self.store.entry(id).playlist.remove(first);
                    self.store.remove_owned(Some(&item.path));
                    self.store.save();
                }
            })?;
        }
        result
    }

    /// The list index "next" would show on screen `id`; one that's stopped comes back.
    fn next_index(&self, id: &str) -> Option<usize> {
        let entry = self.store.screens.get(id)?;
        let live = self.screens.iter().any(|s| s.id == id);
        entry.next(random()).or((!live && !entry.playlist.is_empty()).then_some(0))
    }

    /// Show the next wallpaper on each of these screens that has one.
    fn next(&mut self, el: &ActiveEventLoop, ids: &[String]) -> Result<(), String> {
        let next: Vec<_> = ids.iter().filter_map(|id| Some((id, self.next_index(id)?))).collect();
        if next.is_empty() {
            return Err("no other wallpaper in the list: add one first".into());
        }
        next.into_iter().try_for_each(|(id, i)| self.show(el, id, i))
    }

    /// Do what a `glyphpaper` command asks; returns what it prints.
    fn command(&mut self, el: &ActiveEventLoop, Request { verb, display, files }: Request) -> Result<String, String> {
        let monitors = self.monitor_infos(el);
        let ids: Vec<String> = match display {
            Some(n) => vec![monitors.get(n - 1).ok_or(format!("no display {n}: see `glyphpaper status`"))?.id.clone()],
            None => monitors.iter().map(|m| m.id.clone()).collect(),
        };
        let names = || files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ");
        Ok(match verb {
            Verb::Set => {
                ids.iter().try_for_each(|id| self.set(el, id, &files, true))?;
                format!("set {}", names())
            }
            Verb::Add => {
                ids.iter().try_for_each(|id| self.set(el, id, &files, false))?;
                format!("added {}", names())
            }
            Verb::Next => {
                self.next(el, &ids)?;
                let shown = ids.iter().filter_map(|id| self.showing(id)).collect::<Vec<_>>();
                format!("showing {}", shown.join(", "))
            }
            Verb::Pause | Verb::Resume => {
                self.pause.set(verb == Verb::Pause);
                if verb == Verb::Pause { "paused" } else { "playing" }.into()
            }
            Verb::Stop => {
                ids.iter().filter(|id| self.showing(id).is_some()).cloned().collect::<Vec<_>>().iter().try_for_each(|id| self.stop(id))?;
                "stopped".into()
            }
            Verb::Status => {
                let mut lines: Vec<String> = monitors
                    .iter()
                    .enumerate()
                    .map(|(i, m)| format!("{}  {}  {}", i + 1, m.name, self.showing(&m.id).unwrap_or("(not set)")))
                    .collect();
                if self.pause.held() {
                    lines.push("paused".into());
                }
                lines.join("\n")
            }
        })
    }

    /// The name of the wallpaper that's live on screen `id`.
    fn showing(&self, id: &str) -> Option<&str> {
        self.screens.iter().find(|s| s.id == id)?;
        let entry = self.store.screens.get(id)?;
        Some(&entry.playlist[entry.current()?].name)
    }

    /// Follow the power source and the system's accent color.
    fn follow_system(&mut self) {
        self.pause.power(self.store.prefs.pause_on_battery && platform::on_battery());
        let accent = platform::accent_color();
        if accent != self.accent {
            self.accent = accent;
            for i in 0..self.screens.len() {
                let settings = self.store.settings(&self.screens[i].id);
                if settings.color == Color::Accent
                    && let Err(e) = self.screens[i].apply_settings(&self.gpu, &settings)
                {
                    self.report(e);
                }
            }
        }
    }

    /// macOS sets a wallpaper on the current Space only. When you visit another one that still
    /// has a still of ours, bring it up to date, or put the original back after Stop.
    fn follow_spaces(&mut self, el: &ActiveEventLoop) {
        for (id, monitor) in self.monitors(el) {
            let native = platform::native_id(&monitor);
            let target = platform::current_wallpaper(native).and_then(|shown| self.store.replacement(&id, &shown));
            if let Some(Err(e)) = target.map(|t| platform::set_wallpaper(native, &t)) {
                eprintln!("glyphpaper: wallpaper on this Space: {e}");
            }
        }
    }

    /// Take a wallpaper off the list; if it's on screen, move to another (or stop).
    fn remove(&mut self, el: &ActiveEventLoop, id: &str, index: usize) -> Result<(), String> {
        let entry = self.store.entry(id);
        if index >= entry.playlist.len() {
            return Ok(());
        }
        let on_screen = entry.current() == Some(index);
        let item = entry.playlist.remove(index);
        let left = entry.playlist.len();
        let live = self.screens.iter().any(|s| s.id == id);
        let result = match (on_screen, live, left) {
            (false, ..) => Ok(()),
            (true, false, _) => {
                self.store.entry(id).media = None;
                Ok(())
            }
            (true, true, 0) => self.stop(id),
            (true, true, _) => self.show(el, id, index % left),
        };
        self.store.remove_owned(Some(&item.path));
        self.store.save();
        result
    }

    /// Screens whose next wallpaper is due, and when the next one after that will be.
    fn rotation(&self) -> (Vec<(String, usize)>, Option<Instant>) {
        let now = store::unix_now();
        let mut due = vec![];
        let mut wake: Option<Instant> = None;
        if self.pause.held() {
            return (due, wake);
        }
        for screen in &self.screens {
            let Some(entry) = self.store.screens.get(&screen.id) else { continue };
            let Some(at) = entry.rotate_due() else { continue };
            if at <= now {
                due.extend(entry.next(random()).map(|i| (screen.id.clone(), i)));
            } else {
                let t = Instant::now() + Duration::from_secs(at - now);
                wake = Some(wake.map_or(t, |w| w.min(t)));
            }
        }
        (due, wake)
    }

    fn stop(&mut self, id: &str) -> Result<(), String> {
        let native = self.screens.iter().find(|s| s.id == id).map(|s| s.native);
        self.screens.retain(|s| s.id != id);
        // The file stays in the list, so the wallpaper can come back.
        self.store.entry(id).media = None;
        let result = match native {
            // Not live on this screen, so macOS already shows something else.
            None => Ok(()),
            Some(native) => self.store.restore_target(id).and_then(|target| {
                let Some(target) = target else { return Ok(()) };
                platform::set_wallpaper(native, &target)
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
                Action::Set { id, path } => self.set(el, &id, &items([path]), true).map(|_| {
                    if let Some(p) = &mut self.panel {
                        p.pending.remove(&id);
                    }
                }),
                Action::Add { id, paths } => {
                    let live = self.screens.iter().any(|s| s.id == id);
                    self.set(el, &id, &items(paths), !live)
                }
                Action::Pick { id, index } => self.show(el, &id, index),
                Action::Remove { id, index } => self.remove(el, &id, index),
                Action::Rotation { id, mins, shuffle } => {
                    let entry = self.store.entry(&id);
                    if entry.rotate_mins != mins {
                        // Count the new interval from now, not from when this one went up.
                        entry.shown_at = store::unix_now();
                    }
                    (entry.rotate_mins, entry.shuffle) = (mins, shuffle);
                    self.store.save();
                    Ok(())
                }
                Action::Stop(id) => self.stop(&id),
                Action::Settings { id, settings } => {
                    self.store.entry(&id).settings = settings.clone();
                    self.store.save();
                    match self.screens.iter_mut().find(|s| s.id == id) {
                        Some(s) => s.apply_settings(&self.gpu, &settings),
                        None => Ok(()),
                    }
                }
                Action::HideSettings(hidden) => {
                    self.store.prefs.settings_hidden = hidden;
                    self.store.save_prefs();
                    Ok(())
                }
                Action::Login(on) => platform::set_login_item(on),
                Action::Saver(on) if self.saver_job.is_none() => {
                    let dir = self.store.dir().to_owned();
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(if on { install::turn_on(&dir) } else { install::turn_off(&dir) });
                    });
                    self.saver_job = Some(rx);
                    if let Some(p) = &mut self.panel {
                        p.saver_busy = true;
                        // Show the choice now: macOS takes a few seconds to switch.
                        p.saver = if on { install::SaverState::On } else { install::SaverState::Off };
                    }
                    Ok(())
                }
                Action::Saver(_) => Ok(()),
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

fn random() -> u64 {
    std::collections::hash_map::RandomState::new().hash_one(Instant::now())
}

/// The user's files under their own names.
fn items(paths: impl IntoIterator<Item = PathBuf>) -> Vec<Item> {
    let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    paths.into_iter().map(|p| Item { name: name(&p), path: p }).collect()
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
        // Left click opens the panel, right click this.
        match self.menu.build() {
            Ok(menu) => tray = tray.with_menu(Box::new(menu)).with_menu_on_left_click(false),
            Err(e) => eprintln!("glyphpaper: menu: {e}"),
        }
        self.tray = tray.build().inspect_err(|e| eprintln!("glyphpaper: tray icon: {e}")).ok();
        self.panel = Panel::new(el, &self.gpu).inspect_err(|e| eprintln!("glyphpaper: panel: {e}")).ok();
        if let Some(told) = self.store.keep_damaged() {
            self.report(told);
        }
        self.sync_screens(el);
        self.follow_system();
        self.next_poll = Instant::now() + MONITOR_POLL;
        // The app was updated: bring the screen saver along, if it's in use.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(install::update());
        });
        self.saver_job = Some(rx);
        if let Some(p) = &mut self.panel {
            p.saver_busy = true;
        }
        // First run: open the panel so the app isn't just an icon you might miss.
        if self.store.screens.values().all(|e| e.media.is_none())
            && let Some(p) = &mut self.panel
        {
            p.toggle(None);
        }
    }

    fn resumed(&mut self, _: &ActiveEventLoop) {}

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Tray(TrayIconEvent::Click {
                rect,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }) => {
                if let Some(p) = &mut self.panel {
                    p.toggle(Some(rect));
                }
            }
            UserEvent::Tray(_) => {}
            UserEvent::Menu(e) => match e.id().as_ref() {
                "pause" => self.pause.set(!self.pause.held()),
                "next" => {
                    let ids: Vec<String> = self.screens.iter().map(|s| s.id.clone()).collect();
                    if let Err(e) = self.next(el, &ids) {
                        self.report(e);
                    }
                }
                "battery" => {
                    self.store.prefs.pause_on_battery = self.menu.battery.is_checked();
                    self.store.save_prefs();
                    self.follow_system();
                }
                "quit" => el.exit(),
                _ => {}
            },
            UserEvent::Command((request, reply)) => {
                let _ = reply.send(self.command(el, request));
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.panel.as_ref().is_some_and(|p| p.window_id() == id) {
            if matches!(event, WindowEvent::RedrawRequested) {
                let monitors = self.monitor_infos(el);
                let actions = self.panel.as_mut().unwrap().redraw(&self.gpu, &monitors, &self.store);
                self.handle(el, actions);
            } else {
                self.panel.as_mut().unwrap().on_event(&event);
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
            self.follow_system();
            self.follow_spaces(el);
            self.next_poll = now + MONITOR_POLL;
        }
        if let Some(done) = self.saver_job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.saver_job = None;
            if let Some(p) = &mut self.panel {
                p.saver_busy = false;
                p.saver = install::state();
                p.request_redraw();
            }
            if let Err(e) = done {
                self.report(e);
            }
        }
        let held = self.pause.held();
        for screen in &mut self.screens {
            screen.set_paused(held);
        }
        if let Some(p) = &mut self.panel {
            p.paused = held;
        }
        self.menu.say(held, self.screens.iter().any(|s| self.next_index(&s.id).is_some()));
        let (due, next_rotation) = self.rotation();
        for (id, index) in due {
            if let Err(e) = self.show(el, &id, index) {
                // Don't retry every wakeup; try the one after next time round.
                self.store.entry(&id).shown_at = store::unix_now();
                self.report(format!("couldn't change the wallpaper: {e}"));
            }
        }
        for i in 0..self.screens.len() {
            if self.screens[i].still_due.is_some_and(|t| t <= now) {
                self.export_still(i);
            }
        }
        let mut wake = next_rotation.map_or(self.next_poll, |t| t.min(self.next_poll));
        if self.saver_job.is_some() {
            wake = wake.min(now + Duration::from_millis(200));
        }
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
