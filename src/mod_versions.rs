//! Older versions of Workshop mods. Steam keeps every version of a mod under a number of its own
//! (the manifest) and gives an old one to anybody who names it (`steamcmd::run_version_job`), so
//! nothing has to be copied before an update. Which versions were here: the installed ones are
//! in Steam's record, the earlier ones in its log, which goes back some weeks. What was seen is
//! kept in `mod_versions.json`.
//!
//! An older version goes into the game's Mods folder frozen (`freeze.rs`): the game loads it,
//! and nothing updates it until it is unfrozen.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::fs_util::{present, Stage};

/// So many versions of a mod are remembered.
const REMEMBERED: usize = 20;

/// A version of a mod that was on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    /// Since when (unix seconds): when Steam brought it, or already when it was published.
    pub since: u64,
    /// Steam's number for it.
    pub manifest: String,
}

/// Workshop item -> its versions, the oldest first.
pub type History = BTreeMap<String, Vec<Version>>;

pub fn history_path() -> PathBuf {
    crate::game_install::manager_data_dir().join("mod_versions.json")
}

/// Where a restore leaves its notes (`fs_util::Stage`), for a start after a crash.
pub fn journal_dir() -> PathBuf {
    crate::game_install::manager_data_dir().join("mod_versions.staging")
}

/// "[2026-12-22 21:49:44] [AppID 294100] Detected workshop change (latest from server) : changed
/// cached item 3025493377, new manifest 8713183880363925586"
static CHANGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\[([\d-]+ [\d:]+)\] \[AppID 294100\] .*changed cached item (\d+), new manifest (\d+)").unwrap()
});

/// The updates in Steam's log: the items and the versions that came. Its times are local ones.
fn read_log(text: &str) -> impl Iterator<Item = (String, Version)> + '_ {
    CHANGE_RE.captures_iter(text).filter_map(|c| {
        let at = chrono::NaiveDateTime::parse_from_str(&c[1], "%Y-%m-%d %H:%M:%S").ok()?;
        let at = at.and_local_timezone(chrono::Local).earliest()?;
        let version = Version {
            since: at.timestamp().try_into().ok()?,
            manifest: c[3].to_string(),
        };
        Some((c[2].to_string(), version))
    })
}

fn remember(history: &mut History, item: &str, version: Version) {
    let versions = history.entry(item.to_string()).or_default();
    match versions.iter_mut().find(|v| v.manifest == version.manifest) {
        Some(known) => known.since = known.since.min(version.since),
        None => versions.push(version),
    }
}

/// What is known by now: the file, the logs in these folders (Steam's and SteamCMD's), and the
/// versions that are installed. Anything new goes into the file.
pub fn refresh<'a>(
    file: &Path,
    logs: &[PathBuf],
    installed: impl Iterator<Item = (&'a String, &'a Version)>,
) -> History {
    let saved = std::fs::read_to_string(file).unwrap_or_default();
    let mut history: History = serde_json::from_str(&saved).unwrap_or_default();
    for log in logs {
        for name in ["workshop_log.previous.txt", "workshop_log.txt"] {
            let text = std::fs::read(log.join(name)).unwrap_or_default();
            for (item, version) in read_log(&String::from_utf8_lossy(&text)) {
                remember(&mut history, &item, version);
            }
        }
    }
    for (item, version) in installed {
        remember(&mut history, item, version.clone());
    }
    for versions in history.values_mut() {
        versions.sort_by_key(|v| v.since);
        versions.drain(..versions.len().saturating_sub(REMEMBERED));
    }
    if let Some(text) = serde_json::to_string(&history).ok().filter(|text| *text != saved) {
        let _ = crate::fs_util::write_atomic(file, text);
    }
    history
}

/// The versions before the installed one, the latest first; all of them when it isn't known.
pub fn before<'a>(versions: &'a [Version], installed: Option<&Version>) -> Vec<&'a Version> {
    let older = |v: &&Version| installed.is_none_or(|now| v.manifest != now.manifest && v.since <= now.since);
    versions.iter().rev().filter(older).collect()
}

/// An older version on its way into the game's Mods folder.
#[derive(Debug, Clone)]
pub struct Restore {
    pub name: String,
    pub workshop_id: String,
    /// Since when that version was here.
    pub since: u64,
    /// The folder the game loads now.
    pub current_dir: PathBuf,
    /// That is a Steam subscription: it stays, and the older version gets a folder of its own.
    pub subscription: bool,
    pub mods_dir: Option<PathBuf>,
}

impl Restore {
    /// Copies the version from the folder it was downloaded into (blocking). It takes the place of
    /// a mod that lives in the Mods folder: that one goes to the Recycle Bin once the copy is in
    /// its place, and is back if anything fails. Returns the folder the game loads now.
    pub fn put(&self, downloaded: &Path) -> Result<PathBuf, String> {
        self.put_with(downloaded, &journal_dir(), &|old| {
            crate::cleaner::move_mod_dir_to_trash(old)
        })
    }

    fn put_with(
        &self,
        downloaded: &Path,
        journal: &Path,
        trash: &dyn Fn(&Path) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        let fail = |path: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let dest = if self.subscription {
            let no_mods = || crate::i18n::text(crate::i18n::TranslationKey::FreezeNoModsDir).to_string();
            crate::freeze::free_dir(self.mods_dir.as_deref().ok_or_else(no_mods)?, &self.name)
        } else {
            self.current_dir.clone()
        };
        let Some(mods) = dest.parent() else {
            return Err(fail(&dest, &"no parent directory"));
        };
        // Unfreezing a copy brings the subscription back, also when it was made from another copy.
        let copy = self.subscription || crate::freeze::read(&self.current_dir).is_some_and(|f| f.copy);
        let stage = Stage::new(journal, mods, &dest).map_err(|e| fail(&dest, &e))?;
        let fresh = stage.new_dir();
        crate::fs_util::copy_dir(downloaded, &fresh).map_err(|e| e.to_string())?;
        crate::freeze::mark_frozen(&fresh, Some(self.workshop_id.clone()), self.since, copy)?;
        stage.swap().map_err(|e| fail(&dest, &e))?;

        let old = stage.old_dir();
        if present(&old) {
            if let Err(e) = trash(&old) {
                // A link that is gone from the Mods folder only left its files where they are.
                if present(&old) {
                    std::fs::rename(&dest, &fresh)
                        .and_then(|()| stage.put_back())
                        .map_err(|undo| fail(&old, &format!("{e}; {undo}")))?;
                    return Err(e);
                }
            }
        }
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_versions_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn version(since: u64, manifest: &str) -> Version {
        Version {
            since,
            manifest: manifest.into(),
        }
    }

    #[test]
    fn versions_come_from_the_log_the_record_and_the_file() {
        let root = temp("history");
        let (file, logs) = (root.join("mod_versions.json"), root.join("logs"));
        std::fs::create_dir_all(&logs).unwrap();
        let at = |text: &str| {
            let time = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap();
            let time = time.and_local_timezone(chrono::Local).earliest().unwrap();
            time.timestamp() as u64
        };
        let change = |time: &str, app: u32, item: &str, manifest: &str| {
            format!(
                "[{time}] [AppID {app}] Detected workshop change (latest from server) : changed cached item {item}, new manifest {manifest}\r\n"
            )
        };
        let old = change("2026-12-07 20:45:10", 294100, "7", "111");
        let log = [
            "[2026-12-22 12:00:00] [AppID 294100] Finished Workshop download job : No Error\r\n".to_string(),
            change("2026-12-22 12:48:24", 294100, "7", "222"),
            // Seen again after a new subscription: it was here before.
            change("2026-12-22 13:00:00", 294100, "7", "111"),
            // Another game.
            change("2026-12-22 14:00:00", 440, "7", "333"),
        ];
        std::fs::write(logs.join("workshop_log.previous.txt"), old).unwrap();
        std::fs::write(logs.join("workshop_log.txt"), log.concat()).unwrap();
        let installed: History = [("7".to_string(), vec![version(at("2026-12-22 12:30:00"), "222")])].into();
        let now = |history: &History| -> Vec<(String, Version)> {
            let one = |(item, v): (&String, &Vec<Version>)| (item.clone(), v[0].clone());
            history.iter().map(one).collect()
        };
        let installed = now(&installed);
        let read = |logs: &[PathBuf]| refresh(&file, logs, installed.iter().map(|(item, v)| (item, v)));

        let expected = [
            version(at("2026-12-07 20:45:10"), "111"),
            // Published before Steam brought it.
            version(at("2026-12-22 12:30:00"), "222"),
        ];
        assert_eq!(read(std::slice::from_ref(&logs))["7"], expected);
        // The log is gone, the file still knows.
        assert_eq!(read(&[])["7"], expected);
        // A file that makes no sense is written anew.
        std::fs::write(&file, "?").unwrap();
        assert_eq!(read(&[])["7"], expected[1..]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_what_was_before_the_installed_version_is_offered() {
        let versions: Vec<Version> = (1..=5).map(|n| version(n * 10, &n.to_string())).collect();
        let manifests = |installed: Option<&Version>| -> Vec<&str> {
            let before = before(&versions, installed);
            before.iter().map(|v| v.manifest.as_str()).collect()
        };
        assert_eq!(manifests(Some(&versions[3])), ["3", "2", "1"]);
        assert_eq!(manifests(Some(&versions[0])), [""; 0]);
        // A frozen copy without its subscription.
        assert_eq!(manifests(None), ["5", "4", "3", "2", "1"]);

        // Not more of them than anybody needs, and the latest ones.
        let root = temp("many");
        let file = root.join("mod_versions.json");
        let item = "7".to_string();
        for n in 1..=REMEMBERED as u64 + 5 {
            refresh(&file, &[], [(&item, &version(n, &n.to_string()))].into_iter());
        }
        let kept = &refresh(&file, &[], std::iter::empty())["7"];
        assert_eq!((kept.len(), kept[0].since), (REMEMBERED, 6));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn mod_dir(dir: &Path, text: &str) {
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::write(dir.join("About").join("About.xml"), "<ModMetaData/>").unwrap();
        std::fs::write(dir.join("a.txt"), text).unwrap();
    }

    fn bin(old: &Path) -> Result<(), String> {
        std::fs::remove_dir_all(old).map_err(|e| e.to_string())
    }

    #[test]
    fn a_subscription_stays_and_its_older_version_is_frozen_beside_it() {
        let root = temp("subscription");
        let (workshop, mods, downloaded) = (root.join("7"), root.join("Mods"), root.join("depot"));
        std::fs::create_dir_all(&mods).unwrap();
        mod_dir(&workshop, "new");
        mod_dir(&downloaded, "old");
        let mut restore = Restore {
            name: "My Mod".into(),
            workshop_id: "7".into(),
            since: 5,
            current_dir: workshop.clone(),
            subscription: true,
            mods_dir: None,
        };
        let journal = root.join("journal");
        let text = |dir: &Path| std::fs::read_to_string(dir.join("a.txt")).unwrap();
        assert!(restore.put_with(&downloaded, &journal, &bin).is_err(), "no Mods folder");
        restore.mods_dir = Some(mods.clone());
        let copy = restore.put_with(&downloaded, &journal, &bin).unwrap();
        assert_eq!((text(&copy).as_str(), text(&workshop).as_str()), ("old", "new"));
        let mark = crate::freeze::read(&copy).unwrap();
        assert_eq!(
            (mark.frozen_at, mark.copy, mark.workshop_id.as_deref()),
            (5, true, Some("7"))
        );

        // A still older one takes the place of that copy, and it is a copy as well.
        mod_dir(&downloaded, "older");
        restore.subscription = false;
        restore.current_dir = copy.clone();
        restore.since = 3;
        assert_eq!(restore.put_with(&downloaded, &journal, &bin).as_ref(), Ok(&copy));
        let mark = crate::freeze::read(&copy).unwrap();
        assert_eq!((text(&copy).as_str(), mark.frozen_at, mark.copy), ("older", 3, true));
        assert_eq!(std::fs::read_dir(&mods).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_restore_that_fails_leaves_the_mod() {
        let root = temp("restore_local");
        let (mods, downloaded) = (root.join("Mods"), root.join("depot"));
        let current = mods.join("Local");
        mod_dir(&current, "new");
        let restore = Restore {
            name: "Local".into(),
            workshop_id: "7".into(),
            since: 5,
            current_dir: current.clone(),
            subscription: false,
            mods_dir: Some(mods.clone()),
        };
        let journal = root.join("journal");
        let text = || std::fs::read_to_string(current.join("a.txt")).unwrap();
        let only_the_mod = || std::fs::read_dir(&mods).unwrap().count() == 1;
        assert!(restore.put_with(&downloaded, &journal, &bin).is_err(), "nothing there");
        assert!(text() == "new" && only_the_mod());

        mod_dir(&downloaded, "old");
        let staged = std::cell::Cell::new(false);
        let no_bin = |_: &Path| {
            // By now the stage holds a whole mod; nothing but the mod itself may look like one.
            let like_mods = std::fs::read_dir(&mods).unwrap().flatten();
            let n = like_mods.filter(|e| e.path().join("About").exists()).count();
            staged.set(n == 1);
            Err("no bin".to_string())
        };
        assert!(restore.put_with(&downloaded, &journal, &no_bin).is_err());
        assert!(text() == "new" && only_the_mod() && staged.get());

        assert_eq!(restore.put_with(&downloaded, &journal, &bin).as_ref(), Ok(&current));
        assert!(text() == "old" && only_the_mod());
        assert!(!crate::freeze::read(&current).unwrap().copy, "the only one there is");

        // A link that was removed before its files could not be binned: the copy stays.
        let link_gone = |old: &Path| {
            std::fs::remove_dir_all(old).unwrap();
            Err("target not binned".to_string())
        };
        assert!(restore.put_with(&downloaded, &journal, &link_gone).is_ok());
        assert!(text() == "old" && only_the_mod());
        let _ = std::fs::remove_dir_all(&root);
    }
}
