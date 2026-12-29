//! SteamCMD: downloads Workshop mods without the Steam client (copies of the game without
//! Steam, or when the client won't subscribe). Valve's console tool runs hidden; its output
//! is read line by line and shown in the manager's own window. Mods are downloaded
//! anonymously into SteamCMD's folder, and a link (directory junction) to each one is put
//! into the game's Mods folder, so nothing is stored twice and a re-download updates the mod.

use regex::Regex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use crate::i18n::tr;

pub(crate) mod unpack;

/// Valve's SteamCMD for this OS: `steamcmd.zip` on Windows, `steamcmd_linux.tar.gz` on Linux.
pub const INSTALLER_URL: &str = crate::platform::STEAMCMD_INSTALLER_URL;
pub const RIMWORLD_APP_ID: &str = "294100";
/// Items per SteamCMD run: the command line has a length limit.
const CHUNK: usize = 150;
/// Log lines kept for the window.
const LOG_LINES: usize = 400;
/// The installer is about 3 MB; anything far bigger is not it.
const MAX_INSTALLER: u64 = 50 * 1024 * 1024;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Returned by a run that was stopped from the window.
pub const STOPPED: &str = "stopped";
/// Returned by a run the watchdog stopped: it printed nothing for too long.
const IDLE: &str = "idle";
/// The update step prints steadily; silence this long means the restarted copy hangs.
/// (Without a console, SteamCMD restarted after updating itself never quits; the update is
/// already in place by then.)
const UPDATE_IDLE: Duration = Duration::from_secs(45);

/// The running SteamCMD process, so the window can stop it. One per job: `cancelled` stays set.
#[derive(Debug, Default)]
pub struct Kill {
    cancelled: AtomicBool,
    child: Mutex<Option<Child>>,
}

pub type KillSwitch = Arc<Kill>;

fn cancelled(kill: &KillSwitch) -> bool {
    kill.cancelled.load(Ordering::SeqCst)
}

pub fn default_dir() -> PathBuf {
    crate::game_install::manager_data_dir().join("steamcmd")
}

/// The file that starts SteamCMD: `steamcmd.exe` on Windows, `steamcmd.sh` on Linux.
pub fn exe_path(dir: &Path) -> PathBuf {
    dir.join(crate::platform::STEAMCMD_EXE)
}

pub fn is_installed(dir: &Path) -> bool {
    exe_path(dir).is_file()
}

/// Where SteamCMD puts RimWorld's Workshop items: `<dir>\steamapps\workshop\content\294100`
/// on Windows, `<dir>/Steam/steamapps/workshop/content/294100` on Linux.
pub fn content_dir(dir: &Path) -> PathBuf {
    let root = crate::platform::STEAMCMD_STEAM_ROOT;
    let library = if root.is_empty() {
        dir.to_path_buf()
    } else {
        dir.join(root)
    };
    library
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join(RIMWORLD_APP_ID)
}

/// A mod folder inside some SteamCMD's download folder (`...\content\294100\<id>`, with that
/// SteamCMD's start file above it): such files may be deleted with the mod.
pub fn is_steamcmd_item(path: &Path) -> bool {
    let path = plain_path(path);
    // How far the SteamCMD folder is above an item: `content_dir` plus the item itself.
    let depth = content_dir(Path::new("")).components().count() + 1;
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == RIMWORLD_APP_ID)
        && path
            .ancestors()
            .nth(depth)
            .is_some_and(|d| exe_path(d).is_file() && path.parent() == Some(content_dir(d).as_path()))
}

/// `\\?\C:\x` -> `C:\x` (what links and `canonicalize` return on Windows).
pub fn plain_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

// ----- Output -----

/// What a line of SteamCMD output says about an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineEvent {
    Started(String),
    Downloaded(String),
    Failed(String, String),
}

static STARTED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Downloading item (\d+)").unwrap());
static DONE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Success\. Downloaded item (\d+)").unwrap());
static FAILED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"ERROR! Download item (\d+) failed \(([^)]*)\)").unwrap());
static TIMEOUT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"ERROR! Timeout downloading item (\d+)").unwrap());
static ESCAPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());

pub fn parse_line(line: &str) -> Option<LineEvent> {
    if let Some(c) = DONE_RE.captures(line) {
        return Some(LineEvent::Downloaded(c[1].to_string()));
    }
    if let Some(c) = FAILED_RE.captures(line) {
        return Some(LineEvent::Failed(c[1].to_string(), c[2].to_string()));
    }
    if let Some(c) = TIMEOUT_RE.captures(line) {
        return Some(LineEvent::Failed(c[1].to_string(), "Timeout".to_string()));
    }
    STARTED_RE.captures(line).map(|c| LineEvent::Started(c[1].to_string()))
}

/// A line as shown in the log: no color codes or control characters, trimmed.
fn clean_line(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let text = ESCAPE_RE.replace_all(&text, "");
    text.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// Arguments for one run: anonymous login (RimWorld's Workshop allows it), the items, quit.
pub fn download_args(ids: &[String]) -> Vec<String> {
    let mut args = vec!["+login".to_string(), "anonymous".to_string()];
    for id in ids {
        args.extend([
            "+workshop_download_item".to_string(),
            RIMWORLD_APP_ID.to_string(),
            id.clone(),
        ]);
    }
    args.push("+quit".to_string());
    args
}

// ----- Running SteamCMD -----

/// Runs SteamCMD hidden and passes each output line on. Lines end with `\n` or `\r`
/// (progress lines are redrawn with `\r`). With `idle_limit`, a run that prints nothing for
/// that long is stopped (process tree included) and returns `IDLE`. What a bad exit status
/// means is for the caller to say: SteamCMD ends with one after updating itself, too.
fn run(
    exe: &Path,
    args: &[String],
    kill: &KillSwitch,
    idle_limit: Option<Duration>,
    on_line: &mut dyn FnMut(String),
) -> Result<ExitStatus, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
        // On Linux SteamCMD keeps everything in `$HOME/Steam`: its own folder as HOME keeps
        // it all in there (and away from a Steam client in the real home).
        #[cfg(unix)]
        cmd.env("HOME", dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // A process group of its own: `steamcmd.sh` starts the real SteamCMD as a child, and a
    // stop has to reach both.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let (out, err) = {
        // Under the lock: a stop comes either before the start, or finds the process.
        let mut slot = lock(kill);
        if cancelled(kill) {
            return Err(STOPPED.to_string());
        }
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let streams = (child.stdout.take(), child.stderr.take());
        *slot = Some(child);
        streams
    };

    // The watchdog: output is awaited with a blocking read, so a hung SteamCMD is stopped
    // from another thread (its whole tree: the pipe stays open while any copy runs).
    let last_output = Arc::new(Mutex::new(std::time::Instant::now()));
    let finished = Arc::new(AtomicBool::new(false));
    let idle_stopped = Arc::new(AtomicBool::new(false));
    if let Some(limit) = idle_limit {
        let (last_output, finished, idle_stopped, kill) = (
            last_output.clone(),
            finished.clone(),
            idle_stopped.clone(),
            kill.clone(),
        );
        std::thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                let idle = last_output.lock().map(|t| t.elapsed()).unwrap_or_default();
                if idle > limit && !finished.load(Ordering::Relaxed) {
                    let child = {
                        let mut slot = lock(&kill);
                        let c = slot.take();
                        if c.is_some() {
                            idle_stopped.store(true, Ordering::SeqCst);
                        }
                        c
                    };
                    if let Some(mut c) = child {
                        kill_tree(c.id());
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    break;
                }
            }
        });
    }

    // Both streams are read at once: a full pipe nobody reads would block SteamCMD.
    let (tx, lines) = std::sync::mpsc::channel();
    let streams: [Option<Box<dyn Read + Send>>; 2] = [
        out.map(|s| Box::new(s) as Box<dyn Read + Send>),
        err.map(|s| Box::new(s) as Box<dyn Read + Send>),
    ];
    for stream in streams.into_iter().flatten() {
        let (tx, last_output) = (tx.clone(), last_output.clone());
        std::thread::spawn(move || read_lines(stream, &last_output, &tx));
    }
    drop(tx);
    for line in lines {
        on_line(line);
    }
    finished.store(true, Ordering::Relaxed);
    // Taken by `stop` = stopped from the window.
    let child = lock(kill).take();
    let status = child.map(|mut c| c.wait());
    if cancelled(kill) {
        return Err(STOPPED.to_string());
    }
    if idle_stopped.load(Ordering::SeqCst) {
        return Err(IDLE.to_string());
    }
    match status {
        Some(status) => status.map_err(|e| e.to_string()),
        None => Err(STOPPED.to_string()),
    }
}

/// Passes a stream's lines on until it ends.
fn read_lines(mut stream: Box<dyn Read + Send>, last_output: &Mutex<std::time::Instant>, tx: &Sender<String>) {
    let mut buf = [0u8; 4096];
    let mut line = Vec::new();
    let send = |line: &[u8]| {
        let text = clean_line(line);
        if !text.is_empty() {
            let _ = tx.send(text);
        }
    };
    loop {
        let n = match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if let Ok(mut t) = last_output.lock() {
            *t = std::time::Instant::now();
        }
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                send(&line);
                line.clear();
            } else {
                line.push(b);
            }
        }
    }
    send(&line);
}

fn lock(kill: &KillSwitch) -> std::sync::MutexGuard<'_, Option<Child>> {
    kill.child.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ends a SteamCMD and the copies it started (after updating itself it restarts as a child).
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        // The whole group (`run` starts SteamCMD as the leader of one).
        let _ = Command::new("kill")
            .args(["-9", "--", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Stops the job: the running SteamCMD, if any, and whatever the job would do next. Returns at
/// once (the window calls it); ending the processes takes a while.
pub fn stop(kill: &KillSwitch) {
    kill.cancelled.store(true, Ordering::SeqCst);
    let kill = kill.clone();
    std::thread::spawn(move || {
        // Out of the lock before anything that waits.
        let child = lock(&kill).take();
        if let Some(mut c) = child {
            kill_tree(c.id());
            let _ = c.kill();
            let _ = c.wait();
        }
    });
}

/// Downloads Valve's installer and unpacks SteamCMD into `dir`.
pub fn download_installer(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(120)).build();
    let response = agent.get(INSTALLER_URL).call().map_err(|e| e.to_string())?;
    let bytes = read_installer(response.into_reader())?;
    unpack::install(dir, |stage| unpack::unpack(&bytes, stage, &unpack::LIMITS))
}

/// One that is too long is an error: cut off, it would be another archive.
fn read_installer(reader: impl Read) -> Result<Vec<u8>, String> {
    crate::steam_web::read_limited(reader, MAX_INSTALLER).map_err(|e| e.to_string())
}

// ----- Links in the game's Mods folder -----

/// What happened to a mod's place in the game's Mods folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Linked {
    New,
    Already,
    /// Mods already has a real folder with this name (a copy put there by hand): left alone.
    OwnCopy,
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| {
        crate::platform::path_key(&plain_path(
            &std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()),
        ))
    };
    key(a) == key(b)
}

/// Puts a link `<mods_dir>\<id>` -> the downloaded mod.
pub fn link_into_mods(source: &Path, mods_dir: &Path, id: &str) -> Result<Linked, String> {
    let target = mods_dir.join(id);
    if let Ok(points_to) = std::fs::read_link(&target) {
        if same_dir(&points_to, source) && target.is_dir() {
            return Ok(Linked::Already);
        }
        // A link to somewhere else (an old SteamCMD folder): replaced.
        crate::fs_util::remove_dir_link(&target).map_err(|e| e.to_string())?;
    } else if target.exists() {
        return Ok(Linked::OwnCopy);
    }
    std::fs::create_dir_all(mods_dir).map_err(|e| e.to_string())?;
    make_link(source, &target)?;
    Ok(Linked::New)
}

/// A directory junction: needs no admin rights, works across local drives.
#[cfg(windows)]
fn make_link(source: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let output = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(target)
        .arg(plain_path(source))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() && target.is_dir() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(not(windows))]
fn make_link(source: &Path, target: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(source, target).map_err(|e| e.to_string())
}

// ----- A job: install and/or download, step by step -----

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemState {
    Waiting,
    Downloading,
    Downloaded,
    Failed(String),
    Linked,
    OwnCopy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobItem {
    pub id: String,
    pub title: String,
    pub state: ItemState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Asking Steam for the mods' titles.
    Starting,
    /// Downloading Valve's installer.
    Installing,
    /// SteamCMD updates itself (first start: about 40 MB).
    Updating,
    Downloading,
    Linking,
    /// Running the user's console commands.
    Console,
    Done,
    Stopped,
    Failed(String),
}

impl Phase {
    pub fn is_finished(&self) -> bool {
        matches!(self, Phase::Done | Phase::Stopped | Phase::Failed(_))
    }
}

/// Messages from the job thread.
#[derive(Debug, Clone)]
pub enum Msg {
    Phase(Phase),
    Line(String),
    Titles(HashMap<String, String>),
    Item(String, ItemState),
}

/// What the window shows.
#[derive(Debug, Clone)]
pub struct Job {
    pub items: Vec<JobItem>,
    pub phase: Phase,
    pub log: VecDeque<String>,
    /// What to say in the end instead of how many mods were downloaded.
    pub done_text: Option<String>,
}

impl Job {
    pub fn new(ids: &[String]) -> Self {
        Self {
            items: ids
                .iter()
                .map(|id| JobItem {
                    id: id.clone(),
                    title: String::new(),
                    state: ItemState::Waiting,
                })
                .collect(),
            phase: Phase::Starting,
            log: VecDeque::new(),
            done_text: None,
        }
    }

    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Phase(p) => self.phase = p,
            Msg::Line(line) => {
                if self.log.len() >= LOG_LINES {
                    self.log.pop_front();
                }
                self.log.push_back(line);
            }
            Msg::Titles(titles) => {
                for item in &mut self.items {
                    if let Some(t) = titles.get(&item.id) {
                        item.title = t.clone();
                    }
                }
            }
            Msg::Item(id, state) => {
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    item.state = state;
                }
            }
        }
    }

    /// Items that reached the Mods folder (or were already there as a copy).
    pub fn finished_items(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.state, ItemState::Linked | ItemState::OwnCopy))
            .count()
    }

    pub fn failed_items(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.state, ItemState::Failed(_)))
            .count()
    }

    /// 0..1 for the progress bar: each item counts once downloaded or failed.
    pub fn progress(&self) -> f32 {
        if self.items.is_empty() {
            return if self.phase.is_finished() { 1.0 } else { 0.0 };
        }
        let done = self
            .items
            .iter()
            .filter(|i| !matches!(i.state, ItemState::Waiting | ItemState::Downloading))
            .count();
        done as f32 / self.items.len() as f32
    }
}

/// "exit code: 5 (the last thing it said)".
fn failure_text(status: ExitStatus, last_line: &str) -> String {
    if last_line.is_empty() {
        status.to_string()
    } else {
        format!("{status} ({last_line})")
    }
}

/// What SteamCMD has said about the items of a job.
#[derive(Debug, Default)]
struct Downloads {
    done: HashSet<String>,
    reasons: HashMap<String, String>,
}

impl Downloads {
    fn note(&mut self, event: LineEvent) -> Msg {
        match event {
            LineEvent::Started(id) => Msg::Item(id, ItemState::Downloading),
            LineEvent::Downloaded(id) => {
                self.reasons.remove(&id);
                self.done.insert(id.clone());
                Msg::Item(id, ItemState::Downloaded)
            }
            LineEvent::Failed(id, reason) => {
                self.done.remove(&id);
                self.reasons.insert(id.clone(), reason.clone());
                Msg::Item(id, ItemState::Failed(reason))
            }
        }
    }

    fn left(&self, ids: &[String]) -> Vec<String> {
        ids.iter().filter(|id| !self.done.contains(*id)).cloned().collect()
    }

    /// Downloaded in this job, and a mod. A folder alone may be an older download that could
    /// not be updated, or the start of one that was cut off.
    fn check(&self, dir: &Path, id: &str) -> Result<(), String> {
        if !self.done.contains(id) {
            return Err(self.reasons.get(id).cloned().unwrap_or_default());
        }
        if crate::scanner::about_xml(&content_dir(dir).join(id)).is_some() {
            Ok(())
        } else {
            Err("About.xml not found".to_string())
        }
    }
}

/// Installs SteamCMD if needed, then lets it update itself in a run of its own, under the
/// watchdog: an update in the middle of a download could hang it with no way to tell.
/// Err = the phase the job ends with.
fn prepare(dir: &Path, kill: &KillSwitch, send: &dyn Fn(Msg)) -> Result<(), Phase> {
    // A system that can't run it at all (Linux without 32-bit libraries): say what to install.
    if let Some(missing) = crate::platform::steamcmd_missing_requirement() {
        return Err(Phase::Failed(missing));
    }
    if cancelled(kill) {
        return Err(Phase::Stopped);
    }
    if !is_installed(dir) {
        send(Msg::Phase(Phase::Installing));
        download_installer(dir).map_err(Phase::Failed)?;
        if cancelled(kill) {
            return Err(Phase::Stopped);
        }
    }
    send(Msg::Phase(Phase::Updating));
    let mut last_line = String::new();
    let mut on_line = |l: String| {
        last_line.clone_from(&l);
        send(Msg::Line(l));
    };
    let result = run(
        &exe_path(dir),
        &["+quit".to_string()],
        kill,
        Some(UPDATE_IDLE),
        &mut on_line,
    );
    match result {
        Err(e) if e == STOPPED => return Err(Phase::Stopped),
        // The restarted copy hung after the update: the update itself is in place.
        Err(e) if e == IDLE => {}
        Err(e) => return Err(Phase::Failed(e)),
        // The shell could not start it at all (no library or no right to run it).
        Ok(status) if cfg!(unix) && matches!(status.code(), Some(126 | 127)) => {
            return Err(Phase::Failed(failure_text(status, &last_line)));
        }
        // Other bad codes also come after a successful update.
        Ok(status) if !status.success() => send(Msg::Line(status.to_string())),
        Ok(_) => {}
    }
    if is_installed(dir) {
        Ok(())
    } else {
        Err(Phase::Failed(crate::platform::STEAMCMD_EXE.to_string()))
    }
}

/// Splits the console input into SteamCMD arguments: commands one per line or split by
/// `;`, each becoming `+command args...` ("quoted words" stay whole), after an anonymous
/// login. `login` lines are dropped (an account password would end up in the log), and so
/// are `quit`/`exit` (added at the end). A word with a `+` starts a command wherever it stands,
/// as it does for SteamCMD. Returns the arguments and whether a login was dropped.
pub fn console_args(input: &str) -> (Vec<String>, bool) {
    let mut commands: Vec<Vec<String>> = Vec::new();
    for line in split_commands(input) {
        let mut name_next = true;
        for word in split_words(&line) {
            let bare = word.trim().trim_start_matches(|c: char| c == '+' || c.is_whitespace());
            if name_next || word.trim_start().starts_with('+') {
                // A lone "+": the next word is the name.
                name_next = bare.is_empty();
                if !name_next {
                    commands.push(vec![bare.to_string()]);
                }
            } else if let Some(command) = commands.last_mut() {
                command.push(word);
            }
        }
    }
    let name = |command: &[String]| {
        let first = command[0].split_whitespace().next().unwrap_or_default();
        first.to_lowercase()
    };
    // A login inside a quoted word: whether SteamCMD takes it apart again isn't left to it.
    let hides_login = |word: &String| {
        let parts: Vec<String> = word.to_lowercase().split('+').map(str::to_string).collect();
        parts
            .iter()
            .skip(1)
            .any(|p| p.split_whitespace().next() == Some("login"))
    };
    let all = commands.len();
    commands.retain(|c| name(c) != "login" && !c.iter().any(hides_login));
    let dropped_login = commands.len() < all;
    commands.retain(|c| !matches!(name(c).as_str(), "quit" | "exit"));

    let mut args = vec!["+login".to_string(), "anonymous".to_string()];
    for command in commands {
        args.push(format!("+{}", command[0]));
        args.extend(command.into_iter().skip(1));
    }
    args.push("+quit".to_string());
    (args, dropped_login)
}

/// Commands end at a line's end, and at a `;` outside of quotes.
fn split_commands(input: &str) -> Vec<String> {
    let mut commands = Vec::new();
    for line in input.split(['\n', '\r']) {
        let mut quoted = false;
        let parts = line.split(|c: char| {
            quoted ^= c == '"';
            c == ';' && !quoted
        });
        commands.extend(parts.map(str::to_string));
    }
    commands
}

/// Words split by spaces; "double quoted" parts stay one word (without the quotes).
fn split_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    words.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        words.push(word);
    }
    words
}

/// The console: prepares SteamCMD like a download does, then runs the user's commands.
pub fn run_console(dir: &Path, args: &[String], kill: &KillSwitch, tx: &Sender<Msg>, repaint: &dyn Fn()) {
    let send = |msg: Msg| {
        let _ = tx.send(msg);
        repaint();
    };
    if let Err(phase) = prepare(dir, kill, &send) {
        return send(Msg::Phase(phase));
    }
    send(Msg::Phase(Phase::Console));
    send(Msg::Line(format!("> {}", args.join(" "))));
    let mut last_line = String::new();
    let mut on_line = |l: String| {
        last_line.clone_from(&l);
        send(Msg::Line(l));
    };
    let phase = match run(&exe_path(dir), args, kill, None, &mut on_line) {
        Err(e) if e == STOPPED => Phase::Stopped,
        Err(e) => Phase::Failed(e),
        Ok(status) if !status.success() => Phase::Failed(failure_text(status, &last_line)),
        Ok(_) => Phase::Done,
    };
    send(Msg::Phase(phase));
}

/// Runs a job in the calling thread: installs SteamCMD if needed, lets it update itself,
/// downloads the items, retries the failed ones once, links them into
/// `mods_dir`. Every step is sent to `tx`; `repaint` wakes the window.
pub fn run_job(
    dir: &Path,
    ids: &[String],
    mods_dir: Option<&Path>,
    kill: &KillSwitch,
    tx: &Sender<Msg>,
    repaint: &dyn Fn(),
) {
    let send = |msg: Msg| {
        let _ = tx.send(msg);
        repaint();
    };
    let finish = |phase: Phase| send(Msg::Phase(phase));
    let exe = exe_path(dir);

    if !ids.is_empty() && !cancelled(kill) {
        // Only their names: the download doesn't wait for Steam to have time for them.
        if let Ok(details) = crate::mod_updates::fetch_details_once(ids) {
            send(Msg::Titles(
                details
                    .into_iter()
                    .filter(|(_, d)| !d.title.is_empty())
                    .map(|(id, d)| (id, d.title))
                    .collect(),
            ));
        }
    }

    if let Err(phase) = prepare(dir, kill, &send) {
        return finish(phase);
    }
    if ids.is_empty() {
        return finish(Phase::Done);
    }

    // 2. Download; the ones that failed get one more try.
    send(Msg::Phase(Phase::Downloading));
    let mut downloads = Downloads::default();
    for _attempt in 0..2 {
        for chunk in downloads.left(ids).chunks(CHUNK) {
            if cancelled(kill) {
                return finish(Phase::Stopped);
            }
            let mut last_line = String::new();
            let mut on_line = |line: String| {
                if let Some(event) = parse_line(&line) {
                    send(downloads.note(event));
                }
                last_line.clone_from(&line);
                send(Msg::Line(line));
            };
            // No watchdog: a big mod downloads for minutes without a line of output.
            match run(&exe, &download_args(chunk), kill, None, &mut on_line) {
                Err(e) if e == STOPPED => return finish(Phase::Stopped),
                Err(e) => return finish(Phase::Failed(e)),
                // It also ends like this when just one item failed, and said so itself; the
                // items it said nothing about failed for this.
                Ok(status) if !status.success() => {
                    let why = failure_text(status, &last_line);
                    send(Msg::Line(status.to_string()));
                    for id in downloads.left(chunk) {
                        downloads.reasons.entry(id).or_insert_with(|| why.clone());
                    }
                }
                Ok(_) => {}
            }
        }
    }
    if cancelled(kill) {
        return finish(Phase::Stopped);
    }

    // 3. Links in the game's Mods folder.
    send(Msg::Phase(Phase::Linking));
    let linked = link_downloads(dir, ids, mods_dir, &downloads, kill, &send);
    finish(if linked { Phase::Done } else { Phase::Stopped });
}

/// Where `download_depot` puts its files: below SteamCMD's folder, on Linux below that of its
/// program. All downloads go into this one folder, and SteamCMD doesn't clear it before.
fn depot_dirs(dir: &Path) -> [PathBuf; 2] {
    ["", "linux32"].map(|root| dir.join(root).join("steamapps/content/app_294100/depot_294100"))
}

/// Why no version came: what SteamCMD said last about it.
fn version_failure(said: &str) -> String {
    let reason = said.strip_prefix("Depot download failed : ").unwrap_or(said).trim();
    if reason.contains("Manifest unavailable") {
        return tr!(
            "Steam больше не отдаёт эту версию мода",
            "Steam doesn't give this version of the mod any more",
            "Steam 不再提供该模组的这个版本"
        )
        .to_string();
    }
    reason.to_string()
}

/// Downloads one older version of a mod (`manifest`: Steam's number for it) in the calling
/// thread, installing SteamCMD first if needed. `put` gets the folder with it and puts it where it
/// belongs.
pub fn run_version_job(
    dir: &Path,
    item: &str,
    manifest: &str,
    put: impl FnOnce(&Path) -> Result<(), String>,
    kill: &KillSwitch,
    tx: &Sender<Msg>,
    repaint: &dyn Fn(),
) {
    let send = |msg: Msg| {
        let _ = tx.send(msg);
        repaint();
    };
    let state = |state: ItemState| send(Msg::Item(item.to_string(), state));
    let result = prepare(dir, kill, &send).and_then(|()| {
        send(Msg::Phase(Phase::Downloading));
        state(ItemState::Downloading);
        download_version(dir, manifest, put, kill, &send)
    });
    let phase = match result {
        Ok(()) => {
            state(ItemState::Linked);
            Phase::Done
        }
        Err(phase) => {
            state(ItemState::Failed(String::new()));
            phase
        }
    };
    send(Msg::Phase(phase));
}

/// Err = the phase the job ends with.
fn download_version(
    dir: &Path,
    manifest: &str,
    put: impl FnOnce(&Path) -> Result<(), String>,
    kill: &KillSwitch,
    send: &dyn Fn(Msg),
) -> Result<(), Phase> {
    // What another download left there would get into this mod.
    let clear = || {
        let mut left = depot_dirs(dir).into_iter().filter(|d| d.exists());
        left.try_for_each(|d| std::fs::remove_dir_all(&d).map_err(|e| format!("{}: {e}", d.display())))
    };
    clear().map_err(Phase::Failed)?;
    let (mut complete, mut why, mut last_line) = (false, None, String::new());
    let mut on_line = |line: String| {
        complete |= line.starts_with("Depot download complete");
        if line.starts_with("Depot download failed") {
            why = Some(line.clone());
        }
        last_line.clone_from(&line);
        send(Msg::Line(line));
    };
    let app = RIMWORLD_APP_ID;
    let args = ["+login", "anonymous", "+download_depot", app, app, manifest, "+quit"].map(str::to_string);
    match run(&exe_path(dir), &args, kill, None, &mut on_line) {
        Err(e) if e == STOPPED => return Err(Phase::Stopped),
        Err(e) => return Err(Phase::Failed(e)),
        Ok(_) => {}
    }
    let mut dirs = depot_dirs(dir).into_iter();
    let downloaded = dirs.find(|d| complete && crate::scanner::about_xml(d).is_some());
    let result = match downloaded {
        Some(downloaded) => {
            send(Msg::Phase(Phase::Linking));
            put(&downloaded)
        }
        None => Err(version_failure(&why.unwrap_or(last_line))),
    };
    let _ = clear();
    result.map_err(Phase::Failed)
}

/// Links what this job has downloaded into the game's Mods folder. `false`: stopped on the way.
fn link_downloads(
    dir: &Path,
    ids: &[String],
    mods_dir: Option<&Path>,
    downloads: &Downloads,
    kill: &KillSwitch,
    send: &dyn Fn(Msg),
) -> bool {
    let content = content_dir(dir);
    for id in ids {
        if cancelled(kill) {
            return false;
        }
        if let Err(reason) = downloads.check(dir, id) {
            send(Msg::Item(id.clone(), ItemState::Failed(reason)));
            continue;
        }
        let Some(mods_dir) = mods_dir else {
            send(Msg::Item(id.clone(), ItemState::Failed(String::new())));
            continue;
        };
        let state = match link_into_mods(&content.join(id), mods_dir, id) {
            Ok(Linked::New | Linked::Already) => ItemState::Linked,
            Ok(Linked::OwnCopy) => ItemState::OwnCopy,
            Err(e) => ItemState::Failed(e),
        };
        send(Msg::Item(id.clone(), state));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_steamcmd_output() {
        assert_eq!(
            parse_line("Downloading item 818773962 ..."),
            Some(LineEvent::Started("818773962".into()))
        );
        assert_eq!(
            parse_line(
                r#"Success. Downloaded item 818773962 to "C:\s\steamapps\workshop\content\294100\818773962" (1234 bytes)"#
            ),
            Some(LineEvent::Downloaded("818773962".into()))
        );
        assert_eq!(
            parse_line("ERROR! Download item 123 failed (File Not Found)."),
            Some(LineEvent::Failed("123".into(), "File Not Found".into()))
        );
        assert_eq!(
            parse_line("ERROR! Timeout downloading item 456"),
            Some(LineEvent::Failed("456".into(), "Timeout".into()))
        );
        assert_eq!(parse_line("Connecting anonymously to Steam Public...OK"), None);
        assert_eq!(
            clean_line(b"\x1b[0m[  0%] Checking for available update...\x07  "),
            "[  0%] Checking for available update..."
        );
    }

    #[test]
    fn console_commands() {
        let (args, dropped) = console_args(
            "workshop_download_item 294100 1\n+app_info_print 294100; login me secret\nforce_install_dir \"C:\\My Dir\"\nquit",
        );
        assert_eq!(
            args,
            [
                "+login",
                "anonymous",
                "+workshop_download_item",
                "294100",
                "1",
                "+app_info_print",
                "294100",
                "+force_install_dir",
                "C:\\My Dir",
                "+quit"
            ]
        );
        assert!(dropped, "the password line never reaches SteamCMD or the log");
        assert_eq!(console_args("  ").0, ["+login", "anonymous", "+quit"]);
    }

    #[test]
    fn no_login_gets_through_the_console() {
        for input in [
            "login me secret",
            "+login me secret",
            "++LOGIN me secret",
            "+ login me secret",
            "\"+login\" me secret",
            "\"login\" me secret",
            "\" +login\" me secret",
            "\"login me secret\"",
            "app_info_print 1 +login me secret",
            "app_info_print 1 \"+login\" me secret",
            "app_info_print \"1 +login me secret\"",
            "app_info_print \"1 + login me secret\"",
            "app_info_print 1 + login me secret",
            "app_info_print \"1\nlogin me secret",
        ] {
            let (args, dropped) = console_args(input);
            assert!(dropped, "{input}");
            assert!(!args.iter().any(|a| a.contains("secret")), "{input}: {args:?}");
        }
        // A `;` in quotes is part of the word.
        let (args, dropped) = console_args("force_install_dir \"C:\\a;b\"; app_info_print 1 +app_status 2 +quit");
        assert_eq!(
            args[2..],
            [
                "+force_install_dir",
                "C:\\a;b",
                "+app_info_print",
                "1",
                "+app_status",
                "2",
                "+quit"
            ]
        );
        assert!(!dropped);
    }

    #[test]
    fn only_what_this_job_downloaded_counts() {
        let dir = std::env::temp_dir().join(format!("rwmm_steamcmd_done_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ids: Vec<String> = ["1", "2", "3", "4"].map(String::from).into();
        // 1 and 2 are there from an earlier download; 3 is a folder without a mod.
        for id in ["1", "2"] {
            let about = content_dir(&dir).join(id).join("About");
            std::fs::create_dir_all(&about).unwrap();
            std::fs::write(about.join("About.xml"), "<ModMetaData/>").unwrap();
        }
        std::fs::create_dir_all(content_dir(&dir).join("3")).unwrap();
        let mut d = Downloads::default();
        for line in [
            "Success. Downloaded item 1 to \"x\" (1 bytes)",
            "ERROR! Download item 2 failed (Timeout).",
            "Success. Downloaded item 3 to \"x\" (1 bytes)",
        ] {
            d.note(parse_line(line).unwrap());
        }
        assert_eq!(d.left(&ids), ["2", "4"], "the second try");
        assert_eq!(d.check(&dir, "1"), Ok(()));
        assert_eq!(
            d.check(&dir, "2"),
            Err("Timeout".into()),
            "the old files are no success"
        );
        assert!(d.check(&dir, "3").is_err() && d.check(&dir, "4").is_err());
        // The second try works; or an item fails after all.
        d.note(LineEvent::Downloaded("2".into()));
        d.note(LineEvent::Failed("1".into(), "Failure".into()));
        assert_eq!(
            (d.check(&dir, "2"), d.left(&ids)),
            (Ok(()), vec!["1".into(), "4".into()])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A shell that runs `script`.
    fn shell(script: &str) -> (PathBuf, Vec<String>) {
        if cfg!(windows) {
            let exe = std::env::var_os("ComSpec").expect("ComSpec");
            (exe.into(), vec!["/C".into(), script.into()])
        } else {
            ("/bin/sh".into(), vec!["-c".into(), script.into()])
        }
    }

    #[test]
    fn errors_and_the_exit_status_are_not_lost() {
        let script = if cfg!(windows) {
            "echo said& echo wrong>&2& exit 3"
        } else {
            "echo said; echo wrong >&2; exit 3"
        };
        let (exe, args) = shell(script);
        let mut lines = Vec::new();
        let status = run(&exe, &args, &KillSwitch::default(), None, &mut |l| lines.push(l)).unwrap();
        lines.sort();
        assert_eq!(lines, ["said", "wrong"]);
        assert_eq!(status.code(), Some(3));
        assert!(failure_text(status, "wrong").ends_with("(wrong)"));
    }

    #[test]
    fn a_stop_before_the_start_starts_nothing() {
        let kill = KillSwitch::default();
        stop(&kill);
        let (exe, args) = shell("echo started");
        let result = run(&exe, &args, &kill, None, &mut |l| panic!("{l}"));
        assert_eq!(result.unwrap_err(), STOPPED);
        assert!(matches!(
            prepare(Path::new("no_such_steamcmd"), &kill, &|_| {}),
            Err(Phase::Stopped | Phase::Failed(_))
        ));
        assert!(!Path::new("no_such_steamcmd").exists(), "nothing is downloaded");
    }

    #[test]
    fn too_long_an_installer_is_an_error() {
        let long = |n: u64| read_installer(std::io::repeat(0).take(n));
        assert_eq!(long(MAX_INSTALLER).map(|bytes| bytes.len() as u64), Ok(MAX_INSTALLER));
        assert!(long(MAX_INSTALLER + 1).is_err());
    }

    #[test]
    fn a_stop_ends_the_running_process() {
        let kill = KillSwitch::default();
        let (exe, args) = shell(if cfg!(windows) {
            "ping -n 60 127.0.0.1"
        } else {
            "echo started; sleep 60; echo over"
        });
        let started = std::time::Instant::now();
        let (seen_tx, seen) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let job = s.spawn(|| run(&exe, &args, &kill, None, &mut |_| seen_tx.send(()).unwrap()));
            // Its output: both the shell and the program it starts are there to be stopped.
            seen.recv_timeout(Duration::from_secs(20)).expect("it started");
            stop(&kill);
            assert_eq!(job.join().unwrap().unwrap_err(), STOPPED);
        });
        assert!(started.elapsed() < Duration::from_secs(50), "not waited for to the end");
    }

    /// The window calls it: it must not wait for whoever has the lock.
    #[test]
    fn a_stop_does_not_wait() {
        let kill = KillSwitch::default();
        let busy = lock(&kill);
        stop(&kill);
        assert!(cancelled(&kill));
        drop(busy);
    }

    /// With a SteamCMD of our own: a script that does what the real one does.
    #[cfg(unix)]
    #[test]
    fn an_older_version_comes_without_the_files_of_another_mod() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rwmm_steamcmd_version_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let depot = &depot_dirs(&dir)[1];
        let script = r#"#!/bin/sh
            depot="$HOME/linux32/steamapps/content/app_294100/depot_294100"
            case "$6" in
            222) mkdir -p "$depot/About"; echo "<ModMetaData/>" > "$depot/About/About.xml"
                echo "Depot download complete : \"$depot\" (manifest 222)";;
            *) echo "Depot download failed : Failed downloading 1 manifests (Manifest unavailable)"; exit 14;;
            esac"#;
        std::fs::create_dir_all(depot.join("Textures")).unwrap();
        std::fs::write(depot.join("Textures/of_another_mod.png"), "").unwrap();
        std::fs::write(exe_path(&dir), script).unwrap();
        std::fs::set_permissions(exe_path(&dir), std::fs::Permissions::from_mode(0o755)).unwrap();

        let kill = KillSwitch::default();
        let files = std::cell::RefCell::new(Vec::new());
        let get = |manifest: &str, result: Result<(), String>| {
            files.borrow_mut().clear();
            let put = |from: &Path| {
                let all = walkdir::WalkDir::new(from).into_iter().flatten();
                let all = all
                    .filter(|e| e.file_type().is_file())
                    .map(|e| e.file_name().to_owned());
                files.borrow_mut().extend(all);
                result
            };
            let got = download_version(&dir, manifest, put, &kill, &|_| {});
            assert!(!depot.exists(), "nothing is left for the next one");
            got
        };
        assert_eq!(get("222", Ok(())), Ok(()));
        assert_eq!(*files.borrow(), ["About.xml"]);
        assert_eq!(get("222", Err("no room".into())), Err(Phase::Failed("no room".into())));
        // Steam doesn't have it any more: there is nothing to put anywhere.
        let gone = version_failure("Depot download failed : (Manifest unavailable)");
        assert_eq!(get("333", Ok(())), Err(Phase::Failed(gone)));
        assert!(files.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn why_a_version_did_not_come() {
        let reason = version_failure("Depot download failed : No connection");
        assert_eq!(reason, "No connection");
        assert!(!version_failure("Depot download failed : x (Manifest unavailable)").contains("Manifest"));
    }

    /// Downloads a version of 30 November of a mod that was updated many times since (run by hand:
    /// `cargo test live_old_version -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_old_version() {
        let dir = std::env::temp_dir().join("rwmm_steamcmd_live").join("steamcmd");
        let (tx, rx) = std::sync::mpsc::channel();
        let put = |from: &Path| {
            let id = std::fs::read_to_string(from.join("About/PublishedFileId.txt")).unwrap();
            assert_eq!(id.trim(), "3833016652");
            Ok(())
        };
        run_version_job(
            &dir,
            "3833016652",
            "264787058993180146",
            put,
            &KillSwitch::default(),
            &tx,
            &|| {},
        );
        drop(tx);
        let mut job = Job::new(&["3833016652".to_string()]);
        rx.into_iter().for_each(|msg| job.apply(msg));
        println!("{:#?}", job.log);
        assert_eq!((job.phase, &job.items[0].state), (Phase::Done, &ItemState::Linked));
    }

    #[test]
    fn arguments_for_a_download() {
        assert_eq!(
            download_args(&["1".into(), "2".into()]),
            [
                "+login",
                "anonymous",
                "+workshop_download_item",
                "294100",
                "1",
                "+workshop_download_item",
                "294100",
                "2",
                "+quit"
            ]
        );
    }

    #[test]
    fn job_progress() {
        let mut job = Job::new(&["1".into(), "2".into()]);
        job.apply(Msg::Titles([("1".to_string(), "HugsLib".to_string())].into()));
        job.apply(Msg::Item("1".into(), ItemState::Linked));
        job.apply(Msg::Item("2".into(), ItemState::Failed("Timeout".into())));
        for i in 0..LOG_LINES + 5 {
            job.apply(Msg::Line(i.to_string()));
        }
        assert_eq!(job.items[0].title, "HugsLib");
        assert_eq!((job.finished_items(), job.failed_items()), (1, 1));
        assert_eq!(job.progress(), 1.0);
        assert_eq!(job.log.len(), LOG_LINES);
    }

    #[test]
    fn links_a_downloaded_mod_into_mods() {
        let root = std::env::temp_dir().join(format!("rwmm_steamcmd_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let steamcmd = root.join("steam cmd");
        let item = content_dir(&steamcmd).join("42");
        std::fs::create_dir_all(item.join("About")).unwrap();
        std::fs::write(item.join("About").join("About.xml"), "<ModMetaData/>").unwrap();
        std::fs::write(exe_path(&steamcmd), "").unwrap();
        let mods = root.join("Game Mods");

        assert_eq!(link_into_mods(&item, &mods, "42"), Ok(Linked::New));
        assert!(mods.join("42").join("About").join("About.xml").is_file());
        assert_eq!(link_into_mods(&item, &mods, "42"), Ok(Linked::Already));
        let link_target = std::fs::read_link(mods.join("42")).unwrap();
        assert!(is_steamcmd_item(&link_target), "{link_target:?}");
        assert!(!is_steamcmd_item(&mods.join("42")));

        // A real folder put into Mods by hand is left alone.
        std::fs::create_dir_all(mods.join("43")).unwrap();
        assert_eq!(link_into_mods(&item, &mods, "43"), Ok(Linked::OwnCopy));

        // Removing the link keeps the downloaded files.
        crate::fs_util::remove_dir_link(&mods.join("42")).unwrap();
        assert!(item.join("About").join("About.xml").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Installs SteamCMD into a temp folder and downloads HugsLib (run by hand:
    /// `cargo test --release live_steamcmd -- --ignored --nocapture`; ~100 MB of traffic).
    #[test]
    #[ignore]
    fn live_steamcmd() {
        let dir = std::env::temp_dir().join("rwmm_steamcmd_live");
        let mods = dir.join("Mods");
        let kill = KillSwitch::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let ids = vec!["818773962".to_string()];
        run_job(&dir.join("steamcmd"), &ids, Some(&mods), &kill, &tx, &|| {});
        drop(tx);
        let mut job = Job::new(&ids);
        for msg in rx {
            if let Msg::Line(l) = &msg {
                println!("| {l}");
            }
            job.apply(msg);
        }
        println!("{:?}\n{:?}", job.phase, job.items);
        assert_eq!(job.phase, Phase::Done);
        assert_eq!(job.items[0].state, ItemState::Linked);
        assert!(mods.join("818773962").join("About").is_dir());

        // The console: the same item, typed as a command.
        let (args, _) = console_args("workshop_download_item 294100 818773962");
        let (tx, rx) = std::sync::mpsc::channel();
        run_console(&dir.join("steamcmd"), &args, &kill, &tx, &|| {});
        drop(tx);
        let mut console = Job::new(&[]);
        for msg in rx {
            console.apply(msg);
        }
        println!(
            "console: {:?}\n{}",
            console.phase,
            console.log.iter().cloned().collect::<Vec<_>>().join("\n")
        );
        assert_eq!(console.phase, Phase::Done);
        assert!(console
            .log
            .iter()
            .any(|l| l.contains("Success. Downloaded item 818773962")));
    }

    #[test]
    fn only_what_was_downloaded_now_is_linked() {
        let dir = std::env::temp_dir().join(format!("rwmm_steamcmd_link_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mods = dir.join("Mods");
        std::fs::create_dir_all(&mods).unwrap();
        let ids: Vec<String> = ["1", "2", "3"].map(String::from).into();
        // All three are there; 2 and 3 only from an earlier download.
        for id in &ids {
            let about = content_dir(&dir).join(id).join("About");
            std::fs::create_dir_all(&about).unwrap();
            std::fs::write(about.join("About.xml"), "<ModMetaData/>").unwrap();
        }
        let mut downloads = Downloads::default();
        downloads.note(LineEvent::Downloaded("1".into()));
        downloads.note(LineEvent::Failed("2".into(), "Timeout".into()));
        let run = |mods_dir: Option<&Path>, kill: &KillSwitch| {
            let items = std::cell::RefCell::new(Vec::new());
            let finished = link_downloads(&dir, &ids, mods_dir, &downloads, kill, &|msg| match msg {
                Msg::Item(id, state) => items.borrow_mut().push((id, state)),
                _ => panic!("only items here"),
            });
            (finished, items.into_inner())
        };
        let failed = |id: &str, why: &str| (id.to_string(), ItemState::Failed(why.into()));

        let (finished, items) = run(Some(&mods), &KillSwitch::default());
        assert!(finished);
        assert_eq!(
            items,
            [
                ("1".to_string(), ItemState::Linked),
                failed("2", "Timeout"),
                failed("3", "")
            ]
        );
        let there = |id: &str| mods.join(id).join("About").join("About.xml").is_file();
        assert!(there("1") && !there("2") && !there("3"));

        let (_, items) = run(None, &KillSwitch::default());
        assert_eq!(items[0], failed("1", ""), "no Mods folder to link into");

        let stopped = KillSwitch::default();
        stopped.cancelled.store(true, Ordering::SeqCst);
        assert_eq!(run(Some(&mods), &stopped), (false, Vec::new()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
