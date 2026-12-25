//! Settings → Backups: the copies the program makes before it changes something (the load
//! order, saves, mods' settings, its own settings), and putting them back.

use super::*;

use crate::mods_config::ConfigBackup;
use crate::saves::SaveBackup;

/// Mods' settings as they were before a modpack's took their place: one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModSettingsBackup {
    /// The folder, `2026-12-20_14-05-12`.
    pub name: String,
    /// Unix time, from the name.
    pub saved_at: u64,
    pub files: usize,
}

/// What is on the disk now, each kind newest first.
#[derive(Debug, Clone, Default)]
pub struct BackupList {
    pub orders: Vec<ConfigBackup>,
    pub saves: Vec<SaveBackup>,
    pub mod_settings: Vec<ModSettingsBackup>,
    /// When the program's own settings were copied before an import, if they were.
    pub app_settings: Option<u64>,
    /// Pictures moved away by the optimizer are kept.
    pub textures: bool,
}

#[derive(Default)]
pub struct BackupsState {
    pub list: BackupList,
    /// The frame the list was last shown in: after a break it is read again.
    shown_in: Option<u64>,
    restore_rx: Option<Receiver<Result<String, String>>>,
}

/// `2026-12-20_14-05-12`, the local time, as unix seconds.
fn folder_time(name: &str) -> Option<u64> {
    let at = chrono::NaiveDateTime::parse_from_str(name, "%Y-%m-%d_%H-%M-%S").ok()?;
    let at = at.and_local_timezone(chrono::Local).earliest()?;
    u64::try_from(at.timestamp()).ok()
}

/// The folders in `root`, newest first.
fn mod_settings_backups(root: &Path) -> Vec<ModSettingsBackup> {
    let mut list: Vec<ModSettingsBackup> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let saved_at = folder_time(&name)?;
            let files = std::fs::read_dir(e.path()).ok()?.flatten().count();
            (files > 0).then_some(ModSettingsBackup { name, saved_at, files })
        })
        .collect();
    list.sort_by(|a, b| b.name.cmp(&a.name));
    list
}

impl App {
    /// Reads the copies when the section is opened (it wasn't drawn in the frame before).
    pub fn ensure_backups_listed(&mut self, frame: u64) {
        let open = self.backups.shown_in.is_some_and(|last| frame <= last + 1);
        self.backups.shown_in = Some(frame);
        if !open {
            self.list_backups();
        }
    }

    fn list_backups(&mut self) {
        let data = crate::game_install::manager_data_dir();
        let app_settings = std::fs::metadata(data.join(crate::settings_backup::BEFORE_IMPORT))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        self.backups.list = BackupList {
            orders: crate::mods_config::list_backups(&crate::mods_config::backups_dir()),
            saves: self
                .saves_folder()
                .map(|dir| crate::saves::backups_by_time(&dir))
                .unwrap_or_default(),
            mod_settings: mod_settings_backups(&crate::modlist_settings::backup_root()),
            app_settings,
            textures: crate::optimizer::texture_backup_root().is_dir(),
        };
    }

    /// The copy becomes a save of its own, next to the one it was made of: a newer colony is
    /// never overwritten. In the background, saves are big.
    pub fn restore_save_copy(&mut self, backup: &SaveBackup) {
        if self.backups.restore_rx.is_some() {
            return;
        }
        let Some(dir) = self.saves_folder() else { return };
        let when = chrono::DateTime::from_timestamp(backup.saved_at as i64, 0)
            .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H-%M").to_string())
            .unwrap_or_default();
        let name = tr!("{} (бэкап {})", "{} (backup {})", "{} (备份 {})", backup.save, when);
        let path = backup.path.clone();
        self.backups.restore_rx = Some(
            self.spawn_task(move || crate::saves::restore_save_backup(&path, &dir, &name).map_err(|e| e.to_string())),
        );
    }

    pub fn restoring_save(&self) -> bool {
        self.backups.restore_rx.is_some()
    }

    pub(super) fn poll_save_restore(&mut self) {
        let Some(done) = take_finished(&mut self.backups.restore_rx) else {
            return;
        };
        self.status_message = match done.unwrap_or_else(|TaskLost| Err(task_lost())) {
            Ok(name) => {
                self.refresh_saves();
                tr!(
                    "Сейв восстановлен под именем «{}»",
                    "The save is back as \"{}\"",
                    "存档已恢复为“{}”",
                    crate::saves::shown_name(&name)
                )
            }
            Err(e) => tr!(
                "Не удалось восстановить сейв: {}",
                "Couldn't restore the save: {}",
                "无法恢复存档：{}",
                e
            ),
        };
    }

    /// Puts the settings of one folder back; what they replace is copied away first, so this
    /// can be undone the same way.
    pub fn restore_mod_settings(&mut self, name: &str) {
        let Some(config) = self.game_config_dir() else { return };
        let root = crate::modlist_settings::backup_root();
        let before = root.join(chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string());
        self.status_message = match crate::modlist_settings::restore(&root, name, &config, &before) {
            Ok(done) if done.written == 0 => tr!(
                "Настройки модов уже такие же, как в этом бэкапе",
                "The mods' settings are already the same as in this backup",
                "模组设置已与此备份相同"
            )
            .to_string(),
            Ok(done) => tr!(
                "Настройки модов восстановлены, файлов: {}. Прежние сохранены новым бэкапом",
                "Mods' settings restored, files: {}. The previous ones are kept as a new backup",
                "已恢复模组设置，文件数：{}。之前的设置已另存为新备份",
                done.written
            ),
            Err(e) => tr!(
                "Не удалось восстановить настройки модов: {}",
                "Couldn't restore the mods' settings: {}",
                "无法恢复模组设置：{}",
                e
            ),
        };
        self.list_backups();
    }

    /// The program's settings from before the last import.
    pub fn restore_app_settings(&mut self) {
        let copy = crate::game_install::manager_data_dir().join(crate::settings_backup::BEFORE_IMPORT);
        self.import_settings(&copy);
        self.list_backups();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_settings_folders_are_listed_newest_first() {
        let root = std::env::temp_dir().join(format!("rwmm_settings_folders_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (name, files) in [
            ("2026-12-01_10-00-00", 2),
            ("2026-12-20_14-05-12", 1),
            ("2026-12-19_00-00-00", 0),
            ("notes", 1),
        ] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            for i in 0..files {
                std::fs::write(root.join(name).join(format!("Mod_{i}.xml")), "x").unwrap();
            }
        }
        let list = mod_settings_backups(&root);
        let names: Vec<(&str, usize)> = list.iter().map(|b| (b.name.as_str(), b.files)).collect();
        assert_eq!(names, [("2026-12-20_14-05-12", 1), ("2026-12-01_10-00-00", 2)]);
        assert!(list[0].saved_at > list[1].saved_at);
        let _ = std::fs::remove_dir_all(&root);
        assert!(mod_settings_backups(&root).is_empty());
    }

    /// The three "Restore" buttons, on files of the test's own.
    #[test]
    fn every_kind_of_copy_comes_back_and_nothing_is_lost() {
        let dir = std::env::temp_dir().join(format!("rwmm_restore_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (config, saves) = (dir.join("Config"), dir.join("Saves"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(saves.join("Backups")).unwrap();
        let mut app = App::build(None);
        app.mods_config_path = Some(config.join("ModsConfig.xml"));

        std::fs::write(saves.join("Colony.rws"), "played on").unwrap();
        std::fs::write(saves.join("Backups/Colony.00000000001796674805-000.rws"), "older").unwrap();
        app.ensure_backups_listed(1);
        let [copy] = &app.backups.list.saves[..] else {
            panic!("one copy")
        };
        assert_eq!(
            (copy.save.as_str(), copy.saved_at, copy.size),
            ("Colony", 1796674805, 5)
        );
        let copy = copy.clone();
        app.restore_save_copy(&copy);
        while app.restoring_save() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.poll_save_restore();
        }
        let mut found: Vec<String> = std::fs::read_dir(&saves)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .collect();
        found.sort();
        assert_eq!(found, ["older", "played on"], "{}", app.status_message);

        let folder = crate::modlist_settings::backup_root().join("2001-02-03_04-05-06");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Mod_1_A.xml"), "before").unwrap();
        std::fs::write(config.join("Mod_1_A.xml"), "now").unwrap();
        app.restore_mod_settings("2001-02-03_04-05-06");
        let now = std::fs::read_to_string(config.join("Mod_1_A.xml")).unwrap();
        assert_eq!(now, "before", "{}", app.status_message);
        let kept = app.backups.list.mod_settings.iter().any(|b| {
            let file = crate::modlist_settings::backup_root().join(&b.name).join("Mod_1_A.xml");
            std::fs::read_to_string(file).is_ok_and(|text| text == "now")
        });
        assert!(kept, "the settings it replaced are a backup themselves");

        app.restore_backup(&ConfigBackup {
            path: PathBuf::new(),
            saved_at: 1796674805,
            mods: vec!["ludeon.rimworld".to_string(), "a.b".to_string()],
        });
        assert_eq!(app.active_mods, ["ludeon.rimworld", "a.b"]);
        assert!(
            !config.join("ModsConfig.xml").exists(),
            "written only by \"Save Order\""
        );
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_copies_are_read_again_after_a_break() {
        let mut app = App::build(None);
        app.ensure_backups_listed(10);
        // A mark no folder can give.
        app.backups.list.app_settings = Some(1);
        app.ensure_backups_listed(11);
        assert_eq!(app.backups.list.app_settings, Some(1), "still open");
        app.ensure_backups_listed(50);
        assert_ne!(app.backups.list.app_settings, Some(1), "opened again");

        app.backups.restore_rx = Some(channel().1);
        app.poll_save_restore();
        assert!(!app.restoring_save(), "a job that broke down doesn't block the buttons");
    }
}
