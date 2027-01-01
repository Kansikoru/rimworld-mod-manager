//! What was updated since the last save, and the way back to an older version. Steam updates the
//! mods by itself and says nothing; when the game breaks, these are the first to look at. It is
//! counted from the newest save, because then the game worked with them.

use super::*;
use crate::mod_content::{plain_id, plain_ids};
use crate::mod_updates::{updated_since, Records, UpdatedMod};
use crate::mod_versions::{History, Restore, Version};
use crate::saves::SaveInfo;

/// The newest save and what is another version since.
#[derive(Debug, Clone, PartialEq)]
pub struct SinceSave {
    pub save: String,
    pub time: u64,
    /// The game's version then and now, if it changed.
    pub game: Option<(String, String)>,
    /// The mods that were updated after it, the newest first.
    mods: Vec<UpdatedMod>,
}

#[derive(Default)]
pub struct UpdatedState {
    found: Option<SinceSave>,
    /// The versions that are installed, and all that were here.
    records: Records,
    history: History,
    pub(super) history_file: PathBuf,
    rx: Option<Receiver<(Records, History, Option<SinceSave>)>>,
    /// Something changed during the search: search again.
    again: bool,
    /// What the line told when it was closed; it is back for anything new.
    closed: Option<Vec<UpdatedMod>>,
    pub window: bool,
    /// RWMM_TAB=mods-updated: open the window once there is something in it (screenshots).
    pub(super) open_when_found: bool,
}

impl UpdatedState {
    /// The versions of a mod that were here before the installed one, the latest first.
    pub fn older_versions(&self, m: &ModInfo) -> Vec<&Version> {
        let versions = changelog_id_of(m).and_then(|item| self.history.get(&item));
        let installed = self.records.version(m);
        versions.map_or_else(Vec::new, |v| crate::mod_versions::before(v, installed))
    }

    /// Which of `older` the last save was made with, if the mod was updated after it.
    pub fn version_of_save<'a>(&self, m: &ModInfo, older: &[&'a Version]) -> Option<&'a Version> {
        let found = self.found.as_ref()?;
        found.mods.iter().find(|u| u.package_id == m.package_id)?;
        older.iter().find(|v| v.since <= found.time).copied()
    }
}

/// "1.7.5041 rev1065" -> "1.7.5041".
fn build_number(version: &str) -> &str {
    version.split_whitespace().next().unwrap_or(version)
}

impl App {
    /// Compares the mods with the newest save, in the background: it reads Steam's records and
    /// looks into the folders of some mods. After the mods or the saves were read again.
    pub(super) fn refresh_updated_mods(&mut self) {
        if self.updated.rx.is_some() {
            self.updated.again = true;
            return;
        }
        let save = self.newest_save().filter(|_| self.watch_mod_updates);
        let since = save.and_then(|save| self.nothing_since(save));
        let of_save = save.map(|save| plain_ids(&save.ids)).unwrap_or_default();
        // A frozen mod keeps its version.
        let mut mods = crate::scanner::one_copy_each(&self.all_mods, &self.active_mods);
        mods.retain(|m| !m.frozen);
        let workshop = self.steam_paths.workshop_path.clone();
        let steamcmd = self.steamcmd_dir();
        let programs = self.steam_paths.steam_path.iter().chain([&steamcmd]);
        let logs: Vec<PathBuf> = programs.map(|dir| dir.join("logs")).collect();
        let history_file = self.updated.history_file.clone();
        self.updated.rx = Some(self.spawn_task(move || {
            let records = Records::read(workshop.as_deref(), &steamcmd);
            let history = crate::mod_versions::refresh(&history_file, &logs, records.versions());
            let in_save = |m: &ModInfo| of_save.contains(&plain_id(&m.package_id));
            let since = since.map(|since| SinceSave {
                mods: updated_since(since.time, in_save, &mods, &records),
                ..since
            });
            (records, history, since)
        }));
    }

    fn nothing_since(&self, save: &SaveInfo) -> Option<SinceSave> {
        let now = self.steam_paths.game_version.as_deref().map(build_number);
        let then = save.game_version.as_deref().map(build_number);
        let game = then.zip(now).filter(|(then, now)| then != now);
        Some(SinceSave {
            save: crate::saves::shown_name(&save.name),
            time: save.modified?,
            game: game.map(|(then, now)| (then.to_string(), now.to_string())),
            mods: Vec::new(),
        })
    }

    pub(super) fn poll_updated_mods(&mut self) {
        let Some(result) = take_finished(&mut self.updated.rx) else {
            return;
        };
        if let Ok((records, history, found)) = result {
            self.updated.records = records;
            self.updated.history = history;
            self.updated.found = found;
            self.forget_downloaded_updates();
        }
        if std::mem::take(&mut self.updated.again) {
            self.refresh_updated_mods();
        }
        if self.updated.open_when_found && !self.updated_mods().is_empty() {
            self.updated.open_when_found = false;
            self.open_updated_window();
        }
    }

    /// Updates found by the last check that Steam has downloaded meanwhile aren't waiting any more.
    fn forget_downloaded_updates(&mut self) {
        let Some(report) = self.mod_updates.as_mut() else {
            return;
        };
        report.mods.retain(|id, update| {
            let m = self.mod_index.get(id).map(|&i| &self.all_mods[i]);
            m.and_then(|m| self.updated.records.version(m)).map(|v| v.since) < Some(update.remote_time)
        });
        if report.outdated_count() == 0 {
            self.filter_updates = false;
        }
    }

    /// The save it is counted from, and the game's version since then.
    pub fn updated_since_save(&self) -> Option<&SinceSave> {
        self.updated.found.as_ref()
    }

    /// The updated mods that are on now, the newest update first.
    pub fn updated_mods(&self) -> Vec<&UpdatedMod> {
        let Some(found) = self.updated.found.as_ref().filter(|f| !f.mods.is_empty()) else {
            return Vec::new();
        };
        let active = plain_ids(&self.active_mods);
        let on = |m: &&UpdatedMod| active.contains(&plain_id(&m.package_id));
        found.mods.iter().filter(on).collect()
    }

    /// The line on the Mods tab has something to tell that it hadn't told when it was closed.
    pub fn updated_line_shown(&self, mods: &[&UpdatedMod]) -> bool {
        let game = self.updated.found.as_ref().is_some_and(|f| f.game.is_some());
        match &self.updated.closed {
            Some(told) => mods.iter().any(|m| !told.contains(m)),
            None => game || !mods.is_empty(),
        }
    }

    pub fn close_updated_line(&mut self) {
        self.updated.closed = Some(self.updated_mods().into_iter().cloned().collect());
    }

    /// Opens the window: the list, and with a single mod in it the notes at once.
    pub fn open_updated_window(&mut self) {
        self.updated.window = true;
        if let [only] = self.updated_mods()[..] {
            let item = only.workshop_id.clone();
            self.toggle_updated_notes(&item);
        }
    }

    /// Opens the notes of a mod in the list, or closes them.
    pub fn toggle_updated_notes(&mut self, item: &str) {
        if self.updated_notes().is_some_and(|notes| notes.workshop_id == item) {
            self.changelog = None;
        } else {
            self.open_changelog(item);
            if let Some(notes) = self.changelog.as_mut() {
                notes.in_list = true;
            }
        }
    }

    pub fn close_updated_window(&mut self) {
        if self.updated_notes().is_some() {
            self.changelog = None;
        }
        self.updated.window = false;
    }

    /// The change notes that are open in the list.
    pub fn updated_notes(&self) -> Option<&ChangelogWindow> {
        self.changelog.as_ref().filter(|notes| notes.in_list)
    }

    /// An older version was picked in a menu: asks first. While SteamCMD is busy its window
    /// shows with what.
    pub fn ask_restore_version(&mut self, id: &str, version: Version) {
        if self.steamcmd_busy() {
            self.steamcmd.window = true;
        } else {
            self.pending_question = Some(PendingQuestion::RestoreVersion(id.to_string(), version));
        }
    }

    /// Brings the older version back: SteamCMD downloads it, in its own window, and it goes frozen
    /// into the Mods folder.
    pub(super) fn restore_version(&mut self, id: &str, version: Version) {
        let Some((m, item)) = self.find_mod(id).and_then(|m| Some((m, changelog_id_of(m)?))) else {
            return;
        };
        let restore = Restore {
            name: m.name.clone(),
            workshop_id: item.clone(),
            since: version.since,
            current_dir: m.dir_path.clone(),
            subscription: m.origin == crate::models::ModOrigin::Workshop,
            mods_dir: self.game_mods_dir(),
        };
        let since = crate::ui::components::local_date_time(version.since);
        let mut job = crate::steamcmd::Job::new(std::slice::from_ref(&item));
        job.items[0].title.clone_from(&restore.name);
        job.done_text = Some(tr!(
            "«{}»: вернулась версия, которая стояла с {}. Мод заморожен, обновления его не тронут",
            "\"{}\": the version you had since {} is back. The mod is frozen, updates leave it alone",
            "「{}」：已恢复自 {} 起使用的版本。模组已冻结，更新不会改动它",
            restore.name,
            since
        ));
        // Installed only for this: the Steam client goes on downloading the mods.
        if !crate::steamcmd::is_installed(&self.steamcmd_dir()) {
            self.steamcmd.enabled_set = true;
        }
        self.steamcmd.console = false;
        self.run_steamcmd(job, move |dir, kill, tx, repaint| {
            let put = |downloaded: &Path| restore.put(downloaded).map(|_| ());
            crate::steamcmd::run_version_job(dir, &item, &version.manifest, put, kill, tx, repaint)
        });
    }

    /// Searches for the broken mod among the updated ones, or opens the search that is under way.
    pub fn start_bisect_on_since_save(&mut self) {
        if self.bisect.session.is_some() {
            self.close_updated_window();
            return self.open_bisect();
        }
        let suspects = self.updated_mods().iter().map(|m| m.package_id.clone()).collect();
        self.close_updated_window();
        self.start_bisect_among(suspects);
    }

    /// The switch in Settings.
    pub fn set_watch_mod_updates(&mut self, on: bool) {
        self.watch_mod_updates = on;
        self.refresh_updated_mods();
        if on {
            self.look_for_mod_updates();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changelog::ChangeNote;
    use crate::mod_updates::{ModUpdate, UpdateReport};
    use crate::ui::test_screen::Screen;
    use crate::ui::view_updated::{render_updated_window, updated_line, versions_submenu};

    /// When the last save was made: later than the folders of these tests.
    const SAVED: u64 = 2_000_000_000;

    /// Steam's record: item -> when the version on disk was published, counted from the save.
    /// The items aren't numbers, so nobody asks Steam about their notes.
    fn record(root: &Path, items: &[(&str, i64)]) {
        let item = |(id, time): &(&str, i64)| {
            let published = SAVED.checked_add_signed(*time).unwrap();
            format!("\"{id}\" {{ \"timeupdated\" \"{published}\" \"manifest\" \"{id}{time}\" }}\n")
        };
        let items: String = items.iter().map(item).collect();
        let text = format!("\"AppWorkshop\" {{ \"WorkshopItemsInstalled\" {{ {items} }} }}");
        std::fs::write(root.join("workshop/appworkshop_294100.acf"), text).unwrap();
    }

    /// Mods "mod.<item>", all of them on and in the save.
    fn app_with(name: &str, items: &[(&str, i64)]) -> (App, PathBuf) {
        let root = std::env::temp_dir().join(format!("rwmm_updated_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let workshop = root.join("workshop/content/294100");
        std::fs::create_dir_all(&workshop).unwrap();
        record(&root, items);
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = SteamPaths::default();
        app.steam_paths.workshop_path = Some(workshop.clone());
        app.steam_paths.game_version = Some("1.7.5041 rev1065".into());
        let on_disk = |(id, _): &(&str, i64)| ModInfo {
            package_id: format!("Mod.{id}"),
            name: format!("Mod {id}"),
            steam_item_id: Some(id.to_string()),
            dir_path: workshop.join(id),
            ..Default::default()
        };
        app.all_mods = items.iter().map(on_disk).collect();
        app.rebuild_mod_index();
        app.active_mods = items.iter().map(|(id, _)| format!("mod.{id}")).collect();
        app.saves.loaded_at = Some(std::time::Instant::now());
        app.saves.list = vec![SaveInfo {
            name: "Colony".into(),
            path: root.join("Colony.rws"),
            size: 1,
            modified: Some(SAVED),
            game_version: Some("1.7.5041 rev1065".into()),
            ids: app.active_mods.clone(),
            names: Vec::new(),
            ..Default::default()
        }];
        (app, root)
    }

    fn look(app: &mut App) {
        app.refresh_updated_mods();
        let started = std::time::Instant::now();
        while app.updated.rx.is_some() {
            assert!(started.elapsed().as_secs() < 20);
            std::thread::sleep(std::time::Duration::from_millis(2));
            app.poll_updated_mods();
        }
    }

    fn updated(app: &App) -> Vec<&str> {
        app.updated_mods().iter().map(|m| m.workshop_id.as_str()).collect()
    }

    fn line_shown(app: &App) -> bool {
        app.updated_line_shown(&app.updated_mods())
    }

    #[test]
    fn what_was_updated_of_the_last_save_and_is_on() {
        let items = [("same", -9), ("a", 10), ("b", 20), ("off", 30), ("frozen", 40)];
        let (mut app, root) = app_with("list", &items);
        app.active_mods.retain(|id| id != "mod.off");
        app.all_mods[4].frozen = true;
        // The game writes a Workshop copy that has a local twin with "_steam".
        app.saves.list[0].ids = ["mod.same", "Mod.A_steam", "mod.b", "mod.off", "mod.frozen"]
            .map(String::from)
            .to_vec();
        assert!(!line_shown(&app));
        look(&mut app);
        assert_eq!(updated(&app), ["b", "a"]);
        assert_eq!(app.updated_since_save().unwrap().game, None);

        // Closed: only something new brings the line back.
        assert!(line_shown(&app));
        app.close_updated_line();
        assert!(!line_shown(&app));
        record(&root, &[("a", 10), ("b", 60)]);
        look(&mut app);
        assert!(line_shown(&app));

        // Played and saved since.
        app.saves.list[0].modified = Some(SAVED + 100);
        look(&mut app);
        assert!(updated(&app).is_empty() && !line_shown(&app));

        // The game alone has changed.
        app.saves.list[0].game_version = Some("1.6.4871 rev591".into());
        look(&mut app);
        let game = app.updated_since_save().unwrap().game.clone();
        assert_eq!(game, Some(("1.6.4871".into(), "1.7.5041".into())));
        app.updated.closed = None;
        assert!(line_shown(&app));

        app.watch_mod_updates = false;
        look(&mut app);
        assert!(app.updated_since_save().is_none() && !line_shown(&app));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn waiting(remote_time: u64) -> ModUpdate {
        ModUpdate {
            workshop_id: String::new(),
            outdated: true,
            estimated: false,
            newer_supports_game: false,
            remote_time,
        }
    }

    #[test]
    fn an_update_that_steam_has_brought_is_not_waiting() {
        let (mut app, root) = app_with("brought", &[("a", 10), ("b", 20)]);
        app.mod_updates = Some(UpdateReport {
            mods: [("mod.a", 10), ("mod.b", 99)]
                .map(|(id, time)| (id.to_string(), waiting(SAVED + time)))
                .into(),
            ..Default::default()
        });
        app.filter_updates = true;
        look(&mut app);
        assert!(app.mod_update("mod.a").is_none() && app.mod_update("mod.b").is_some() && app.filter_updates);
        record(&root, &[("a", 10), ("b", 99)]);
        look(&mut app);
        assert!(app.mod_update("mod.b").is_none() && !app.filter_updates);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_check_nobody_asked_for_tells_only_of_updates() {
        let mut app = App::build(None);
        app.rescan_rx = None;
        let mut said = |quiet: bool, answer: Result<UpdateReport, String>| {
            let (tx, rx) = channel();
            tx.send(answer).unwrap();
            app.mod_updates_rx = Some(rx);
            app.mod_updates_quiet = quiet;
            app.status_message = "as it was".into();
            app.poll_background_tasks();
            app.status_message.clone()
        };
        let none = UpdateReport {
            checked: 3,
            gone: [("a".to_string(), "1".to_string())].into(),
            ..Default::default()
        };
        assert_eq!(said(true, Ok(none.clone())), "as it was");
        assert_eq!(said(true, Err("offline".into())), "as it was");
        assert!(said(false, Err("offline".into())).contains("offline"));
        assert_ne!(said(false, Ok(none.clone())), "as it was");
        let mods = [("a".to_string(), waiting(5))].into();
        assert_ne!(said(true, Ok(UpdateReport { mods, ..none })), "as it was");

        // Asked for while it runs: the answer is told in full.
        let (_running, rx) = channel();
        app.mod_updates_rx = Some(rx);
        app.mod_updates_quiet = true;
        app.check_mod_updates();
        assert!(!app.mod_updates_quiet);
    }

    #[test]
    fn the_version_of_the_save_is_known_and_a_frozen_mod_has_its_versions() {
        let (mut app, root) = app_with("of_save", &[("a", -90), ("b", -90)]);
        app.updated.history_file = root.join("mod_versions.json");
        look(&mut app);
        record(&root, &[("a", -50), ("b", -50)]);
        look(&mut app);
        record(&root, &[("a", 10), ("b", -50)]);
        look(&mut app);
        let versions = |m: &ModInfo| {
            let older = app.updated.older_versions(m);
            let of_save = app.updated.version_of_save(m, &older);
            (older.len(), of_save.map(|v| v.since))
        };
        assert_eq!(versions(app.find_mod("mod.a").unwrap()), (2, Some(SAVED - 50)));
        // The installed one was here already.
        assert_eq!(versions(app.find_mod("mod.b").unwrap()), (1, None));

        // A copy in the Mods folder: only its mark knows the item.
        let copy = root.join("Mods/B (frozen)");
        std::fs::create_dir_all(&copy).unwrap();
        crate::freeze::mark_frozen(&copy, Some("b".into()), 1, true).unwrap();
        let frozen = ModInfo {
            frozen: true,
            dir_path: copy,
            ..Default::default()
        };
        assert_eq!(versions(&frozen), (2, None));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_window_shows_the_notes_and_the_way_back() {
        const HOUR: i64 = 3600;
        let (mut app, root) = app_with("window", &[("a", -5 * HOUR), ("b", -3 * HOUR)]);
        app.updated.history_file = root.join("mod_versions.json");
        look(&mut app);
        assert!(updated(&app).is_empty());
        for b in [HOUR, 2 * HOUR] {
            record(&root, &[("a", 10), ("b", b)]);
            look(&mut app);
        }
        let mut screen = Screen::new(640.0, 480.0, 1.5);
        screen.draw(|ui| updated_line(&mut app, ui));
        assert_eq!(screen.unreadable(), [""; 0]);
        let show = screen.text(tr!("Показать", "Show", "查看")).center();
        screen.click(show, |ui| updated_line(&mut app, ui));
        assert!(app.updated.window && app.updated_notes().is_none());
        // A list of one opens with its notes.
        app.active_mods.retain(|id| id == "mod.b");
        app.open_updated_window();
        assert_eq!(app.updated_notes().unwrap().workshop_id, "b");
        app.active_mods.push("mod.a".into());

        let note = |time: i64, text: &str| ChangeNote {
            time: SAVED.checked_add_signed(time).unwrap(),
            text: text.into(),
        };
        let notes = vec![
            note(2 * HOUR, "Fixed turrets"),
            note(HOUR, ""),
            note(-3 * HOUR, "Played with that one"),
        ];
        app.changelog_rx = None;
        app.changelog.as_mut().unwrap().notes = Some(Ok(notes));
        screen.draw(|ui| render_updated_window(&mut app, ui.ctx()));
        assert_eq!(screen.unreadable(), [""; 0]);
        assert!(screen.shows("Fixed turrets") && !screen.shows("Played with"));
        let empty = tr!(
            "Обновления без описания: {}",
            "Updates without a description: {}",
            "没有说明的更新：{}",
            1
        );
        assert!(screen.shows(&empty));

        // The versions that were here, the latest first; the save was made with the second one.
        let menu = screen
            .text(tr!("Вернуть версию", "Restore a version", "恢复版本"))
            .center();
        screen.click(menu, |ui| render_updated_window(&mut app, ui.ctx()));
        let date = |time: i64| crate::ui::components::local_date_time(SAVED.checked_add_signed(time).unwrap());
        let since = |time: i64| tr!("с {}", "since {}", "{} 起", date(time));
        // With what the author wrote first about that version.
        let of_save = String::from(" · Played with that one")
            + tr!(" · при последнем сейве", " · at the last save", " · 上次存档时");
        assert!(screen.text(&since(HOUR)).top() < screen.text(&(since(-3 * HOUR) + &of_save)).top());
        assert!(!screen.shows(&since(2 * HOUR)), "that one is installed");
        let version = screen.text(&since(-3 * HOUR)).center();
        screen.click(version, |ui| render_updated_window(&mut app, ui.ctx()));
        let of_save = Version {
            since: SAVED - 3 * 3600,
            manifest: format!("b{}", -3 * HOUR),
        };
        let question = PendingQuestion::RestoreVersion("Mod.b".into(), of_save);
        assert_eq!(app.pending_question, Some(question));
        // Escape is the answer to that question; without one it closes the window.
        let mut both = |ui: &mut egui::Ui| {
            render_updated_window(&mut app, ui.ctx());
            app.render_question(ui.ctx());
        };
        screen.draw(&mut both);
        screen.key(egui::Key::Escape, &mut both);
        assert!(app.updated.window && app.pending_question.is_none());
        screen.key(egui::Key::Escape, |ui| render_updated_window(&mut app, ui.ctx()));
        assert!(!app.updated.window && app.changelog.is_none());
        app.updated.window = true;
        screen.draw(|ui| render_updated_window(&mut app, ui.ctx()));

        // A row opens its notes and closes them.
        for open in [Some("a"), None] {
            let row = screen.text("Mod a").center();
            screen.click(row, |ui| render_updated_window(&mut app, ui.ctx()));
            assert_eq!(app.updated_notes().map(|n| n.workshop_id.as_str()), open);
            assert!(app.updated.window);
        }

        // The same from the mod's menu in the lists.
        let m = app.find_mod("mod.b").unwrap().clone();
        let mut picked = None;
        let mut menu = |ui: &mut egui::Ui| versions_submenu(&app.updated, ui, &m, &mut picked);
        let mut lists = Screen::new(640.0, 480.0, 1.5);
        lists.draw(&mut menu);
        for item in [tr!("Версии мода", "Versions of the mod", "模组版本"), &since(HOUR)] {
            let at = lists.text(item).center();
            lists.click(at, &mut menu);
        }
        let picked: Option<(String, Version)> = picked;
        assert_eq!(
            picked.map(|(id, v)| (id, v.manifest)),
            Some(("Mod.b".into(), "b3600".into()))
        );

        // And in "What changed": a button at each update that was here.
        app.open_changelog("b");
        app.changelog_rx = None;
        let notes = [note(HOUR, "Broke turrets"), note(-3 * HOUR, "Played with that one")];
        app.changelog.as_mut().unwrap().notes = Some(Ok(notes.to_vec()));
        let mut page = |ui: &mut egui::Ui| crate::ui::view_changelog::render_changelog_window(&mut app, ui.ctx());
        let mut updates = Screen::new(640.0, 900.0, 1.0);
        updates.draw(&mut page);
        let back = updates.text(tr!("Вернуть", "Restore", "恢复"));
        assert!(back.top() > updates.text(&date(HOUR)).top() && back.top() < updates.text(&date(-3 * HOUR)).top());
        updates.click(back.center(), &mut page);
        let hour_later = Version {
            since: SAVED + 3600,
            manifest: "b3600".into(),
        };
        let question = PendingQuestion::RestoreVersion("Mod.b".into(), hour_later);
        assert_eq!(app.pending_question.take(), Some(question));
        assert!(app.changelog.is_none());

        // The mod whose notes are open leaves the list: they don't come up in a window of their own.
        let row = screen.text("Mod a").center();
        screen.click(row, |ui| render_updated_window(&mut app, ui.ctx()));
        app.active_mods.retain(|id| id != "mod.a");
        let mut page = |ui: &mut egui::Ui| {
            render_updated_window(&mut app, ui.ctx());
            crate::ui::view_changelog::render_changelog_window(&mut app, ui.ctx());
        };
        screen.draw(&mut page);
        screen.draw(page);
        assert!(app.updated.window && !screen.shows("Mod a"));

        // Nothing is left to show.
        app.active_mods.clear();
        screen.draw(|ui| render_updated_window(&mut app, ui.ctx()));
        assert!(!app.updated.window);
        let _ = std::fs::remove_dir_all(&root);
    }
}
