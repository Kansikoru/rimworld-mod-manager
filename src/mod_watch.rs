//! Notices mods that appear, change or go while the manager is open: downloaded or removed by
//! Steam, SteamCMD, the user, whoever.
//!
//! Two levels, so that the counters move with every mod and a download of hundreds doesn't
//! keep the computer busy. A thread lists the mod folders every couple of seconds (names and
//! the date of About.xml, nothing is read); the Workshop counters go by that list. The mods
//! themselves are read again only now and then (`rescan_due`).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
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

/// The size and the date of a file.
type Stamp = (u64, Option<SystemTime>);

/// The mods on disk: folder -> size and date of its About.xml. An update may leave that file
/// alone, so Steam's record of the installed versions is here too, with a number for them all.
pub type Snapshot = HashMap<PathBuf, Stamp>;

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
            let about = std::fs::metadata(crate::scanner::about_xml(&dir)?).ok()?;
            Some((dir, (about.len(), about.modified().ok())))
        })
        .collect()
}

/// The number for the versions in Steam's record. The file is read only when it is another one
/// than before: Steam writes other things into it as well, such as each start of the game.
fn versions(record: &Path, known: &mut HashMap<PathBuf, (Stamp, u64)>) -> u64 {
    let stamp = std::fs::metadata(record).map(|m| (m.len(), m.modified().ok())).ok();
    let before = known.get(record).copied();
    if let Some((_, number)) = before.filter(|(old, _)| Some(*old) == stamp) {
        return number;
    }
    // Being written right now: the next look reads it.
    let (Some(stamp), Ok(text)) = (stamp, std::fs::read_to_string(record)) else {
        return before.map_or(0, |(_, number)| number);
    };
    let of_item = |item: (&String, &u64)| {
        let mut hasher = DefaultHasher::new();
        item.hash(&mut hasher);
        hasher.finish()
    };
    let installed = crate::mod_updates::parse_acf_installed(&text);
    let number = installed.iter().map(of_item).fold(0, u64::wrapping_add);
    known.insert(record.to_path_buf(), (stamp, number));
    number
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
    /// Steam's records as last read.
    records: HashMap<PathBuf, (Stamp, u64)>,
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
    let (dirs, mut records) = {
        let seen = lock(seen);
        (seen.dirs.clone(), seen.records.clone())
    };
    if dirs.is_empty() {
        return false;
    }
    let mut now = look(&dirs);
    for record in dirs.iter().filter_map(|dir| crate::mod_updates::acf_path(dir)) {
        let number = versions(&record, &mut records);
        now.insert(record, (number, None));
    }
    let mut seen = lock(seen);
    // Other folders were set meanwhile.
    if seen.dirs != dirs {
        return false;
    }
    seen.records = records;
    if seen.mods.as_deref() == Some(&now) {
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
    fn an_update_that_leaves_about_xml_alone_is_noticed() {
        let root = std::env::temp_dir().join(format!("rwmm_watch_record_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("workshop/content/294100");
        add_mod(&mods, "7", "<a/>");
        let record = |last_run: u32, updated: u32| {
            let text = format!(
                r#""AppWorkshop" {{ "TimeLastAppRan" "{last_run}"
                    "WorkshopItemsInstalled" {{ "7" {{ "timeupdated" "{updated}" }} }} }}"#
            );
            std::fs::write(root.join("workshop/appworkshop_294100.acf"), text).unwrap();
        };
        record(1, 5);
        let watch = ModWatch::default();
        watch.set_dirs([Some(&mods), None]);
        assert!(step(&watch.seen) && !step(&watch.seen));
        record(22, 5);
        assert!(!step(&watch.seen), "the game was started, no mod has changed");
        record(22, 666);
        assert!(step(&watch.seen) && !step(&watch.seen));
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
