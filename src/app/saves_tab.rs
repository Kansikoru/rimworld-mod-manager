//! Saves tab (F7): the game's saves, their mods, renaming and deleting them.

use super::*;

/// State of the Saves tab: headers of the game's saves, read in the background.
pub struct SavesState {
    pub list: Vec<crate::saves::SaveInfo>,
    pub(super) rx: Option<Receiver<Vec<crate::saves::SaveInfo>>>,
    pub(super) loaded_at: Option<std::time::Instant>,
    pub selected: Option<String>,
    pub search: String,
    pub dialog: Option<SaveDialog>,
    /// RimSaves folders the user has opened or closed.
    pub folders: HashMap<String, bool>,
    /// RimSaves' picture of the open save.
    pub picture: Picture,
}

impl App {
    /// The saves' headers were read.
    pub(super) fn poll_saves(&mut self) {
        // Broken down: the list read before stays.
        if let Some(Ok(saves)) = take_finished(&mut self.saves.rx) {
            let newest = |app: &Self| app.newest_save().map(|s| (s.path.clone(), s.modified));
            let before = newest(self);
            self.saves.list = saves;
            if newest(self) != before {
                self.refresh_updated_mods();
            }
            if let Some(sel) = &self.saves.selected {
                if !self.saves.list.iter().any(|s| &s.name == sel) {
                    self.saves.selected = None;
                }
            }
            self.name_search_when_ready();
        }
    }

    /// The game's Saves folder (next to the Config folder with ModsConfig.xml). Before the
    /// game's first start there is no ModsConfig.xml yet, but Steam Cloud may already have put
    /// the saves into the game's data folder: that one then.
    pub fn saves_folder(&self) -> Option<PathBuf> {
        match self.mods_config_path.as_deref() {
            Some(config) => crate::saves::saves_dir(config),
            None => crate::game_install::user_data_dir().map(|dir| dir.join("Saves")),
        }
    }

    /// Reads the save headers in the background (the first read of big files can be slow).
    pub fn refresh_saves(&mut self) {
        if self.saves.rx.is_some() {
            return;
        }
        let Some(dir) = self.saves_folder() else { return };
        self.saves.loaded_at = Some(std::time::Instant::now());
        self.saves.rx = Some(self.spawn_task(move || crate::saves::list_saves(&dir)));
    }

    /// Reads the saves when the Saves tab is shown, and again every 30 s while it is
    /// open, so new saves and autosaves appear by themselves.
    pub fn ensure_saves_loaded(&mut self) {
        const REREAD: std::time::Duration = std::time::Duration::from_secs(30);
        if self.saves.loaded_at.is_none_or(|t| t.elapsed() > REREAD) {
            self.refresh_saves();
        }
    }

    pub fn saves_loading(&self) -> bool {
        self.saves.rx.is_some()
    }

    pub fn open_save(&self) -> Option<&crate::saves::SaveInfo> {
        let open = self.saves.selected.as_deref()?;
        self.saves.list.iter().find(|s| s.name == open)
    }

    /// A RimSaves folder shows its saves in the list: at first the one played last and the one
    /// of the open save.
    pub fn save_folder_open(&self, folder: Option<&str>) -> bool {
        let of = |save: Option<&crate::saves::SaveInfo>| {
            save.is_some_and(|s| crate::saves::split_folder(&s.name).0 == folder)
        };
        let chosen = self.saves.folders.get(folder.unwrap_or_default()).copied();
        chosen.unwrap_or_else(|| of(self.newest_save()) || of(self.open_save()))
    }

    /// The save's mods compared with the current load order.
    pub fn save_compare(&self, save: &crate::saves::SaveInfo) -> crate::saves::SaveCompare {
        crate::saves::compare(&save.ids, &self.active_mods, |id| self.find_mod(id).is_some())
    }

    /// The save's mods are the current load order. Asked for every row of the list in every
    /// frame, so without the whole comparison.
    pub fn save_is_current(&self, save: &crate::saves::SaveInfo) -> bool {
        let same = |(a, b): (&String, &String)| a.eq_ignore_ascii_case(b);
        save.ids.len() == self.active_mods.len() && save.ids.iter().zip(&self.active_mods).all(same)
    }

    /// The save was made on another major game version than the installed one.
    pub fn save_other_version(&self, save: &crate::saves::SaveInfo) -> bool {
        let installed = self
            .steam_paths
            .game_version
            .as_deref()
            .and_then(crate::game_install::major_minor);
        let saved = save.game_version.as_deref().and_then(crate::game_install::major_minor);
        matches!((installed, saved), (Some(a), Some(b)) if a != b)
    }

    /// "Enable as in the save": the save's mods in its order, as unsaved changes
    /// (ModsConfig.xml changes only on "Save Order"; mods not on disk are kept).
    pub fn load_save_mods(&mut self, name: &str) {
        let Some(save) = self.saves.list.iter().find(|s| s.name == name) else {
            return;
        };
        let mut ids = Vec::with_capacity(save.ids.len());
        for id in &save.ids {
            add_active_id(&mut ids, id);
        }
        self.skip_save_check = true;
        self.active_mods = ids;
        self.modpacks.current = None;
        self.validate_deps();
        let name = crate::saves::shown_name(name);
        self.status_message = fmt(self.i18n.get(TranslationKey::SavesLoaded), &[&name]);
    }

    /// Keeps the save's mod list as a modpack named after the save.
    pub fn save_to_modlist(&mut self, name: &str) {
        let t = self.i18n;
        let Some(dir) = self.modlists_folder() else {
            self.status_message = t.get(TranslationKey::SetsNoFolder).to_string();
            return;
        };
        let Some(save) = self.saves.list.iter().find(|s| s.name == name) else {
            return;
        };
        let entries: Vec<crate::modlists::ModListEntry> = save
            .ids
            .iter()
            .map(|id| {
                let m = self.find_mod(id);
                crate::modlists::ModListEntry {
                    id: id.to_lowercase(),
                    name: m
                        .map(|m| m.name.clone())
                        .or_else(|| save.name_of(id).map(str::to_string))
                        .unwrap_or_else(|| id.clone()),
                    steam_id: save
                        .steam_id(id)
                        .map(str::to_string)
                        .or_else(|| m.and_then(workshop_id_of)),
                }
            })
            .collect();
        let base = crate::modlists::check_name(crate::saves::split_folder(name).1)
            .unwrap_or_else(|_| t.get(TranslationKey::SetsImportedName).to_string());
        let set_name = crate::modlists::unique_name(&dir, &base);
        let version = save
            .game_version
            .clone()
            .unwrap_or_else(|| self.game_version_for_sets());
        match crate::modlists::write_rml(&crate::modlists::path_for(&dir, &set_name), &version, &entries) {
            Ok(()) => {
                self.refresh_modlists();
                self.modpacks.selected = Some(set_name.clone());
                self.status_message = fmt(t.get(TranslationKey::SavesToSetDone), &[&set_name]);
            }
            Err(e) => self.status_message = fmt(t.get(TranslationKey::SetsWriteError), &[&e.to_string()]),
        }
    }

    /// F7: renames a save file on disk. It stays in its RimSaves folder.
    pub fn rename_save(&mut self, from: &str, raw_name: &str) -> Result<(), String> {
        let name = crate::modlists::check_name(raw_name).map_err(|p| self.name_problem_text(p))?;
        let in_folder = from.strip_suffix(crate::saves::split_folder(from).1);
        let name = format!("{}{name}", in_folder.unwrap_or_default());
        if name == from {
            return Ok(());
        }
        let dir = self
            .saves_folder()
            .ok_or_else(|| self.i18n.get(TranslationKey::SavesNoFolder).to_string())?;
        let source = self
            .saves
            .list
            .iter()
            .find(|s| s.name == from)
            .map(|s| s.path.clone())
            .unwrap_or_else(|| crate::saves::path_for(&dir, from));
        let target = crate::saves::path_for(&dir, &name);
        if crate::fs_util::name_taken(&source, &target) {
            return Err(self.i18n.get(TranslationKey::SavesNameExists).to_string());
        }
        crate::saves::rename_save(&source, &target)
            .map_err(|e| fmt(self.i18n.get(TranslationKey::SavesWriteError), &[&e.to_string()]))?;
        if let Some(save) = self.saves.list.iter_mut().find(|s| s.name == from) {
            save.name = name.clone();
            save.path = target;
        }
        self.refresh_saves();
        if self.saves.selected.as_deref() == Some(from) {
            self.saves.selected = Some(name.clone());
        }
        let (from, to) = (crate::saves::shown_name(from), crate::saves::shown_name(&name));
        self.status_message = fmt(self.i18n.get(TranslationKey::SavesRenamed), &[&from, &to]);
        Ok(())
    }

    /// F7: moves a save file to the Recycle Bin, with what RimSaves keeps about it.
    pub fn delete_save(&mut self, name: &str) {
        let Some(path) = self
            .saves
            .list
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.path.clone())
            .or_else(|| self.saves_folder().map(|d| crate::saves::path_for(&d, name)))
        else {
            return;
        };
        match crate::cleaner::move_mod_dir_to_trash(&path) {
            Ok(()) => {
                for file in crate::saves::kept_by_rimsaves(&path) {
                    let _ = crate::cleaner::move_mod_dir_to_trash(&file);
                }
                self.saves.list.retain(|s| s.name != name);
                if self.saves.selected.as_deref() == Some(name) {
                    self.saves.selected = None;
                }
                let name = crate::saves::shown_name(name);
                self.status_message = fmt(self.i18n.get(TranslationKey::SavesDeleted), &[&name]);
            }
            Err(e) => {
                self.status_message = fmt(self.i18n.get(TranslationKey::SavesWriteError), &[&e]);
            }
        }
    }

    // ----- Mods the newest save needs (F9 of the plan, item 24) -----

    /// The save written last, once the saves are read (read in the background at start).
    pub fn newest_save(&self) -> Option<&crate::saves::SaveInfo> {
        self.saves.list.iter().find(|s| !crate::saves::in_trash(&s.name))
    }

    /// Mods of `before` that are off now and that the newest save is made with
    /// (Core stays on anyway): asks whether to turn them back on. Once the player has chosen to
    /// keep them off, not again until the order is saved.
    pub(super) fn warn_removed_from_save(&mut self, before: &[String]) {
        if self.pending_question.is_some() || self.keep_off_until_saved {
            return;
        }
        let Some(save) = self.newest_save() else { return };
        let off = turned_off_from_save(before, &self.active_mods, &save.ids);
        let names: Vec<String> = off
            .iter()
            .map(|id| {
                self.find_mod(id)
                    .map(|m| m.name.clone())
                    .or_else(|| save.name_of(id).map(str::to_string))
                    .unwrap_or_else(|| id.clone())
            })
            .collect();
        if !names.is_empty() {
            let (name, path) = (crate::saves::shown_name(&save.name), save.path.clone());
            self.pending_question = Some(PendingQuestion::RemovedFromSave { save: name, names });
            self.start_loss_count(path, off, before.to_vec());
        }
    }

    /// F7: window for renaming or deleting a save file.
    pub(super) fn render_save_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.saves.dialog.clone() else {
            return;
        };
        let t = self.i18n;
        let (title, button, style) = match &dialog {
            SaveDialog::Rename { .. } => (
                TranslationKey::SavesDialogRenameTitle,
                TranslationKey::SetsBtnRename,
                ButtonStyle::Primary,
            ),
            SaveDialog::Delete { .. } => (
                TranslationKey::SavesDialogDeleteTitle,
                TranslationKey::SetsBtnDelete,
                ButtonStyle::Danger,
            ),
        };
        let button = (t.get(button), style);
        let answer = windows::ask(ctx, "save", t.get(title), button, |ui| match &mut dialog {
            SaveDialog::Rename { name, error, .. } => {
                windows::field(ui, t.get(TranslationKey::SavesNameLabel), name, error.as_deref(), None)
            }
            SaveDialog::Delete { name } => {
                let name = crate::saves::shown_name(name);
                ui.add(egui::Label::new(fmt(t.get(TranslationKey::SavesDialogDeleteBody), &[&name])).wrap());
                false
            }
        });
        self.saves.dialog = match (answer, dialog) {
            (None, dialog) => Some(dialog),
            (Some(false), _) => None,
            (Some(true), SaveDialog::Rename { from, name, .. }) => {
                let error = self.rename_save(&from, &name).err();
                error.is_some().then_some(SaveDialog::Rename { from, name, error })
            }
            (Some(true), SaveDialog::Delete { name }) => {
                self.delete_save(&name);
                None
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;
    use crate::ui::view_saves::render_saves_view;

    fn a_save(name: &str, ids: &[&str]) -> crate::saves::SaveInfo {
        crate::saves::SaveInfo {
            name: name.into(),
            path: PathBuf::from(format!("Saves/{name}.rws")),
            size: 1024,
            modified: Some(0),
            game_version: Some("1.6.4871 rev591".into()),
            ids: ids.iter().map(|id| id.to_string()).collect(),
            names: ids.iter().map(|id| format!("Mod {id}")).collect(),
            steam_ids: [("removed".to_string(), "22".to_string())].into(),
            ..Default::default()
        }
    }

    /// Mods a, b and c are on disk, a and c are on; the saves are already read.
    fn app_with(saves: Vec<crate::saves::SaveInfo>) -> App {
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.steam_paths.game_version = Some("1.7.5041 rev1065".into());
        app.workshop_index = None;
        // Steam was asked and knows no such item, so nothing asks it now.
        app.ws_item_checked = ["22".to_string()].into();
        app.all_mods = ["a", "b", "c"]
            .map(|id| ModInfo {
                package_id: id.into(),
                name: format!("Mod {id}"),
                supported_versions: vec!["1.7".into()],
                ..Default::default()
            })
            .to_vec();
        app.rebuild_mod_index();
        app.active_mods = vec!["a".into(), "c".into()];
        app.saves.loaded_at = Some(std::time::Instant::now());
        app.saves.list = saves;
        app
    }

    #[test]
    fn a_click_opens_a_save_and_shows_how_its_mods_differ() {
        let mut app = app_with(vec![
            a_save("Newest", &["A", "c"]),
            a_save("Older", &["a", "b", "nowhere", "removed"]),
        ]);
        let mut screen = Screen::new(1600.0, 900.0, 1.5);
        screen.draw(|ui| render_saves_view(&mut app, ui));
        assert_eq!(app.saves.selected.as_deref(), Some("Newest"), "one is always open");
        let t = app.i18n;
        screen.text(t.get(TranslationKey::SavesMatches));

        let older = screen.text("Older").center();
        screen.click(older, |ui| render_saves_view(&mut app, ui));
        assert_eq!(app.saves.selected.as_deref(), Some("Older"));
        screen.text("−2");
        for tag in [
            t.get(TranslationKey::SavesTagDisabled),
            t.get(TranslationKey::ModsNotOnDisk),
            tr!("удалён из Workshop", "removed from the Workshop", "已从创意工坊移除"),
            t.get(TranslationKey::SavesTagExtra),
        ] {
            screen.text(tag);
        }
        // The save's own mods, then the enabled one it doesn't have; every row as tall as the
        // others, with a tag or without (else a long list shakes while it scrolls).
        let rows = ["Mod a", "Mod b", "Mod nowhere", "Mod removed", "Mod c"];
        let rows = rows.map(|name| screen.text(name).center().y);
        let step = rows[1] - rows[0];
        let even = rows.windows(2).all(|pair| (pair[1] - pair[0] - step).abs() < 0.5);
        assert!(step > 20.0 && even, "{rows:?}");
        assert_eq!(app.active_mods, ["a", "c"], "looking changes nothing");
    }

    #[test]
    fn rimsaves_folders_open_with_a_click_and_its_trash_comes_last() {
        // Newest first; the one deleted in the game was written last.
        let names = ["__Trash__#§#Default__Gone", "Tribe#§#Raid", "Base#§#Winter", "Loose"];
        let mut app = app_with(names.map(|name| a_save(name, &["a", "c"])).to_vec());
        app.saves.list[2].note = Some("Before the siege".into());
        let mut screen = Screen::new(1100.0, 700.0, 1.0);
        screen.draw(|ui| render_saves_view(&mut app, ui));
        assert_eq!(app.open_save().unwrap().name, "Tribe#§#Raid", "the colony played last");
        let trash = crate::saves::folder_title(Some(crate::saves::TRASH));
        let rows = ["Tribe", "Raid", "Base", crate::saves::folder_title(None), trash];
        let rows = rows.map(|name| screen.text(name).top());
        assert!(rows.is_sorted(), "{rows:?}");
        assert!(!screen.shows("Winter") && !screen.shows("Loose") && !screen.shows("Gone"));

        for (folder, save) in [("Base", "Winter"), (trash, "Gone")] {
            let at = screen.text(folder).center();
            screen.click(at, |ui| render_saves_view(&mut app, ui));
            assert!(screen.shows(save) && screen.shows("Raid"), "{folder}");
            screen.click(at, |ui| render_saves_view(&mut app, ui));
            assert!(!screen.shows(save), "{folder}");
        }
        // Found by the folder or by the note, in a closed folder too.
        for (query, save) in [("base", "Winter"), ("SIEGE", "Winter"), ("gone", "Gone")] {
            app.saves.search = query.into();
            screen.draw(|ui| render_saves_view(&mut app, ui));
            assert!(screen.shows(save) && !screen.shows("Tribe"), "{query}");
        }
    }

    #[test]
    fn a_renamed_save_stays_in_its_rimsaves_folder() {
        let root = std::env::temp_dir().join(format!("rwmm_rename_{}", std::process::id()));
        let dir = root.join("Saves");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Tribe#§#Raid.rws"), "save").unwrap();
        std::fs::write(dir.join("Tribe#§#Taken.rws"), "save").unwrap();
        let mut app = app_with(vec![a_save("Tribe#§#Raid", &["a"])]);
        app.mods_config_path = Some(root.join("Config/ModsConfig.xml"));
        app.saves.list[0].path = dir.join("Tribe#§#Raid.rws");
        app.saves.selected = Some("Tribe#§#Raid".into());
        assert!(app.rename_save("Tribe#§#Raid", "Taken").is_err());
        app.rename_save("Tribe#§#Raid", "Siege").unwrap();
        assert!(dir.join("Tribe#§#Siege.rws").is_file() && !dir.join("Tribe#§#Raid.rws").exists());
        assert_eq!(app.open_save().unwrap().name, "Tribe#§#Siege");
        assert!(app.status_message.contains("Tribe / Siege"), "{}", app.status_message);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_saves_page_fits_small_windows() {
        let mut app = app_with(vec![a_save(&"Long name ".repeat(12), &["a", "b", "nowhere"])]);
        for (width, text_scale) in [(576.0, 1.0), (576.0, 1.5), (800.0, 1.5), (1100.0, 1.5)] {
            let mut screen = Screen::new(width, 440.0, text_scale);
            screen.draw(|ui| render_saves_view(&mut app, ui));
            assert_eq!(screen.unreadable(), Vec::<String>::new(), "{width} {text_scale}");
        }
        app.saves.list.clear();
        app.saves.selected = None;
        let mut screen = Screen::new(576.0, 440.0, 1.5);
        screen.draw(|ui| render_saves_view(&mut app, ui));
        screen.text(app.i18n.get(TranslationKey::SavesHint));
    }

    #[test]
    fn a_save_is_current_when_nothing_differs() {
        let app = app_with(Vec::new());
        for ids in [
            &["a", "c"][..],
            &["A", "C"],
            &["c", "a"],
            &["a"],
            &["a", "b", "c"],
            &["a", "a"],
        ] {
            let save = a_save("S", ids);
            assert_eq!(app.save_is_current(&save), app.save_compare(&save).matches(), "{ids:?}");
        }
    }
}
