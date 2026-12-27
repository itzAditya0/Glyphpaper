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
use objc2_core_foundation::{CFRetained, CFUUID};
use objc2_core_graphics::{
    CGGetActiveDisplayList,
    CGDisplayModelNumber, CGDisplaySerialNumber, CGDisplayVendorNumber, CGWindowLevelForKey,
    CGWindowLevelKey,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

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

/// How tall `window` can get before it runs off its screen or under the Dock, in points.
pub fn room_below(window: &Window) -> f32 {
    let room = || {
        let RawWindowHandle::AppKit(appkit) = window.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: as in `make_desktop_window`.
        let view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
        let ns_window = view.window()?;
        let (frame, usable) = (ns_window.frame(), ns_window.screen()?.visibleFrame());
        Some((frame.origin.y + frame.size.height - usable.origin.y) as f32)
    };
    room().unwrap_or(f32::INFINITY)
}

/// wgpu draws into a CAMetalLayer it adds under the window's view; AppKit then stacks the
/// blur subview's layer over it. A higher zPosition keeps our drawing on top of the blur.
/// Pinned to the top ("bottomLeft": the view is flipped), the drawing is cropped, not stretched,
/// when the window changes height.
pub fn raise_metal_layer(window: &Window) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return };
    // SAFETY: same view lifetime/thread guarantee as `make_desktop_window`; `layer`,
    // `sublayers`, `isKindOfClass:`, `setZPosition:` and `setContentsGravity:` have the declared signatures.
    unsafe {
        let view: &NSView = appkit.ns_view.cast().as_ref();
        let Some(root) = view.layer() else { return };
        let subs: Option<Retained<objc2_foundation::NSArray<AnyObject>>> = objc2::msg_send![&*root, sublayers];
        for layer in subs.iter().flat_map(|s| s.iter()) {
            let metal: bool = objc2::msg_send![&*layer, isKindOfClass: objc2::class!(CAMetalLayer)];
            if metal {
                let _: () = objc2::msg_send![&*layer, setZPosition: 1.0f64];
                let _: () = objc2::msg_send![&*layer, setContentsGravity: &*NSString::from_str("bottomLeft")];
            }
        }
    }
}

/// Whether the Mac runs on battery now (false on one without).
pub fn on_battery() -> bool {
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSGetTimeRemainingEstimate() -> f64;
    }
    // SAFETY: takes nothing and returns seconds left, -1 while estimating, or -2 on power.
    unsafe { IOPSGetTimeRemainingEstimate() != -2.0 }
}

/// Any mouse button held right now, anywhere on screen.
pub fn mouse_buttons_down() -> bool {
    NSEvent::pressedMouseButtons() != 0
}

/// CoreGraphics display number for a winit monitor.
pub fn native_id(monitor: &MonitorHandle) -> u32 {
    monitor.native_id()
}

/// A connected display.
#[derive(Clone, Debug)]
pub struct Display {
    /// CoreGraphics display number: changes across replugs.
    pub native: u32,
    /// Vendor, model and serial number: stable, but the same for identical monitors that
    /// report no serial.
    pub id: String,
    /// macOS's id for it, which tells those apart.
    pub uuid: String,
}

pub fn display(native: u32) -> Display {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        // In ColorSync; the objc2 crates don't bind it.
        fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> Option<NonNull<CFUUID>>;
    }
    // SAFETY: takes any display number and returns null or a new reference that we own.
    let uuid = unsafe { CGDisplayCreateUUIDFromDisplayID(native).map(|p| CFRetained::from_raw(p)) };
    Display {
        native,
        id: format!(
            "{:x}-{:x}-{:x}",
            CGDisplayVendorNumber(native),
            CGDisplayModelNumber(native),
            CGDisplaySerialNumber(native)
        ),
        uuid: uuid.and_then(|u| CFUUID::new_string(None, Some(&u))).map(|s| s.to_string()).unwrap_or_default(),
    }
}

/// Every active display.
pub fn displays() -> Vec<Display> {
    let (mut ids, mut n) = ([0u32; 32], 0u32);
    // SAFETY: `ids` has room for the 32 we ask for, and `n` receives how many were written.
    unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) };
    ids[..n as usize].iter().map(|&native| display(native)).collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_display_gets_its_own_uuid() {
        let mut uuids: Vec<String> = displays().into_iter().map(|d| d.uuid).collect();
        assert!(uuids.iter().all(|u| u.len() == 36), "{uuids:?}");
        let n = uuids.len();
        uuids.sort();
        uuids.dedup();
        assert_eq!(uuids.len(), n);
    }
}
