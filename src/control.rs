//! Glyphpaper from outside the panel: the `glyphpaper` Terminal command and pausing.
//!
//! The running app listens on a Unix socket in its own folder. `glyphpaper set cat.gif` is this
//! same binary started with arguments: it sends one line of JSON there, prints the answer
//! and exits. Nothing leaves the Mac.

use glyphpaper::media;
use glyphpaper::store::{Item, Store};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use std::{fs, io};

pub const HELP: &str = "\
glyphpaper: live ASCII-art wallpapers

  glyphpaper                 start the app (click @ in the menu bar)
  glyphpaper set <file>...   show a photo, GIF or video; more files join the list
  glyphpaper add <file>...   add to the list without changing what's on screen
  glyphpaper next            show the next wallpaper in the list
  glyphpaper pause           hold the picture still
  glyphpaper resume          play again
  glyphpaper stop            put your original wallpaper back
  glyphpaper status          list the displays and what they show

  --display <n>   with set, add, next or stop: only display <n> (see status)
  --help, --version
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verb {
    Set,
    Add,
    Next,
    Pause,
    Resume,
    Stop,
    Status,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub verb: Verb,
    /// As `status` numbers them, from 1. None = every display.
    pub display: Option<usize>,
    pub files: Vec<Item>,
}

/// A request and where its answer goes.
pub type Call = (Request, Sender<Result<String, String>>);

/// Files on their way from the command to the app.
const INCOMING: &str = "incoming";
/// Longer than any request; a longer line is not from us.
const MAX_REQUEST: u64 = 1 << 20;

fn socket(dir: &Path) -> PathBuf {
    dir.join("control.sock")
}

fn parse(args: &[String]) -> Result<Request, String> {
    let verb = match args[0].as_str() {
        "set" => Verb::Set,
        "add" => Verb::Add,
        "next" => Verb::Next,
        "pause" => Verb::Pause,
        "resume" => Verb::Resume,
        "stop" => Verb::Stop,
        "status" => Verb::Status,
        other => return Err(format!("unknown command: {other}")),
    };
    let (mut display, mut files) = (None, vec![]);
    let mut rest = args[1..].iter();
    let mut only_files = false;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--" if !only_files => only_files = true,
            "--display" if !only_files => {
                let n = rest.next().and_then(|n| n.parse().ok()).filter(|n| *n > 0);
                display = Some(n.ok_or("--display needs a number from `glyphpaper status`")?);
            }
            flag if flag.starts_with("--") && !only_files => return Err(format!("unknown option: {flag}")),
            file => {
                let path = std::path::absolute(file).map_err(|e| format!("{file}: {e}"))?;
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                files.push(Item { path, name });
            }
        }
    }
    let takes_files = matches!(verb, Verb::Set | Verb::Add);
    if takes_files == files.is_empty() {
        return Err(format!("{} {}", args[0], if takes_files { "needs a file" } else { "takes no files" }));
    }
    if display.is_some() && matches!(verb, Verb::Pause | Verb::Resume | Verb::Status) {
        return Err(format!("{} is for every display", args[0]));
    }
    Ok(Request { verb, display, files })
}

/// The `glyphpaper` command. Returns its exit code.
pub fn run(args: &[String]) -> i32 {
    match args[0].as_str() {
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            return 0;
        }
        "version" | "--version" | "-V" => {
            println!("glyphpaper {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        _ => {}
    }
    let request = match parse(args) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("glyphpaper: {e} (see glyphpaper --help)");
            return 2;
        }
    };
    match send(&Store::default_dir(), request) {
        Ok(answer) => {
            println!("{answer}");
            0
        }
        Err(e) => {
            eprintln!("glyphpaper: {e}");
            1
        }
    }
}

fn send(dir: &Path, mut request: Request) -> Result<String, String> {
    for f in &request.files {
        if !media::is_supported(&f.path) {
            return Err(format!("can't use {}: pick a photo, video or gif", f.name));
        }
        if !f.path.is_file() {
            return Err(format!("no such file: {}", f.path.display()));
        }
    }
    let mut stream = match UnixStream::connect(socket(dir)) {
        Ok(s) => s,
        Err(_) if matches!(request.verb, Verb::Set | Verb::Add | Verb::Next) => start_app(dir)?,
        Err(_) => return Err("Glyphpaper isn't running; start it with `glyphpaper`".into()),
    };
    // Terminal can read these files; the app would have to ask for each folder. So copy them
    // here, and the app takes its own copies from ours.
    let staged = dir.join(INCOMING).join(std::process::id().to_string());
    let answer = stage(&staged, &mut request.files).and_then(|_| exchange(&mut stream, &request));
    let _ = fs::remove_dir_all(&staged);
    answer.unwrap_or_else(|e| Err(format!("no answer from Glyphpaper: {e}")))
}

fn stage(staged: &Path, files: &mut [Item]) -> io::Result<()> {
    for (i, f) in files.iter_mut().enumerate() {
        fs::create_dir_all(staged)?;
        let copy = staged.join(format!("{i}.{}", f.path.extension().unwrap_or_default().to_string_lossy()));
        fs::copy(&f.path, &copy)?;
        f.path = copy;
    }
    Ok(())
}

fn exchange(stream: &mut UnixStream, request: &Request) -> io::Result<Result<String, String>> {
    stream.set_read_timeout(Some(Duration::from_secs(70)))?;
    stream.write_all((serde_json::to_string(request)? + "\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

/// Open the app this command belongs to and wait until it listens.
fn start_app(dir: &Path) -> Result<UnixStream, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app"));
    let app = app.ok_or("Glyphpaper isn't running")?;
    let opened = std::process::Command::new("open").arg("-g").arg(app).status();
    if !opened.is_ok_and(|s| s.success()) {
        return Err("couldn't start Glyphpaper".into());
    }
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        if let Ok(s) = UnixStream::connect(socket(dir)) {
            return Ok(s);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("Glyphpaper didn't start".into())
}

/// Listen for commands and hand each to `call` (which wakes the app). Does nothing if
/// another copy of the app already listens.
pub fn listen(dir: &Path, call: impl Fn(Call) + Send + 'static) -> io::Result<()> {
    let path = socket(dir);
    if UnixStream::connect(&path).is_ok() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    // Left by a command or an app that was killed.
    let _ = fs::remove_dir_all(dir.join(INCOMING));
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new().name("glyphpaper-control".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Err(e) = answer(stream, &call) {
                eprintln!("glyphpaper: command: {e}");
            }
        }
    })?;
    Ok(())
}

fn answer(mut stream: UnixStream, call: &impl Fn(Call)) -> io::Result<()> {
    // Copying big files comes between connecting and asking.
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line)?;
    if line.is_empty() {
        return Ok(()); // only checking that we're here
    }
    let (tx, rx) = std::sync::mpsc::channel();
    call((serde_json::from_str(&line)?, tx));
    let reply = rx.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|_| Err("Glyphpaper is busy; try again".into()));
    stream.write_all((serde_json::to_string(&reply)? + "\n").as_bytes())
}

/// Whether playback is held, by the user or because the Mac runs on battery.
#[derive(Default)]
pub struct Pause {
    by_hand: bool,
    by_battery: bool,
    /// On battery, with "pause on battery" on.
    saving: bool,
}

impl Pause {
    pub fn held(&self) -> bool {
        self.by_hand || self.by_battery
    }

    /// Resuming on battery lasts until the power is next unplugged.
    pub fn set(&mut self, held: bool) {
        self.by_hand = held;
        self.by_battery = false;
    }

    /// Power back never resumes what the user paused.
    pub fn power(&mut self, saving: bool) {
        if saving != self.saving {
            (self.saving, self.by_battery) = (saving, saving);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(String::from).collect()
    }

    #[test]
    fn parses_commands() {
        let r = parse(&args("set /a/cat.gif --display 2 /b/dog.mp4")).unwrap();
        assert_eq!((r.verb, r.display), (Verb::Set, Some(2)));
        assert_eq!(r.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["cat.gif", "dog.mp4"]);
        assert!(parse(&args("add cat.gif")).unwrap().files[0].path.is_absolute());
        assert_eq!(parse(&args("set -- --odd.png")).unwrap().files[0].name, "--odd.png");
        assert_eq!(parse(&args("stop --display 1")).unwrap().display, Some(1));
        for bad in ["set", "next cat.gif", "dance", "set a.gif --display", "stop --display 0", "stop --display x", "pause --display 1", "stop --now"] {
            assert!(parse(&args(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_command_reaches_the_app_and_its_answer_comes_back() {
        // Short: a socket's path can't be longer than ~100 bytes.
        let dir = PathBuf::from(format!("/tmp/glyphpaper-control-{}", std::process::id()));
        let file = dir.with_extension("gif");
        fs::write(&file, b"gif").unwrap();
        let ask = |line: String| send(&dir, parse(&args(&line)).unwrap());
        assert!(ask("pause".into()).unwrap_err().contains("isn't running"));

        listen(&dir, |(r, reply): Call| {
            let _ = reply.send(match r.verb {
                // The app gets a copy it can read, under the user's name for it.
                Verb::Set => Ok(format!("{} {}", r.files[0].name, fs::read_to_string(&r.files[0].path).unwrap())),
                _ => Err("no".into()),
            });
        })
        .unwrap();
        let name = file.file_name().unwrap().to_string_lossy();
        assert_eq!(ask(format!("set {}", file.display())), Ok(format!("{name} gif")));
        assert_eq!(ask("next".into()), Err("no".into()));
        assert!(ask("set /nowhere/cat.gif".into()).unwrap_err().contains("no such file"));
        assert!(ask("set /etc/hosts".into()).unwrap_err().contains("can't use hosts"));
        assert_eq!(fs::read_dir(dir.join(INCOMING)).unwrap().count(), 0, "copies are cleaned up");
        assert_eq!(fs::metadata(socket(&dir)).unwrap().permissions().mode() & 0o777, 0o600);
        // A second copy of the app leaves the first one's socket alone.
        listen(&dir, |_| panic!("the first app answers")).unwrap();
        assert_eq!(ask("stop".into()), Err("no".into()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(file);
    }

    #[test]
    fn battery_and_hand_pauses_dont_undo_each_other() {
        let mut p = Pause::default();
        p.power(true);
        assert!(p.held(), "unplugged");
        p.set(false);
        p.power(true);
        assert!(!p.held(), "resumed by hand while still on battery");
        p.power(false);
        p.power(true);
        assert!(p.held(), "unplugged again");
        p.power(false);
        assert!(!p.held(), "plugged in");
        p.set(true);
        p.power(true);
        p.power(false);
        assert!(p.held(), "paused by hand stays paused");
    }
}
