//! Translations tab: the mods that need a translation, looked for on the Workshop for all of
//! them at once or for one, a Workshop search by text, and the installed translations.

use super::*;

/// The tab's sections, listed on the left like the Settings sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslationsSection {
    #[default]
    Mods,
    /// A Workshop search by text.
    Search,
    /// Translating on this computer.
    Machine,
    /// Translation mods on disk for the chosen language.
    Installed,
}

/// Which mods the section "For my mods" lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListedMods {
    /// The enabled ones that don't have the chosen language.
    #[default]
    Untranslated,
    /// The ones translations were found for.
    Found,
    /// The ones translated here that have new texts since.
    Renewed,
    /// The ones whose translation by others leaves a part out.
    Partly,
    All,
}

/// Where a mod has the chosen language from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Translated {
    /// The mod brings it itself.
    BuiltIn,
    /// By another mod on disk.
    Installed,
    /// By one that is off.
    TurnedOff,
}

/// State of the Translations tab.
#[derive(Default)]
pub struct TranslationsState {
    pub section: TranslationsSection,
    pub target_lang: TranslationTargetLang,
    /// The Workshop search by text.
    pub search_query: String,
    pub search_results: Vec<WorkshopItemResult>,
    pub search_rx: Option<Receiver<WorkshopSearchOutcome>>,
    pub listed: ListedMods,
    /// The text the lists of mods and of installed translations are searched for.
    pub mod_query: String,
    pub installed_query: String,
    /// Mods whose translations the user showed or hid (lowercase package IDs, like the next two).
    pub folded: HashMap<String, bool>,
    /// Mods asked about one at a time, until Steam answers.
    pub asked: HashMap<String, Option<Receiver<Result<ModTranslations, String>>>>,
    /// Mods Steam was asked about: it answered, or why not.
    pub answers: HashMap<String, Result<(), String>>,
    /// Modpack-wide translation search: messages, stop flag, progress (done, total).
    pub batch_rx: Option<Receiver<BatchSearchMsg>>,
    pub batch_stop: Arc<AtomicBool>,
    pub batch_progress: (usize, usize),
    /// Mods with translations found, by name; the language they were searched for.
    pub batch_results: Vec<ModTranslations>,
    pub batch_lang: TranslationTargetLang,
    /// The modpack was searched for the chosen language: before that nothing is known about
    /// its translations.
    pub batch_searched: bool,
    /// Active mods not searched: the language is already in the mod or a translation is installed.
    pub batch_skipped: usize,
    /// Translations already on disk that the search turned on first.
    pub batch_turned_on: usize,
    /// Mods Steam gave no answer about.
    pub batch_errors: usize,
    /// Workshop IDs ticked for "Subscribe", and the ones already sent to Steam.
    pub batch_checked: std::collections::HashSet<String>,
    pub batch_subscribed: std::collections::HashSet<String>,
    /// The ones the user unticked: nothing ticks them again by itself.
    pub batch_rejected: std::collections::HashSet<String>,
    /// RWMM_TAB=translations-batch: start the modpack search once the mods are scanned (screenshots).
    pub(super) batch_search_after_scan: bool,
}

/// Why the modpack search has no translations to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTranslations {
    /// Not searched for the chosen language yet.
    NotSearched,
    Searching,
    /// No active mod needs this language.
    NothingToSearch,
    /// Steam answered nothing at all.
    NoAnswer,
    /// None for the mods that were checked.
    NotFound,
}

impl TranslationsState {
    pub fn why_empty(&self) -> NoTranslations {
        let (done, total) = self.batch_progress;
        if self.batch_rx.is_some() {
            NoTranslations::Searching
        } else if !self.batch_searched {
            NoTranslations::NotSearched
        } else if total == 0 {
            NoTranslations::NothingToSearch
        } else if done > 0 && self.batch_errors == done {
            NoTranslations::NoAnswer
        } else {
            NoTranslations::NotFound
        }
    }

    /// Another language is chosen: what was found for the previous one says nothing about it.
    pub fn forget_found(&mut self) {
        self.batch_results.clear();
        self.batch_checked.clear();
        self.batch_searched = false;
        self.folded.clear();
        self.asked.clear();
        self.answers.clear();
        self.listed = ListedMods::default();
    }

    /// What Steam answered about a mod. The found ones stay sorted by the mods' names.
    fn keep(&mut self, found: ModTranslations) {
        self.answers.insert(found.package_id.clone(), Ok(()));
        self.batch_results.retain(|r| r.package_id != found.package_id);
        if !found.items.is_empty() {
            let key = found.mod_name.to_lowercase();
            let pos = self.batch_results.partition_point(|r| r.mod_name.to_lowercase() < key);
            self.batch_results.insert(pos, found);
        }
    }
}

/// A mod to look for translations of.
struct SearchedMod {
    /// Lowercase package ID.
    id: String,
    name: String,
    item: Option<String>,
}

impl SearchedMod {
    fn new(m: &ModInfo) -> Self {
        Self {
            id: m.package_id.to_lowercase(),
            name: m.name.clone(),
            item: workshop_id_of(m),
        }
    }

    /// Asks the Workshop; the installed translations are left out. `strict`: only what has the
    /// mod's name in its title, for a search whose finds get ticked by themselves.
    fn search(
        &self,
        lang: TranslationTargetLang,
        installed: &HashSet<String>,
        route: &crate::workshop_browse::Route,
        strict: bool,
    ) -> Result<ModTranslations, String> {
        let raw = search_steam_workshop(&format!("{} {}", self.name, lang.search_suffix()), route)?;
        let item = self.item.as_deref();
        let has_installed = crate::matcher::translation_installed(&raw, &self.name, item, lang, installed);
        let mut items = if strict {
            crate::matcher::translations_for_mod(raw, &self.name, item, lang, installed)
        } else {
            filter_and_rank_workshop_translations(raw, &self.name, item, lang)
        };
        items.retain(|i| !installed.contains(&i.id));
        Ok(ModTranslations {
            package_id: self.id.clone(),
            mod_name: self.name.clone(),
            items,
            has_installed,
        })
    }
}

impl App {
    /// The Workshop search by text finished, or Steam answered about a mod.
    pub(super) fn poll_translation_search(&mut self) {
        let mut answers = Vec::new();
        self.translations.asked.retain(|id, rx| {
            let answer = take_finished(rx);
            let waiting = answer.is_none();
            answers.extend(answer.map(|a| (id.clone(), a.unwrap_or_else(|TaskLost| Err(task_lost())))));
            waiting
        });
        for (id, answer) in answers {
            match answer {
                Ok(found) => self.translations.keep(found),
                Err(e) => {
                    self.translations.answers.insert(id, Err(e));
                }
            }
        }
        if let Some(res) = take_finished(&mut self.translations.search_rx) {
            match res.unwrap_or_else(|TaskLost| Err(task_lost())) {
                Ok((items, status)) => {
                    self.translations.search_results = items;
                    self.status_message = status;
                }
                Err(e) => {
                    self.status_message = tr!(
                        "Ошибка поиска в Workshop: {}",
                        "Workshop search failed: {}",
                        "创意工坊搜索失败：{}",
                        e
                    )
                }
            }
        }
    }

    /// Translation mods installed for the language selected on the Translations tab.
    pub fn translations_for_target_lang(&self) -> Vec<&ModInfo> {
        self.all_mods
            .iter()
            .filter(|m| m.is_translation_mod && !self.is_official_mod(m))
            .filter(|m| self.translations.target_lang.matches_mod_info(m))
            .collect()
    }

    /// "Delete all translations": only for the selected language, and only after confirmation.
    pub fn request_delete_translations(&mut self) {
        let mods = self.translations_for_target_lang();
        if mods.is_empty() {
            self.status_message = fmt(
                self.i18n.get(TranslationKey::TransNoneForLang),
                &[self.translations.target_lang.label()],
            );
            return;
        }
        let pending = PendingDelete {
            kind: DeleteKind::Translations,
            ids: mods.iter().map(|m| m.package_id.clone()).collect(),
            names: mods.iter().map(|m| m.name.clone()).collect(),
            copies: Vec::new(),
            pack: None,
        };
        self.pending_delete = Some(pending);
    }

    /// The mods a translation may be looked for, and where each has the chosen language from
    /// if it does. In the load order; `off_too`: all installed ones.
    pub fn mods_to_translate(&self, off_too: bool) -> Vec<(&ModInfo, Option<Translated>)> {
        let lang = self.translations.target_lang;
        // Not only `translations_for_target_lang`: a translation may bring patches along.
        let mut translations: HashMap<String, Vec<&ModInfo>> = HashMap::new();
        for tr in self.all_mods.iter().filter(|m| lang.matches_mod_info(m)) {
            if let Some(of) = &tr.translation_of {
                translations.entry(of.to_lowercase()).or_default().push(tr);
            }
        }
        let on = crate::mod_content::plain_ids(&self.active_mods);
        let mods: Vec<&ModInfo> = if off_too {
            self.all_mods.iter().collect()
        } else {
            self.active_mods.iter().filter_map(|id| self.find_mod(id)).collect()
        };
        let mut seen = HashSet::new();
        mods.into_iter()
            .filter(|m| !m.is_translation_mod && m.translation_of.is_none() && !self.is_official_mod(m))
            .filter_map(|m| {
                let id = m.package_id.to_lowercase();
                let has = if lang.is_built_into(m) {
                    Some(Translated::BuiltIn)
                } else {
                    let state = |tr: &&ModInfo| {
                        if on.contains(&crate::mod_content::plain_id(&tr.package_id)) {
                            Translated::Installed
                        } else {
                            Translated::TurnedOff
                        }
                    };
                    let mut of_it = translations.get(&id).into_iter().flatten().map(state);
                    let first = of_it.next();
                    if of_it.any(|s| s == Translated::Installed) {
                        Some(Translated::Installed)
                    } else {
                        first
                    }
                };
                seen.insert(id).then_some((m, has))
            })
            .collect()
    }

    /// Looks for translations of one mod, in the background.
    pub fn find_translations_of(&mut self, id: &str) {
        let Some(m) = self.find_mod(id) else { return };
        let searched = SearchedMod::new(m);
        if self.translations.asked.contains_key(&searched.id) {
            return;
        }
        let lang = self.translations.target_lang;
        let installed = workshop_ids_of(&self.all_mods);
        let route = self.workshop_route();
        let key = searched.id.clone();
        self.translations.answers.remove(&key);
        let rx = self.spawn_task(move || searched.search(lang, &installed, &route, false));
        self.translations.asked.insert(key, Some(rx));
    }

    /// The same words in the Workshop search by text, for the user to change.
    pub fn find_translations_by_hand(&mut self, name: &str) {
        let tr = &mut self.translations;
        tr.search_query = format!("{name} {}", tr.target_lang.search_suffix());
        tr.section = TranslationsSection::Search;
        self.search_workshop_custom();
    }

    pub fn is_batch_searching(&self) -> bool {
        self.translations.batch_rx.is_some()
    }

    /// "Find translations for the whole modpack" (T1): searches the Workshop for a translation
    /// of every active mod into the selected language, in the background (3 requests at a time).
    /// Skipped: Core/DLC, translation mods, mods that already ship the language, mods that
    /// already have a translation installed: one that is off is turned on first. Shown: only items whose title names the mod.
    pub fn start_batch_translation_search(&mut self) {
        if self.translations.batch_rx.is_some() {
            return;
        }
        let lang = self.translations.target_lang;
        let active = self.active_mods.clone();
        let turned_on = self.add_translations_of(&active, |m| lang.is_built_into(m)).len();
        if turned_on > 0 {
            self.validate_deps();
        }
        self.translations.batch_turned_on = turned_on;
        let installed_steam = workshop_ids_of(&self.all_mods);
        let (needed, translated): (Vec<_>, Vec<_>) = self
            .mods_to_translate(false)
            .into_iter()
            .partition(|(_, has)| has.is_none());
        let skipped = translated.len();
        let candidates: Vec<SearchedMod> = needed.iter().map(|(m, _)| SearchedMod::new(m)).collect();

        self.translations.batch_results.clear();
        self.translations.batch_checked.clear();
        self.translations.batch_rejected.clear();
        self.translations.answers.clear();
        self.translations.folded.clear();
        self.translations.batch_lang = lang;
        self.translations.batch_searched = true;
        self.translations.batch_skipped = skipped;
        self.translations.batch_errors = 0;
        self.translations.batch_progress = (0, candidates.len());
        self.translations.listed = ListedMods::Found;
        if candidates.is_empty() {
            self.status_message = tr!(
                "Искать нечего: нет активных модов, которым нужен перевод на {}",
                "Nothing to search: no active mod needs a {} translation",
                "无需搜索：没有需要 {} 翻译的已启用模组",
                lang.label()
            );
            self.tell_turned_on();
            return;
        }
        self.status_message = tr!(
            "Поиск переводов на {} для {} модов...",
            "Searching {} translations for {} mods...",
            "正在为 {1} 个模组搜索 {0} 翻译...",
            lang.label(),
            candidates.len()
        );
        self.tell_turned_on();

        let stop = Arc::new(AtomicBool::new(false));
        self.translations.batch_stop = stop.clone();
        let (tx, rx) = channel();
        self.translations.batch_rx = Some(rx);
        let ctx = self.repaint_ctx.clone();
        let route = self.workshop_route();
        std::thread::spawn(move || {
            use std::sync::atomic::AtomicUsize;
            let _repaint = repaint_on_drop(ctx.clone());
            let tx = tx;
            let total = candidates.len();
            let next = AtomicUsize::new(0);
            let done = AtomicUsize::new(0);
            let errors = AtomicUsize::new(0);
            std::thread::scope(|s| {
                // A few requests at a time: fast enough, and gentle with Steam.
                for _ in 0..3 {
                    s.spawn(|| loop {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(searched) = candidates.get(i) else {
                            break;
                        };
                        match searched.search(lang, &installed_steam, &route, true) {
                            Ok(found) => {
                                let _ = tx.send(BatchSearchMsg::Answer(found));
                            }
                            Err(_) => {
                                errors.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                        let _ = tx.send(BatchSearchMsg::Progress { done: d, total });
                        if let Some(ctx) = &ctx {
                            ctx.request_repaint();
                        }
                    });
                }
            });
            let _ = tx.send(BatchSearchMsg::Done {
                searched: done.load(Ordering::Relaxed),
                errors: errors.load(Ordering::Relaxed),
                cancelled: stop.load(Ordering::Relaxed),
            });
        });
    }

    /// The translation of a mod to tick by itself: the best one, if the mod has none yet. It
    /// has one when that is installed, sent to Steam or ticked; and the user's unticking any
    /// of its translations is a "no" to this mod.
    fn translation_to_tick(&self, found: &ModTranslations) -> Option<String> {
        let tr = &self.translations;
        let decided = |id: &String| {
            tr.batch_checked.contains(id) || tr.batch_subscribed.contains(id) || tr.batch_rejected.contains(id)
        };
        if found.has_installed || found.items.iter().any(|i| decided(&i.id)) {
            return None;
        }
        let best = &found.items.first()?.id;
        // Another Workshop item with the same package ID: the game would see the mod twice.
        let package = |id: &str| self.workshop_index.as_ref().and_then(|idx| idx.package_for_id(id));
        if let Some(pkg) = package(best) {
            let same = |id: &String| package(id).is_some_and(|p| p.eq_ignore_ascii_case(pkg));
            if self.find_mod(pkg).is_some() || tr.batch_checked.iter().chain(&tr.batch_subscribed).any(same) {
                return None;
            }
        }
        Some(best.clone())
    }

    /// "Tick the best": one translation for each mod that has none.
    pub fn tick_best_translations(&mut self) {
        let results = std::mem::take(&mut self.translations.batch_results);
        for found in &results {
            if let Some(best) = self.translation_to_tick(found) {
                self.translations.batch_checked.insert(best);
            }
        }
        self.translations.batch_results = results;
    }

    /// The user's own tick. Unticked: nothing ticks it again by itself.
    pub fn tick_translation(&mut self, id: &str, on: bool) {
        let tr = &mut self.translations;
        if on {
            tr.batch_rejected.remove(id);
            tr.batch_checked.insert(id.to_string());
        } else {
            tr.batch_checked.remove(id);
            tr.batch_rejected.insert(id.to_string());
        }
    }

    /// T2: mods for which the last modpack search found a translation that isn't subscribed
    /// yet: lowercase package ID -> the best match's title.
    pub fn translation_hints(&self) -> std::collections::HashMap<String, String> {
        self.translations
            .batch_results
            .iter()
            .filter(|r| {
                !r.items
                    .iter()
                    .any(|i| self.translations.batch_subscribed.contains(&i.id))
            })
            .filter_map(|r| r.items.first().map(|best| (r.package_id.clone(), best.title.clone())))
            .collect()
    }

    /// Opens the Translations tab on the modpack search results.
    pub fn open_batch_translations(&mut self) {
        self.translations.section = TranslationsSection::Mods;
        self.translations.listed = ListedMods::Found;
        self.current_tab = AppTab::Translations;
    }

    pub fn stop_batch_translation_search(&mut self) {
        self.translations.batch_stop.store(true, Ordering::Relaxed);
        self.status_message = tr!("Останавливаю поиск...", "Stopping the search...", "正在停止搜索...").to_string();
    }

    /// Adds to the status line how many translations from the disk the search turned on.
    fn tell_turned_on(&mut self) {
        let count = self.translations.batch_turned_on;
        if count > 0 {
            self.status_message.push_str(&tr!(
                " | включено уже скачанных: {} (порядок не сохранён)",
                " | already on disk and turned on: {} (order not saved)",
                " | 已启用本地已有的：{}（排序未保存）",
                count
            ));
        }
    }

    pub(super) fn poll_batch_search(&mut self) {
        let Some(rx) = &self.translations.batch_rx else { return };
        let mut finished = None;
        let (messages, lost) = drain(rx);
        for msg in messages {
            match msg {
                BatchSearchMsg::Progress { done, total } => self.translations.batch_progress = (done, total),
                BatchSearchMsg::Answer(found) => {
                    // The best match of each mod is ticked.
                    if let Some(best) = self.translation_to_tick(&found) {
                        self.translations.batch_checked.insert(best);
                    }
                    self.translations.keep(found);
                }
                BatchSearchMsg::Done {
                    searched,
                    errors,
                    cancelled,
                } => finished = Some((searched, errors, cancelled)),
            }
        }
        if let Some((searched, errors, cancelled)) = finished {
            self.translations.batch_rx = None;
            self.translations.batch_errors = errors;
            let mut msg = tr!(
                "Проверено модов: {} | с переводом на {}: {}",
                "Mods checked: {} | with a {} translation: {}",
                "已检查模组：{} | 有 {} 翻译的：{}",
                searched,
                self.translations.batch_lang.label(),
                self.translations.batch_results.len()
            );
            if cancelled {
                msg.push_str(tr!(" | остановлено", " | stopped", " | 已停止"));
            }
            if errors > 0 {
                msg.push_str(&tr!(
                    " | без ответа Steam: {}",
                    " | no answer from Steam: {}",
                    " | Steam 无响应：{}",
                    errors
                ));
            }
            self.status_message = msg;
            self.tell_turned_on();
        } else if lost {
            self.translations.batch_rx = None;
            self.status_message = task_lost();
        }
    }

    /// Subscribes to one of the found translations.
    pub fn subscribe_translation(&mut self, id: &str) {
        if self.steam_busy() {
            return;
        }
        self.translations.batch_checked.remove(id);
        self.translations.batch_subscribed.insert(id.to_string());
        self.subscribe_steam_mod(id);
    }

    /// Subscribes to the ticked translations in one Steam session (background).
    pub fn subscribe_checked_translations(&mut self) {
        if self.steam_busy() || self.translations.batch_checked.is_empty() {
            return;
        }
        if self.steamcmd_active() {
            let ids: Vec<String> = self.translations.batch_checked.drain().collect();
            self.translations.batch_subscribed.extend(ids.iter().cloned());
            self.start_steamcmd_job(ids);
            return;
        }
        if self.steam_paths.steam_dll_path.is_none() {
            self.status_message = tr!(
                "{} не найден — проверьте папку игры в Настройках",
                "{} not found — check the game folder in Settings",
                "找不到 {} — 请在设置中检查游戏文件夹",
                crate::platform::STEAM_API_LIB
            );
            return;
        }
        let ids: Vec<String> = self.translations.batch_checked.drain().collect();
        self.translations.batch_subscribed.extend(ids.iter().cloned());
        self.status_message = tr!(
            "Подписка на переводы: {}...",
            "Subscribing to translations: {}...",
            "正在订阅翻译：{}...",
            ids.len()
        );
        self.start_steam_client_download(ids, false);
    }

    /// Free-text Workshop search — in the background (S5).
    pub fn search_workshop_custom(&mut self) {
        if self.translations.search_rx.is_some() || self.translations.search_query.trim().is_empty() {
            return;
        }
        let query = self.translations.search_query.clone();
        self.status_message = tr!(
            "Поиск в Workshop: {}...",
            "Searching the Workshop: {}...",
            "正在搜索创意工坊：{}...",
            query
        );
        let route = self.workshop_route();
        self.translations.search_rx = Some(self.spawn_task(move || {
            let res = search_steam_workshop(&query, &route)?;
            let status = tr!(
                "Поиск в Workshop «{}»: результатов {}",
                "Workshop search \"{}\": {} results",
                "创意工坊搜索「{}」：{} 个结果",
                query,
                res.len()
            );
            Ok((res, status))
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;
    use crate::ui::view_translations::render_translations_view;

    fn found(name: &str, items: &[&str], has_installed: bool) -> ModTranslations {
        ModTranslations {
            package_id: name.into(),
            mod_name: name.into(),
            items: items
                .iter()
                .map(|id| WorkshopItemResult {
                    id: id.to_string(),
                    ..crate::workshop_search::found_item(String::new(), String::new(), None, Vec::new(), "")
                })
                .collect(),
            has_installed,
        }
    }

    /// Three enabled mods (Alpha has Russian of its own, Beta by a translation, Gamma none), a
    /// disabled one and the translation, which is disabled too.
    fn app_with_mods() -> App {
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        let on_disk = |id: &str, name: &str| ModInfo {
            package_id: id.into(),
            name: name.into(),
            supported_versions: vec!["1.7".into()],
            ..Default::default()
        };
        app.all_mods = vec![
            on_disk("x.gamma", "Gamma"),
            on_disk("x.alpha", "Alpha"),
            on_disk("X.Beta", "Beta"),
            on_disk("x.off", "Off"),
            on_disk("ru.beta", "Beta Russian Language Pack"),
        ];
        app.all_mods[1].languages = vec!["Russian".into()];
        app.all_mods[4].languages = vec!["Russian".into()];
        app.all_mods[4].is_translation_mod = true;
        app.all_mods[4].parent_package_id = Some("x.beta".into());
        app.all_mods[4].translation_of = Some("x.beta".into());
        app.rebuild_mod_index();
        app.active_mods = ["x.gamma", "x.alpha", "x.beta"].map(String::from).to_vec();
        app
    }

    /// 23.12.2026: "for the selected mod" sent to another section, for a mod chosen on another tab.
    #[test]
    fn a_mod_is_chosen_in_the_list_and_its_translations_open_under_it() {
        let mut app = app_with_mods();
        let mut screen = Screen::new(1100.0, 700.0, 1.0);
        screen.draw(|ui| render_translations_view(&mut app, ui));
        assert!(screen.shows("Gamma") && !screen.shows("Alpha") && !screen.shows("Beta"));
        // With patches it isn't a translation to delete, but one it is.
        let mods = std::mem::take(&mut app.all_mods);
        app.all_mods = mods.clone();
        app.all_mods[4].is_translation_mod = false;
        app.all_mods[4].parent_package_id = None;
        app.active_mods.push("ru.beta".into());
        screen.draw(|ui| render_translations_view(&mut app, ui));
        assert!(screen.shows("Gamma") && !screen.shows("Beta"));
        app.all_mods = mods;

        // Steam has answered already, so that the click doesn't ask it.
        let title = "Gamma RUS";
        let mut answer = found("x.gamma", &["7"], false);
        answer.mod_name = "Gamma".into();
        answer.items[0].title = title.into();
        app.translations.keep(answer);
        let at = screen.text("Gamma").center();
        screen.click(at, |ui| render_translations_view(&mut app, ui));
        assert_eq!(app.translations.section, TranslationsSection::Mods);
        assert!(screen.text(title).top() > screen.text("Gamma").top());
        screen.click(at, |ui| render_translations_view(&mut app, ui));
        assert!(!screen.shows(title));

        // A search by name goes through all the mods, disabled ones too.
        for (query, shown) in [("alp", "Alpha"), ("X.BETA", "Beta"), ("off", "Off")] {
            app.translations.mod_query = query.into();
            screen.draw(|ui| render_translations_view(&mut app, ui));
            assert!(screen.shows(shown) && !screen.shows("Gamma"), "{query}");
        }
    }

    #[test]
    fn steams_answer_about_one_mod_comes_into_the_list() {
        let mut app = app_with_mods();
        let mut answer = |id: &str, answer: Option<Result<ModTranslations, String>>| {
            let (tx, rx) = channel();
            app.translations.asked.insert(id.into(), Some(rx));
            answer.into_iter().for_each(|answer| tx.send(answer).unwrap());
            drop(tx);
            app.poll_translation_search();
            assert!(app.translations.asked.is_empty(), "{id}");
            let names = app.translations.batch_results.iter().map(|r| r.mod_name.clone());
            (names.collect::<Vec<_>>(), app.translations.answers[id].is_ok())
        };
        assert_eq!(
            answer("m", Some(Ok(found("m", &["1"], false)))),
            (vec!["m".into()], true)
        );
        assert_eq!(
            answer("b", Some(Ok(found("b", &["2"], false)))),
            (vec!["b".into(), "m".into()], true)
        );
        assert_eq!(
            answer("a", Some(Ok(found("a", &[], false)))),
            (vec!["b".into(), "m".into()], true)
        );
        assert_eq!(
            answer("m", Some(Ok(found("m", &[], false)))),
            (vec!["b".into()], true),
            "gone since"
        );
        assert_eq!(answer("c", Some(Err("no net".into()))), (vec!["b".into()], false));
        assert_eq!(answer("d", None), (vec!["b".into()], false), "the search broke down");
    }

    /// 23.12.2026: the list named the package ID of the mod.
    #[test]
    fn an_installed_translation_names_its_mod() {
        let mut app = app_with_mods();
        app.translations.section = TranslationsSection::Installed;
        let mut screen = Screen::new(1100.0, 700.0, 1.0);
        screen.draw(|ui| render_translations_view(&mut app, ui));
        let (name, title) = (screen.text("Beta"), screen.text("Beta Russian Language Pack"));
        assert!(name.right() < title.left() && !screen.shows("x.beta") && !screen.shows("X.Beta"));
        // Its switch stands before the two buttons at the end of the row.
        let pack = app.translations_for_target_lang()[0].clone();
        let is_on = |app: &App| {
            app.active_mods
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&pack.package_id))
        };
        assert!(!is_on(&app) && app.original_is_on(&pack));
        for x in (940..1080).step_by(4) {
            if !is_on(&app) {
                let place = egui::pos2(x as f32, name.center().y);
                screen.click(place, |ui| render_translations_view(&mut app, ui));
            }
        }
        assert!(is_on(&app));
        app.turn_translation(&pack.package_id, false);
        assert!(!is_on(&app));
        // Without the mod itself the switch has no use.
        app.active_mods.retain(|id| !id.eq_ignore_ascii_case("x.beta"));
        assert!(!app.original_is_on(&pack));
        app.translations.installed_query = "gamma".into();
        screen.draw(|ui| render_translations_view(&mut app, ui));
        assert!(!screen.shows("Beta"));
    }

    #[test]
    fn the_translations_page_fits_small_windows() {
        let mut app = app_with_mods();
        app.all_mods[0].name = "A long name of a mod ".repeat(5);
        app.translations.keep(found("x.gamma", &["7", "8"], true));
        app.translations.folded.insert("x.gamma".into(), true);
        app.translations.batch_searched = true;
        let sections = [TranslationsSection::Mods, TranslationsSection::Installed];
        for (width, text_scale) in [(576.0, 1.0), (576.0, 1.5), (800.0, 1.5), (1100.0, 1.0)] {
            for section in sections {
                app.translations.section = section;
                let mut screen = Screen::new(width, 440.0, text_scale);
                screen.draw(|ui| render_translations_view(&mut app, ui));
                assert_eq!(
                    screen.unreadable(),
                    Vec::<String>::new(),
                    "{width} {text_scale} {section:?}"
                );
            }
        }
    }

    /// 30.11.2026: "Tick all" ticked every translation of every mod, and with them the ones
    /// the user had unticked: 75 duplicates were subscribed to.
    #[test]
    fn one_translation_per_mod_is_ticked() {
        let mut app = App::build(None);
        app.workshop_index = None;
        app.translations.batch_results = vec![
            found("two to choose from", &["1", "2", "3"], false),
            found("translated already", &["4"], true),
            found("unticked by the user", &["5", "6"], false),
            found("sent to Steam", &["7", "8"], false),
            found("the same item as the first", &["1"], false),
        ];
        app.translations.batch_checked.clear();
        app.translations.batch_subscribed = ["8".to_string()].into();
        app.tick_translation("5", true);
        app.tick_translation("5", false);
        app.tick_best_translations();
        assert_eq!(app.translations.batch_checked, ["1".to_string()].into());

        // "Untick all" and "Tick the best" again: the same, and no more.
        app.translations.batch_checked.clear();
        app.tick_best_translations();
        assert_eq!(app.translations.batch_checked, ["1".to_string()].into());

        // The user may still take several, or change their mind.
        app.tick_translation("2", true);
        app.tick_translation("5", true);
        assert_eq!(app.translations.batch_checked.len(), 3);
        assert!(!app.translations.batch_rejected.contains("5"));
    }

    /// 22.12.2026: before the first search the tab said that every active mod had the language,
    /// and after a change of language it showed the previous search's "none found".
    #[test]
    fn nothing_is_said_about_mods_that_were_not_searched() {
        let mut app = App::build(None);
        app.active_mods.clear();
        assert_eq!(app.translations.why_empty(), NoTranslations::NotSearched);

        // No active mods: known without asking Steam, but only once asked for.
        app.start_batch_translation_search();
        assert!(!app.is_batch_searching());
        assert_eq!(app.translations.why_empty(), NoTranslations::NothingToSearch);

        app.translations.forget_found();
        assert_eq!(app.translations.why_empty(), NoTranslations::NotSearched);
    }

    #[test]
    fn a_silent_steam_is_not_a_missing_translation() {
        let mut app = App::build(None);
        app.translations.batch_searched = true;
        let mut search = |errors: usize| {
            let (tx, rx) = channel();
            app.translations.batch_rx = Some(rx);
            assert_eq!(app.translations.why_empty(), NoTranslations::Searching);
            tx.send(BatchSearchMsg::Progress { done: 2, total: 5 }).unwrap();
            tx.send(BatchSearchMsg::Done {
                searched: 2,
                errors,
                cancelled: true,
            })
            .unwrap();
            app.poll_batch_search();
            app.translations.why_empty()
        };
        assert_eq!(search(2), NoTranslations::NoAnswer);
        assert_eq!(search(1), NoTranslations::NotFound, "one mod was checked");
        assert_eq!(search(0), NoTranslations::NotFound);
    }
}
