//! Modpacks → "To a Steam collection": puts the mods of a modpack into a collection the player
//! has made on Steam, so a modpack can be shared by one link.

use super::*;
use crate::steam::{CollectionOutcome, SteamDownloadProgress, UgcItem};

/// Steam takes no more items into a collection.
pub const COLLECTION_LIMIT: usize = 1000;

#[derive(Default)]
pub struct CollectionExport {
    /// The modpack whose window is open.
    pub modpack: Option<String>,
    /// The player's collections, or why Steam didn't tell them.
    pub mine: Option<Result<Vec<UgcItem>, String>>,
    mine_rx: Option<Receiver<Result<Vec<UgcItem>, String>>>,
    pub chosen: Option<u64>,
    /// Takes out what the modpack doesn't have.
    pub remove_others: bool,
    rx: Option<Receiver<ExportMsg>>,
    stop: Arc<AtomicBool>,
    pub progress: Option<SteamDownloadProgress>,
    pub outcome: Option<Result<CollectionOutcome, String>>,
}

enum ExportMsg {
    Progress(SteamDownloadProgress),
    Done(Result<CollectionOutcome, String>),
}

/// What is to be done for the collection to have the modpack.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CollectionPlan {
    pub add: Vec<u64>,
    /// Already in it.
    pub there: usize,
    /// In it, but not in the modpack.
    pub others: Vec<u64>,
    /// Names of the mods that can't be in a collection: they aren't on the Workshop.
    pub local: Vec<String>,
}

impl App {
    pub fn open_collection_export(&mut self, modpack: &str) {
        self.collection_export = CollectionExport {
            modpack: Some(modpack.to_string()),
            ..Default::default()
        };
        self.ask_my_collections();
    }

    pub fn close_collection_export(&mut self) {
        self.stop_collection_export();
        self.collection_export.modpack = None;
    }

    /// Asks the Steam client for the player's collections.
    pub fn ask_my_collections(&mut self) {
        if self.collection_export.mine_rx.is_some() {
            return;
        }
        self.collection_export.mine = None;
        let Some(dll) = self.steam_paths.steam_dll_path.clone() else {
            let error = tr!(
                "{} не найден — проверьте папку игры в Настройках",
                "{} not found — check the game folder in Settings",
                "找不到 {} — 请在设置中检查游戏文件夹",
                crate::platform::STEAM_API_LIB
            );
            self.collection_export.mine = Some(Err(error));
            return;
        };
        self.collection_export.mine_rx = Some(self.spawn_task(move || crate::steam::my_collections(&dll)));
    }

    pub fn chosen_collection(&self) -> Option<&UgcItem> {
        let mine = self.collection_export.mine.as_ref()?.as_ref().ok()?;
        mine.iter().find(|c| Some(c.id) == self.collection_export.chosen)
    }

    /// The modpack of the window against the items of a collection.
    pub fn collection_plan(&self, collection: &UgcItem) -> CollectionPlan {
        let mut plan = CollectionPlan::default();
        let name = self.collection_export.modpack.as_deref();
        let Some(list) = self.modpacks.lists.iter().find(|l| Some(l.name.as_str()) == name) else {
            return plan;
        };
        let there: HashSet<u64> = collection.children.iter().copied().collect();
        // What Steam has just refused isn't offered again.
        let told = self.collection_export.outcome.as_ref().and_then(|o| o.as_ref().ok());
        let refused = |item: &u64| told.is_some_and(|o| o.refused.contains(item));
        let nested = |item: &u64| told.is_some_and(|o| o.nested.contains(item));
        let mut wanted = HashSet::new();
        for listed in list.mods() {
            let id = crate::mod_content::plain_id(listed.id);
            if id.starts_with("ludeon.rimworld") || id == crate::companion::PACKAGE_ID {
                continue;
            }
            let on_disk = self.find_mod(listed.id);
            let item = on_disk
                .and_then(workshop_id_of)
                .or_else(|| self.workshop_id_for(listed.id, listed.steam_id, listed.name))
                .filter(|item| !self.workshop_item_gone(item))
                .and_then(|item| item.parse::<u64>().ok());
            match item {
                Some(item) if !wanted.insert(item) => {}
                Some(item) if there.contains(&item) => plan.there += 1,
                Some(item) if refused(&item) => {}
                Some(item) => plan.add.push(item),
                None => plan.local.push(
                    on_disk
                        .map(|m| m.name.clone())
                        .or_else(|| listed.name.map(str::to_string))
                        .unwrap_or_else(|| listed.id.to_string()),
                ),
            }
        }
        let others = collection.children.iter().copied();
        plan.others = others.filter(|c| !wanted.contains(c) && !nested(c)).collect();
        plan
    }

    pub fn exporting_collection(&self) -> bool {
        self.collection_export.rx.is_some()
    }

    /// Changes the chosen collection on the player's Steam account.
    pub fn start_collection_export(&mut self) {
        let (Some(dll), Some(collection)) = (self.steam_paths.steam_dll_path.clone(), self.chosen_collection()) else {
            return;
        };
        if self.exporting_collection() || self.steam_busy() {
            return;
        }
        let id = collection.id;
        let mut plan = self.collection_plan(collection);
        if !self.collection_export.remove_others {
            plan.others.clear();
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.collection_export.stop = stop.clone();
        self.collection_export.outcome = None;
        self.collection_export.progress = Some(SteamDownloadProgress {
            total: plan.add.len() + plan.others.len(),
            ..Default::default()
        });
        let (tx, rx) = channel();
        self.collection_export.rx = Some(rx);
        let ctx = self.repaint_ctx.clone();
        std::thread::spawn(move || {
            let _repaint = repaint_on_drop(ctx.clone());
            let tx = tx;
            let told = |p| {
                let _ = tx.send(ExportMsg::Progress(p));
                if let Some(ctx) = &ctx {
                    ctx.request_repaint();
                }
            };
            let done = crate::steam::change_collection(&dll, id, plan.add, plan.others, &stop, told);
            let _ = tx.send(ExportMsg::Done(done));
        });
    }

    pub fn stop_collection_export(&mut self) {
        self.collection_export.stop.store(true, Ordering::Relaxed);
    }

    pub(super) fn poll_collection_export(&mut self) {
        if let Some(mine) = take_finished(&mut self.collection_export.mine_rx) {
            let mine = mine.unwrap_or_else(|TaskLost| Err(task_lost()));
            // With one there is nothing to choose.
            if let (Ok([only]), None) = (mine.as_deref(), self.collection_export.chosen) {
                self.collection_export.chosen = Some(only.id);
            }
            self.collection_export.mine = Some(mine);
        }
        let Some(rx) = &self.collection_export.rx else { return };
        let (messages, lost) = drain(rx);
        let mut done = lost.then(|| Err(task_lost()));
        for message in messages {
            match message {
                ExportMsg::Progress(p) => self.collection_export.progress = Some(p),
                ExportMsg::Done(result) => done = Some(result),
            }
        }
        if let Some(result) = done {
            self.collection_export.rx = None;
            self.collection_export.progress = None;
            if let Ok(outcome) = &result {
                self.keep_changed_collection(outcome);
            }
            self.collection_export.outcome = Some(result);
        }
    }

    /// What the collection has now, without asking Steam again: it needs a while to tell.
    fn keep_changed_collection(&mut self, outcome: &CollectionOutcome) {
        let chosen = self.collection_export.chosen;
        let Some(Ok(mine)) = &mut self.collection_export.mine else {
            return;
        };
        if let Some(collection) = mine.iter_mut().find(|c| Some(c.id) == chosen) {
            collection.children.retain(|c| !outcome.removed.contains(c));
            collection.children.extend(&outcome.added);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;
    use crate::ui::view_collection_export::render_collection_export;

    /// The modpack "Pack": Core, two mods of the Workshop (one of them twice), a local one.
    fn app_with(mine: Vec<UgcItem>) -> App {
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.workshop_index = None;
        app.ws_item_checked.clear();
        app.all_mods = vec![ModInfo {
            package_id: "c.local".into(),
            name: "Local mod".into(),
            ..Default::default()
        }];
        app.rebuild_mod_index();
        let ids = [
            "ludeon.rimworld",
            "c.one",
            "c.two",
            "c.two_steam",
            "c.local",
            "c.unknown",
        ];
        app.modpacks.lists = vec![crate::modlists::ModList {
            name: "Pack".into(),
            path: PathBuf::new(),
            game_version: None,
            ids: ids.map(String::from).to_vec(),
            names: ids.map(|id| format!("Name of {id}")).to_vec(),
            modified: None,
            steam_ids: [("c.one", "11"), ("c.two", "22"), ("c.two_steam", "22")]
                .map(|(id, item)| (id.to_string(), item.to_string()))
                .into(),
        }];
        app.collection_export.modpack = Some("Pack".into());
        app.collection_export.mine = Some(Ok(mine));
        app
    }

    fn collection(id: u64, title: &str, children: &[u64]) -> UgcItem {
        UgcItem {
            id,
            title: title.into(),
            is_collection: true,
            children: children.to_vec(),
            private: id == 1,
            ..Default::default()
        }
    }

    #[test]
    fn only_what_the_collection_lacks_is_added() {
        let app = app_with(Vec::new());
        let plan = app.collection_plan(&collection(1, "Mine", &[22, 99]));
        assert_eq!(plan.add, [11]);
        assert_eq!((plan.there, plan.others.as_slice()), (1, &[99][..]));
        assert_eq!(plan.local, ["Local mod", "Name of c.unknown"]);
        assert_eq!(
            app.collection_plan(&collection(1, "Mine", &[])).add,
            [11, 22],
            "in the load order"
        );

        let mut app = app;
        app.collection_export.outcome = Some(Ok(CollectionOutcome {
            refused: vec![11],
            nested: vec![99],
            ..Default::default()
        }));
        let plan = app.collection_plan(&collection(1, "Mine", &[22, 99]));
        assert!(plan.add.is_empty() && plan.others.is_empty(), "{plan:?}");
    }

    #[test]
    fn a_change_is_seen_without_asking_steam_again() {
        let mut app = app_with(vec![collection(1, "Mine", &[22, 99])]);
        app.collection_export.chosen = Some(1);
        let (tx, rx) = channel();
        app.collection_export.rx = Some(rx);
        let outcome = CollectionOutcome {
            added: vec![11],
            removed: vec![99],
            ..Default::default()
        };
        tx.send(ExportMsg::Progress(Default::default())).unwrap();
        tx.send(ExportMsg::Done(Ok(outcome))).unwrap();
        app.poll_collection_export();
        assert!(!app.exporting_collection());
        assert_eq!(app.chosen_collection().unwrap().children, [22, 11]);
        let plan = app.collection_plan(app.chosen_collection().unwrap());
        assert!(plan.add.is_empty() && plan.others.is_empty());

        // The thread broke down.
        let (tx, rx) = channel::<ExportMsg>();
        app.collection_export.rx = Some(rx);
        drop(tx);
        app.poll_collection_export();
        assert!(!app.exporting_collection() && app.collection_export.outcome.as_ref().unwrap().is_err());
    }

    #[test]
    fn a_collection_is_chosen_and_nothing_is_sent_before_the_button() {
        let mut app = app_with(vec![collection(1, "Mine", &[22, 99]), collection(2, "Other", &[])]);
        let mut screen = Screen::new(900.0, 700.0, 1.0);
        screen.draw(|ui| render_collection_export(&mut app, ui.ctx()));
        assert_eq!(app.collection_export.chosen, None);
        let at = screen.text("Mine").center();
        screen.click(at, |ui| render_collection_export(&mut app, ui.ctx()));
        assert_eq!(app.collection_export.chosen, Some(1));
        assert!(!app.exporting_collection() && !app.collection_export.remove_others);
        screen.text(tr!("Добавить моды: {}", "Add mods: {}", "添加模组：{}", 1).as_str());
        screen.key(egui::Key::Escape, |ui| render_collection_export(&mut app, ui.ctx()));
        assert_eq!(app.collection_export.modpack, None);
    }

    #[test]
    fn the_collection_window_fits_small_windows() {
        let long = "A long name of a collection ".repeat(4);
        let mine: Vec<UgcItem> = (1..9).map(|id| collection(id, &long, &[22, 99])).collect();
        let states: [Option<Result<Vec<UgcItem>, String>>; 4] = [
            None,
            Some(Ok(Vec::new())),
            Some(Ok(mine)),
            Some(Err("Steam is closed".into())),
        ];
        for (width, text_scale) in [(640.0, 1.0), (640.0, 1.5), (1280.0, 1.5)] {
            for state in &states {
                let mut app = app_with(Vec::new());
                app.collection_export.mine = state.clone();
                app.collection_export.chosen = Some(1);
                app.collection_export.outcome = Some(Ok(CollectionOutcome {
                    added: vec![11],
                    refused: vec![5],
                    ..Default::default()
                }));
                let mut screen = Screen::new(width, 480.0, text_scale);
                screen.draw(|ui| render_collection_export(&mut app, ui.ctx()));
                let shown = state.as_ref().map(|s| s.as_ref().map(Vec::len));
                assert_eq!(
                    screen.unreadable(),
                    Vec::<String>::new(),
                    "{width} {text_scale} {shown:?}"
                );
            }
        }
    }
}
