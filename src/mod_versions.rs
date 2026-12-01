//! Previous versions of mods (F9 of the plan, item 20): when the update check finds a mod
//! with a newer Workshop version, the installed copy is saved before Steam or SteamCMD
//! replaces it, so "Restore previous version" can bring it back after a broken update.
//!
//! One copy per mod (the version before the newest update) in
//! `%LOCALAPPDATA%\RimWorldModManager\mod_versions\<lowercase package ID>\`, with
//! `rmm_version.json` beside the files. Restoring puts the copy into the game's Mods folder
//! frozen (`freeze.rs`): the game loads it, and nothing updates it until it is unfrozen.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::fs_util::{present, recover_stages, stage_root, Stage};

/// The note file in a saved copy.
pub const META: &str = "rmm_version.json";

/// What a saved copy is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedVersion {
    pub package_id: String,
    pub name: String,
    #[serde(default)]
    pub workshop_id: Option<String>,
    /// Unix time the copy was saved.
    pub saved_at: u64,
    /// Newest file date of the copy (the same date means the same version).
    #[serde(default)]
    pub files_time: u64,
    /// Bytes on disk.
    #[serde(default)]
    pub size: u64,
    /// The folder with the copy (not stored: it is where the note lies).
    #[serde(skip)]
    pub dir: PathBuf,
}

/// One mod to save: package ID, name, Workshop ID, its folder now.
#[derive(Debug, Clone)]
pub struct SaveItem {
    pub package_id: String,
    pub name: String,
    pub workshop_id: Option<String>,
    pub dir: PathBuf,
}

pub fn versions_dir() -> PathBuf {
    crate::game_install::manager_data_dir().join("mod_versions")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Saved copies in `root`, by lowercase package ID. Folders without a readable note are skipped.
/// First finishes what a crash interrupted: a copy being saved, a mod being restored.
pub fn list(root: &Path) -> HashMap<String, SavedVersion> {
    recover_stages(&stage_root(root));
    let Ok(entries) = std::fs::read_dir(root) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let text = std::fs::read_to_string(dir.join(META)).ok()?;
            let mut v: SavedVersion = serde_json::from_str(&text).ok()?;
            v.dir = dir;
            Some((v.package_id.to_lowercase(), v))
        })
        .collect()
}

/// The folder inside `root` for a package ID, or `None` if the ID is nothing but dots and spaces.
fn folder_for(root: &Path, package_id: &str) -> Option<PathBuf> {
    let sanitized: String = package_id
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    crate::fs_util::storage_child(root, sanitized.trim())
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    crate::fs_util::copy_dir(from, to).map_err(std::io::Error::from)
}

/// Saves the copies (blocking — call from a background task). A mod whose saved copy
/// already has the same files is skipped; a different older copy is replaced.
/// Returns the saved ones and the errors (one line per mod).
pub fn save(root: &Path, items: &[SaveItem]) -> (Vec<SavedVersion>, Vec<String>) {
    let existing = list(root);
    let mut saved = Vec::new();
    let mut errors = Vec::new();
    for item in items {
        let files_time = crate::mod_updates::newest_file_time(&item.dir).unwrap_or(0);
        if existing
            .get(&item.package_id.to_lowercase())
            .is_some_and(|v| v.files_time == files_time && files_time > 0)
        {
            continue;
        }
        let Some(dest) = folder_for(root, &item.package_id) else {
            errors.push(format!("{}: invalid packageId '{}'", item.name, item.package_id));
            continue;
        };
        let version = SavedVersion {
            package_id: item.package_id.to_lowercase(),
            name: item.name.clone(),
            workshop_id: item.workshop_id.clone(),
            saved_at: now(),
            files_time,
            size: crate::app::folder_size(&item.dir),
            dir: dest.clone(),
        };
        let replace = || -> std::io::Result<()> {
            let staging = stage_root(root);
            let stage = Stage::new(&staging, &staging, &dest)?;
            copy_dir(&item.dir, &stage.new_dir())?;
            let json = serde_json::to_string_pretty(&version).map_err(std::io::Error::other)?;
            crate::fs_util::write_atomic(&stage.new_dir().join(META), json)?;
            std::fs::create_dir_all(root)?;
            stage.swap()?;
            stage.discard_old();
            Ok(())
        };
        match replace() {
            Ok(()) => saved.push(version),
            Err(e) => errors.push(format!("{}: {e}", item.name)),
        }
    }
    (saved, errors)
}

/// Puts a saved copy back (blocking): into a new frozen folder in `mods_dir` for a Steam
/// subscription (Steam keeps its own folder), or in place of `current_dir` for a mod that
/// lives in the Mods folder (`current_dir` goes to the Recycle Bin once the copy is in its
/// place; if anything fails, it is back).
/// Returns the folder the game loads now.
pub fn restore(
    version: &SavedVersion,
    current_dir: &Path,
    from_workshop: bool,
    mods_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    restore_with(version, current_dir, from_workshop, mods_dir, &|old| {
        crate::cleaner::move_mod_dir_to_trash(old)
    })
}

fn restore_with(
    version: &SavedVersion,
    current_dir: &Path,
    from_workshop: bool,
    mods_dir: Option<&Path>,
    trash: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let fail = |path: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let dest = if from_workshop {
        let mods_dir =
            mods_dir.ok_or_else(|| crate::i18n::text(crate::i18n::TranslationKey::FreezeNoModsDir).to_string())?;
        crate::freeze::free_dir(mods_dir, &version.name)
    } else {
        current_dir.to_path_buf()
    };
    let (Some(mods), Some(store)) = (dest.parent(), version.dir.parent()) else {
        return Err(fail(&dest, &"no parent directory"));
    };
    let stage = Stage::new(&stage_root(store), mods, &dest).map_err(|e| fail(&dest, &e))?;
    let fresh = stage.new_dir();
    copy_dir(&version.dir, &fresh).map_err(|e| fail(&version.dir, &e))?;
    let _ = std::fs::remove_file(fresh.join(META));
    crate::freeze::mark_frozen(&fresh, version.workshop_id.clone(), from_workshop)?;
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

/// Deletes one saved copy, or all of them (`None`).
pub fn delete(root: &Path, package_id: Option<&str>) -> std::io::Result<()> {
    match package_id {
        Some(id) => {
            let dir = folder_for(root, id).ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("invalid packageId '{id}'"))
            })?;
            if dir.exists() {
                std::fs::remove_dir_all(dir)?;
            }
            Ok(())
        }
        None if root.exists() => std::fs::remove_dir_all(root),
        None => Ok(()),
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

    fn mod_dir(dir: &Path, text: &str) {
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::write(dir.join("About").join("About.xml"), "<ModMetaData/>").unwrap();
        std::fs::write(dir.join("a.txt"), text).unwrap();
    }

    #[test]
    fn saved_once_per_version_and_restored_frozen() {
        let root = temp("save");
        let (store, workshop, mods) = (root.join("store"), root.join("workshop").join("123"), root.join("Mods"));
        std::fs::create_dir_all(&mods).unwrap();
        mod_dir(&workshop, "old");
        let item = SaveItem {
            package_id: "Author.Mod".into(),
            name: "My Mod".into(),
            workshop_id: Some("123".into()),
            dir: workshop.clone(),
        };

        let (saved, errors) = save(&store, std::slice::from_ref(&item));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(saved.len(), 1);
        let listed = list(&store);
        let v = &listed["author.mod"];
        assert_eq!((v.name.as_str(), v.workshop_id.as_deref()), ("My Mod", Some("123")));
        assert!(v.size > 0 && v.dir.join("a.txt").is_file());
        // The same files again: nothing new is saved.
        assert!(save(&store, std::slice::from_ref(&item)).0.is_empty());

        // Steam updates its folder; the old copy goes into Mods, frozen.
        std::fs::write(workshop.join("a.txt"), "new").unwrap();
        let dest = restore(v, &workshop, true, Some(&mods)).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("a.txt")).unwrap(), "old");
        assert!(crate::freeze::is_frozen(&dest) && !dest.join(META).exists());
        assert_eq!(
            std::fs::read_to_string(workshop.join("a.txt")).unwrap(),
            "new",
            "Steam's folder untouched"
        );
        assert!(
            restore(v, &workshop, true, None).is_err(),
            "no Mods folder to restore into"
        );

        delete(&store, Some("AUTHOR.MOD")).unwrap();
        assert!(list(&store).is_empty());
        delete(&store, None).unwrap();
        assert!(!store.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_local_restore_that_fails_leaves_the_mod() {
        let root = temp("restore_local");
        let (store, mods) = (root.join("store"), root.join("Mods"));
        let current = mods.join("Local");
        mod_dir(&current, "new");
        let saved_dir = store.join("a.b");
        mod_dir(&saved_dir, "old");
        let version = SavedVersion {
            package_id: "a.b".into(),
            name: "Local".into(),
            dir: saved_dir,
            ..Default::default()
        };
        let text = || std::fs::read_to_string(current.join("a.txt")).unwrap();
        let only_the_mod = || std::fs::read_dir(&mods).unwrap().count() == 1;

        let staged = std::cell::Cell::new(false);
        let no_bin = |_: &Path| {
            // By now the stage holds a whole mod; nothing but the mod itself may look like one.
            let like_mods = std::fs::read_dir(&mods).unwrap().flatten();
            let n = like_mods.filter(|e| e.path().join("About").exists()).count();
            staged.set(n == 1);
            Err("no bin".to_string())
        };
        assert!(restore_with(&version, &current, false, None, &no_bin).is_err());
        assert!(text() == "new" && only_the_mod() && staged.get());

        let bin = |old: &Path| std::fs::remove_dir_all(old).map_err(|e| e.to_string());
        assert_eq!(
            restore_with(&version, &current, false, None, &bin).as_ref(),
            Ok(&current)
        );
        assert!(text() == "old" && only_the_mod() && crate::freeze::is_frozen(&current));

        // A link that was removed before its files could not be binned: the copy stays.
        let link_gone = |old: &Path| {
            std::fs::remove_dir_all(old).unwrap();
            Err("target not binned".to_string())
        };
        assert!(restore_with(&version, &current, false, None, &link_gone).is_ok());
        assert!(text() == "old" && only_the_mod());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_save_keeps_the_saved_copy_and_odd_ids_are_saved() {
        let root = temp("save_fails");
        let (store, dir) = (root.join("store"), root.join("mod"));
        mod_dir(&dir, "v1");
        let item = |id: &str, dir: &Path| SaveItem {
            package_id: id.into(),
            name: id.into(),
            workshop_id: None,
            dir: dir.to_path_buf(),
        };
        let ids = ["aux.mod", ".staging", "con.something"];
        let (saved, errors) = save(&store, &ids.map(|id| item(id, &dir)));
        assert!(saved.len() == 3 && errors.is_empty(), "{errors:?}");

        let (saved, errors) = save(&store, &[item("aux.mod", &root.join("missing"))]);
        assert!(saved.is_empty() && errors.len() == 1);
        let listed = list(&store);
        assert!(ids.iter().all(|id| listed[*id].dir.join("a.txt").is_file()));
        assert_eq!(std::fs::read_dir(stage_root(&store)).unwrap().count(), 0);

        delete(&store, Some(".staging")).unwrap();
        assert_eq!(list(&store).len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_traversal_handles_dot_saving_and_keeps_local_on_restore_failure() {
        let root = temp("safety");
        let (store, mod_a, local_cur) = (root.join("store"), root.join("mod_a"), root.join("Mods").join("Local"));
        std::fs::create_dir_all(&store).unwrap();
        mod_dir(&mod_a, "v1");
        mod_dir(&local_cur, "working");

        // Traversal package IDs must be rejected and never delete `root`.
        let bad = SaveItem {
            package_id: "..".into(),
            name: "Bad".into(),
            workshop_id: None,
            dir: mod_a.clone(),
        };
        let (saved, errors) = save(&store, &[bad]);
        assert!(saved.is_empty() && !errors.is_empty());
        assert!(delete(&store, Some("..")).is_err());
        assert!(delete(&store, Some(".")).is_err());
        assert!(root.is_dir() && store.is_dir());

        // Package ID ending in `.saving` must not collide with temp staging dir.
        let dot_saving = SaveItem {
            package_id: "author.saving".into(),
            name: "Saving Mod".into(),
            workshop_id: None,
            dir: mod_a.clone(),
        };
        let (saved, errors) = save(&store, &[dot_saving]);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(saved.len(), 1);
        assert!(list(&store).contains_key("author.saving"));

        // Local restore with missing backup dir must fail WITHOUT trashing `local_cur`.
        let missing_ver = SavedVersion {
            package_id: "local.mod".into(),
            name: "Local".into(),
            dir: root.join("does_not_exist"),
            ..Default::default()
        };
        assert!(restore(&missing_ver, &local_cur, false, None).is_err());
        assert_eq!(
            std::fs::read_to_string(local_cur.join("a.txt")).unwrap(),
            "working",
            "current local mod must remain untouched when restore fails"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
