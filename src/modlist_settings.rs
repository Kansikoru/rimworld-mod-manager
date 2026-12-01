//! Mod settings kept with a modpack: a copy of the game's `Config\Mod_*.xml` files (what
//! mods save from their settings windows), taken when the player asks for it and put back
//! when the modpack is enabled. Kept in `%LOCALAPPDATA%\RimWorldModManager\modlist_settings\<modpack>`.
//!
//! Putting a copy back only replaces the files the copy has; settings of other mods stay,
//! and every file that changes is copied to a backup folder first.

use std::path::{Path, PathBuf};

use crate::fs_util::{present, recover_stages, same_path, stage_root, Stage};
use crate::modlists::is_mod_config_name;

pub fn root() -> PathBuf {
    crate::game_install::manager_data_dir().join("modlist_settings")
}

/// Where replaced settings files go before a copy is put back.
pub fn backup_root() -> PathBuf {
    crate::game_install::manager_data_dir().join("mod_settings_backup")
}

/// A modpack's saved copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    pub files: usize,
    /// When the copy was taken (unix seconds).
    pub saved_at: Option<u64>,
}

/// What putting a copy back did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restored {
    /// Files that differed and were replaced (or were missing and were added).
    pub written: usize,
    /// Replaced files copied to the backup folder first.
    pub backed_up: usize,
}

fn dir_for(root: &Path, name: &str) -> Option<PathBuf> {
    crate::fs_util::storage_child(root, name)
}

fn stage(root: &Path, dest: &Path) -> std::io::Result<Stage> {
    let staging = stage_root(root);
    Stage::new(&staging, &staging, dest)
}

/// `Mod_*.xml` files of a folder, by name. A folder that can't be read is an error: taken for
/// an empty one, it would replace a good copy.
fn settings_files(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if is_mod_config_name(&name) && entry.file_type()?.is_file() {
            files.push((name, entry.path()));
        }
    }
    files.sort();
    Ok(files)
}

/// The modpack's copy, if it has one.
pub fn saved(root: &Path, name: &str) -> Option<Saved> {
    let dir = dir_for(root, name)?;
    if !dir.is_dir() {
        // The program may have been stopped while the copy was being replaced.
        recover_stages(&stage_root(root));
    }
    if !dir.is_dir() {
        return None;
    }
    let saved_at = std::fs::metadata(&dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    Some(Saved {
        files: settings_files(&dir).map_or(0, |files| files.len()),
        saved_at,
    })
}

/// Takes a new copy of the settings in `config_dir` (the old copy is replaced as a whole).
/// Returns how many files it has.
pub fn save(root: &Path, name: &str, config_dir: &Path) -> Result<usize, String> {
    let dir = dir_for(root, name).ok_or_else(|| format!("invalid modpack name: {name}"))?;
    replace(root, &dir, config_dir).map_err(|e| e.to_string())
}

/// `dir` becomes a copy of the settings in `from`; on an error it stays as it was.
fn replace(root: &Path, dir: &Path, from: &Path) -> std::io::Result<usize> {
    let files = settings_files(from)?;
    std::fs::create_dir_all(root)?;
    let stage = stage(root, dir)?;
    let fresh = stage.new_dir();
    std::fs::create_dir_all(&fresh)?;
    for (file, path) in &files {
        std::fs::copy(path, fresh.join(file))?;
    }
    stage.swap()?;
    stage.discard_old();
    Ok(files.len())
}

/// Puts the modpack's copy back into `config_dir`. A file that is already the same is left
/// alone; one that differs is copied to `backup_dir` first (and kept if that fails).
pub fn restore(root: &Path, name: &str, config_dir: &Path, backup_dir: &Path) -> Result<Restored, String> {
    let dir = dir_for(root, name).ok_or_else(|| format!("invalid modpack name: {name}"))?;
    let mut done = Restored::default();
    std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
    for (file, path) in settings_files(&dir).map_err(|e| e.to_string())? {
        let new = std::fs::read(&path).map_err(|e| e.to_string())?;
        let target = config_dir.join(&file);
        match std::fs::read(&target) {
            Ok(old) => {
                if old == new {
                    continue;
                }
                std::fs::create_dir_all(backup_dir).map_err(|e| e.to_string())?;
                crate::fs_util::write_atomic(&backup_dir.join(&file), &old).map_err(|e| e.to_string())?;
                done.backed_up += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        crate::fs_util::write_atomic(&target, &new).map_err(|e| e.to_string())?;
        done.written += 1;
    }
    Ok(done)
}

/// Forgets the modpack's copy.
pub fn remove(root: &Path, name: &str) {
    if let Some(dir) = dir_for(root, name) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The copy follows a renamed modpack.
pub fn rename(root: &Path, from: &str, to: &str) {
    if from == to {
        return;
    }
    let (Some(source), Some(target)) = (dir_for(root, from), dir_for(root, to)) else {
        return;
    };
    if !present(&target) {
        if present(&source) {
            let _ = std::fs::rename(source, target);
        }
        return;
    }
    if present(&source) && same_path(&source, &target) {
        // Only the letter case changes: through another name.
        if let Ok(stage) = stage(root, &source) {
            if stage.set_aside().is_ok() && std::fs::rename(stage.old_dir(), &target).is_err() {
                let _ = stage.put_back();
            }
        }
        return;
    }
    // A copy left by a modpack that is gone: the renamed one must not inherit it.
    let Ok(stage) = stage(root, &target) else { return };
    if stage.set_aside().is_err() {
        return;
    }
    if present(&source) && std::fs::rename(&source, &target).is_err() {
        let _ = stage.put_back();
    } else {
        stage.discard_old();
    }
}

/// A duplicated modpack gets the same copy.
pub fn copy(root: &Path, from: &str, to: &str) {
    let (Some(source), Some(target)) = (dir_for(root, from), dir_for(root, to)) else {
        return;
    };
    if source.is_dir() && !same_path(&source, &target) {
        let _ = replace(root, &target, &source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_set_settings_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_copy_is_taken_and_put_back_with_a_backup() {
        let dir = temp("roundtrip");
        let (root, config, backup) = (dir.join("kept"), dir.join("Config"), dir.join("backup"));
        std::fs::create_dir_all(&config).unwrap();
        let write = |file: &str, text: &str| std::fs::write(config.join(file), text).unwrap();
        let read = |file: &str| std::fs::read_to_string(config.join(file)).unwrap();
        write("Mod_1_A.xml", "a1");
        write("Mod_2_B.xml", "b1");
        write("ModsConfig.xml", "order");
        write("Prefs.xml", "prefs");

        assert_eq!(saved(&root, "Pack"), None);
        assert_eq!(save(&root, "Pack", &config), Ok(2));
        assert_eq!(saved(&root, "Pack").map(|s| s.files), Some(2));

        // The player changes one mod's settings and gets a new mod; the game's own files
        // change too.
        write("Mod_1_A.xml", "a2");
        write("Mod_3_C.xml", "c1");
        write("ModsConfig.xml", "other order");
        std::fs::remove_file(config.join("Mod_2_B.xml")).unwrap();

        let done = restore(&root, "Pack", &config, &backup).unwrap();
        assert_eq!(
            done,
            Restored {
                written: 2,
                backed_up: 1
            }
        );
        assert_eq!((read("Mod_1_A.xml"), read("Mod_2_B.xml")), ("a1".into(), "b1".into()));
        // What the copy doesn't have stays as it is.
        assert_eq!(
            (read("Mod_3_C.xml"), read("ModsConfig.xml"), read("Prefs.xml")),
            ("c1".into(), "other order".into(), "prefs".into())
        );
        assert_eq!(std::fs::read_to_string(backup.join("Mod_1_A.xml")).unwrap(), "a2");
        // A second time changes nothing.
        assert_eq!(restore(&root, "Pack", &config, &backup).unwrap(), Restored::default());

        // A new copy replaces the old one as a whole.
        std::fs::remove_file(config.join("Mod_2_B.xml")).unwrap();
        assert_eq!(save(&root, "Pack", &config), Ok(2));
        assert!(!root.join("Pack").join("Mod_2_B.xml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_copy_follows_the_modpack() {
        let dir = temp("follow");
        let (root, config) = (dir.join("kept"), dir.join("Config"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("Mod_1_A.xml"), "a").unwrap();
        save(&root, "Pack", &config).unwrap();

        copy(&root, "Pack", "Pack (copy)");
        rename(&root, "Pack", "Renamed");
        assert_eq!(saved(&root, "Pack"), None);
        assert_eq!(saved(&root, "Renamed").map(|s| s.files), Some(1));
        assert_eq!(saved(&root, "Pack (copy)").map(|s| s.files), Some(1));
        remove(&root, "Renamed");
        assert_eq!(saved(&root, "Renamed"), None);
        // A modpack without a copy has nothing to follow it.
        copy(&root, "Nothing", "Nothing (copy)");
        assert_eq!(saved(&root, "Nothing (copy)"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_config_folder_keeps_the_copy() {
        let dir = temp("unreadable");
        let (root, config) = (dir.join("kept"), dir.join("Config"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("Mod_1_A.xml"), "a").unwrap();
        save(&root, "Pack", &config).unwrap();
        std::fs::remove_dir_all(&config).unwrap();
        assert!(
            save(&root, "Pack", &config).is_err(),
            "no folder is not an empty folder"
        );
        std::fs::write(&config, "a file").unwrap();
        assert!(save(&root, "Pack", &config).is_err());
        assert_eq!(saved(&root, "Pack").map(|s| s.files), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_modpack_does_not_inherit_a_left_copy() {
        let dir = temp("orphan");
        let (root, config) = (dir.join("kept"), dir.join("Config"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("Mod_1_A.xml"), "a").unwrap();
        save(&root, "Gone", &config).unwrap();
        rename(&root, "NoCopy", "Gone");
        assert_eq!(saved(&root, "Gone"), None);

        save(&root, "Gone", &config).unwrap();
        std::fs::write(config.join("Mod_2_B.xml"), "b").unwrap();
        save(&root, "Pack", &config).unwrap();
        rename(&root, "Pack", "Gone");
        assert_eq!(saved(&root, "Gone").map(|s| s.files), Some(2));
        assert_eq!(saved(&root, "Pack"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn any_name_of_a_list_file_has_a_copy_of_its_own() {
        let dir = temp("names");
        let (root, config) = (dir.join("kept"), dir.join("Config"));
        std::fs::create_dir_all(&config).unwrap();
        assert_eq!(saved(&root, ".staging"), None);
        for name in [".staging", "Pack.", "CON", "Pack"] {
            save(&root, name, &config).unwrap();
        }
        std::fs::write(config.join("Mod_1_A.xml"), "a").unwrap();
        save(&root, "Pack.", &config).unwrap();
        assert_eq!(saved(&root, "Pack").map(|s| s.files), Some(0));
        remove(&root, ".staging");
        rename(&root, "Pack.", "New");
        assert_eq!(saved(&root, "New").map(|s| s.files), Some(1));
        assert!(saved(&root, "CON").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_name_case_only_rename_and_dot_new_do_not_destroy_settings() {
        let dir = temp("safe_rename");
        let (root, config) = (dir.join("kept"), dir.join("Config"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("Mod_1_A.xml"), "a").unwrap();
        save(&root, "Pack", &config).unwrap();
        save(&root, "Pack.new", &config).unwrap();

        // Saving "Pack" again must not touch "Pack.new".
        save(&root, "Pack", &config).unwrap();
        assert_eq!(saved(&root, "Pack.new").map(|s| s.files), Some(1));

        // Same-name rename must keep settings.
        rename(&root, "Pack", "Pack");
        assert_eq!(saved(&root, "Pack").map(|s| s.files), Some(1));

        // Case-only rename must keep settings on every OS.
        rename(&root, "Pack", "pack");
        assert_eq!(saved(&root, "pack").map(|s| s.files), Some(1));

        // Traversal names must be rejected and never delete parent dirs.
        assert!(save(&root, "..", &config).is_err());
        remove(&root, "..");
        remove(&root, ".");
        assert!(root.is_dir() && dir.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
