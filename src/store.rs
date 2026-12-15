//! Per-screen config + the app's own copies of media and wallpaper stills.

use crate::look::Shape;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub font: String,
    /// Points; the wallpaper uses `font_size * scale_factor` pixels per em.
    pub font_size: f32,
    pub contrast: f32,
    pub brightness: f32,
    pub transition_secs: f32,
    /// How the picture meets the screen's shape.
    pub shape: Shape,
    /// Levels, midtones and detail picked from the picture; contrast and bright adjust on top.
    pub auto: bool,
    /// CRT look: glyphs glow, with faint scanlines and darker corners.
    pub crt: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font: "Menlo".into(),
            font_size: 10.0,
            contrast: 1.0,
            brightness: 0.0,
            transition_secs: 2.5,
            shape: Shape::Auto,
            auto: true,
            crt: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Our copy of the user's file; None = Glyphpaper is off on this screen.
    pub media: Option<PathBuf>,
    pub settings: Settings,
    /// What macOS showed before we first took over, for Stop.
    pub original_wallpaper: Option<PathBuf>,
    /// Our copy of `original_wallpaper`, in case the user moves or deletes theirs.
    pub original_copy: Option<PathBuf>,
    /// The still we last set as the real wallpaper.
    pub still: Option<PathBuf>,
}

pub struct Store {
    dir: PathBuf,
    pub screens: BTreeMap<String, Entry>,
}

fn stamp() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

impl Store {
    pub fn default_dir() -> PathBuf {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        home.join("Library/Application Support/Glyphpaper")
    }

    pub fn load(dir: PathBuf) -> Self {
        let screens = fs::read(dir.join("config.json"))
            .ok()
            .and_then(|bytes| match serde_json::from_slice(&bytes) {
                Ok(s) => Some(s),
                Err(e) => {
                    eprintln!("glyphpaper: ignoring unreadable config: {e}");
                    None
                }
            })
            .unwrap_or_default();
        Self { dir, screens }
    }

    pub fn save(&self) {
        let tmp = self.dir.join("config.json.tmp");
        let result = fs::create_dir_all(&self.dir)
            .and_then(|_| fs::write(&tmp, serde_json::to_vec_pretty(&self.screens).unwrap()))
            // rename is atomic, so a crash mid-write never leaves half a config.
            .and_then(|_| fs::rename(&tmp, self.dir.join("config.json")));
        if let Err(e) = result {
            eprintln!("glyphpaper: couldn't save config: {e}");
        }
    }

    pub fn entry(&mut self, id: &str) -> &mut Entry {
        self.screens.entry(id.to_owned()).or_default()
    }

    pub fn settings(&self, id: &str) -> Settings {
        self.screens.get(id).map(|e| e.settings.clone()).unwrap_or_default()
    }

    /// Only files under our own folder are ever deleted.
    pub fn owns(&self, path: &Path) -> bool {
        path.starts_with(&self.dir)
    }

    pub fn remove_owned(&self, path: Option<&Path>) {
        if let Some(p) = path.filter(|p| self.owns(p)) {
            let _ = fs::remove_file(p);
        }
    }

    /// Copy a user's file into our folder so the wallpaper survives them moving it.
    pub fn import_media(&self, id: &str, src: &Path) -> Result<PathBuf, String> {
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("bin");
        let dest = self.dir.join("media").join(format!("{id}-{}.{ext}", stamp()));
        fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::copy(src, &dest).map_err(|e| format!("couldn't copy file: {e}"))?;
        Ok(dest)
    }

    /// Unique per call: macOS caches wallpapers by URL and ignores a rewritten file.
    pub fn new_still_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("still-{id}-{}.png", stamp()))
    }

    /// One of our exported stills, as opposed to a picture that was the user's.
    pub fn is_still(&self, path: &Path) -> bool {
        self.owns(path) && path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("still-"))
    }

    /// What Stop gives back to macOS: their own file if it's still there, else our copy of it.
    /// `Ok(None)` when we never replaced anything.
    pub fn restore_target(&self, id: &str) -> Result<Option<PathBuf>, String> {
        let Some(e) = self.screens.get(id).filter(|e| e.original_wallpaper.is_some()) else { return Ok(None) };
        let found = [&e.original_wallpaper, &e.original_copy].into_iter().flatten().find(|p| p.exists());
        found.cloned().map(Some).ok_or_else(|| "its file is gone".to_owned())
    }

    /// macOS shows `restored` again: forget the takeover and delete what's no longer used.
    pub fn finish_restore(&mut self, id: &str, restored: &Path) {
        let e = self.entry(id);
        e.original_wallpaper = None;
        let still = e.still.take();
        // macOS now points at whichever file we restored, so that one stays.
        let copy = e.original_copy.take_if(|c| c != restored);
        self.remove_owned(still.as_deref());
        self.remove_owned(copy.as_deref());
    }

    /// Copy the wallpaper we're replacing into our folder; None if there's nothing to copy.
    pub fn copy_original(&self, id: &str, src: &Path) -> Option<PathBuf> {
        // System pictures don't move, and our own copy is already safe.
        if src.starts_with("/System") || self.owns(src) {
            return None;
        }
        let ext = src.extension()?.to_string_lossy();
        let dest = self.dir.join(format!("original-{id}-{}.{ext}", stamp()));
        fs::create_dir_all(&self.dir).and_then(|_| fs::copy(src, &dest)).ok()?;
        Some(dest)
    }
}

pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let file = fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_only_owned_files_are_deleted() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-test-{}", stamp()));
        let mut store = Store::load(dir.clone());
        let e = store.entry("abc");
        e.media = Some(dir.join("media/abc.png"));
        e.settings.shape = Shape::Fit;
        e.original_wallpaper = Some("/System/Library/Desktop Pictures/x.heic".into());
        store.save();

        let loaded = Store::load(dir.clone());
        assert_eq!(loaded.screens, store.screens);
        assert!(loaded.owns(&dir.join("still-x.png")));
        assert!(!loaded.owns(Path::new("/System/Library/Desktop Pictures/x.heic")));

        // The replaced wallpaper gets copied; our stills and system pictures don't.
        let user_pic = std::env::temp_dir().join(format!("glyphpaper-test-user-{}.png", stamp()));
        fs::write(&user_pic, b"png").unwrap();
        let copy = loaded.copy_original("abc", &user_pic).unwrap();
        assert!(loaded.owns(&copy) && !loaded.is_still(&copy) && fs::read(&copy).unwrap() == b"png");
        assert!(loaded.is_still(&loaded.new_still_path("abc")));
        assert_eq!(loaded.copy_original("abc", &copy), None);
        assert_eq!(loaded.copy_original("abc", Path::new("/System/Library/x.heic")), None);
        let _ = fs::remove_file(user_pic);

        // Old configs missing new fields still load.
        fs::write(dir.join("config.json"), r#"{"abc":{"media":null}}"#).unwrap();
        assert_eq!(Store::load(dir.clone()).settings("abc"), Settings::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn stop_restores_their_file_else_our_copy() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-stop-{}", stamp()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = Store::load(dir.clone());
        let theirs = dir.with_extension("theirs.png"); // outside our folder
        let (copy, still, gone) = (dir.join("original-a.png"), dir.join("still-a.png"), dir.join("gone.png"));
        for f in [&theirs, &copy, &still] {
            fs::write(f, b"x").unwrap();
        }
        let e = store.entry("a");
        (e.original_wallpaper, e.original_copy, e.still) = (Some(theirs.clone()), Some(copy.clone()), Some(still.clone()));

        // Their file is there: give it back; our copy and still are no longer needed.
        assert_eq!(store.restore_target("a"), Ok(Some(theirs.clone())));
        store.finish_restore("a", &theirs);
        assert!(theirs.exists() && !copy.exists() && !still.exists());
        assert_eq!(store.restore_target("a"), Ok(None));

        // Their file moved: give back our copy, and keep it because macOS now shows it.
        fs::write(&copy, b"x").unwrap();
        let e = store.entry("a");
        (e.original_wallpaper, e.original_copy) = (Some(gone.clone()), Some(copy.clone()));
        assert_eq!(store.restore_target("a"), Ok(Some(copy.clone())));
        store.finish_restore("a", &copy);
        assert!(copy.exists());

        // Both gone: Stop has to say so.
        let e = store.entry("a");
        (e.original_wallpaper, e.original_copy) = (Some(gone), None);
        assert!(store.restore_target("a").is_err());
        let _ = fs::remove_file(theirs);
        let _ = fs::remove_dir_all(dir);
    }
}
