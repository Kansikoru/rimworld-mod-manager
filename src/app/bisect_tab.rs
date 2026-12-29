//! Broken-mod search (F8): the wizard's state and its steps.

use super::*;

/// State of the broken-mod search. The session is saved to bisect.json after every change,
/// so it survives closing the program in the middle.
pub struct BisectUiState {
    /// RWMM_TAB=bisect: open the broken-mod search once the mods are scanned (screenshots).
    pub(super) open_after_scan: bool,
    pub open: bool,
    pub session: Option<crate::bisect::Bisect>,
    /// Setup screen: mods ticked as "never turn off" (lowercase IDs).
    pub keep: Option<std::collections::HashSet<String>>,
    pub filter: String,
    /// Why the last wizard action didn't run (game running, unsaved order...).
    pub note: Option<String>,
    /// Watches for RimWorld to exit after a bisect launch and analyzes Player.log.
    pub(super) watch_rx: Option<Receiver<Option<LogReport>>>,
}

impl App {
    /// RimWorld closed after a bisect launch: answer the step from its log when the log is clear.
    pub(super) fn poll_bisect_watch(&mut self) {
        let report = match take_finished(&mut self.bisect.watch_rx) {
            Some(Ok(Some(report))) => report,
            // The player answers this step.
            Some(Err(TaskLost)) => {
                self.bisect.note = Some(task_lost());
                return;
            }
            Some(Ok(None)) | None => return,
        };
        // Only a clear log answers by itself: a crash = "still there", not a single
        // error = "gone". Errors without a crash are in almost every RimWorld log,
        // working ones too, so then the player answers (the search would otherwise
        // end on an innocent mod).
        let answer = if report.has_hard_crash {
            Some(true)
        } else if report.total_errors == 0 && report.culprits.is_empty() {
            Some(false)
        } else {
            None
        };
        let errors = report.total_errors;
        self.analyzer.report = Some(report);
        self.analyzer.reload_companion_files(self.mods_config_path.as_deref());
        if self
            .bisect
            .session
            .as_ref()
            .is_some_and(|s| s.applied && s.outcome().is_none())
        {
            let note = match answer {
                Some(problem) => {
                    self.bisect_answer(problem);
                    let key = if problem {
                        TranslationKey::BisectAutoYes
                    } else {
                        TranslationKey::BisectAutoNo
                    };
                    self.i18n.get(key).to_string()
                }
                None => fmt(self.i18n.get(TranslationKey::BisectAutoUnsure), &[&errors.to_string()]),
            };
            self.bisect.note = Some(note);
        }
    }

    /// Opens the search window: the running search, or the setup for a new one.
    pub fn open_bisect(&mut self) {
        self.bisect.open = true;
        self.bisect.note = None;
        if self.bisect.session.is_none() && self.bisect.keep.is_none() {
            self.bisect.keep = Some(self.bisect_default_keep());
        }
    }

    /// Never turned off by default: Core and DLC, Harmony / Prepatcher, frameworks.
    pub(super) fn bisect_default_keep(&self) -> std::collections::HashSet<String> {
        self.saved_active_mods
            .iter()
            .filter(|id| {
                let lower = id.to_lowercase();
                lower == "ludeon.rimworld"
                    || lower.starts_with("ludeon.rimworld.")
                    || lower == "brrainz.harmony"
                    || lower == "zetrith.prepatcher"
                    || lower == crate::companion::PACKAGE_ID
                    || self
                        .find_mod(id)
                        .is_some_and(|m| self.is_official_mod(m) || m.categories.contains(&ModCategory::Framework))
            })
            .map(|id| id.to_lowercase())
            .collect()
    }

    /// What each mod of `ids` needs among `ids` (alternatives and Prepatcher-for-Harmony count).
    pub fn bisect_requirements(&self, ids: &[String]) -> std::collections::BTreeMap<String, Vec<String>> {
        // The copy from Steam is listed as `id_steam` next to a local one; it is asked for as `id`.
        let present: std::collections::HashMap<String, String> = ids
            .iter()
            .map(|i| (crate::mod_content::plain_id(i), i.to_lowercase()))
            .collect();
        let mut out = std::collections::BTreeMap::new();
        for id in ids {
            let Some(m) = self.find_mod(id) else { continue };
            let mut needs: Vec<String> = Vec::new();
            for dep in &m.dependencies {
                let dep = dep.trim().to_lowercase();
                let declared = m.dependency_alternatives.get(&dep).cloned().unwrap_or_default();
                let choice = std::iter::once(dep.clone())
                    .chain(declared.into_iter().map(|a| a.to_lowercase()))
                    .chain(
                        crate::dependencies::dependency_substitutes(&dep)
                            .iter()
                            .map(|s| s.to_string()),
                    )
                    .find_map(|candidate| present.get(&crate::mod_content::plain_id(&candidate)).cloned());
                if let Some(c) = choice {
                    needs.push(c);
                }
            }
            if !needs.is_empty() {
                out.insert(id.to_lowercase(), needs);
            }
        }
        out
    }

    pub(super) fn persist_bisect(&self) {
        let path = bisect_session_path();
        match &self.bisect.session {
            Some(search) => {
                if let Ok(text) = serde_json::to_string(search) {
                    let _ = crate::fs_util::write_atomic(&path, text);
                }
            }
            None => {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Why a step can't run now: the game is open, or the list has unsaved changes.
    pub(super) fn bisect_blocker(&self, check_unsaved: bool) -> Option<String> {
        let t = self.i18n;
        if self.mods_config_path.is_none() {
            return Some(t.get(TranslationKey::BisectNoConfig).to_string());
        }
        if check_unsaved && self.has_unsaved_changes() {
            return Some(t.get(TranslationKey::BisectUnsaved).to_string());
        }
        if crate::game_install::is_game_running() {
            return Some(t.get(TranslationKey::BisectCloseGame).to_string());
        }
        None
    }

    /// Starts a search from the load order the game uses now, keeping the ticked mods on.
    /// The current order is saved as a modpack first, so it can always be brought back.
    pub fn start_bisect(&mut self) {
        if let Some(why) = self.bisect_blocker(true) {
            self.bisect.note = Some(why);
            return;
        }
        let original = self.saved_active_mods.clone();
        // At the end nobody could bring it back.
        if let Err(e) = crate::mods_config::require_core(&original) {
            self.bisect.note = Some(e);
            return;
        }
        let requires = self.bisect_requirements(&original);
        let search = new_search(&original, self.bisect.keep.clone().unwrap_or_default(), &requires);

        // "Before the search" modpack (overwritten each time).
        if let Some(dir) = self.modlists_folder() {
            let name = self.i18n.get(TranslationKey::BisectBackupSetName);
            let entries = self.modlist_entries();
            let version = self.game_version_for_sets();
            if crate::modlists::write_rml(&crate::modlists::path_for(&dir, name), &version, &entries).is_ok() {
                self.refresh_modlists();
            }
        }
        self.bisect.session = Some(search);
        self.bisect.keep = None;
        self.bisect.note = None;
        self.persist_bisect();
    }

    /// Writes the current test's load order to ModsConfig.xml, and starts the game if asked.
    pub fn bisect_apply(&mut self, launch: bool) {
        if let Some(why) = self.bisect_blocker(false) {
            self.bisect.note = Some(why);
            return;
        }
        let (Some(search), Some(config)) = (self.bisect.session.as_ref(), self.mods_config_path.clone()) else {
            return;
        };
        let enabled = search.enabled();
        // One backup at the first launch; later steps don't push real backups out.
        let first = search.history.is_empty() && !search.applied;
        let written = if first {
            save_active_mods(&config, &enabled, self.steam_paths.game_version.as_deref())
        } else {
            crate::mods_config::write_active_mods(&config, &enabled, self.steam_paths.game_version.as_deref())
        };
        if let Err(e) = written {
            self.bisect.note = Some(e);
            return;
        }
        self.skip_save_check = true;
        self.active_mods = enabled.clone();
        self.remember_saved_order(&enabled);
        self.validate_deps();
        if let Some(search) = self.bisect.session.as_mut() {
            search.applied = true;
        }
        self.bisect.note = None;
        self.persist_bisect();
        if launch {
            self.launch_game_now();
            self.start_bisect_game_watch();
        }
    }

    /// F8: watches for the game process to exit after a bisect launch, then analyzes Player.log.
    pub(super) fn start_bisect_game_watch(&mut self) {
        self.bisect.watch_rx = Some(self.spawn_game_log_watch());
    }

    pub fn bisect_watching_game(&self) -> bool {
        self.bisect.watch_rx.is_some()
    }

    pub fn bisect_answer(&mut self, problem: bool) {
        self.bisect.watch_rx = None;
        if let Some(search) = self.bisect.session.as_mut() {
            search.answer(problem);
            self.bisect.note = None;
            self.persist_bisect();
        }
    }

    pub fn bisect_step_back(&mut self) {
        self.bisect.watch_rx = None;
        if let Some(search) = self.bisect.session.as_mut() {
            search.step_back();
            self.bisect.note = None;
            self.persist_bisect();
        }
    }

    /// Ends the search: brings the original load order back, without the found mods and
    /// what needs them if `turn_off_found`.
    pub fn bisect_finish(&mut self, turn_off_found: bool) {
        if let Some(why) = self.bisect_blocker(false) {
            self.bisect.note = Some(why);
            return;
        }
        let Some(search) = self.bisect.session.as_ref() else {
            return;
        };
        let Some(config) = self.mods_config_path.clone() else {
            return;
        };
        let t = self.i18n;
        let mut order = search.original.clone();
        let mut message = t.get(TranslationKey::BisectRestored).to_string();
        if turn_off_found {
            if let Some(crate::bisect::Outcome::Found(found)) = search.outcome() {
                let mut off: Vec<String> = found.clone();
                off.extend(search.dependents_of(found));
                order.retain(|id| !off.contains(id));
                message = fmt(t.get(TranslationKey::BisectTurnedOff), &[&off.len().to_string()]);
            }
        }
        if let Err(e) = save_active_mods(&config, &order, self.steam_paths.game_version.as_deref()) {
            self.bisect.note = Some(e);
            return;
        }
        self.skip_save_check = true;
        self.active_mods = order.clone();
        self.remember_saved_order(&order);
        self.validate_deps();
        self.bisect.session = None;
        self.bisect.open = false;
        self.bisect.note = None;
        self.persist_bisect();
        self.status_message = message;
    }

    /// The setup screen is closed without starting.
    pub fn close_bisect_window(&mut self) {
        self.bisect.open = false;
        if self.bisect.session.is_some() {
            self.status_message = tr!(
                "Поиск виновника не закончен: вернуться к нему можно кнопкой под «Играть»",
                "The search for the broken mod isn't finished: go back to it with the button under Play",
                "故障模组搜索尚未完成：可通过“开始游戏”下方的按钮返回"
            )
            .to_string();
        }
        self.bisect.keep = None;
        self.bisect.note = None;
    }

    /// Launches a bisect search over the mods updated or added since the last good run (F9).
    pub fn start_bisect_on_updated(&mut self) {
        let Some(diff) = &self.analyzer.last_good_diff else {
            return;
        };
        let suspects = diff.updated.iter().chain(&diff.added).cloned().collect();
        self.start_bisect_among(suspects);
    }

    /// Searches among these mods only; the rest stay on as the base.
    /// A search under way is never replaced: its original order would be lost with it.
    pub fn start_bisect_among(&mut self, suspects: Vec<String>) {
        if self.bisect.session.is_some() || suspects.is_empty() {
            return;
        }
        let suspects = suspects.iter().map(|id| id.to_lowercase()).collect();
        self.bisect.keep = Some(keep_all_but(&self.active_mods, &suspects));
        self.start_bisect();
        self.bisect.open = true;
    }
}

/// Everything but the suspects stays on; Core does even as one (a game update "updates" it).
fn keep_all_but(active: &[String], suspects: &HashSet<String>) -> HashSet<String> {
    active
        .iter()
        .map(|id| id.to_lowercase())
        .filter(|id| !suspects.contains(id) || is_protected_package_id(id))
        .collect()
}

fn new_search(
    original: &[String],
    keep: HashSet<String>,
    requires: &std::collections::BTreeMap<String, Vec<String>>,
) -> crate::bisect::Bisect {
    crate::bisect::Bisect::new(original, &with_protected(keep, original), requires)
}

/// The mods kept on, with those the game can't start without, whatever was ticked.
fn with_protected(keep: HashSet<String>, original: &[String]) -> Vec<String> {
    let protected = original.iter().filter(|id| is_protected_package_id(id));
    let mut keep: Vec<String> = keep.into_iter().chain(protected.map(|id| id.to_lowercase())).collect();
    keep.sort();
    keep.dedup();
    keep
}

fn bisect_session_path() -> PathBuf {
    crate::game_install::manager_data_dir().join("bisect.json")
}

/// An unfinished broken-mod search from an earlier run, if any.
pub(super) fn load_bisect_session() -> Option<crate::bisect::Bisect> {
    let text = std::fs::read_to_string(bisect_session_path()).ok()?;
    read_search(&text)
}

/// A search whose original order has no Core is none: that order is never written back, and the
/// window would have no way out.
fn read_search(text: &str) -> Option<crate::bisect::Bisect> {
    let search: crate::bisect::Bisect = serde_json::from_str(text).ok()?;
    crate::mods_config::require_core(&search.original).ok()?;
    Some(search)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_stays_on_also_as_a_suspect() {
        let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let active = ids(&["brrainz.harmony", "Ludeon.RimWorld", "a.mod"]);
        let suspects: HashSet<String> = ids(&["ludeon.rimworld", "a.mod"]).into_iter().collect();
        let keep = keep_all_but(&active, &suspects);
        assert_eq!(keep, ids(&["brrainz.harmony", "ludeon.rimworld"]).into_iter().collect());
        // Unticked by hand: kept all the same.
        assert_eq!(with_protected(HashSet::new(), &active), ["ludeon.rimworld"]);
        let kept = with_protected(["a.mod".to_string()].into(), &active);
        assert_eq!(kept, ["a.mod", "ludeon.rimworld"]);
    }

    #[test]
    fn a_search_under_way_is_not_replaced() {
        let mut app = App::build(None);
        let order = ["ludeon.rimworld", "a.mod", "b.mod"].map(String::from);
        let search = crate::bisect::Bisect::new(&order, &order[..1], &Default::default());
        app.bisect.session = Some(search.clone());
        app.bisect.keep = None;
        app.analyzer.last_good_diff = Some(crate::last_good::LastGoodDiff {
            updated: vec!["a.mod".into()],
            added: Vec::new(),
            removed: Vec::new(),
            order_changed: false,
        });
        // A search saved on this computer would have opened it.
        app.bisect.open = false;
        app.start_bisect_on_updated();
        assert_eq!(app.bisect.session, Some(search));
        assert!(app.bisect.keep.is_none() && !app.bisect.open);
    }

    #[test]
    fn a_search_that_can_not_be_undone_is_none() {
        let text = |order: &[&str]| {
            let order: Vec<String> = order.iter().map(|s| s.to_string()).collect();
            serde_json::to_string(&crate::bisect::Bisect::new(&order, &[], &Default::default())).unwrap()
        };
        assert!(read_search(&text(&["Ludeon.RimWorld", "a.mod"])).is_some());
        for bad in [text(&[]), text(&["a.mod", "b.mod"]), "{}".into(), String::new()] {
            assert!(read_search(&bad).is_none(), "{bad}");
        }

        // Nor is one begun: no search, and no modpack "before the search" of a list that is none.
        for order in [vec![], vec!["a.mod".to_string()]] {
            let mut app = App::build(None);
            app.bisect.session = None;
            app.active_mods = order.clone();
            app.remember_saved_order(&order);
            app.bisect.keep = Some(HashSet::new());
            app.start_bisect();
            assert!(app.bisect.session.is_none() && app.bisect.note.is_some());
            assert!(!bisect_session_path().exists());
            let name = app.i18n.get(TranslationKey::BisectBackupSetName);
            assert!(app
                .modlists_folder()
                .is_none_or(|dir| !crate::modlists::path_for(&dir, name).exists()));
        }
    }

    /// The game has closed, and its report is not there (being written): the one shown stays.
    #[test]
    fn a_closed_game_takes_no_report_away() {
        let mut app = App::build(None);
        app.bisect.session = None;
        app.analyzer.companion_report = Some(Default::default());
        app.analyzer.tick_profile = Some(Default::default());
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Some(LogReport::default())).unwrap();
        app.bisect.watch_rx = Some(rx);
        app.poll_bisect_watch();
        assert!(app.analyzer.report.is_some() && app.bisect.watch_rx.is_none());
        assert!(app.analyzer.companion_report.is_some() && app.analyzer.tick_profile.is_some());
    }

    #[test]
    fn core_is_on_in_every_test() {
        let order = ["brrainz.harmony", "Ludeon.RimWorld", "a.mod", "b.mod", "c.mod"].map(String::from);
        // Every way to answer the first five tests, with nothing ticked to stay on.
        for answers in 0..32u32 {
            let mut search = new_search(&order, HashSet::new(), &Default::default());
            for step in 0..5 {
                let enabled = search.enabled();
                assert!(enabled.iter().any(|id| id == "ludeon.rimworld"), "{enabled:?}");
                search.answer(answers & (1 << step) != 0);
            }
        }
    }
}
