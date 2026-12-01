//! Deleting a modpack, or a downloaded collection, together with its mods: only those nobody
//! else needs. A window shows what goes, what stays and who keeps it.

use super::*;

/// What is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pack {
    /// A modpack, by name.
    Modpack(String),
    /// A downloaded collection, by its Workshop ID.
    Collection(String),
}

/// Something else that has mods of its own: they stay while it is ticked.
#[derive(Debug, Clone)]
struct Keeper {
    name: String,
    /// Lowercase package IDs.
    mods: HashSet<String>,
    /// Workshop IDs, also of the mods that aren't on disk.
    items: HashSet<String>,
    shared: usize,
    keep: bool,
}

/// What becomes of the pack's mods.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Plan {
    delete: HashSet<String>,
    /// In other modpacks.
    shared: usize,
    /// Not in any, but mods that stay depend on them.
    needed: usize,
}

/// The state of the window.
#[derive(Debug, Clone)]
pub struct PackDelete {
    pack: Pack,
    name: String,
    /// The pack's mods that can be deleted, lowercase.
    mods: HashSet<String>,
    items: HashSet<String>,
    /// The pack's mods that are no downloads: local folders are the user's own.
    local: usize,
    keepers: Vec<Keeper>,
    plan: Plan,
}

impl PackDelete {
    /// What is still being downloaded for this pack alone.
    fn unwanted_items(&self) -> Vec<String> {
        let wanted = |item: &String| self.keepers.iter().any(|k| k.keep && k.items.contains(item));
        self.items.iter().filter(|i| !wanted(i)).cloned().collect()
    }
}

/// Which of the pack's mods go: not those of `kept`, and not those the mods that stay depend
/// on (through any number of steps). `installed`: every mod with what it depends on.
fn plan(pack: &HashSet<String>, kept: &[&HashSet<String>], installed: &[(String, Vec<String>)]) -> Plan {
    let mut delete = pack.clone();
    delete.retain(|id| !kept.iter().any(|k| k.contains(id)));
    let shared = pack.len() - delete.len();
    let before = delete.len();
    loop {
        let needed: Vec<String> = installed
            .iter()
            .filter(|(id, _)| !delete.contains(id))
            .flat_map(|(_, deps)| deps)
            .filter(|dep| delete.contains(*dep))
            .cloned()
            .collect();
        if needed.is_empty() {
            break;
        }
        for id in needed {
            delete.remove(&id);
        }
    }
    Plan {
        shared,
        needed: before - delete.len(),
        delete,
    }
}

/// The collection is what the modpack was saved from, or the other way round: nine mods of
/// ten are the same.
fn same_mods(a: &HashSet<String>, b: &HashSet<String>) -> bool {
    let shared = a.intersection(b).count();
    shared * 10 >= a.len().max(b.len()) * 9 && shared > 0
}

/// Keep the currently active mods checked by default unless the deleted pack is the exact
/// same set of mods (or the exact same set of its downloaded mods). A small active list that
/// happens to be a subset of a large deleted pack must stay protected.
fn keep_active_by_default(active: &HashSet<String>, pack_all: &HashSet<String>, pack_mods: &HashSet<String>) -> bool {
    active != pack_all && active != pack_mods
}

impl App {
    /// The mod's package IDs by the Workshop IDs on disk (the set-aside copies too).
    fn packages_by_item(&self) -> HashMap<String, String> {
        let mut map: HashMap<String, String> = HashMap::new();
        for dup in &self.duplicate_mods {
            for (_, dir) in &dup.origins {
                let name = dir.file_name().and_then(|n| n.to_str());
                if let Some(id) = name.filter(|n| crate::modlists::is_workshop_id(n)) {
                    map.insert(id.to_string(), dup.package_id.to_lowercase());
                }
            }
        }
        for m in &self.all_mods {
            if let Some(id) = workshop_id_of(m) {
                map.insert(id, m.package_id.to_lowercase());
            }
        }
        map
    }

    /// A list's mods on disk (lowercase package IDs; Core and DLC left out).
    fn list_mods<'a>(&self, ids: impl Iterator<Item = &'a String>) -> HashSet<String> {
        ids.filter_map(|id| self.find_mod(id))
            .filter(|m| !self.is_official_mod(m))
            .map(|m| m.package_id.to_lowercase())
            .collect()
    }

    fn modlist_items(list: &crate::modlists::ModList) -> HashSet<String> {
        let named = list.ids.iter().filter_map(|id| id.strip_prefix("workshop."));
        list.steam_ids
            .values()
            .cloned()
            .chain(named.map(str::to_string))
            .collect()
    }

    /// Opens the window.
    pub fn request_pack_delete(&mut self, pack: Pack) {
        self.load_downloaded_collections();
        let by_item = self.packages_by_item();
        let collection_mods = |item: &crate::workshop_browse::WorkshopItem| -> HashSet<String> {
            let ids: Vec<String> = item.children.iter().filter_map(|c| by_item.get(c).cloned()).collect();
            self.list_mods(ids.iter())
        };

        let mut own = None;
        let mut keepers = Vec::new();
        for list in &self.modpacks.lists {
            let (mods, items) = (self.list_mods(list.ids.iter()), Self::modlist_items(list));
            if pack == Pack::Modpack(list.name.clone()) {
                own = Some((list.name.clone(), mods, items));
            } else {
                keepers.push((list.name.clone(), mods, items, true));
            }
        }
        for item in &self.workshop.downloaded {
            let (mods, items) = (collection_mods(item), item.children.iter().cloned().collect());
            if pack == Pack::Collection(item.id.clone()) {
                own = Some((item.title.clone(), mods, items));
            } else {
                let name = tr!(
                    "Скачанная коллекция «{}»",
                    "Downloaded collection \"{}\"",
                    "已下载的合集「{}」",
                    item.title
                );
                keepers.push((name, mods, items, false));
            }
        }
        let Some((name, all, items)) = own else { return };

        let downloaded = |id: &String| {
            self.find_mod(id)
                .is_some_and(|m| m.steam_item_id.is_some() || is_steamcmd_mod(m))
        };
        let (mods, local): (HashSet<String>, HashSet<String>) = all.iter().cloned().partition(downloaded);

        let mut keepers: Vec<Keeper> = keepers
            .into_iter()
            .map(|(name, theirs, their_items, is_modpack)| Keeper {
                // The collection this modpack was saved from would keep all of it: its record
                // stays in any case, to download it again.
                keep: is_modpack || !(same_mods(&theirs, &mods) || same_mods(&their_items, &items)),
                shared: theirs.intersection(&mods).count(),
                name,
                mods: theirs,
                items: their_items,
            })
            .collect();
        let active = self.list_mods(self.active_mods.iter());
        // A list that is loaded but not saved isn't what the game runs.
        let on_disk = self.list_mods(self.saved_active_mods.iter());
        if on_disk != active {
            keepers.push(Keeper {
                name: tr!(
                    "Моды в ModsConfig.xml",
                    "The mods in ModsConfig.xml",
                    "ModsConfig.xml 中的模组"
                )
                .to_string(),
                keep: true,
                shared: on_disk.intersection(&mods).count(),
                items: HashSet::new(),
                mods: on_disk,
            });
        }
        keepers.push(Keeper {
            name: tr!("Включённые сейчас моды", "The mods enabled now", "当前启用的模组").to_string(),
            keep: keep_active_by_default(&active, &all, &mods),
            shared: active.intersection(&mods).count(),
            items: HashSet::new(),
            mods: active,
        });
        // Mods in common may all be still downloading: those are only known by Workshop ID.
        keepers.retain(|k| k.shared > 0 || !k.items.is_disjoint(&items));

        let mut window = PackDelete {
            pack,
            name,
            mods,
            items,
            local: local.len(),
            keepers,
            plan: Plan::default(),
        };
        self.replan_pack_delete(&mut window);
        self.pack_delete = Some(window);
    }

    fn replan_pack_delete(&self, window: &mut PackDelete) {
        let installed: Vec<(String, Vec<String>)> = self
            .all_mods
            .iter()
            .map(|m| {
                let others = m.dependency_alternatives.values().flatten();
                let deps = m.dependencies.iter().chain(others).map(|d| d.to_lowercase());
                (m.package_id.to_lowercase(), deps.collect())
            })
            .collect();
        let kept: Vec<&HashSet<String>> = window.keepers.iter().filter(|k| k.keep).map(|k| &k.mods).collect();
        window.plan = plan(&window.mods, &kept, &installed);
    }

    pub(super) fn render_pack_delete(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.pack_delete.take() else {
            return;
        };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut confirm = false;
        let mut replan = false;
        let (width, max_height) = crate::ui::components::dialog_size(ctx, 520.0);
        let title = match window.pack {
            Pack::Modpack(_) => tr!(
                "Удалить сборку вместе с модами?",
                "Delete the modpack with its mods?",
                "删除模组列表及其模组？"
            ),
            Pack::Collection(_) => tr!(
                "Удалить коллекцию вместе с модами?",
                "Delete the collection with its mods?",
                "删除合集及其模组？"
            ),
        };
        egui::Window::new(title)
            .id(egui::Id::unique("pack_delete_window"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(width);
                let text = |ui: &mut egui::Ui, text: String, color| {
                    ui.add(egui::Label::new(egui::RichText::new(text).color(color)).wrap());
                };
                text(ui, window.name.clone(), THEME.text_primary);
                ui.add_space(4.0);
                let n = window.plan.delete.len();
                text(
                    ui,
                    tr!("Будет удалено модов: {}", "Mods to delete: {}", "将删除的模组：{}", n),
                    if n > 0 { THEME.accent_rose } else { THEME.text_muted },
                );
                for (count, line) in [
                    (
                        window.plan.shared,
                        tr!(
                            "Останутся, они есть не только здесь: {}",
                            "Stay, being in others too: {}",
                            "保留（其他列表也有）：{}",
                            window.plan.shared
                        ),
                    ),
                    (
                        window.plan.needed,
                        tr!(
                            "Останутся, от них зависят другие моды: {}",
                            "Stay, other mods depend on them: {}",
                            "保留（其他模组依赖它们）：{}",
                            window.plan.needed
                        ),
                    ),
                    (
                        window.local,
                        tr!(
                            "Останутся, это ваши локальные папки: {}",
                            "Stay, being your own local folders: {}",
                            "保留（您自己的本地文件夹）：{}",
                            window.local
                        ),
                    ),
                ] {
                    if count > 0 {
                        text(ui, line, THEME.text_secondary);
                    }
                }

                if !window.keepers.is_empty() {
                    ui.add_space(8.0);
                    text(
                        ui,
                        tr!(
                            "Не трогать моды, которые есть в:",
                            "Keep the mods that are in:",
                            "保留以下列表中的模组："
                        )
                        .to_string(),
                        THEME.text_primary,
                    );
                    // Only the two lists scroll: the buttons are always in sight.
                    egui::ScrollArea::vertical()
                        .id_salt("pack_delete_keepers")
                        .auto_shrink([false, true])
                        .max_height(max_height * 0.25)
                        .show(ui, |ui| {
                            for k in &mut window.keepers {
                                let label = tr!(
                                    "{} — общих модов: {}",
                                    "{} — mods in common: {}",
                                    "{} — 共有模组：{}",
                                    k.name,
                                    k.shared
                                );
                                replan |= ui.checkbox(&mut k.keep, label).changed();
                            }
                        });
                }

                if n > 0 {
                    ui.add_space(8.0);
                    let mut names: Vec<&str> = self
                        .all_mods
                        .iter()
                        .filter(|m| window.plan.delete.contains(&m.package_id.to_lowercase()))
                        .map(|m| m.name.as_str())
                        .collect();
                    names.sort_unstable_by_key(|n| n.to_lowercase());
                    let row = ui.text_style_height(&egui::TextStyle::Body);
                    egui::ScrollArea::vertical()
                        .id_salt("pack_delete_list")
                        .auto_shrink([false, true])
                        .max_height(max_height * 0.25)
                        .show_rows(ui, row, names.len(), |ui, rows| {
                            for name in &names[rows] {
                                ui.add(egui::Label::new(format!("• {name}")).truncate());
                            }
                        });
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let button = if n > 0 {
                        tr!(
                            "Удалить вместе с модами ({})",
                            "Delete with mods ({})",
                            "连同模组一起删除（{}）",
                            n
                        )
                    } else {
                        tr!("Убрать только из списка", "Remove from the list only", "仅从列表中移除").to_string()
                    };
                    let idle = self.delete_rx.is_none();
                    if crate::ui::components::button_if(
                        ui,
                        idle,
                        None,
                        &button,
                        crate::ui::components::ButtonStyle::Danger,
                    )
                    .clicked()
                    {
                        confirm = true;
                    }
                    if crate::ui::components::secondary_button(ui, self.i18n.get(TranslationKey::BtnCancel)).clicked() {
                        close = true;
                    }
                });
            });
        if confirm {
            self.delete_pack(window);
        } else if !close {
            if replan {
                self.replan_pack_delete(&mut window);
            }
            self.pack_delete = Some(window);
        }
    }

    fn delete_pack(&mut self, window: PackDelete) {
        let unwanted = window.unwanted_items();
        self.steam_queue.forget_downloads(&unwanted);

        let targets: Vec<&ModInfo> = self
            .all_mods
            .iter()
            .filter(|m| window.plan.delete.contains(&m.package_id.to_lowercase()))
            .collect();
        if targets.is_empty() {
            self.forget_pack(&window.pack);
            return;
        }
        // Copies of a mod that were set aside (two items of one package ID in the collection).
        let copies: Vec<ModInfo> = self
            .duplicate_mods
            .iter()
            .flat_map(|dup| dup.origins.iter().map(move |(_, dir)| (dup, dir)))
            .filter_map(|(dup, dir)| {
                let m = targets
                    .iter()
                    .find(|m| m.package_id.eq_ignore_ascii_case(&dup.package_id))?;
                let id = dir.file_name()?.to_str()?;
                let steam = dir.parent() == self.steam_paths.workshop_path.as_deref();
                (steam && *dir != m.dir_path && unwanted.iter().any(|u| u == id)).then(|| ModInfo {
                    dir_path: dir.clone(),
                    steam_item_id: Some(id.to_string()),
                    ..(*m).clone()
                })
            })
            .collect();
        // Steam removes the files of its own mods; SteamCMD's go to the Recycle Bin.
        let kind = if targets.iter().all(|m| m.steam_item_id.is_some()) {
            DeleteKind::Unsubscribe
        } else {
            DeleteKind::Mods
        };
        self.pending_delete = Some(PendingDelete {
            kind,
            ids: targets.iter().map(|m| m.package_id.clone()).collect(),
            names: targets.iter().map(|m| m.name.clone()).collect(),
            copies,
            pack: Some(window.pack),
        });
        self.confirm_pending_delete();
    }

    /// The modpack's file goes to the Recycle Bin, the collection leaves the list.
    pub(super) fn forget_pack(&mut self, pack: &Pack) {
        match pack {
            Pack::Modpack(name) => self.delete_modlist(name),
            Pack::Collection(id) => self.forget_downloaded_collection(id),
        }
    }
}

/// A mod SteamCMD downloaded (a link in the Mods folder to its files).
fn is_steamcmd_mod(m: &ModInfo) -> bool {
    std::fs::read_link(&m.dir_path)
        .is_ok_and(|target| crate::steamcmd::is_steamcmd_item(&crate::steamcmd::plain_path(&target)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    fn installed(mods: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        mods.iter()
            .map(|(id, deps)| (id.to_string(), deps.iter().map(|d| d.to_string()).collect()))
            .collect()
    }

    #[test]
    fn only_what_no_other_modpack_has_is_deleted() {
        let pack = set(&["a", "b", "c", "d"]);
        let other = set(&["b", "x"]);
        let third = set(&["c"]);
        let mods = installed(&[("a", &[]), ("b", &[]), ("c", &[]), ("d", &[]), ("x", &[])]);
        let p = plan(&pack, &[&other, &third], &mods);
        assert_eq!((p.delete, p.shared, p.needed), (set(&["a", "d"]), 2, 0));
        // A keeper that is unticked keeps nothing.
        let p = plan(&pack, &[&third], &mods);
        assert_eq!((p.delete, p.shared), (set(&["a", "b", "d"]), 1));
        // Two modpacks with the same mods: nothing goes.
        let p = plan(&pack, &[&pack], &mods);
        assert_eq!((p.delete.len(), p.shared), (0, 4));
    }

    #[test]
    fn what_the_mods_that_stay_depend_on_stays() {
        // x (of another modpack) needs the library, which needs harmony; a needs only b.
        let pack = set(&["harmony", "library", "a", "b"]);
        let other = set(&["x"]);
        let mods = installed(&[
            ("harmony", &[]),
            ("library", &["harmony"]),
            ("a", &["b", "harmony"]),
            ("b", &[]),
            ("x", &["library"]),
        ]);
        let p = plan(&pack, &[&other], &mods);
        assert_eq!((p.delete, p.shared, p.needed), (set(&["a", "b"]), 0, 2));
        // Nothing else on disk needs them: everything goes.
        let p = plan(&pack, &[], &mods[..4]);
        assert_eq!((p.delete.len(), p.needed), (4, 0));
    }

    #[test]
    fn a_collection_and_the_modpack_saved_from_it_are_the_same() {
        let many: HashSet<String> = (0..100).map(|i| i.to_string()).collect();
        let nearly: HashSet<String> = (0..95).map(|i| i.to_string()).collect();
        let half: HashSet<String> = (0..50).map(|i| i.to_string()).collect();
        assert!(same_mods(&many, &nearly) && same_mods(&nearly, &many));
        assert!(!same_mods(&many, &half));
        assert!(!same_mods(&set(&[]), &set(&[])));
    }

    /// The window on a manager with two modpacks, without Steam or files.
    #[test]
    fn the_window_knows_who_keeps_what() {
        let mut app = App::build(None);
        let workshop = |id: &str, item: &str| ModInfo {
            package_id: id.into(),
            name: id.into(),
            steam_item_id: Some(item.into()),
            ..Default::default()
        };
        let own_folder = ModInfo {
            package_id: "Me.Mine".into(),
            name: "Mine".into(),
            ..Default::default()
        };
        app.all_mods = vec![
            workshop("A.One", "1"),
            workshop("A.Two", "2"),
            workshop("A.Three", "3"),
            own_folder,
        ];
        app.rebuild_mod_index();
        let list = |name: &str, ids: &[&str]| crate::modlists::ModList {
            name: name.into(),
            ids: ids.iter().map(|s| s.to_string()).collect(),
            path: PathBuf::new(),
            game_version: None,
            names: Vec::new(),
            modified: None,
            steam_ids: HashMap::new(),
        };
        app.modpacks.lists = vec![
            list("First", &["a.one", "a.two", "me.mine", "workshop.9"]),
            list("Second", &["a.two", "a.three"]),
        ];
        app.active_mods = vec!["a.one".into(), "a.two".into()];
        app.workshop.downloaded = vec![crate::workshop_browse::WorkshopItem {
            id: "77".into(),
            title: "Collection".into(),
            children: vec!["1".into(), "2".into(), "9".into()],
            ..Default::default()
        }];

        app.request_pack_delete(Pack::Modpack("First".into()));
        let w = app.pack_delete.take().unwrap();
        assert_eq!(w.plan.delete, set(&["a.one"]));
        assert_eq!((w.plan.shared, w.local), (1, 1));
        assert!(w.items.contains("9"));
        let ticks: Vec<(usize, bool)> = w.keepers.iter().map(|k| (k.shared, k.keep)).collect();
        // Second keeps its own; the collection has the same downloads as First (it was saved
        // from it), and what is enabled is First itself.
        assert_eq!(ticks, [(1, true), (2, false), (2, false)]);

        // Enabled is something else that has a mod of First.
        app.active_mods = vec!["a.one".into(), "a.three".into()];
        app.request_pack_delete(Pack::Modpack("First".into()));
        assert!(app.pack_delete.take().unwrap().plan.delete.is_empty());

        // The collection: First, saved from it, keeps all of its mods.
        app.request_pack_delete(Pack::Collection("77".into()));
        let mut w = app.pack_delete.take().unwrap();
        assert!(w.plan.delete.is_empty());
        for k in &mut w.keepers {
            k.keep = k.name == "Second";
        }
        app.replan_pack_delete(&mut w);
        assert_eq!(w.plan.delete, set(&["a.one"]));

        app.request_pack_delete(Pack::Modpack("No such".into()));
        assert!(app.pack_delete.is_none());

        // A small active list that is a proper subset of the deleted pack must stay kept by default.
        app.active_mods = vec!["a.one".into()];
        app.request_pack_delete(Pack::Modpack("First".into()));
        let w = app.pack_delete.take().unwrap();
        assert!(
            w.keepers.last().is_some_and(|k| k.keep),
            "active subset must be ticked by default"
        );
        assert!(
            !w.plan.delete.contains("a.one"),
            "active subset mod must not be scheduled for deletion"
        );

        // First is loaded into the list but not saved: the game still runs a.one.
        app.active_mods = vec!["a.one".into(), "a.two".into()];
        app.saved_active_mods = vec!["a.one".into()];
        app.request_pack_delete(Pack::Modpack("First".into()));
        let w = app.pack_delete.take().unwrap();
        assert!(!w.plan.delete.contains("a.one"), "{:?}", w.plan);

        // Third shares only a mod that is still downloading.
        app.modpacks.lists.push(list("Third", &["workshop.9"]));
        app.request_pack_delete(Pack::Modpack("First".into()));
        let w = app.pack_delete.take().unwrap();
        assert!(
            !w.unwanted_items().contains(&"9".to_string()),
            "Third still waits for it"
        );
    }
}
