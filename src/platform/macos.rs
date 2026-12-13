//! macOS glue: window level, screen identity, system wallpaper, login item, accent color.
#![allow(unsafe_code)]

use egui_winit::winit::monitor::MonitorHandle;
use egui_winit::winit::platform::macos::MonitorHandleExtMacOS;
use egui_winit::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use egui_winit::winit::window::Window;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSColor, NSColorSpace, NSEvent, NSFont, NSFontManager, NSFontTraitMask, NSScreen, NSView, NSWindowCollectionBehavior,
    NSWorkspace,
};
use objc2_core_graphics::{
    CGDisplayModelNumber, CGDisplaySerialNumber, CGDisplayVendorNumber, CGWindowLevelForKey,
    CGWindowLevelKey,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::path::{Path, PathBuf};

/// Behind the desktop icons, on every Space, out of Cmd-` cycling, click-through.
pub fn make_desktop_window(window: &Window) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return };
    // SAFETY: winit guarantees `ns_view` points to a live NSView for as long as `window` is
    // alive (we hold `&Window`), and winit only calls us on the main thread.
    let view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
    let Some(ns_window) = view.window() else { return };
    ns_window.setLevel(CGWindowLevelForKey(CGWindowLevelKey::DesktopWindowLevelKey) as isize);
    ns_window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    ns_window.setIgnoresMouseEvents(true);
    ns_window.setHasShadow(false);
}

/// wgpu draws into a CAMetalLayer it adds under the window's view; AppKit then stacks the
/// blur subview's layer over it. A higher zPosition keeps our drawing on top of the blur.
pub fn raise_metal_layer(window: &Window) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return };
    // SAFETY: same view lifetime/thread guarantee as `make_desktop_window`; `layer`,
    // `sublayers`, `isKindOfClass:` and `setZPosition:` have the declared signatures.
    unsafe {
        let view: &NSView = appkit.ns_view.cast().as_ref();
        let Some(root) = view.layer() else { return };
        let subs: Option<Retained<objc2_foundation::NSArray<AnyObject>>> = objc2::msg_send![&*root, sublayers];
        for layer in subs.iter().flat_map(|s| s.iter()) {
            let metal: bool = objc2::msg_send![&*layer, isKindOfClass: objc2::class!(CAMetalLayer)];
            if metal {
                let _: () = objc2::msg_send![&*layer, setZPosition: 1.0f64];
            }
        }
    }
}

/// Any mouse button held right now, anywhere on screen.
pub fn mouse_buttons_down() -> bool {
    NSEvent::pressedMouseButtons() != 0
}

/// CoreGraphics display number for a winit monitor.
pub fn native_id(monitor: &MonitorHandle) -> u32 {
    monitor.native_id()
}

/// Stable key for a monitor across reorders and replugs.
// shortcut: identical monitors without serial numbers share an id, add the port if that bites.
pub fn display_id(native: u32) -> String {
    format!(
        "{:x}-{:x}-{:x}",
        CGDisplayVendorNumber(native),
        CGDisplayModelNumber(native),
        CGDisplaySerialNumber(native)
    )
}

fn ns_screen(native: u32) -> Option<Retained<NSScreen>> {
    let mtm = MainThreadMarker::new()?;
    let key = NSString::from_str("NSScreenNumber");
    NSScreen::screens(mtm).iter().find(|screen| {
        screen
            .deviceDescription()
            .objectForKey(&key)
            .and_then(|n| n.downcast::<NSNumber>().ok())
            .is_some_and(|n| n.unsignedIntValue() == native)
    })
}

/// Installed fixed-pitch font families, from font metadata only (no font files get read).
pub fn monospace_families() -> Vec<String> {
    let Some(mtm) = MainThreadMarker::new() else { return vec![] };
    let names = NSFontManager::sharedFontManager(mtm).availableFontNamesWithTraits(NSFontTraitMask::FixedPitchFontMask);
    let mut out: Vec<String> = names
        .iter()
        .flat_map(|names| names.iter())
        .filter_map(|name| NSFont::fontWithName_size(&name, 12.0)?.familyName())
        .map(|family| family.to_string())
        .filter(|family| !family.starts_with('.'))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The name System Settings shows, e.g. "Built-in Retina Display".
pub fn screen_name(native: u32) -> Option<String> {
    Some(ns_screen(native)?.localizedName().to_string())
}

/// The image macOS currently uses as this screen's wallpaper, if it is a plain file.
pub fn current_wallpaper(native: u32) -> Option<PathBuf> {
    let screen = ns_screen(native)?;
    let url = NSWorkspace::sharedWorkspace().desktopImageURLForScreen(&screen)?;
    url.to_file_path()
}

/// A decodable picture for a wallpaper path: built-in `.madesktop` wallpapers are plists
/// pointing at a still thumbnail.
pub fn wallpaper_picture(path: &Path) -> Option<PathBuf> {
    if path.extension().is_none_or(|e| e != "madesktop") {
        return Some(path.to_owned());
    }
    let url = NSURL::from_file_path(path)?;
    // SAFETY: reads a plist into an NSDictionary; values are type-checked by `downcast`.
    #[allow(deprecated)]
    let plist = unsafe { NSDictionary::<NSString, AnyObject>::dictionaryWithContentsOfURL(&url) }?;
    let thumb = plist.objectForKey(&NSString::from_str("thumbnailPath"))?;
    Some(PathBuf::from(thumb.downcast::<NSString>().ok()?.to_string()))
}

/// Set the real macOS wallpaper of one screen (current Space) to an image file.
pub fn set_wallpaper(native: u32, path: &Path) -> Result<(), String> {
    let screen = ns_screen(native).ok_or("screen not found")?;
    let url = NSURL::from_file_path(path).ok_or("bad wallpaper path")?;
    let options = NSDictionary::new();
    // SAFETY: all arguments are live, correctly typed objects; an empty options dictionary is valid.
    unsafe {
        NSWorkspace::sharedWorkspace()
            .setDesktopImageURL_forScreen_options_error(&url, &screen, &options)
    }
    .map_err(|e| e.localizedDescription().to_string())
}

pub fn login_item_enabled() -> bool {
    // SAFETY: plain getters on the shared main-app service object.
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

/// Register/unregister the running .app as a login item (macOS 13+ ServiceManagement).
pub fn set_login_item(on: bool) -> Result<(), String> {
    // SAFETY: the service object is valid; errors come back as NSError, not exceptions.
    let service = unsafe { SMAppService::mainAppService() };
    let result = unsafe {
        if on {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        }
    };
    result.map_err(|e| e.localizedDescription().to_string())
}

/// The user's accent color from System Settings, as sRGB bytes.
pub fn accent_color() -> [u8; 3] {
    let color = NSColor::controlAccentColor();
    let Some(srgb) = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) else {
        return [10, 132, 255]; // system blue
    };
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        byte(srgb.redComponent()),
        byte(srgb.greenComponent()),
        byte(srgb.blueComponent()),
    ]
}

/// System monospace font (bytes, face index) for the panel UI.
pub fn ui_font() -> Option<(Vec<u8>, u32)> {
    ["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc"]
        .iter()
        .find_map(|p| std::fs::read(p).ok().map(|bytes| (bytes, 0)))
}
