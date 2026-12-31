//! Per-screen config + the app's own copies of media and wallpaper stills.

use crate::look::Shape;
use crate::platform::Display;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// What color the glyphs are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    /// Each glyph takes the color of the picture under it.
    #[default]
    Picture,
    Green,
    Amber,
    White,
    /// The accent color in System Settings.
    Accent,
}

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
    pub color: Color,
}

/// Settings for the whole app, in prefs.json.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub pause_on_battery: bool,
    /// The panel's settings section is folded away.
    pub settings_hidden: bool,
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
            color: Color::Picture,
        }
    }
}

/// One wallpaper in a screen's list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Our copy.
    pub path: PathBuf,
    /// The user's file name, for the list.
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Our copy of the file on screen now; None = Glyphpaper is off on this screen.
    pub media: Option<PathBuf>,
    /// Everything set or added on this screen; `media` is one of these.
    pub playlist: Vec<Item>,
    /// Move to the next wallpaper every this many minutes; 0 = never.
    pub rotate_mins: u32,
    /// Pick the next one at random instead of in order.
    pub shuffle: bool,
    /// Unix seconds when `media` went up, so rotation survives restarts.
    pub shown_at: u64,
    pub settings: Settings,
    /// What macOS showed before we first took over, for Stop.
    pub original_wallpaper: Option<PathBuf>,
    /// Our copy of `original_wallpaper`, in case the user moves or deletes theirs.
    pub original_copy: Option<PathBuf>,
    /// The still we last set as the real wallpaper; kept after Stop, as other Spaces may show it.
    pub still: Option<PathBuf>,
    /// Which physical monitor this is, to tell identical ones apart.
    pub monitor: Option<String>,
}

pub struct Store {
    dir: PathBuf,
    pub screens: BTreeMap<String, Entry>,
    pub prefs: Prefs,
    /// config.json was there but couldn't be used.
    damaged: bool,
}

fn stamp() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Entry {
    /// Where `media` sits in the playlist.
    pub fn current(&self) -> Option<usize> {
        let media = self.media.as_ref()?;
        self.playlist.iter().position(|i| &i.path == media)
    }

    /// The playlist index to show after the current one (None with fewer than two).
    pub fn next(&self, random: u64) -> Option<usize> {
        let n = self.playlist.len();
        if n < 2 {
            return None;
        }
        let at = self.current();
        Some(match (self.shuffle, at) {
            // Any other one: skip over the current index.
            (true, Some(at)) => (at + 1 + (random % (n as u64 - 1)) as usize) % n,
            (true, None) => (random % n as u64) as usize,
            (false, at) => at.map_or(0, |a| (a + 1) % n),
        })
    }

    /// Unix seconds when rotation is due, if it's on.
    pub fn rotate_due(&self) -> Option<u64> {
        (self.rotate_mins > 0 && self.media.is_some() && self.playlist.len() > 1)
            .then(|| self.shown_at + self.rotate_mins as u64 * 60)
    }
}

impl Store {
    pub fn default_dir() -> PathBuf {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        home.join("Library/Application Support/Glyphpaper")
    }

    pub fn load(dir: PathBuf) -> Self {
        let fresh = || serde_json::Value::Object(Default::default());
        let mut damaged = false;
        let json = match fs::read(dir.join("config.json")) {
            // First launch: nothing saved yet, nothing to report.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fresh(),
            Err(e) => {
                eprintln!("glyphpaper: couldn't read config: {e}");
                damaged = true;
                fresh()
            }
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                eprintln!("glyphpaper: ignoring unreadable config: {e}");
                damaged = true;
                fresh()
            }),
        };
        let mut screens: BTreeMap<String, Entry> = match BTreeMap::deserialize(&json) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("glyphpaper: ignoring unreadable config: {e}");
                damaged = true;
                BTreeMap::new()
            }
        };
        // Configs from before auto tone: their contrast/bright made up for the flat tone,
        // and would overshoot on top of it.
        for (id, e) in &mut screens {
            if json[id]["settings"].get("auto").is_none() {
                (e.settings.contrast, e.settings.brightness) = (1.0, 0.0);
            }
        }
        // Configs from before playlists: the one wallpaper becomes a list of one.
        for e in screens.values_mut() {
            if let Some(media) = e.media.clone().filter(|_| e.playlist.is_empty()) {
                // Their file name wasn't kept back then; ours is just a timestamp.
                let ext = media.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                e.playlist.push(Item { path: media, name: format!("earlier wallpaper.{ext}") });
            }
        }
        let prefs = fs::read(dir.join("prefs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { dir, screens, prefs, damaged }
    }

    /// Move a config we couldn't use out of the way, so the next save doesn't replace it.
    /// Returns what to tell the user. (The app does this; the screen saver only reads.)
    pub fn keep_damaged(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.damaged) {
            return None;
        }
        let name = format!("config.damaged-{}.json", stamp());
        Some(match fs::rename(self.dir.join("config.json"), self.dir.join(&name)) {
            Ok(()) => format!("your settings couldn't be read, so Glyphpaper started fresh. The old ones are kept as {name} in {}", self.dir.display()),
            Err(e) => format!("your settings couldn't be read ({e}), so Glyphpaper started fresh"),
        })
    }

    /// Which entry each connected display uses. A display is its model and serial number
    /// (`display.id`); identical ones without serials share that, so the extra ones get
    /// `-2`, `-3`... and keep theirs by the UUID macOS gives each.
    pub fn keys(&self, displays: &[Display]) -> Vec<String> {
        let candidates = |d: &Display| {
            let id = d.id.clone();
            (1..=displays.len().max(self.screens.len()) + 1).map(move |n| if n == 1 { id.clone() } else { format!("{id}-{n}") })
        };
        let owner = |key: &String| self.screens.get(key).and_then(|e| e.monitor.as_ref());
        // First the ones we know, then the rest take what no connected display uses (a lone
        // monitor keeps its settings even if macOS gives it a new UUID on another port).
        let mut keys: Vec<Option<String>> =
            displays.iter().map(|d| candidates(d).find(|k| !d.uuid.is_empty() && owner(k) == Some(&d.uuid))).collect();
        for (i, d) in displays.iter().enumerate() {
            if keys[i].is_none() {
                keys[i] = candidates(d).find(|k| !keys.iter().flatten().any(|used| used == k));
            }
        }
        keys.into_iter().zip(displays).map(|(k, d)| k.unwrap_or_else(|| d.id.clone())).collect()
    }

    /// `keys`, remembering which monitor got which.
    pub fn claim(&mut self, displays: &[Display]) -> Vec<String> {
        let keys = self.keys(displays);
        let mut changed = false;
        for (key, d) in keys.iter().zip(displays) {
            let entry = self.entry(key);
            if entry.monitor.as_ref() != Some(&d.uuid) {
                entry.monitor = Some(d.uuid.clone());
                changed = true;
            }
        }
        if changed {
            self.save();
        }
        keys
    }

    pub fn save(&self) {
        self.write("config.json", &self.screens);
    }

    pub fn save_prefs(&self) {
        self.write("prefs.json", &self.prefs);
    }

    fn write(&self, name: &str, value: &impl Serialize) {
        let tmp = self.dir.join(format!("{name}.tmp"));
        let result = fs::create_dir_all(&self.dir)
            .and_then(|_| fs::write(&tmp, serde_json::to_vec_pretty(value).unwrap()))
            // rename is atomic, so a crash mid-write never leaves half a file.
            .and_then(|_| fs::rename(&tmp, self.dir.join(name)));
        if let Err(e) = result {
            eprintln!("glyphpaper: couldn't save {name}: {e}");
        }
    }

    /// Our folder (config, copies, stills).
    pub fn dir(&self) -> &Path {
        &self.dir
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
        // Several files can arrive in the same millisecond.
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dest = self.dir.join("media").join(format!("{id}-{}-{n}.{ext}", stamp()));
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

    /// Remember the wallpaper we're about to replace, for Stop, with a copy of it. Kept after
    /// Stop too: other Spaces get it back when they're next visited.
    pub fn keep_original(&mut self, id: &str, shown: PathBuf) {
        let e = self.entry(id);
        let known = e.original_wallpaper.as_ref() == Some(&shown) || e.original_copy.as_ref() == Some(&shown);
        if known || self.is_still(&shown) {
            return;
        }
        let copy = self.copy_original(id, &shown);
        let e = self.entry(id);
        let before = e.original_wallpaper.replace(shown);
        let old = std::mem::replace(&mut e.original_copy, copy);
        // If their file was gone, macOS may be showing our copy of it on some Space.
        if before.is_some_and(|b| b.exists()) {
            self.remove_owned(old.as_deref());
        }
    }

    /// What a Space that shows `shown` should show instead, if that's a still of ours that's
    /// out of date or from before Stop.
    pub fn replacement(&self, id: &str, shown: &Path) -> Option<PathBuf> {
        let e = self.screens.get(id).filter(|_| self.is_still(shown))?;
        let target = if e.media.is_some() { e.still.clone() } else { self.restore_target(id).ok().flatten() };
        target.filter(|t| t != shown && t.exists())
    }

    /// Where a file with the same contents already sits in this screen's list.
    pub fn find(&self, id: &str, file: &Path) -> Option<usize> {
        self.screens.get(id)?.playlist.iter().position(|i| same_contents(&i.path, file).unwrap_or(false))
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

fn same_contents(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (a, b) = (fs::File::open(a)?, fs::File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (BufReader::with_capacity(1 << 20, a), BufReader::with_capacity(1 << 20, b));
    loop {
        let (x, y) = (a.fill_buf()?, b.fill_buf()?);
        let n = x.len().min(y.len());
        if n == 0 || x[..n] != y[..n] {
            return Ok(x.is_empty() && y.is_empty());
        }
        a.consume(n);
        b.consume(n);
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
        e.playlist = vec![Item { path: dir.join("media/abc.png"), name: "abc.png".into() }];
        (e.rotate_mins, e.shuffle, e.shown_at) = (30, true, 42);
        e.settings.shape = Shape::Fit;
        e.settings.color = Color::Amber;
        e.original_wallpaper = Some("/System/Library/Desktop Pictures/x.heic".into());
        store.save();
        store.prefs.pause_on_battery = true;
        store.save_prefs();

        let loaded = Store::load(dir.clone());
        assert_eq!((&loaded.screens, &loaded.prefs), (&store.screens, &store.prefs));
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
    fn a_damaged_config_is_kept_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-damaged-{}", stamp()));
        fs::create_dir_all(&dir).unwrap();
        // Cut short, and readable JSON that isn't ours.
        for bad in [r#"{"abc":{"playlist":[{"path":"/m/a.gif""#, r#"{"abc":{"settings":{"shape":"Hexagon"}}}"#] {
            fs::write(dir.join("config.json"), bad).unwrap();
            let mut store = Store::load(dir.clone());
            let told = store.keep_damaged().expect("says so");
            store.save();
            let kept = fs::read_dir(&dir).unwrap().flatten().find(|f| f.file_name().to_string_lossy().starts_with("config.damaged-")).unwrap();
            assert_eq!(fs::read_to_string(kept.path()).unwrap(), bad);
            assert!(told.contains(&*kept.file_name().to_string_lossy()));
            assert_eq!(store.keep_damaged(), None, "once");
            fs::remove_file(kept.path()).unwrap();
        }
        assert_eq!(Store::load(dir.clone()).keep_damaged(), None, "a good config is left alone");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(Store::load(dir).keep_damaged(), None, "so is a first launch");
    }

    #[test]
    fn identical_monitors_keep_their_own_settings() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-twins-{}", stamp()));
        let d = |id: &str, uuid: &str| Display { native: 0, id: id.into(), uuid: uuid.into() };
        let (left, right, laptop) = (d("m", "L"), d("m", "R"), d("lap", "X"));
        let mut store = Store::load(dir.clone());
        assert_eq!(store.claim(&[laptop.clone(), left.clone(), right.clone()]), ["lap", "m", "m-2"]);
        // Any order, and either one alone (they wake one at a time), saved or not.
        let store = Store::load(dir.clone());
        assert_eq!(store.keys(&[right.clone(), laptop, left.clone()]), ["m-2", "lap", "m"]);
        assert_eq!(store.keys(std::slice::from_ref(&right)), ["m-2"]);
        // A monitor macOS gave a new UUID (another port) keeps its settings.
        assert_eq!(store.keys(&[d("m", "new")]), ["m"]);
        assert_eq!(store.keys(&[d("m", "new"), left]), ["m-2", "m"]);
        // macOS gave no UUIDs: still one entry each.
        assert_eq!(store.keys(&[d("m", ""), d("m", "")]), ["m", "m-2"]);
        // Settings from before this: the one entry goes to one of them.
        let mut old = Store::load(dir.join("none"));
        old.entry("m").rotate_mins = 5;
        assert_eq!(old.keys(&[right, d("m", "L")]), ["m", "m-2"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn playlist_order_shuffle_and_rotation_timing() {
        let item = |n: &str| Item { path: PathBuf::from(format!("/x/{n}")), name: n.into() };
        let mut e = Entry { playlist: vec![item("a"), item("b"), item("c")], ..Entry::default() };
        e.media = Some("/x/b".into());
        assert_eq!(e.current(), Some(1));
        assert_eq!(e.next(0), Some(2));
        e.media = Some("/x/c".into());
        assert_eq!(e.next(7), Some(0), "wraps around");
        // Shuffle never picks the one already showing.
        e.shuffle = true;
        assert!((0..50).all(|r| e.next(r).is_some_and(|i| i != 2 && i < 3)));
        // Rotation: off at 0 min, due `mins` after it went up, never with one item.
        e.shown_at = 1000;
        assert_eq!(e.rotate_due(), None);
        e.rotate_mins = 15;
        assert_eq!(e.rotate_due(), Some(1000 + 15 * 60));
        e.playlist.truncate(1);
        assert_eq!((e.rotate_due(), e.next(0)), (None, None));
    }

    #[test]
    fn old_configs_get_a_one_item_playlist() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-migrate-{}", stamp()));
        fs::create_dir_all(&dir).unwrap();
        let old = r#"{"abc":{"media":"/m/abc-1.jpeg","settings":{"fit":true,"contrast":1.4,"brightness":0.1}}}"#;
        fs::write(dir.join("config.json"), old).unwrap();
        let store = Store::load(dir.clone());
        let e = &store.screens["abc"];
        assert_eq!(e.playlist, vec![Item { path: "/m/abc-1.jpeg".into(), name: "earlier wallpaper.jpeg".into() }]);
        assert_eq!(e.current(), Some(0));
        // Auto tone is on, and old slider tweaks don't stack on top of it.
        assert!(e.settings.auto && e.settings.contrast == 1.0 && e.settings.brightness == 0.0);
        // Once saved with `auto`, tweaks stick.
        let mut store = store;
        store.entry("abc").settings.contrast = 1.5;
        store.save();
        assert_eq!(Store::load(dir.clone()).settings("abc").contrast, 1.5);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn stop_restores_their_file_else_our_copy_on_every_space() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-stop-{}", stamp()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = Store::load(dir.clone());
        let (theirs, other) = (dir.with_extension("theirs.png"), dir.with_extension("other.png")); // outside our folder
        let (old, still) = (dir.join("still-a-1.png"), dir.join("still-a-2.png"));
        for f in [&theirs, &other, &still] {
            fs::write(f, b"x").unwrap();
        }
        assert_eq!(store.restore_target("a"), Ok(None), "nothing replaced yet");
        store.keep_original("a", theirs.clone());
        let copy = store.entry("a").original_copy.clone().unwrap();
        let e = store.entry("a");
        (e.media, e.still) = (Some(dir.join("m.gif")), Some(still.clone()));

        // Live: a Space with an older still gets the new one; the user's own picture is left alone.
        assert_eq!(store.replacement("a", &old), Some(still.clone()));
        assert_eq!(store.replacement("a", &still), None);
        assert_eq!(store.replacement("a", &other), None);

        // Stopped: each Space with our still gets their file back, or our copy once that's gone.
        store.entry("a").media = None;
        assert_eq!(store.restore_target("a"), Ok(Some(theirs.clone())));
        assert_eq!(store.replacement("a", &still), Some(theirs.clone()));
        assert_eq!(store.replacement("a", &theirs), None);
        fs::remove_file(&theirs).unwrap();
        assert_eq!(store.replacement("a", &still), Some(copy.clone()));

        // Set again: from our still or our copy, the original stays what it was...
        store.keep_original("a", still.clone());
        store.keep_original("a", copy.clone());
        assert_eq!(store.restore_target("a"), Ok(Some(copy.clone())));
        // ...and a wallpaper they picked since replaces it. macOS may still show the old copy.
        store.keep_original("a", other.clone());
        assert_eq!(store.restore_target("a"), Ok(Some(other.clone())));
        assert!(copy.exists());

        // Both gone: Stop has to say so.
        let copy = store.entry("a").original_copy.take().unwrap();
        fs::remove_file(copy).unwrap();
        fs::remove_file(other).unwrap();
        assert!(store.restore_target("a").is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_already_in_the_list_is_found_by_its_contents() {
        let dir = std::env::temp_dir().join(format!("glyphpaper-same-{}", stamp()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = Store::load(dir.join("ours"));
        let file = dir.join("cat.gif");
        let big = vec![7u8; (1 << 20) + 5]; // longer than one read
        fs::write(&file, &big).unwrap();
        assert_eq!(store.find("a", &file), None);
        let gone = Item { path: dir.join("gone.gif"), name: "cat.gif".into() };
        let copy = Item { path: store.import_media("a", &file).unwrap(), name: "cat.gif".into() };
        store.entry("a").playlist = vec![gone, copy];
        assert_eq!(store.find("a", &file), Some(1));
        assert_eq!(store.find("b", &file), None, "each display has its own list");
        // Edited since, at the same size: a new wallpaper.
        let mut edited = big;
        *edited.last_mut().unwrap() = 8;
        fs::write(&file, edited).unwrap();
        assert_eq!(store.find("a", &file), None);
        let _ = fs::remove_dir_all(dir);
    }
}
