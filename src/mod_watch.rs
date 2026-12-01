//! Notices mods that appear, change or go while the manager is open: downloaded or removed by
//! Steam, SteamCMD, the user, whoever.
//!
//! Two levels, so that the counters move with every mod and a download of hundreds doesn't
//! keep the computer busy. A thread lists the mod folders every couple of seconds (names and
//! the date of About.xml, nothing is read); the Workshop counters go by that list. The mods
//! themselves are read again only now and then (`rescan_due`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

/// Between two looks at the folders.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// No change for this long: whatever was going on is over.
const QUIET: Duration = Duration::from_secs(3);
/// While mods keep coming or going, the list is read again this often...
const FLOW_EVERY: Duration = Duration::from_secs(10);
/// ...and never more than a tenth of the time is spent on it.
const SCAN_SHARE: u32 = 10;

/// The mods on disk: folder -> size and date of its About.xml.
pub type Snapshot = HashMap<PathBuf, (u64, Option<SystemTime>)>;

/// The mod folders in `dirs`. One without About.xml is not a mod (Steam leaves empty ones).
pub fn look(dirs: &[PathBuf]) -> Snapshot {
    let entries = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten();
    entries
        .filter_map(|entry| {
            let dir = entry.path();
            let about = std::fs::metadata(dir.join("About").join("About.xml")).ok()?;
            Some((dir, (about.len(), about.modified().ok())))
        })
        .collect()
}

/// Whether the mods are to be read again: something has changed since they were read last,
/// `changed` ago since the last change, `scanned` ago since they were read (which took `took`).
pub fn rescan_due(changed: Duration, scanned: Duration, took: Duration) -> bool {
    scanned >= took * SCAN_SHARE && (changed >= QUIET || scanned >= FLOW_EVERY)
}

#[derive(Default)]
struct Seen {
    dirs: Vec<PathBuf>,
    /// None: the folders haven't been looked at yet.
    mods: Option<Arc<Snapshot>>,
    changed_at: Option<Instant>,
}

/// The manager's handle on the thread.
#[derive(Default)]
pub struct ModWatch {
    seen: Arc<Mutex<Seen>>,
}

fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(|e| e.into_inner())
}

impl ModWatch {
    /// Starts the thread; `on_change` wakes the window up.
    pub fn start(on_change: impl Fn() + Send + 'static) -> Self {
        let watch = Self::default();
        let seen = Arc::downgrade(&watch.seen);
        std::thread::spawn(move || loop {
            match seen.upgrade() {
                Some(seen) => {
                    if step(&seen) {
                        on_change();
                    }
                }
                None => return,
            }
            std::thread::sleep(LOOK_EVERY);
        });
        watch
    }

    /// The folders to watch; other ones than before are looked at anew.
    pub fn set_dirs(&self, dirs: [Option<&Path>; 2]) {
        let same = |seen: &Seen| seen.dirs.iter().map(PathBuf::as_path).eq(dirs.into_iter().flatten());
        let mut seen = lock(&self.seen);
        if !same(&seen) {
            *seen = Seen {
                dirs: dirs.into_iter().flatten().map(Path::to_path_buf).collect(),
                ..Default::default()
            };
        }
    }

    /// The mods on disk as last seen, and how long ago that changed.
    pub fn seen(&self) -> Option<(Arc<Snapshot>, Duration)> {
        let seen = lock(&self.seen);
        let mods = seen.mods.clone()?;
        Some((mods, seen.changed_at.map_or(Duration::MAX, |at| at.elapsed())))
    }
}

/// One look at the folders; whether anything changed.
fn step(seen: &Mutex<Seen>) -> bool {
    let dirs = lock(seen).dirs.clone();
    if dirs.is_empty() {
        return false;
    }
    let now = look(&dirs);
    let mut seen = lock(seen);
    // Other folders were set meanwhile, or nothing is new.
    if seen.dirs != dirs || seen.mods.as_deref() == Some(&now) {
        return false;
    }
    seen.changed_at = Some(Instant::now());
    seen.mods = Some(Arc::new(now));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_mod(root: &Path, name: &str, about: &str) {
        let dir = root.join(name).join("About");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("About.xml"), about).unwrap();
    }

    #[test]
    fn mods_that_come_go_and_change_are_noticed() {
        let root = std::env::temp_dir().join(format!("rwmm_watch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        add_mod(&root, "1", "<a/>");
        // Left behind by Steam: not a mod.
        std::fs::create_dir_all(root.join("2")).unwrap();

        let watch = ModWatch::default();
        assert!(!step(&watch.seen), "no folders yet");
        watch.set_dirs([Some(&root), None]);
        assert!(watch.seen().is_none());
        assert!(step(&watch.seen));
        assert_eq!(watch.seen().unwrap().0.len(), 1);
        assert!(!step(&watch.seen));

        add_mod(&root, "3", "<a/>");
        assert!(step(&watch.seen));
        assert_eq!(watch.seen().unwrap().0.len(), 2);
        // An update of a mod.
        add_mod(&root, "1", "<longer/>");
        assert!(step(&watch.seen));
        std::fs::remove_dir_all(root.join("3")).unwrap();
        assert!(step(&watch.seen));
        assert_eq!(watch.seen().unwrap().0.len(), 1);

        // The same folders again change nothing, others start anew.
        watch.set_dirs([Some(&root), None]);
        assert!(watch.seen().is_some());
        watch.set_dirs([None, Some(Path::new("no_such_folder"))]);
        assert!(watch.seen().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_mods_are_read_again_after_a_pause_or_now_and_then() {
        let s = Duration::from_secs;
        let ms = Duration::from_millis;
        // One mod came, the last reading was long ago; then one more right after it.
        assert!(rescan_due(s(0), s(100), ms(300)));
        assert!(rescan_due(s(3), s(5), ms(300)));
        assert!(!rescan_due(s(1), s(5), ms(300)));
        // Mods keep coming.
        assert!(!rescan_due(s(1), s(9), ms(300)));
        assert!(rescan_due(s(1), s(10), ms(300)));
        // A slow disk: the pause grows with the time the reading takes.
        assert!(!rescan_due(s(1), s(10), s(4)));
        assert!(!rescan_due(s(30), s(39), s(4)));
        assert!(rescan_due(s(30), s(40), s(4)));
    }

    /// Live, read-only: `cargo test real_mod_folders -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_mod_folders() {
        let paths = crate::steam::detect_steam_paths();
        let dirs: Vec<PathBuf> = [paths.workshop_path.clone(), paths.local_mods_path.clone()]
            .into_iter()
            .flatten()
            .collect();
        for _ in 0..3 {
            let started = Instant::now();
            let mods = look(&dirs).len();
            let looked = started.elapsed();
            let started = Instant::now();
            let scanned = crate::scanner::scan_mods(
                paths.workshop_path.as_deref(),
                paths.local_mods_path.as_deref(),
                paths.game_data_path.as_deref(),
            );
            println!(
                "look: {mods} mods, {looked:?}; scan: {} mods, {:?}",
                scanned.len(),
                started.elapsed()
            );
        }
    }
}
