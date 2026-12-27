//! Glyphpaper.saver (built into the app bundle by bundle.sh) as the screen saver: install
//! it, make it the one macOS uses, and put the previous one back when it's turned off.
//!
//! macOS 14+ keeps the screen-saver choice in WallpaperAgent's store (Index.plist): one
//! "Idle" entry per display and Space, plus defaults. WallpaperAgent holds that store in
//! memory and writes it back when it quits, so a change is made between two restarts of
//! it: the first one saves anything it had pending, the second one loads our change.

use plist::{Dictionary, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaverState {
    /// Not running from Glyphpaper.app, so there's no saver to install.
    Unavailable,
    /// Some other screen saver is in use.
    Off,
    /// Glyphpaper is the screen saver.
    On,
    /// Glyphpaper is the screen saver, but the app carries a newer build of it.
    Outdated,
}

const STORE: &str = "Library/Application Support/com.apple.wallpaper/Store/Index.plist";
const PROVIDER: &str = "com.apple.wallpaper.choice.screen-saver";
/// The screen saver that was in use before Glyphpaper, in our folder, to put back.
const BEFORE: &str = "screen-saver-before.plist";

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

const NAME: &str = "Glyphpaper.saver";

/// The saver inside the running app: Glyphpaper.app/Contents/Resources/Glyphpaper.saver.
fn bundled() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let saver = exe.parent()?.parent()?.join("Resources").join(NAME);
    saver.exists().then_some(saver)
}

fn installed() -> PathBuf {
    home().join("Library/Screen Savers").join(NAME)
}

/// Same build: byte-identical executables (whose code signature also seals the bundle's
/// other files). Two reads of ~20 MB, mostly from the file cache, each time the panel opens.
fn same_build(a: &Path, b: &Path) -> bool {
    let exe = |p: &Path| fs::read(p.join("Contents/MacOS/Glyphpaper")).ok();
    exe(a).is_some_and(|x| Some(x) == exe(b))
}

pub fn state() -> SaverState {
    // shortcut: Glyphpaper.saver is built for Apple silicon only, so Intel Macs (which can't
    // load it) don't offer it; build it universal (lipo, like the app) to lift this.
    if !cfg!(target_arch = "aarch64") {
        return SaverState::Unavailable;
    }
    let Some(ours) = bundled() else { return SaverState::Unavailable };
    let store = fs::read(home().join(STORE)).ok().and_then(|b| Value::from_reader(std::io::Cursor::new(b)).ok());
    if !store.as_ref().and_then(chosen).is_some_and(|c| is_ours(&c)) {
        SaverState::Off
    } else if same_build(&ours, &installed()) {
        SaverState::On
    } else {
        SaverState::Outdated
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

/// Copy the saver into ~/Library/Screen Savers, replacing an older build.
fn install() -> Result<PathBuf, String> {
    let ours = bundled().ok_or("the screen saver comes with Glyphpaper.app")?;
    let dest = installed();
    if !same_build(&ours, &dest) {
        let tmp = dest.with_extension("saver.tmp");
        let _ = fs::remove_dir_all(&tmp);
        copy_dir(&ours, &tmp).map_err(|e| format!("couldn't copy the screen saver: {e}"))?;
        let _ = fs::remove_dir_all(&dest);
        fs::rename(&tmp, &dest).map_err(|e| format!("couldn't install the screen saver: {e}"))?;
        // macOS keeps savers loaded in this host; restart it so the new build is used.
        let _ = Command::new("killall").arg("legacyScreenSaver").status();
    }
    Ok(dest)
}

/// If Glyphpaper is the screen saver but from an older app, replace it with this app's.
/// Reads both builds: run it off the main thread.
pub fn update() -> Result<(), String> {
    if state() == SaverState::Outdated { install().map(|_| ()) } else { Ok(()) }
}

/// Make Glyphpaper the screen saver, remembering the one it replaces (in `dir`).
/// Blocks for a few seconds: run it off the main thread.
pub fn turn_on(dir: &Path) -> Result<(), String> {
    let saver = install()?;
    let store = read_store()?;
    if let Some(before) = chosen(&store).filter(|c| !is_ours(c)) {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        before.to_file_binary(dir.join(BEFORE)).map_err(|e| e.to_string())?;
    }
    apply(&Value::Array(vec![choice_for(&saver)]))
}

/// Put back the screen saver Glyphpaper replaced. Blocks for a few seconds.
pub fn turn_off(dir: &Path) -> Result<(), String> {
    let before = Value::from_file(dir.join(BEFORE))
        .map_err(|_| "pick another screen saver in System Settings › Wallpaper".to_owned())?;
    apply(&before)?;
    let _ = fs::remove_file(dir.join(BEFORE));
    Ok(())
}

fn read_store() -> Result<Value, String> {
    Value::from_file(home().join(STORE)).map_err(|e| format!("couldn't read the screen saver settings: {e}"))
}

/// The screen saver choices in use (the store's all-displays entry).
fn chosen(store: &Value) -> Option<Value> {
    let idle = store.as_dictionary()?.get("AllSpacesAndDisplays")?.as_dictionary()?.get("Idle")?;
    idle.as_dictionary()?.get("Content")?.as_dictionary()?.get("Choices").cloned()
}

/// Whether these choices are Glyphpaper.saver.
fn is_ours(choices: &Value) -> bool {
    let first = choices.as_array().and_then(|a| a.first()).and_then(Value::as_dictionary);
    let config = first.and_then(|c| c.get("Configuration")).and_then(Value::as_data);
    let config = config.and_then(|d| Value::from_reader(std::io::Cursor::new(d)).ok());
    let module = config.as_ref().and_then(|c| c.as_dictionary()?.get("module")?.as_dictionary()?.get("relative")?.as_string());
    module.is_some_and(|m| m.ends_with(&format!("/{}", NAME.replace(' ', "%20"))))
}

/// A store choice for the saver at `path`, as System Settings writes it.
fn choice_for(path: &Path) -> Value {
    let url = format!("file://{}", percent_encode(&path.to_string_lossy()));
    let module = Dictionary::from_iter([("relative".to_owned(), Value::String(url))]);
    let config = Value::Dictionary(Dictionary::from_iter([("module".to_owned(), Value::Dictionary(module))]));
    let mut bytes = vec![];
    config.to_writer_binary(&mut bytes).expect("in-memory plist");
    Value::Dictionary(Dictionary::from_iter([
        ("Configuration".to_owned(), Value::Data(bytes)),
        ("Files".to_owned(), Value::Array(vec![])),
        ("Provider".to_owned(), Value::String(PROVIDER.to_owned())),
    ]))
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Set every Idle entry (each display and Space, and the defaults) to `choices`.
fn set_idle(node: &mut Value, choices: &Value) -> usize {
    let mut n = 0;
    match node {
        Value::Dictionary(d) => {
            for (key, value) in d.iter_mut() {
                if key == "Idle"
                    && let Some(content) = value.as_dictionary_mut().and_then(|i| i.get_mut("Content")).and_then(Value::as_dictionary_mut)
                {
                    content.insert("Choices".to_owned(), choices.clone());
                    n += 1;
                } else {
                    n += set_idle(value, choices);
                }
            }
        }
        Value::Array(a) => n += a.iter_mut().map(|v| set_idle(v, choices)).sum::<usize>(),
        _ => {}
    }
    n
}

/// Write `choices` into the store between two WallpaperAgent restarts, and check it held.
fn apply(choices: &Value) -> Result<(), String> {
    let restart = || {
        let _ = Command::new("killall").arg("WallpaperAgent").status();
        std::thread::sleep(Duration::from_millis(1500));
    };
    for _ in 0..2 {
        restart();
        let mut store = read_store()?;
        if set_idle(&mut store, choices) == 0 {
            return Err("couldn't find the screen saver settings to change".into());
        }
        let path = home().join(STORE);
        let tmp = path.with_extension("plist.glyphpaper");
        store.to_file_binary(&tmp).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).map_err(|e| format!("couldn't save the screen saver settings: {e}"))?;
        restart();
        if read_store().ok().and_then(|s| chosen(&s)).as_ref() == Some(choices) {
            return Ok(());
        }
    }
    Err("macOS didn't take the new screen saver; pick it in System Settings › Wallpaper".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_saver_into_every_idle_entry_and_recognizes_it() {
        let other = Value::Array(vec![Value::String("Hello".into())]);
        let idle = |c: &Value| {
            let content = Dictionary::from_iter([("Choices".to_owned(), c.clone())]);
            Value::Dictionary(Dictionary::from_iter([("Content".to_owned(), Value::Dictionary(content))]))
        };
        let desktop = Value::Dictionary(Dictionary::from_iter([("Content".to_owned(), Value::String("photo".into()))]));
        let display = Value::Dictionary(Dictionary::from_iter([("Idle".to_owned(), idle(&other)), ("Desktop".to_owned(), desktop.clone())]));
        let mut store = Value::Dictionary(Dictionary::from_iter([
            ("AllSpacesAndDisplays".to_owned(), Value::Dictionary(Dictionary::from_iter([("Idle".to_owned(), idle(&other))]))),
            ("Displays".to_owned(), Value::Dictionary(Dictionary::from_iter([("A".to_owned(), display)]))),
        ]));
        assert!(!is_ours(&chosen(&store).unwrap()));
        let ours = Value::Array(vec![choice_for(Path::new("/Users/me/Library/Screen Savers/Glyphpaper.saver"))]);
        assert_eq!(set_idle(&mut store, &ours), 2);
        assert!(is_ours(&chosen(&store).unwrap()));
        // The desktop picture is left alone.
        let d = store.as_dictionary().unwrap()["Displays"].as_dictionary().unwrap()["A"].as_dictionary().unwrap();
        assert_eq!(d["Desktop"], desktop);
        assert!(is_ours(&d["Idle"].as_dictionary().unwrap()["Content"].as_dictionary().unwrap()["Choices"]));
        // Spaces in the path are encoded the way System Settings writes them.
        let config = choice_for(Path::new("/a b/Glyphpaper.saver"));
        let bytes = config.as_dictionary().unwrap()["Configuration"].as_data().unwrap().to_vec();
        let module = Value::from_reader(std::io::Cursor::new(bytes)).unwrap();
        let url = module.as_dictionary().unwrap()["module"].as_dictionary().unwrap()["relative"].as_string().unwrap().to_owned();
        assert_eq!(url, "file:///a%20b/Glyphpaper.saver");
    }

    #[test]
    fn copies_a_bundle_and_tells_builds_apart() {
        let root = std::env::temp_dir().join(format!("glyphpaper-install-{}", std::process::id()));
        let (a, b) = (root.join("a.saver"), root.join("b.saver"));
        fs::create_dir_all(a.join("Contents/MacOS")).unwrap();
        fs::write(a.join("Contents/Info.plist"), "plist").unwrap();
        fs::write(a.join("Contents/MacOS/Glyphpaper"), vec![7u8; 100_000]).unwrap();
        assert!(!same_build(&a, &b), "nothing installed yet");
        copy_dir(&a, &b).unwrap();
        assert_eq!(fs::read(b.join("Contents/Info.plist")).unwrap(), b"plist");
        assert!(same_build(&a, &b));
        // A rebuild of the same size that differs only near the start, outside the signature
        // at the end, is still a different build.
        let mut exe = vec![7u8; 100_000];
        exe[10] = 8;
        fs::write(a.join("Contents/MacOS/Glyphpaper"), exe).unwrap();
        assert!(!same_build(&a, &b));
        let _ = fs::remove_dir_all(root);
    }
}
