//! Workshop downloads and removals that see themselves through.
//!
//! Steam drops requests when there are many, stops halfway, or can't work because the game is
//! running. So what the user asked for is kept in a file until it is done, and a thread in the
//! background does it: starts a download again when it stopped, makes Steam finish removing
//! the files of unsubscribed mods, and goes on after a restart of the manager. It shows no
//! window of its own and needs none (the manager may be minimized).
//!
//! The user's last word wins. What they unsubscribed from meanwhile is not downloaded again,
//! what they asked to download again is not removed: a modpack is deleted and another one with
//! some of the same mods is downloaded right after it, or while it is still being deleted. And
//! it waits while the game runs.

use crate::steam::{self, DownloadItem, DownloadOutcome, SteamDownloadProgress};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often the thread looks at the removals' folders.
const STEP: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 2000 });
/// After the manager's start, before anything is continued.
const START_DELAY: Duration = Duration::from_secs(15);
/// Before a download that got somewhere goes on.
const NEXT_SESSION: Duration = Duration::from_secs(5);
/// While the game runs, and after it was started from the manager.
const GAME_WAIT: Duration = Duration::from_secs(60);
/// How long nothing may happen before Steam is prompted to remove the files: while it sits
/// idle, and while it has something to do. Prompting a Steam that works is no help at all: it
/// suspends the job, which may be the removal together with a big download (30.11.2026: 4 mods
/// to remove and 132 to download in one job, suspended every 45 seconds).
const PATIENCE_IDLE: Duration = Duration::from_secs(60);
const PATIENCE_BUSY: Duration = Duration::from_secs(180);
/// How many times it is prompted.
const REMOVAL_PROMPTS: u32 = 5;
/// Attempts in a row that brought nothing, before the download waits for the next start of
/// the manager (or the user).
const FRUITLESS_LIMIT: u32 = 8;

/// An unsubscribed mod whose files Steam has to remove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removal {
    pub id: u64,
    pub dir: PathBuf,
    /// Steam took the unsubscribe. From here on it is only prompted, never asked again: the
    /// user may have subscribed anew.
    pub accepted: bool,
}

impl Removal {
    /// Steam may leave the empty folder: a mod is there while its About is.
    fn on_disk(&self) -> bool {
        self.dir.join("About").exists()
    }
}

/// What is left to do, as kept in the file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Queue {
    pub downloads: Vec<DownloadItem>,
    pub removals: Vec<Removal>,
    /// Counts the user's requests (`DownloadItem::round`).
    #[serde(skip)]
    rounds: u64,
}

impl Queue {
    pub fn load(path: &Path) -> Self {
        let mut queue: Self = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        // Counted on from there: a new request must not look like one from before the restart.
        queue.rounds = queue.downloads.iter().map(|d| d.round).max().unwrap_or(0);
        queue
    }

    fn save(&self, path: &Path) {
        if self.downloads.is_empty() && self.removals.is_empty() {
            let _ = std::fs::remove_file(path);
        } else if let Ok(json) = serde_json::to_string(self) {
            let _ = crate::fs_util::write_atomic(path, json);
        }
    }

    /// The user asks for these (again): a new request, whatever became of an earlier one.
    pub fn add_downloads(&mut self, ids: &[u64], force: bool) {
        self.removals.retain(|r| !ids.contains(&r.id));
        self.rounds += 1;
        for &id in ids {
            let item = DownloadItem {
                id,
                accepted: false,
                force,
                round: self.rounds,
            };
            match self.downloads.iter_mut().find(|d| d.id == id) {
                Some(d) => *d = item,
                None => self.downloads.push(item),
            }
        }
    }

    /// The user asked for these to go (`forget_downloads` was called then). What is in the
    /// downloads by now, they asked for after that: it stays.
    pub fn add_removals(&mut self, mut removals: Vec<Removal>) {
        removals.retain(|r| !self.downloads.iter().any(|d| d.id == r.id));
        self.removals.retain(|old| !removals.iter().any(|r| r.id == old.id));
        self.removals.extend(removals);
    }

    /// Takes over what a session with the downloads `sent` brought; whether it got anywhere.
    /// An item the user asked for again meanwhile is another request: it stays as it is.
    fn apply(&mut self, sent: &[DownloadItem], outcome: &DownloadOutcome) -> bool {
        let mut progress = false;
        self.downloads.retain_mut(|d| {
            if !sent.iter().any(|s| s.id == d.id && s.round == d.round) {
                return true;
            }
            if [&outcome.installed, &outcome.refused, &outcome.dropped]
                .iter()
                .any(|ids| ids.contains(&d.id))
            {
                progress = true;
                return false;
            }
            if outcome.accepted.contains(&d.id) {
                progress |= !d.accepted;
                d.accepted = true;
                // Steam has been asked for the files; from here on it knows what it has.
                d.force = false;
            }
            true
        });
        progress
    }

    /// Drops the removals whose files are gone; how many there were.
    fn drop_removed(&mut self) -> usize {
        let before = self.removals.len();
        self.removals.retain(|r| !r.accepted || r.on_disk());
        before - self.removals.len()
    }
}

/// What the thread tells the manager.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Progress(SteamDownloadProgress),
    /// A download session has ended.
    Session {
        installed: usize,
        refused: usize,
        left: usize,
        /// It goes on by itself.
        goes_on: bool,
        error: Option<String>,
    },
    /// The user stopped the download.
    Cancelled,
    /// Steam removes the files of other mods first. What it has `taken` of the download, it
    /// goes on with in the same job.
    WaitsForRemoval {
        left: usize,
        taken: usize,
    },
    /// The game is running: the rest waits for it to close.
    WaitsForGame {
        left: usize,
    },
    /// Mods whose files are gone since the removal began, and the ones still to go.
    Removed {
        done: usize,
        left: usize,
    },
    /// Steam doesn't remove these files, however often it is prompted.
    NotRemoved(usize),
}

struct State {
    queue: Queue,
    /// The Steam API library; without it (or with SteamCMD in use) the queue waits.
    dll: Option<PathBuf>,
    /// When a download session may start.
    download_at: Instant,
    fruitless: u32,
    /// The running session's stop flag.
    session: Option<Arc<AtomicBool>>,
    told_game: bool,
    told_removal: bool,
    /// The manager is deleting mods: what Steam has to remove is known only after that.
    held: bool,
    /// Mods whose files are gone since the removal began.
    removed: usize,
    /// When a removal last got anywhere, and how often Steam was prompted since.
    removal_moved: Instant,
    prompts: u32,
    /// What Steam was doing when last looked at.
    work: Option<SteamWork>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    path: Option<PathBuf>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, state: &State) {
        if let Some(path) = &self.path {
            state.queue.save(path);
        }
    }
}

/// What the thread needs of Steam (a made-up one in the tests).
trait Steam {
    fn game_runs(&self) -> bool;
    fn download(
        &self,
        dll: &Path,
        items: Vec<DownloadItem>,
        stop: &AtomicBool,
        on_progress: &dyn Fn(SteamDownloadProgress),
    ) -> Result<DownloadOutcome, String>;
    /// The items unsubscribed from.
    fn unsubscribe(&self, dll: &Path, ids: &[String]) -> Vec<u64>;
    /// A short session: Steam tidies up when a game closes.
    fn prompt(&self, dll: &Path);
    /// What Steam is doing with the mods, seen from a mod's folder.
    fn work(&self, mod_dir: &Path) -> SteamWork;
}

/// Steam's Workshop job for the game.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SteamWork {
    /// It has something to download or to update.
    busy: bool,
    /// Changes with whatever Steam writes.
    mark: u64,
}

/// Reads it off the disk: the Workshop's `appworkshop_*.acf` and the folder of the download
/// under way (gone once the job is done).
fn steam_work(mod_dir: &Path) -> SteamWork {
    use std::hash::{Hash, Hasher};
    let app = crate::steam::RIMWORLD_APP_ID.to_string();
    // <library>/steamapps/workshop/content/294100/<item>
    let of_the_game = mod_dir
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == app.as_str());
    let Some(workshop) = mod_dir.ancestors().nth(3).filter(|_| of_the_game) else {
        return SteamWork::default();
    };
    let acf = workshop.join(format!("appworkshop_{app}.acf"));
    // The flags are among the first lines; the rest is the list of all items.
    let text = std::fs::read_to_string(&acf).unwrap_or_default();
    let flagged = text.lines().take(20).any(|line| {
        let mut words = line.split('"').map(str::trim).filter(|w| !w.is_empty());
        matches!(words.next(), Some("NeedsUpdate" | "NeedsDownload")) && words.next().is_some_and(|v| v != "0")
    });
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    let mut files = 0usize;
    let under_way = walkdir::WalkDir::new(workshop.join("downloads").join(&app));
    for entry in under_way.into_iter().flatten().take(20_000) {
        files += 1;
        if let Ok(meta) = entry.metadata() {
            (meta.len(), meta.modified().ok()).hash(&mut hash);
        }
    }
    files.hash(&mut hash);
    let acf_at = std::fs::metadata(&acf).and_then(|m| m.modified()).ok();
    acf_at.hash(&mut hash);
    SteamWork {
        busy: flagged || files > 0,
        mark: hash.finish(),
    }
}

struct RealSteam;

impl Steam for RealSteam {
    fn game_runs(&self) -> bool {
        crate::game_install::is_game_running()
    }

    fn download(
        &self,
        dll: &Path,
        items: Vec<DownloadItem>,
        stop: &AtomicBool,
        on_progress: &dyn Fn(SteamDownloadProgress),
    ) -> Result<DownloadOutcome, String> {
        steam::download_workshop_items(dll, items, stop, on_progress)
    }

    fn unsubscribe(&self, dll: &Path, ids: &[String]) -> Vec<u64> {
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        // The hold is dropped right away: Steam is to remove the files.
        steam::unsubscribe_workshop_items(dll, &refs)
            .map(|u| u.done)
            .unwrap_or_default()
    }

    fn prompt(&self, dll: &Path) {
        let _ = steam::steam_api_check(dll);
    }

    fn work(&self, mod_dir: &Path) -> SteamWork {
        steam_work(mod_dir)
    }
}

/// What the thread does next.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Nothing to do until something is added.
    Sleep,
    /// Look again in a moment.
    Wait,
    /// Ask Steam to unsubscribe from what it hasn't answered about yet.
    Unsubscribe,
    /// Files that should be gone are still there: prompt Steam.
    Prompt,
    Download,
}

/// Removals go first: while a download session runs, Steam counts the game as running and
/// removes nothing.
fn next_step(state: &State, now: Instant) -> Step {
    let q = &state.queue;
    if q.downloads.is_empty() && q.removals.is_empty() {
        return Step::Sleep;
    }
    if state.dll.is_none() || state.held {
        return Step::Wait;
    }
    let due = now >= state.download_at;
    if !q.removals.is_empty() {
        let busy = state.work.is_some_and(|w| w.busy);
        let patience = if busy { PATIENCE_BUSY } else { PATIENCE_IDLE };
        let stands_still = now.saturating_duration_since(state.removal_moved) >= patience;
        return match q.removals.iter().any(|r| !r.accepted) {
            true if due => Step::Unsubscribe,
            false if stands_still => Step::Prompt,
            _ => Step::Wait,
        };
    }
    if state.fruitless >= FRUITLESS_LIMIT {
        // Until the user asks for something (or the manager is started again).
        Step::Sleep
    } else if due {
        Step::Download
    } else {
        Step::Wait
    }
}

/// The pause after `fruitless` attempts in a row that brought nothing: 30 s, 1, 2, 4, 5 min.
fn pause_after(fruitless: u32) -> Duration {
    if fruitless == 0 {
        return NEXT_SESSION;
    }
    let secs = 30u64 << (fruitless - 1).min(10);
    Duration::from_secs(secs.min(300))
}

/// The manager's handle on the queue and its thread.
pub struct SteamQueue {
    shared: Arc<Shared>,
    events: Receiver<Event>,
}

pub fn queue_path() -> PathBuf {
    crate::game_install::manager_data_dir().join("steam_queue.json")
}

impl SteamQueue {
    /// With the file at `path` and the thread that works on it; `on_event` wakes the window up.
    pub fn start(path: PathBuf, on_event: impl Fn() + Send + 'static) -> Self {
        let (queue, tx) = Self::build(Some(path));
        let shared = queue.shared.clone();
        std::thread::spawn(move || {
            let tell = |event: Event| {
                let _ = tx.send(event);
                on_event();
            };
            loop {
                step_or_recover(&shared, &RealSteam, Instant::now(), &tell);
            }
        });
        queue
    }

    /// Without a file and a thread (tests, screenshots).
    pub fn idle() -> Self {
        Self::build(None).0
    }

    fn build(path: Option<PathBuf>) -> (Self, Sender<Event>) {
        let (tx, events) = channel();
        let now = Instant::now();
        let state = State {
            queue: path.as_deref().map(Queue::load).unwrap_or_default(),
            dll: None,
            download_at: now + START_DELAY,
            fruitless: 0,
            session: None,
            told_game: false,
            told_removal: false,
            held: false,
            removed: 0,
            removal_moved: now,
            prompts: 0,
            work: None,
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            wake: Condvar::new(),
            path,
        });
        (Self { shared, events }, tx)
    }

    /// The library Steam is reached through; None while the Steam client isn't to be used.
    pub fn set_dll(&self, dll: Option<&Path>) {
        let mut state = self.shared.lock();
        if state.dll.as_deref() != dll {
            state.dll = dll.map(Path::to_path_buf);
        }
    }

    /// While the manager deletes mods, nothing is started: a download would keep Steam from
    /// removing the files.
    pub fn hold(&self, held: bool) {
        self.shared.lock().held = held;
    }

    #[cfg(test)]
    pub fn held(&self) -> bool {
        self.shared.lock().held
    }

    /// Asks for these items now.
    pub fn download(&self, ids: &[String], force: bool) {
        let ids: Vec<u64> = ids.iter().filter_map(|id| id.trim().parse().ok()).collect();
        let mut state = self.shared.lock();
        state.queue.add_downloads(&ids, force);
        state.fruitless = 0;
        state.told_game = false;
        state.told_removal = false;
        state.download_at = Instant::now();
        self.shared.save(&state);
        self.shared.wake.notify_all();
    }

    /// Unsubscribed mods whose files Steam is to remove.
    pub fn removing(&self, removals: Vec<Removal>) {
        let mut state = self.shared.lock();
        if state.queue.removals.is_empty() {
            state.removed = 0;
        }
        state.queue.add_removals(removals);
        state.removal_moved = Instant::now();
        state.prompts = 0;
        self.shared.save(&state);
        self.shared.wake.notify_all();
    }

    /// Nothing more is downloaded (what Steam has taken, it still downloads itself).
    pub fn cancel_downloads(&self) {
        let mut state = self.shared.lock();
        state.queue.downloads.clear();
        if let Some(stop) = &state.session {
            stop.store(true, Ordering::Relaxed);
        }
        self.shared.save(&state);
    }

    /// These mods are being deleted from now on: they're not to be downloaded (until the user
    /// asks for them again).
    pub fn forget_downloads(&self, ids: &[String]) {
        let mut state = self.shared.lock();
        state.queue.downloads.retain(|d| !ids.contains(&d.id.to_string()));
        self.shared.save(&state);
    }

    /// Lets go of Steam for `pause`: the game is being started, or mods are being removed. The
    /// download goes on after that.
    pub fn interrupt(&self, pause: Duration) {
        let mut state = self.shared.lock();
        if let Some(stop) = &state.session {
            stop.store(true, Ordering::Relaxed);
        }
        state.download_at = Instant::now() + pause;
    }

    /// The game is being started from the manager.
    pub fn interrupt_for_game(&self) {
        self.interrupt(GAME_WAIT);
    }

    /// A download session is running.
    pub fn downloading(&self) -> bool {
        self.shared.lock().session.is_some()
    }

    pub fn has_downloads(&self) -> bool {
        !self.shared.lock().queue.downloads.is_empty()
    }

    /// The items still to be downloaded.
    pub fn download_ids(&self) -> std::collections::HashSet<String> {
        let state = self.shared.lock();
        state.queue.downloads.iter().map(|d| d.id.to_string()).collect()
    }

    pub fn next_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

/// One step. A panic in it must not end the thread: with its session still noted as running,
/// the manager would count as downloading for good.
fn step_or_recover(shared: &Shared, steam: &dyn Steam, now: Instant, tell: &dyn Fn(Event)) {
    let step = std::panic::AssertUnwindSafe(|| work(shared, steam, now, tell));
    if std::panic::catch_unwind(step).is_ok() {
        return;
    }
    let mut state = shared.lock();
    let downloading = state.session.take().is_some();
    state.fruitless += 1;
    state.download_at = state.download_at.max(Instant::now() + pause_after(state.fruitless));
    state.removal_moved = Instant::now();
    let left = state.queue.downloads.len();
    let goes_on = left > 0 && state.fruitless < FRUITLESS_LIMIT;
    drop(state);
    if downloading {
        tell(Event::Session {
            installed: 0,
            refused: 0,
            left,
            goes_on,
            error: Some("internal error".to_string()),
        });
    }
    std::thread::sleep(STEP);
}

/// One step of the thread.
fn work(shared: &Shared, steam: &dyn Steam, now: Instant, tell: &dyn Fn(Event)) {
    let mut state = shared.lock();
    let removed = state.queue.drop_removed();
    if removed > 0 {
        state.removed += removed;
        let event = Event::Removed {
            done: state.removed,
            left: state.queue.removals.len(),
        };
        state.removal_moved = Instant::now();
        state.prompts = 0;
        shared.save(&state);
        if state.queue.removals.is_empty() {
            // Steam has just let go of the last one: a download may follow.
            state.download_at = state.download_at.max(Instant::now() + NEXT_SESSION);
        }
        drop(state);
        tell(event);
        return;
    }
    if let Some(dir) = state.queue.removals.first().map(|r| r.dir.clone()) {
        drop(state);
        let work = steam.work(&dir);
        state = shared.lock();
        // Anything Steam writes is a sign that it works: it is left alone.
        if state.work.replace(work).is_some_and(|before| before.mark != work.mark) {
            state.removal_moved = now;
            state.prompts = 0;
        }
    }
    let step = next_step(&state, now);
    let dll = state.dll.clone().unwrap_or_default();
    match step {
        Step::Sleep => drop(shared.wake.wait(state)),
        Step::Wait => {
            let left = state.queue.downloads.len();
            if left > 0 && !state.queue.removals.is_empty() && !state.told_removal {
                state.told_removal = true;
                let taken = state.queue.downloads.iter().filter(|d| d.accepted).count();
                drop(state);
                tell(Event::WaitsForRemoval { left, taken });
                return;
            }
            drop(shared.wake.wait_timeout(state, STEP));
        }
        Step::Unsubscribe => {
            let ids: Vec<String> = state
                .queue
                .removals
                .iter()
                .filter(|r| !r.accepted)
                .map(|r| r.id.to_string())
                .collect();
            drop(state);
            unsubscribe_rest(shared, steam, &dll, &ids);
        }
        Step::Prompt => {
            drop(state);
            if let Some(stuck) = prompt_removal(shared, steam, &dll) {
                tell(Event::NotRemoved(stuck));
            }
        }
        Step::Download => {
            drop(state);
            download(shared, steam, &dll, now, tell);
        }
    }
}

fn unsubscribe_rest(shared: &Shared, steam: &dyn Steam, dll: &Path, ids: &[String]) {
    let done = steam.unsubscribe(dll, ids);
    let mut state = shared.lock();
    for r in state.queue.removals.iter_mut().filter(|r| done.contains(&r.id)) {
        r.accepted = true;
    }
    state.removal_moved = Instant::now();
    state.prompts = if done.is_empty() { state.prompts + 1 } else { 0 };
    state.download_at = Instant::now() + pause_after(state.prompts);
    if state.prompts >= REMOVAL_PROMPTS {
        // Steam won't have it: the mods stay subscribed, the user sees them in the list.
        state.queue.removals.retain(|r| r.accepted);
        // The next removal has all its attempts.
        state.prompts = 0;
    }
    shared.save(&state);
}

/// How many mods' files are given up on, after the last attempt.
fn prompt_removal(shared: &Shared, steam: &dyn Steam, dll: &Path) -> Option<usize> {
    let game_runs = steam.game_runs();
    if !game_runs {
        steam.prompt(dll);
    }
    let mut state = shared.lock();
    state.removal_moved = Instant::now();
    if game_runs {
        return None;
    }
    state.prompts += 1;
    if state.prompts < REMOVAL_PROMPTS {
        return None;
    }
    let stuck = state.queue.removals.len();
    state.queue.removals.clear();
    state.prompts = 0;
    shared.save(&state);
    Some(stuck)
}

fn download(shared: &Shared, steam: &dyn Steam, dll: &Path, now: Instant, tell: &dyn Fn(Event)) {
    if steam.game_runs() {
        let mut state = shared.lock();
        state.download_at = Instant::now() + GAME_WAIT;
        let left = state.queue.downloads.len();
        if !std::mem::replace(&mut state.told_game, true) {
            drop(state);
            tell(Event::WaitsForGame { left });
        }
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let items = {
        let mut state = shared.lock();
        // Looking for the game takes a moment: things may have changed (the game is being
        // started from the manager, SteamCMD was turned on).
        if now < state.download_at
            || state.dll.as_deref() != Some(dll)
            || state.held
            || !state.queue.removals.is_empty()
            || state.queue.downloads.is_empty()
        {
            return;
        }
        state.session = Some(stop.clone());
        state.told_game = false;
        state.queue.downloads.clone()
    };
    let result = steam.download(dll, items.clone(), &stop, &|p| tell(Event::Progress(p)));

    let mut state = shared.lock();
    state.session = None;
    let interrupted = stop.load(Ordering::Relaxed);
    let (outcome, error) = match result {
        Ok(outcome) => (outcome, None),
        Err(e) => (DownloadOutcome::default(), Some(e)),
    };
    let progress = state.queue.apply(&items, &outcome);
    if progress {
        state.fruitless = 0;
    } else if !interrupted {
        state.fruitless += 1;
    }
    let next = Instant::now() + pause_after(state.fruitless);
    // An interruption has set a later time.
    state.download_at = state.download_at.max(next);
    shared.save(&state);
    let left = state.queue.downloads.len();
    let goes_on = left > 0 && state.fruitless < FRUITLESS_LIMIT;
    drop(state);
    // Nothing left because it was cleared. A session that got everything has ended well, also
    // when it was interrupted at that very moment.
    if left == 0 && interrupted && !progress {
        tell(Event::Cancelled);
        return;
    }
    tell(Event::Session {
        installed: outcome.installed.len(),
        refused: outcome.refused.len(),
        left,
        goes_on,
        error,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn removal(id: u64, accepted: bool) -> Removal {
        Removal {
            id,
            dir: PathBuf::from(format!("no_such_folder_{id}")),
            accepted,
        }
    }

    fn state_of(queue: Queue) -> State {
        let now = Instant::now();
        State {
            queue,
            dll: Some(PathBuf::from("steam_api64.dll")),
            download_at: now,
            fruitless: 0,
            session: None,
            told_game: false,
            told_removal: false,
            held: false,
            removed: 0,
            removal_moved: now,
            prompts: 0,
            work: None,
        }
    }

    /// A Steam that behaves like the real one on a bad day: a session takes 100 items, gets
    /// 60 of them, and every third one fails outright.
    #[derive(Default)]
    struct BadDay {
        sessions: std::cell::Cell<u32>,
        subscribed: std::cell::RefCell<std::collections::BTreeSet<u64>>,
        on_disk: std::cell::RefCell<std::collections::BTreeSet<u64>>,
        game: std::cell::Cell<bool>,
        prompts: std::cell::Cell<u32>,
        unsubscribed: std::cell::RefCell<Vec<u64>>,
        /// Steam writes something between any two looks.
        working: std::cell::Cell<bool>,
        mark: std::cell::Cell<u64>,
    }

    impl Steam for BadDay {
        fn game_runs(&self) -> bool {
            self.game.get()
        }

        fn download(
            &self,
            _: &Path,
            items: Vec<DownloadItem>,
            _: &AtomicBool,
            on_progress: &dyn Fn(SteamDownloadProgress),
        ) -> Result<DownloadOutcome, String> {
            let n = self.sessions.get() + 1;
            self.sessions.set(n);
            if n.is_multiple_of(3) {
                return Err("no answer".into());
            }
            on_progress(SteamDownloadProgress::default());
            let mut out = DownloadOutcome::default();
            let mut subscribed = self.subscribed.borrow_mut();
            let mut on_disk = self.on_disk.borrow_mut();
            for item in &items {
                if subscribed.contains(&item.id) {
                    out.accepted.push(item.id);
                } else if item.accepted {
                    out.dropped.push(item.id);
                } else if out.accepted.len() < 100 {
                    subscribed.insert(item.id);
                    out.accepted.push(item.id);
                }
            }
            for &id in &out.accepted {
                if on_disk.contains(&id) || out.installed.len() < 60 {
                    on_disk.insert(id);
                    out.installed.push(id);
                }
            }
            Ok(out)
        }

        fn unsubscribe(&self, _: &Path, ids: &[String]) -> Vec<u64> {
            let done: Vec<u64> = ids.iter().take(100).map(|id| id.parse().unwrap()).collect();
            self.unsubscribed.borrow_mut().extend(&done);
            done
        }

        fn prompt(&self, _: &Path) {
            self.prompts.set(self.prompts.get() + 1);
        }

        fn work(&self, _: &Path) -> SteamWork {
            if self.working.get() {
                self.mark.set(self.mark.get() + 1);
            }
            SteamWork {
                busy: self.working.get(),
                mark: self.mark.get(),
            }
        }
    }

    /// Steps of the thread until `done`, with every pause skipped.
    fn run(q: &SteamQueue, steam: &BadDay, done: impl Fn(&State) -> bool) -> Vec<Event> {
        let events = std::cell::RefCell::new(Vec::new());
        let mut now = Instant::now();
        for _ in 0..200 {
            {
                let state = q.shared.lock();
                if done(&state) {
                    break;
                }
                now += Duration::from_secs(600);
                // A step that would only wait is skipped: a test has no time for it.
                let waits = matches!(next_step(&state, now), Step::Wait | Step::Sleep);
                let removed = state.queue.removals.iter().any(|r| r.accepted && !r.on_disk());
                if waits && !removed {
                    break;
                }
            }
            work(&q.shared, steam, now, &|e| events.borrow_mut().push(e));
        }
        events.into_inner()
    }

    fn texts(ids: std::ops::RangeInclusive<u64>) -> Vec<String> {
        ids.map(|id| id.to_string()).collect()
    }

    #[test]
    fn a_collection_gets_there_whatever_steam_does() {
        let steam = BadDay::default();
        let q = SteamQueue::idle();
        q.set_dll(Some(Path::new("steam_api64.dll")));
        q.download(&texts(1..=524), false);
        let events = run(&q, &steam, |s| s.queue.downloads.is_empty());
        assert_eq!(steam.on_disk.borrow().len(), 524);
        assert!(!q.has_downloads());
        assert!(events.iter().any(|e| matches!(e, Event::Session { left: 0, .. })));
        let failed = |e: &Event| {
            matches!(
                e,
                Event::Session {
                    error: Some(_),
                    goes_on: true,
                    ..
                }
            )
        };
        assert!(events.iter().any(failed), "a failed session is followed by another");
    }

    #[test]
    fn a_running_game_is_waited_for() {
        let steam = BadDay::default();
        steam.game.set(true);
        let q = SteamQueue::idle();
        q.set_dll(Some(Path::new("steam_api64.dll")));
        q.download(&texts(1..=3), false);
        let events = run(&q, &steam, |s| s.told_game);
        assert_eq!(events, [Event::WaitsForGame { left: 3 }]);
        assert_eq!(steam.sessions.get(), 0);
        steam.game.set(false);
        run(&q, &steam, |s| s.queue.downloads.is_empty());
        assert_eq!(steam.on_disk.borrow().len(), 3);
    }

    #[test]
    fn what_the_user_unsubscribed_from_is_not_downloaded_again() {
        let steam = BadDay::default();
        let q = SteamQueue::idle();
        q.set_dll(Some(Path::new("steam_api64.dll")));
        q.download(&texts(1..=100), false);
        run(&q, &steam, |s| s.queue.downloads.len() == 40);
        // In Steam itself, between two sessions.
        steam.subscribed.borrow_mut().remove(&100);
        run(&q, &steam, |s| s.queue.downloads.is_empty());
        assert!(!steam.on_disk.borrow().contains(&100));
        // Until asked for again.
        q.download(&texts(100..=100), false);
        run(&q, &steam, |s| s.queue.downloads.is_empty());
        assert!(steam.on_disk.borrow().contains(&100));
    }

    #[test]
    fn a_removal_is_seen_through_before_a_download() {
        let steam = BadDay::default();
        let q = SteamQueue::idle();
        q.set_dll(Some(Path::new("steam_api64.dll")));
        // Steam has not answered about any of the 250 yet; their folders are gone already.
        q.removing((1..=250).map(|id| removal(id, false)).collect());
        q.download(&texts(250..=260), false);
        let events = run(&q, &steam, |s| {
            s.queue.downloads.is_empty() && s.queue.removals.is_empty()
        });
        // The count goes on from batch to batch.
        let counts: Vec<(usize, usize)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Removed { done, left } => Some((*done, *left)),
                _ => None,
            })
            .collect();
        assert_eq!(counts, [(100, 149), (200, 49), (249, 0)]);
        // 250 is in the other modpack: not unsubscribed from, but downloaded.
        assert_eq!(steam.unsubscribed.borrow().len(), 249);
        assert!(!steam.unsubscribed.borrow().contains(&250));
        assert_eq!(*steam.on_disk.borrow(), (250..=260).collect());
        let at = |f: &dyn Fn(&Event) -> bool| events.iter().position(f).unwrap();
        let removed = at(&|e| matches!(e, Event::Removed { .. }));
        assert!(removed < at(&|e| matches!(e, Event::Session { .. })));
    }

    /// 30.11.2026: mods were unsubscribed from during a download; Steam removed them and
    /// downloaded the rest in one long job, which the queue kept suspending.
    #[test]
    fn a_working_steam_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("rwmm_queue_busy_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("About")).unwrap();
        let steam = BadDay::default();
        steam.working.set(true);
        let q = SteamQueue::idle();
        q.set_dll(Some(Path::new("steam_api64.dll")));
        q.removing(vec![Removal {
            id: 1,
            dir: dir.clone(),
            accepted: true,
        }]);
        q.download(&texts(2..=3), false);
        let events = std::cell::RefCell::new(Vec::new());
        let step = |now| work(&q.shared, &steam, now, &|e| events.borrow_mut().push(e));
        let mut now = Instant::now();
        step(now);
        for _ in 0..50 {
            now += Duration::from_secs(600);
            step(now);
        }
        assert_eq!((steam.prompts.get(), steam.sessions.get()), (0, 0));
        // It stops writing, with the files still there: prompted, but not at once.
        steam.working.set(false);
        step(now + PATIENCE_IDLE / 2);
        assert_eq!(steam.prompts.get(), 0);
        step(now + PATIENCE_IDLE);
        assert_eq!(steam.prompts.get(), 1);
        assert_eq!(*events.borrow(), [Event::WaitsForRemoval { left: 2, taken: 0 }]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn steams_job_is_read_off_the_disk() {
        let root = std::env::temp_dir().join(format!("rwmm_steam_work_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let item = root.join("content").join("294100").join("1");
        std::fs::create_dir_all(&item).unwrap();
        let acf = |needs: &str| {
            let text =
                format!("\"AppWorkshop\"\n{{\n\t\"appid\"\t\t\"294100\"\n\t\"NeedsDownload\"\t\t\"{needs}\"\n}}\n");
            std::fs::write(root.join("appworkshop_294100.acf"), text).unwrap();
        };
        assert!(!steam_work(&item).busy);
        acf("0");
        assert!(!steam_work(&item).busy);
        acf("1");
        assert!(steam_work(&item).busy);
        acf("0");
        // A download under way, then one more file of it.
        let under_way = root.join("downloads").join("294100");
        std::fs::create_dir_all(&under_way).unwrap();
        let before = steam_work(&item);
        assert!(before.busy);
        assert_eq!(steam_work(&item), before);
        std::fs::write(under_way.join("a"), "x").unwrap();
        assert_ne!(steam_work(&item).mark, before.mark);
        // Not a Workshop folder of the game.
        assert_eq!(steam_work(Path::new("Mods/Some")), SteamWork::default());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_that_stay_are_prompted_for_and_then_told_about() {
        let dir = std::env::temp_dir().join(format!("rwmm_queue_stuck_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("About")).unwrap();
        let steam = BadDay::default();
        let q = SteamQueue::idle();
        q.set_dll(Some(Path::new("steam_api64.dll")));
        q.removing(vec![Removal {
            id: 1,
            dir: dir.clone(),
            accepted: true,
        }]);
        let events = run(&q, &steam, |s| s.queue.removals.is_empty());
        assert_eq!(events, [Event::NotRemoved(1)]);
        assert_eq!(steam.prompts.get(), REMOVAL_PROMPTS);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stopped_download_keeps_what_is_left() {
        let mut q = Queue::default();
        q.add_downloads(&(1..=524).collect::<Vec<_>>(), false);
        // 100 taken, 60 of them on disk; one is deleted from the Workshop.
        let outcome = DownloadOutcome {
            accepted: (1..=100).collect(),
            installed: (1..=60).collect(),
            refused: vec![524],
            dropped: vec![],
        };
        let sent = q.downloads.clone();
        assert!(q.apply(&sent, &outcome));
        assert_eq!(q.downloads.len(), 524 - 60 - 1);
        assert_eq!(q.downloads.iter().filter(|d| d.accepted).count(), 40);
        // The same again brings nothing new.
        let again = DownloadOutcome {
            accepted: (61..=100).collect(),
            ..Default::default()
        };
        assert!(!q.apply(&sent, &again));
        // The user unsubscribed from one in Steam: it's not downloaded again.
        let dropped = DownloadOutcome {
            dropped: vec![70],
            ..Default::default()
        };
        assert!(q.apply(&sent, &dropped));
        assert!(!q.downloads.iter().any(|d| d.id == 70));
    }

    #[test]
    fn the_users_last_word_wins() {
        let mut q = Queue::default();
        q.add_removals(vec![removal(2, true), removal(3, false)]);
        q.add_downloads(&[3, 1], true);
        assert_eq!(q.removals.iter().map(|r| r.id).collect::<Vec<_>>(), [2]);
        assert_eq!(q.downloads.len(), 2);
        assert!(q.downloads.iter().all(|d| d.force && !d.accepted));
    }

    /// Modpack A (1, 2, 3) is deleted, modpack B (3, 4) is downloaded: 3 is in both.
    #[test]
    fn another_modpack_with_the_same_mods_is_downloaded_in_full() {
        let ids = |q: &Queue| q.downloads.iter().map(|d| d.id).collect::<Vec<_>>();

        // A is gone or still being removed when B is asked for.
        let mut q = Queue::default();
        q.add_removals(vec![removal(1, true), removal(2, true), removal(3, true)]);
        q.add_downloads(&[3, 4], false);
        assert_eq!(ids(&q), [3, 4]);
        assert_eq!(q.removals.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2]);

        // B is asked for while the unsubscribe from A still runs; its end doesn't take 3 away.
        let mut q = Queue::default();
        q.add_downloads(&[3, 4], false);
        q.add_removals(vec![removal(1, true), removal(2, true), removal(3, true)]);
        assert_eq!(ids(&q), [3, 4]);
        assert_eq!(q.removals.len(), 2);

        // A was still downloading, and its session ends after B was asked for: that 3 was
        // dropped (or taken) then is no word on the new request.
        let mut q = Queue::default();
        q.add_downloads(&[1, 2, 3], false);
        let session_of_a = q.downloads.clone();
        q.downloads.clear();
        q.add_downloads(&[3, 4], false);
        let end_of_a = DownloadOutcome {
            accepted: vec![1, 2],
            dropped: vec![3],
            ..Default::default()
        };
        assert!(!q.apply(&session_of_a, &end_of_a));
        let end_of_a = DownloadOutcome {
            accepted: vec![1, 2, 3],
            ..Default::default()
        };
        assert!(!q.apply(&session_of_a, &end_of_a));
        assert_eq!(ids(&q), [3, 4]);
        assert!(q.downloads.iter().all(|d| !d.accepted));
    }

    #[test]
    fn removed_files_leave_the_queue() {
        let dir = std::env::temp_dir().join(format!("rwmm_queue_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("About")).unwrap();
        let still_there = Removal {
            id: 1,
            dir: dir.clone(),
            accepted: true,
        };
        let mut q = Queue::default();
        // 3 isn't unsubscribed yet, so a missing folder says nothing about it.
        q.add_removals(vec![still_there, removal(2, true), removal(3, false)]);
        assert_eq!(q.drop_removed(), 1);
        assert_eq!(q.removals.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 3]);
        std::fs::remove_dir_all(dir.join("About")).unwrap();
        assert_eq!(q.drop_removed(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removals_go_before_downloads() {
        let mut q = Queue::default();
        let now = Instant::now();
        assert_eq!(next_step(&state_of(q.clone()), now), Step::Sleep);
        q.add_downloads(&[1], false);
        assert_eq!(next_step(&state_of(q.clone()), Instant::now()), Step::Download);
        q.add_removals(vec![removal(2, true)]);
        let mut s = state_of(q.clone());
        assert_eq!(next_step(&s, Instant::now()), Step::Wait);
        assert_eq!(next_step(&s, s.removal_moved + PATIENCE_IDLE), Step::Prompt);
        // Steam has a job: it gets much longer before it's disturbed.
        s.work = Some(SteamWork { busy: true, mark: 1 });
        assert_eq!(next_step(&s, s.removal_moved + PATIENCE_IDLE), Step::Wait);
        assert_eq!(next_step(&s, s.removal_moved + PATIENCE_BUSY), Step::Prompt);
        s.work = None;
        s.queue.add_removals(vec![removal(3, false)]);
        assert_eq!(next_step(&s, Instant::now()), Step::Unsubscribe);
        // Mods are being deleted: nothing starts until what Steam has to remove is known.
        s.held = true;
        assert_eq!(next_step(&s, Instant::now()), Step::Wait);
        s.held = false;
        // SteamCMD in use: everything waits.
        s.dll = None;
        assert_eq!(next_step(&s, Instant::now()), Step::Wait);
    }

    #[test]
    fn a_download_that_goes_nowhere_is_tried_less_and_less_often() {
        assert_eq!(pause_after(0), NEXT_SESSION);
        let secs: Vec<u64> = (1..=6).map(|n| pause_after(n).as_secs()).collect();
        assert_eq!(secs, [30, 60, 120, 240, 300, 300]);
        let mut q = Queue::default();
        q.add_downloads(&[1], false);
        let mut s = state_of(q);
        s.fruitless = FRUITLESS_LIMIT;
        assert_eq!(next_step(&s, Instant::now()), Step::Sleep);
        // A removal doesn't depend on it.
        s.queue.add_removals(vec![removal(2, true)]);
        assert_eq!(next_step(&s, s.removal_moved + PATIENCE_IDLE), Step::Prompt);
    }

    /// T-2: the count of requests goes on after a restart.
    #[test]
    fn a_request_after_a_restart_is_a_new_one() {
        let path = std::env::temp_dir().join(format!("rwmm_queue_rounds_{}.json", std::process::id()));
        let mut q = Queue::default();
        q.add_downloads(&[1], false);
        q.add_downloads(&[2], false);
        q.save(&path);
        let mut q = Queue::load(&path);
        let _ = std::fs::remove_file(&path);
        let session = q.downloads.clone();
        // Asked for again while that session runs: what it dropped is no word on this.
        q.add_downloads(&[1, 2], false);
        assert!(q.downloads.iter().all(|d| d.round > 2));
        let end = DownloadOutcome {
            dropped: vec![1, 2],
            ..Default::default()
        };
        assert!(!q.apply(&session, &end));
        assert_eq!(q.downloads.len(), 2);
    }

    /// Something happens while the thread looks for the game, or during the session.
    struct Meanwhile<'a, F: Fn(&SteamQueue), G: Fn(&SteamQueue)> {
        q: &'a SteamQueue,
        looking: F,
        running: G,
        sessions: std::cell::Cell<u32>,
        outcome: DownloadOutcome,
    }

    impl<F: Fn(&SteamQueue), G: Fn(&SteamQueue)> Steam for Meanwhile<'_, F, G> {
        fn game_runs(&self) -> bool {
            (self.looking)(self.q);
            false
        }

        fn download(
            &self,
            _: &Path,
            _: Vec<DownloadItem>,
            _: &AtomicBool,
            _: &dyn Fn(SteamDownloadProgress),
        ) -> Result<DownloadOutcome, String> {
            self.sessions.set(self.sessions.get() + 1);
            (self.running)(self.q);
            Ok(self.outcome.clone())
        }

        fn unsubscribe(&self, _: &Path, _: &[String]) -> Vec<u64> {
            Vec::new()
        }

        fn prompt(&self, _: &Path) {}

        fn work(&self, _: &Path) -> SteamWork {
            SteamWork::default()
        }
    }

    fn one_session(
        looking: impl Fn(&SteamQueue),
        running: impl Fn(&SteamQueue),
        outcome: DownloadOutcome,
    ) -> (u32, Vec<Event>, SteamQueue) {
        let q = SteamQueue::idle();
        q.set_dll(Some(Path::new("steam_api64.dll")));
        q.download(&texts(1..=1), false);
        let events = std::cell::RefCell::new(Vec::new());
        let steam = Meanwhile {
            q: &q,
            looking,
            running,
            sessions: Default::default(),
            outcome,
        };
        step_or_recover(&q.shared, &steam, Instant::now(), &|e| events.borrow_mut().push(e));
        let sessions = steam.sessions.get();
        (sessions, events.into_inner(), q)
    }

    #[test]
    fn a_session_does_not_start_once_things_have_changed() {
        let nothing = |_: &SteamQueue| {};
        let none = DownloadOutcome::default;
        assert_eq!(one_session(nothing, nothing, none()).0, 1);
        assert_eq!(one_session(|q| q.interrupt_for_game(), nothing, none()).0, 0);
        assert_eq!(one_session(|q| q.set_dll(None), nothing, none()).0, 0);
        let other = |q: &SteamQueue| q.set_dll(Some(Path::new("other.dll")));
        assert_eq!(one_session(other, nothing, none()).0, 0);
        assert_eq!(one_session(|q| q.hold(true), nothing, none()).0, 0);
    }

    #[test]
    fn a_finished_session_is_told_from_a_cancelled_one() {
        let all = DownloadOutcome {
            accepted: vec![1],
            installed: vec![1],
            ..Default::default()
        };
        let (_, events, _) = one_session(|_| {}, |q| q.interrupt_for_game(), all);
        assert!(matches!(
            events[..],
            [Event::Session {
                installed: 1,
                left: 0,
                ..
            }]
        ));
        let (_, events, _) = one_session(|_| {}, |q| q.cancel_downloads(), Default::default());
        assert_eq!(events, [Event::Cancelled]);
    }

    #[test]
    fn a_panic_does_not_leave_a_session_running() {
        let breaks = |_: &SteamQueue| panic!("a session breaks down (expected in this test)");
        let (_, events, q) = one_session(|_| {}, breaks, Default::default());
        assert!(!q.downloading() && q.has_downloads());
        assert!(q.shared.lock().download_at > Instant::now());
        let told = matches!(
            events[..],
            [Event::Session {
                left: 1,
                goes_on: true,
                error: Some(_),
                ..
            }]
        );
        assert!(told, "{events:?}");
    }

    #[test]
    fn giving_up_on_one_removal_leaves_the_next_its_attempts() {
        let q = SteamQueue::idle();
        q.removing(vec![removal(1, false)]);
        let steam = Meanwhile {
            q: &q,
            looking: |_: &SteamQueue| {},
            running: |_: &SteamQueue| {},
            sessions: Default::default(),
            outcome: Default::default(),
        };
        for n in 1..=REMOVAL_PROMPTS {
            assert!(!q.shared.lock().queue.removals.is_empty(), "attempt {n}");
            unsubscribe_rest(&q.shared, &steam, Path::new("x.dll"), &texts(1..=1));
        }
        let state = q.shared.lock();
        assert!(state.queue.removals.is_empty());
        assert_eq!(state.prompts, 0);
    }

    #[test]
    fn the_queue_survives_a_restart() {
        let path = std::env::temp_dir().join(format!("rwmm_queue_{}.json", std::process::id()));
        let mut q = Queue::default();
        q.add_downloads(&[1, 2], true);
        q.add_removals(vec![removal(3, true)]);
        q.save(&path);
        let loaded = Queue::load(&path);
        assert_eq!((&loaded.downloads, &loaded.removals), (&q.downloads, &q.removals));
        // Nothing left to do: no file either.
        Queue::default().save(&path);
        assert!(!path.exists());
        assert_eq!(Queue::load(&path), Queue::default());
    }

    #[test]
    fn an_interruption_stops_the_session_and_keeps_the_queue() {
        let q = SteamQueue::idle();
        q.download(&["1".into(), "not a number".into(), "2".into()], false);
        let stop = Arc::new(AtomicBool::new(false));
        q.shared.lock().session = Some(stop.clone());
        q.interrupt_for_game();
        assert!(stop.load(Ordering::Relaxed));
        assert_eq!(q.download_ids().len(), 2);
        assert!(q.shared.lock().download_at > Instant::now());
        q.forget_downloads(&["1".into()]);
        assert_eq!(q.download_ids().len(), 1);
        q.cancel_downloads();
        assert!(!q.has_downloads());
    }
}
