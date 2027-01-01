//! Workshop tab: browsing the Steam Workshop, collections, previews and downloads.

use super::*;
use crate::workshop_browse::WorkshopItem;

/// The mods a mod needs that aren't here.
type Needs = Result<Vec<WorkshopItem>, String>;

/// State of the Workshop tab: the page shown, its items, previews by URL.
pub struct WorkshopTabState {
    pub query: crate::workshop_browse::BrowseQuery,
    pub search: String,
    pub items: Vec<crate::workshop_browse::WorkshopItem>,
    /// How many pages this list has; `None`: Steam didn't say.
    pub pages: Option<u32>,
    pub selected: Option<String>,
    pub error: Option<String>,
    pub(super) rx: Option<Receiver<Result<crate::workshop_browse::Loaded, String>>>,
    /// Where the last list came from: once the website refuses, the Steam client goes first.
    pub source: crate::workshop_browse::Source,
    pub loaded: bool,
    /// The picked collection's mods: its ID and the result.
    pub collection: Option<CollectionMods>,
    pub(super) collection_rx: Option<Receiver<CollectionMods>>,
    /// Items sent to Steam or SteamCMD from the tab this session.
    pub requested: std::collections::HashSet<String>,
    /// The collections downloaded with the manager, the newest first.
    pub downloaded: Vec<crate::workshop_browse::WorkshopItem>,
    /// The ones only the link is known of, being asked about; asked once a start.
    pub(super) downloaded_rx: Option<Receiver<Result<Vec<crate::workshop_browse::WorkshopItem>, String>>>,
    pub(super) downloaded_asked: bool,
    /// The mod to download while what it needs is being asked about.
    pub needs_rx: Option<(WorkshopItem, Receiver<Needs>)>,
    pub(super) previews: std::collections::HashMap<String, PreviewSlot>,
    pub(super) preview_tx: Option<std::sync::mpsc::Sender<(String, String, u32)>>,
    pub(super) preview_rx: Option<Receiver<(String, Option<egui::ColorImage>)>>,
}

impl App {
    /// Loads the first page the first time the tab is shown.
    pub fn ensure_workshop_loaded(&mut self) {
        if !self.workshop.loaded {
            self.workshop.loaded = true;
            self.browse_workshop();
        }
    }

    /// Loads `ws_query`'s page in the background.
    pub fn browse_workshop(&mut self) {
        if self.workshop.rx.is_some() {
            return;
        }
        self.workshop.error = None;
        if self.workshop.query.section == crate::workshop_browse::Section::Downloaded {
            self.show_downloaded_collections();
            return;
        }
        let query = self.workshop.query.clone();
        let route = self.workshop_route();
        self.workshop.rx = Some(self.spawn_task(move || crate::workshop_browse::load_page(&query, &route)));
    }

    /// With the setting on, the Steam client is the other way to the Workshop (the game's
    /// `steam_api64.dll` is needed for it), and goes first once the website has refused.
    pub(super) fn workshop_route(&self) -> crate::workshop_browse::Route {
        crate::workshop_browse::Route {
            steam_dll: self
                .workshop_via_steam_client
                .then(|| self.steam_paths.steam_dll_path.clone())
                .flatten(),
            prefer_steam: self.workshop.source == crate::workshop_browse::Source::SteamClient,
        }
    }

    pub fn workshop_loading(&self) -> bool {
        self.workshop.rx.is_some()
    }

    /// Opens the Workshop tab searching for a mod's name (version tags dropped). The tab
    /// opens even when it's hidden in Settings.
    pub fn open_workshop_search(&mut self, name: &str) {
        self.workshop.search = crate::name_search::clean_name(name);
        self.workshop.query.section = crate::workshop_browse::Section::Mods;
        self.workshop.selected = None;
        self.workshop.loaded = true;
        self.current_tab = AppTab::Workshop;
        // A page still loading would be replaced by the search right after.
        self.workshop.rx = None;
        self.search_workshop_tab();
    }

    /// Opens mods in the Workshop tab instead of the browser: the grid shows just them, the
    /// first one's card on the right ("Open the Steam page" is still there). The tab opens
    /// even when hidden.
    pub fn open_workshop_items(&mut self, item_ids: Vec<String>) {
        let Some(first) = item_ids.first() else {
            return;
        };
        self.workshop.selected = Some(first.clone());
        self.workshop.loaded = true;
        self.workshop.error = None;
        self.workshop.query.section = crate::workshop_browse::Section::Mods;
        self.current_tab = AppTab::Workshop;
        let route = self.workshop_route();
        self.workshop.rx = Some(self.spawn_task(move || crate::workshop_browse::load_items(&item_ids, &route)));
    }

    /// "Mods" / "Collections": page 1 of the other section (a page still loading is dropped).
    pub fn set_workshop_section(&mut self, section: crate::workshop_browse::Section) {
        if self.workshop.query.section == section {
            return;
        }
        self.workshop.query.section = section;
        self.workshop.selected = None;
        self.workshop.items.clear();
        self.workshop.rx = None;
        self.search_workshop_tab();
    }

    /// Loads the picked collection's mods once (in the background).
    pub fn ensure_collection_mods(&mut self) {
        let Some(item) = self
            .workshop
            .selected
            .as_ref()
            .and_then(|id| self.workshop.items.iter().find(|i| &i.id == id))
            .filter(|i| i.is_collection)
        else {
            return;
        };
        let loaded = self.workshop.collection.as_ref().is_some_and(|(id, _)| id == &item.id);
        if loaded || self.workshop.collection_rx.is_some() {
            return;
        }
        let (id, children) = (item.id.clone(), item.children.clone());
        let route = self.workshop_route();
        self.workshop.collection_rx =
            Some(self.spawn_task(move || (id, crate::workshop_browse::load_collection_mods(&children, &route))));
    }

    /// "Save as a modpack" on the Workshop tab: the collection becomes a new modpack.
    pub fn import_workshop_collection(&mut self, id: &str) {
        if let Err(e) = self.import_steam_collection(id) {
            self.status_message = e;
        }
    }

    /// A new search or sort: back to page 1.
    pub fn search_workshop_tab(&mut self) {
        self.workshop.query.text = self.workshop.search.trim().to_string();
        self.workshop.query.page = 1;
        self.workshop.pages = None;
        self.browse_workshop();
    }

    pub fn workshop_page(&mut self, page: u32) {
        if self.workshop.rx.is_some() {
            return;
        }
        let last = self.workshop.pages.unwrap_or(crate::workshop_browse::MAX_PAGES);
        self.workshop.query.page = page.clamp(1, last.max(1));
        self.browse_workshop();
    }

    pub(super) fn poll_workshop(&mut self) {
        match take_finished(&mut self.workshop.rx) {
            Some(Ok(Ok(loaded))) => {
                let items = loaded.items;
                if !self
                    .workshop
                    .selected
                    .as_ref()
                    .is_some_and(|s| items.iter().any(|i| &i.id == s))
                {
                    self.workshop.selected = None;
                }
                self.workshop.items = items;
                self.workshop.source = loaded.source;
                if let Some(pages) = loaded.pages {
                    self.workshop.query.page = pages.current;
                    self.workshop.pages = Some(pages.total);
                }
            }
            Some(Ok(Err(e))) => {
                // The site refused and the other way is turned off: say where it is.
                let hint = (!self.workshop_via_steam_client && self.steam_paths.steam_dll_path.is_some())
                    .then(|| format!("\n{}", crate::i18n::text(crate::i18n::TranslationKey::WsSteamClientOff)));
                self.workshop.error = Some(e + hint.as_deref().unwrap_or(""));
            }
            Some(Err(TaskLost)) => self.workshop.error = Some(task_lost()),
            None => {}
        }
        self.poll_downloaded_collections();
        match take_finished(&mut self.workshop.collection_rx) {
            Some(Ok(result)) => self.keep_collection_mods(result),
            // An error for the collection that is shown, or it would be asked for every frame.
            Some(Err(TaskLost)) => {
                let shown = self.workshop.selected.clone();
                self.workshop.collection = shown.map(|id| (id, Err(task_lost())));
            }
            None => {}
        }
        if let Some(rx) = &self.workshop.preview_rx {
            let ctx = self.repaint_ctx.clone();
            let (loaded, lost) = drain(rx);
            if lost {
                // The next preview starts new threads.
                self.workshop.preview_rx = None;
                self.workshop.preview_tx = None;
                for slot in self.workshop.previews.values_mut() {
                    if matches!(slot, PreviewSlot::Loading) {
                        *slot = PreviewSlot::Failed;
                    }
                }
            }
            for (key, image) in loaded {
                let slot = match (image, &ctx) {
                    (Some(image), Some(ctx)) => {
                        PreviewSlot::Ready(ctx.load_texture(&key, image, egui::TextureOptions::LINEAR))
                    }
                    _ => PreviewSlot::Failed,
                };
                self.workshop.previews.insert(key, slot);
            }
        }
    }

    /// A Workshop preview at `width` px: the texture once it's downloaded (four at a time,
    /// in the background); None while loading or when there's none.
    pub fn workshop_preview(&mut self, url: &str, width: u32) -> Option<egui::TextureHandle> {
        let key = format!("{width}:{url}");
        if let Some(slot) = self.workshop.previews.get(&key) {
            return match slot {
                PreviewSlot::Ready(t) => Some(t.clone()),
                _ => None,
            };
        }
        // Many pages browsed: the oldest textures go (they load again if needed).
        if self.workshop.previews.len() > 400 {
            self.workshop.previews.retain(|_, s| matches!(s, PreviewSlot::Loading));
        }
        if self.workshop.preview_tx.is_none() {
            self.start_preview_workers();
        }
        if let Some(tx) = &self.workshop.preview_tx {
            let _ = tx.send((key.clone(), url.to_string(), width));
            self.workshop.previews.insert(key, PreviewSlot::Loading);
        }
        None
    }

    pub(super) fn start_preview_workers(&mut self) {
        let (req_tx, req_rx) = channel::<(String, String, u32)>();
        let (res_tx, res_rx) = channel();
        let req_rx = Arc::new(std::sync::Mutex::new(req_rx));
        for _ in 0..4 {
            let (req_rx, res_tx, ctx) = (req_rx.clone(), res_tx.clone(), self.repaint_ctx.clone());
            std::thread::spawn(move || loop {
                let next = req_rx.lock().ok().and_then(|rx| rx.recv().ok());
                let Some((key, url, width)) = next else { break };
                let load = || {
                    crate::workshop_browse::load_preview(&crate::workshop_browse::sized_preview(&url, width), width)
                        .map(|rgba| crate::icon_cache::to_color_image(&rgba))
                };
                // A broken picture fails by itself instead of taking the thread with it.
                let image = std::panic::catch_unwind(load).ok().flatten();
                if res_tx.send((key, image)).is_err() {
                    break;
                }
                if let Some(ctx) = &ctx {
                    ctx.request_repaint();
                }
            });
        }
        self.workshop.preview_tx = Some(req_tx);
        self.workshop.preview_rx = Some(res_rx);
    }

    /// Workshop IDs on disk: Workshop mods, and folders named by a Workshop ID in the game's
    /// Mods folder (SteamCMD links, copies on a game without Steam).
    pub fn installed_workshop_ids(&self) -> std::collections::HashSet<String> {
        // The folders as they are now: the mods themselves are read again only now and then.
        let seen = self.mod_watch.seen();
        let watched = [&self.steam_paths.workshop_path, &self.steam_paths.local_mods_path];
        let gone = |dir: &Path| {
            seen.as_ref().is_some_and(|(mods, _)| {
                !mods.contains_key(dir) && watched.iter().any(|w| w.as_deref() == dir.parent())
            })
        };
        let new = seen.iter().flat_map(|(mods, _)| mods.keys()).filter_map(|dir| {
            let name = dir.file_name()?.to_str()?;
            crate::modlists::is_workshop_id(name).then(|| name.to_string())
        });
        self.all_mods
            .iter()
            .filter(|m| !gone(&m.dir_path))
            .filter_map(workshop_id_of)
            .chain(new)
            .collect()
    }

    /// "Download" on the Workshop tab: Steam subscription or SteamCMD, as set up. If the mod needs
    /// others that aren't here, the player is asked first.
    pub fn download_workshop_item(&mut self, id: &str) {
        let item = self.workshop.items.iter().find(|i| i.id == id).cloned();
        self.download_with_needs(item.unwrap_or_else(|| WorkshopItem {
            id: id.to_string(),
            title: format!("#{id}"),
            ..Default::default()
        }));
    }

    pub(super) fn download_with_needs(&mut self, item: WorkshopItem) {
        if self.steam_busy() || self.checking_needs() {
            return;
        }
        let mut ids = self.installed_workshop_ids();
        ids.extend(self.workshop.requested.iter().cloned());
        // A copy that isn't from the Workshop has no ID there.
        let mods = self.all_mods.iter();
        let own: std::collections::HashSet<String> = mods
            .flat_map(|m| [m.name.trim().to_lowercase(), m.package_id.to_lowercase()])
            .collect();
        let (id, dll, index) = (item.id.clone(), self.steam_queue_dll(), self.workshop_index.clone());
        let rx = self.spawn_task(move || {
            let index = index.as_deref();
            crate::workshop_browse::load_missing_needs(&id, dll.as_deref(), index, |need| {
                let package = index.and_then(|index| index.package_for_id(&need.id));
                ids.contains(&need.id)
                    || own.contains(&need.title.trim().to_lowercase())
                    || package.is_some_and(|package| own.contains(package))
            })
        });
        self.workshop.needs_rx = Some((item, rx));
    }

    pub fn checking_needs(&self) -> bool {
        self.workshop.needs_rx.is_some()
    }

    pub(crate) fn poll_needs(&mut self) {
        // Another question or download goes first.
        if self.pending_question.is_some() || self.steam_busy() {
            return;
        }
        let Some((_, rx)) = &self.workshop.needs_rx else { return };
        let answer = match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            answer => answer.unwrap_or_else(|_| Err(task_lost())),
        };
        let Some((item, _)) = self.workshop.needs_rx.take() else {
            return;
        };
        match answer {
            Ok(needs) if !needs.is_empty() => {
                self.pending_question = Some(PendingQuestion::DownloadNeeds {
                    id: item.id,
                    title: item.title,
                    needs,
                });
            }
            Ok(_) => self.download_workshop_items(vec![item.id]),
            Err(e) => {
                self.download_workshop_items(vec![item.id]);
                self.status_message = tr!(
                    "Мод скачивается, но узнать, какие ещё моды ему нужны, не вышло: {}",
                    "The mod is being downloaded, but what other mods it needs could not be found out: {}",
                    "正在下载模组，但无法得知它还需要哪些模组：{}",
                    e
                );
            }
        }
    }

    /// The "Downloaded" section: the remembered collections whose name has the search text.
    fn show_downloaded_collections(&mut self) {
        let text = self.workshop.query.text.to_lowercase();
        let list = self.workshop.downloaded.iter();
        self.workshop.items = list
            .filter(|i| text.is_empty() || i.title.to_lowercase().contains(&text))
            .cloned()
            .collect();
        self.ask_downloaded_collections();
    }

    /// Asks Steam once a session what the downloaded collections hold now: of some only the link
    /// is known, and the authors change the others.
    pub(super) fn ask_downloaded_collections(&mut self) {
        let ids: Vec<String> = self.workshop.downloaded.iter().map(|i| i.id.clone()).collect();
        if !ids.is_empty() && !self.workshop.downloaded_asked && cfg!(not(test)) {
            self.workshop.downloaded_asked = true;
            self.workshop.downloaded_rx =
                Some(self.spawn_task(move || crate::workshop_browse::fetch_collections(&ids)));
        }
    }

    pub(super) fn poll_downloaded_collections(&mut self) {
        if let Some(Ok(Ok(found))) = take_finished(&mut self.workshop.downloaded_rx) {
            self.fill_downloaded_collections(found);
        }
    }

    /// What Steam knows of the remembered collections; one that is gone keeps its link.
    fn fill_downloaded_collections(&mut self, found: Vec<crate::workshop_browse::WorkshopItem>) {
        for item in found {
            if let Some(known) = self.workshop.downloaded.iter_mut().find(|i| i.id == item.id) {
                known.renew(item);
            }
        }
        self.save_downloaded_collections();
        self.drop_linked_collections();
        // The mods of the collection shown may be others now.
        self.workshop.collection = None;
        let changed = self
            .workshop
            .downloaded
            .iter()
            .filter(|i| i.changes() != Default::default());
        let names: Vec<&str> = changed.map(|i| i.title.as_str()).collect();
        if !names.is_empty() {
            self.status_message = tr!(
                "Авторы изменили скачанные коллекции: {}",
                "Downloaded collections changed by their authors: {}",
                "已下载的合集有变动：{}",
                names.join(", ")
            );
        }
        if self.workshop.query.section == crate::workshop_browse::Section::Downloaded {
            self.show_downloaded_collections();
        }
    }

    /// The mods of the collection shown. Other collections among them are only links: they leave
    /// the collection's mods, here and in what is remembered of it.
    pub(super) fn keep_collection_mods(
        &mut self,
        (id, mut result): (String, Result<Vec<crate::workshop_browse::WorkshopItem>, String>),
    ) {
        if let Ok(mods) = &mut result {
            let linked: Vec<String> = mods.iter().filter(|m| m.is_collection).map(|m| m.id.clone()).collect();
            mods.retain(|m| !m.is_collection);
            for item in self.workshop.items.iter_mut().filter(|i| i.id == id) {
                item.move_linked(&linked);
            }
            let mut known = self.workshop.downloaded.iter_mut().filter(|i| i.id == id);
            if known.any(|i| i.move_linked(&linked)) {
                self.save_downloaded_collections();
                self.drop_linked_collections();
            }
        }
        self.workshop.collection = Some((id, result));
    }

    /// Up to 2.2.9 a modpack saved from a collection took the collections it links to for mods
    /// ("workshop.<ID>", never on disk): they leave the modpacks shown and the active mods.
    pub(super) fn drop_linked_collections(&mut self) {
        self.refresh_modlists();
        let linked = self.linked_collection_ids();
        let before = self.active_mods.len();
        self.active_mods.retain(|id| !linked.contains(&id.to_lowercase()));
        if self.active_mods.len() < before {
            self.skip_save_check = true;
            self.validate_deps();
        }
    }

    /// The collections other downloaded ones link to, as modpacks have named them.
    pub(super) fn linked_collection_ids(&self) -> HashSet<String> {
        let linked = self.workshop.downloaded.iter().flat_map(|i| &i.linked);
        linked.map(|id| format!("workshop.{id}")).collect()
    }

    /// A collection imported by its link: the link is remembered, the rest is asked for when the
    /// "Downloaded" section is shown.
    pub(super) fn remember_collection_link(&mut self, id: &str, title: &str) {
        if self.collection_remembered(id) {
            return;
        }
        let item = crate::workshop_browse::bare_collection(id, title);
        crate::workshop_browse::remember_downloaded(&mut self.workshop.downloaded, &item);
        self.workshop.downloaded_asked = false;
        self.save_downloaded_collections();
    }

    /// Puts the collection shown into the "Downloaded" section, whatever of it is on disk.
    pub fn remember_collection(&mut self, id: &str) {
        if let Some(mut item) = self.workshop.items.iter().find(|i| i.id == id).cloned() {
            let before = self.workshop.downloaded.iter().find(|i| i.id == id);
            // One kept by an older version has only `children`: what it was downloaded with.
            let before = before.unwrap_or(&item);
            let known = [&before.known, &before.children]
                .into_iter()
                .find(|ids| !ids.is_empty());
            item.known = known.cloned().unwrap_or_default();
            crate::workshop_browse::remember_downloaded(&mut self.workshop.downloaded, &item);
            self.save_downloaded_collections();
        }
    }

    /// The player has seen what changed in a downloaded collection.
    pub fn accept_collection_changes(&mut self, id: &str) {
        let lists = [&mut self.workshop.downloaded, &mut self.workshop.items];
        for item in lists.into_iter().flatten().filter(|i| i.id == id) {
            item.known.clone_from(&item.children);
        }
        self.save_downloaded_collections();
    }

    /// The collection is in the "Downloaded" section.
    pub fn collection_remembered(&self, id: &str) -> bool {
        self.workshop.downloaded.iter().any(|i| i.id == id)
    }

    /// Downloads what is missing of a collection, and remembers the collection.
    pub fn download_collection(&mut self, id: &str, missing: Vec<String>) {
        self.remember_collection(id);
        self.download_workshop_items(missing);
    }

    /// Takes a collection out of the "Downloaded" section; its mods stay.
    pub fn forget_downloaded_collection(&mut self, id: &str) {
        self.workshop.downloaded.retain(|i| i.id != id);
        self.save_downloaded_collections();
        if self.workshop.query.section == crate::workshop_browse::Section::Downloaded {
            self.workshop.selected = None;
            self.show_downloaded_collections();
        }
    }

    pub(super) fn save_downloaded_collections(&mut self) {
        let path = crate::workshop_browse::downloaded_path();
        let config = self.mods_config_path.as_deref();
        let copy = config.and_then(crate::workshop_browse::downloaded_copy_path);
        if let Err(e) = crate::workshop_browse::save_downloaded(&path, copy.as_deref(), &self.workshop.downloaded) {
            self.status_message = tr!(
                "Не удалось сохранить список скачанных коллекций: {}",
                "Could not save the list of downloaded collections: {}",
                "无法保存已下载合集列表：{}",
                e
            );
        }
    }

    /// W1: downloads the Workshop item together with its missing dependencies.
    pub fn download_workshop_items(&mut self, ids: Vec<String>) {
        if self.steam_busy() || ids.is_empty() {
            return;
        }
        for id in &ids {
            self.workshop.requested.insert(id.clone());
        }
        if ids.len() == 1 {
            self.subscribe_steam_mod(&ids[0]);
        } else {
            self.subscribe_workshop_ids(ids);
        }
    }
}
