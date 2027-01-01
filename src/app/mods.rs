//! Mod lists, filters and load-order actions.

use super::*;

/// The mod has the game's language `folder`: a folder of the same name, or of the short one
/// ("Russian" for "Russian (Русский)"), which the game takes as well.
pub(super) fn has_language_folder(m: &ModInfo, folder: &str) -> bool {
    let short = |name: &str| name.split(" (").next().unwrap_or(name).trim().to_lowercase();
    m.languages.iter().any(|l| short(l) == short(folder))
}

/// Undo / redo of the active list (F9 of the plan, item 23).
#[derive(Debug, Default)]
pub struct ActiveHistory {
    /// Earlier orders, oldest first; undone ones.
    pub undo: Vec<Vec<String>>,
    pub redo: Vec<Vec<String>>,
    /// The list as of the last look (`None` before the first one: nothing to compare).
    seen: Option<Vec<String>>,
}

impl ActiveHistory {
    const MAX_STEPS: usize = 100;

    /// Looks at the list once a frame; a change becomes an undo step (and drops the redo
    /// steps). Returns the list as it was before the change.
    pub fn observe(&mut self, current: &[String]) -> Option<Vec<String>> {
        let Some(seen) = self.seen.as_ref() else {
            self.seen = Some(current.to_vec());
            return None;
        };
        if seen == current {
            return None;
        }
        let before = self.seen.replace(current.to_vec())?;
        self.undo.push(before.clone());
        if self.undo.len() > Self::MAX_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
        Some(before)
    }

    /// The list read from disk, not an edit: nothing to undo for it.
    pub fn settle(&mut self, current: &[String]) {
        self.seen = Some(current.to_vec());
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// The list before the last change; `current` becomes a redo step.
    pub fn undo(&mut self, current: &[String]) -> Option<Vec<String>> {
        let prev = self.undo.pop()?;
        self.redo.push(current.to_vec());
        self.seen = Some(prev.clone());
        Some(prev)
    }

    pub fn redo(&mut self, current: &[String]) -> Option<Vec<String>> {
        let next = self.redo.pop()?;
        self.undo.push(current.to_vec());
        self.seen = Some(next.clone());
        Some(next)
    }
}

impl App {
    /// A mod of the game's Mods folder: not from Workshop and not Core/DLC.
    pub fn is_local_mod(&self, m: &ModInfo) -> bool {
        m.origin == crate::models::ModOrigin::Local && !self.is_official_mod(m)
    }

    /// The "updates", "no support for this version" and "local" filters of the mod lists.
    pub fn passes_extra_filters(&self, m: Option<&ModInfo>, game_mm: Option<&str>) -> bool {
        let has_update = m.is_some_and(|m| self.mod_update(&m.package_id).is_some());
        let lacks_version = m.is_some_and(|m| crate::version_check::supports_version(m, game_mm) == Some(false));
        let local = m.is_some_and(|m| self.is_local_mod(m));
        let workshop = m.is_some_and(|m| self.is_workshop_mod(m));
        let colored = self.color_filter.is_empty()
            || m.and_then(|m| self.mod_colors.get(&m.package_id.to_lowercase()))
                .is_some_and(|c| self.color_filter.contains(c));
        (has_update || !self.filter_updates)
            && (lacks_version || !self.filter_no_version)
            && (local || !self.filter_local)
            && (workshop || !self.filter_workshop)
            && colored
            && (self.dlc_filter.is_empty()
                || m.is_some_and(|m| required_dlcs(m).iter().any(|d| self.dlc_filter.contains(d))))
    }

    /// A Steam Workshop subscription (not Core/DLC).
    pub fn is_workshop_mod(&self, m: &ModInfo) -> bool {
        m.origin == crate::models::ModOrigin::Workshop && !self.is_official_mod(m)
    }

    /// Whether a chip filter applies to both mod lists.
    pub fn filters_on(&self) -> bool {
        !self.category_filter.is_empty()
            || self.filter_updates
            || self.filter_no_version
            || self.filter_local
            || self.filter_workshop
            || !self.color_filter.is_empty()
            || !self.dlc_filter.is_empty()
    }

    pub(crate) fn available_mods_filtered(&self) -> bool {
        self.filters_on() || self.searching(&self.available_search_query)
    }

    pub(crate) fn active_mods_filtered(&self) -> bool {
        self.filters_on() || self.searching(&self.active_search_query)
    }

    /// Something is typed in the search above both lists or in the list's `own` one.
    fn searching(&self, own: &str) -> bool {
        [&self.mod_search_query, own].iter().any(|q| !q.trim().is_empty())
    }

    /// What a list is searched for: the search above both lists and the list's `own` one.
    fn queries(&self, own: &str) -> [String; 2] {
        [&self.mod_search_query, own].map(|q| q.trim().to_lowercase())
    }

    /// A mod has to match both searches: by its name, ID, author or the player's note.
    fn mod_shown(&self, m: Option<&ModInfo>, id: &str, queries: &[String; 2], game_mm: Option<&str>) -> bool {
        let text_ok = queries.iter().all(|query| {
            query.is_empty()
                || id.to_lowercase().contains(query)
                || self.notes.mention(id, query)
                || m.is_some_and(|m| m.name_lower.contains(query) || m.author.to_lowercase().contains(query))
        });
        text_ok && (!self.filters_on() || (self.passes_category_filter(m) && self.passes_extra_filters(m, game_mm)))
    }

    /// The available mod count before filtering, and the rows shown after filtering
    /// (`copies::row_mod`): next to a mod its copies the game doesn't list.
    pub(crate) fn visible_available_rows(&self) -> (usize, Vec<usize>) {
        // `<id>_steam` is a mod of its own only next to a copy in the Mods folder.
        let active: HashSet<_> = self
            .active_mods
            .iter()
            .map(|id| self.find_mod(id).map_or(id, |m| &m.package_id).to_lowercase())
            .collect();
        let queries = self.queries(&self.available_search_query);
        let game_mm = self.steam_paths.game_major_minor();
        let mut spares: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, m) in crate::app::copies::spares(&self.duplicate_mods).enumerate() {
            let of = spares.entry(crate::mod_content::plain_id(&m.package_id)).or_default();
            of.push(self.all_mods.len() + i);
        }
        let mut total = 0;
        let mut shown = Vec::new();
        for (i, m) in self.all_mods.iter().enumerate() {
            let own = (!active.contains(&m.package_id.to_lowercase())).then_some(i);
            let copies = match spares.is_empty() {
                true => None,
                false => spares.remove(&crate::mod_content::plain_id(&m.package_id)),
            };
            for row in own.into_iter().chain(copies.into_iter().flatten()) {
                let Some(m) = crate::app::copies::row_mod(&self.all_mods, &self.duplicate_mods, row) else {
                    continue;
                };
                total += 1;
                if self.mod_shown(Some(m), &m.package_id, &queries, game_mm.as_deref()) {
                    shown.push(row);
                }
            }
        }
        (total, shown)
    }

    /// The indices of the active mods shown on screen, in load order.
    pub(crate) fn visible_active_rows(&self) -> Vec<usize> {
        if !self.active_mods_filtered() {
            return (0..self.active_mods.len()).collect();
        }
        let queries = self.queries(&self.active_search_query);
        let game_mm = self.steam_paths.game_major_minor();
        self.active_mods
            .iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let m = self.find_mod(id);
                self.mod_shown(m, id, &queries, game_mm.as_deref()).then_some(i)
            })
            .collect()
    }

    // ----- Colour marks (F9 of the plan) -----

    /// Gives the mods `ids` the colour `color` (`None` takes it away) and saves the marks.
    pub fn set_mod_color(&mut self, ids: &[String], color: Option<crate::mod_colors::ModColor>) {
        crate::mod_colors::set(&mut self.mod_colors, ids, color);
        if let Err(e) = crate::mod_colors::save(&crate::mod_colors::marks_path(), &self.mod_colors) {
            self.status_message = fmt(self.i18n.get(TranslationKey::ColorSaveFailed), &[&e.to_string()]);
        }
        // A colour nobody has any more can't stay a filter.
        let used: std::collections::HashSet<_> = self.mod_colors.values().copied().collect();
        self.color_filter.retain(|c| used.contains(c));
    }

    /// Keeps the player's note on a mod.
    pub fn set_note(&mut self, id: &str, note: &str) {
        self.notes.set(id, note);
        self.save_notes();
    }

    /// Calls a colour mark by a name of the player's own; an empty one brings its own back.
    pub fn name_color(&mut self, color: crate::mod_colors::ModColor, name: &str) {
        self.notes.name_color(color, name);
        self.save_notes();
    }

    fn save_notes(&mut self) {
        if let Err(e) = crate::fs_util::save_json(&crate::mod_notes::path(), &self.notes) {
            self.status_message = tr!(
                "Не удалось сохранить заметки: {}",
                "Couldn't save the notes: {}",
                "无法保存备注：{}",
                e
            );
        }
    }

    /// Shows the card of a mod with the cursor in its note.
    pub fn write_note(&mut self, id: &str) {
        self.selected_mod_ids = [id.to_string()].into();
        self.selected_mod_id = Some(id.to_string());
        self.is_details_panel_visible = true;
        // The card is under this list, where only one fits.
        self.mods_show_active = true;
        self.focus_note = true;
    }

    pub fn mod_color(&self, id: &str) -> Option<crate::mod_colors::ModColor> {
        self.mod_colors.get(&id.to_lowercase()).copied()
    }

    /// Installed mods (not Core/DLC) with the colour `color`, for deleting a whole group.
    pub fn mods_with_color(&self, color: crate::mod_colors::ModColor) -> Vec<String> {
        self.all_mods
            .iter()
            .filter(|m| !self.is_official_mod(m) && self.mod_color(&m.package_id) == Some(color))
            .map(|m| m.package_id.clone())
            .collect()
    }

    // ----- Order of the available mods (F9 of the plan) -----

    /// Chooses the order; loads what it needs the first time (Steam's Workshop details,
    /// folder sizes in the background, folder dates at once).
    pub fn set_inactive_sort(&mut self, sort: InactiveSort) {
        self.inactive_sort = sort;
        if sort.needs_workshop() && self.workshop_stats.is_none() && self.workshop_stats_rx.is_none() {
            let ids: Vec<String> = self
                .all_mods
                .iter()
                .filter(|m| !self.is_official_mod(m))
                .filter_map(workshop_id_of)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            if ids.is_empty() {
                self.workshop_stats = Some(HashMap::new());
            } else {
                self.workshop_stats_rx = Some(self.spawn_task(move || crate::mod_updates::fetch_details(&ids)));
            }
        }
        if sort == InactiveSort::Size && self.mod_sizes.is_none() && self.mod_sizes_rx.is_none() {
            let dirs: Vec<(String, PathBuf)> = self
                .all_mods
                .iter()
                .map(|m| (m.package_id.to_lowercase(), m.dir_path.clone()))
                .collect();
            self.mod_sizes_rx =
                Some(self.spawn_task(move || dirs.into_iter().map(|(id, dir)| (id, folder_size(&dir))).collect()));
        }
        if sort == InactiveSort::Added && self.mod_added.is_none() {
            self.mod_added = Some(
                self.all_mods
                    .iter()
                    .filter_map(|m| Some((m.package_id.to_lowercase(), folder_added(&m.dir_path)?)))
                    .collect(),
            );
        }
    }

    /// The data for the chosen order is still loading.
    pub fn inactive_sort_loading(&self) -> bool {
        match self.inactive_sort {
            s if s.needs_workshop() => self.workshop_stats_rx.is_some(),
            InactiveSort::Size => self.mod_sizes_rx.is_some(),
            _ => false,
        }
    }

    /// The number the chosen order sorts `m` by (bigger first); `None` goes to the end.
    pub fn inactive_sort_value(&self, m: &ModInfo) -> Option<u64> {
        let remote = || {
            let id = workshop_id_of(m)?;
            self.workshop_stats.as_ref()?.get(&id)
        };
        let key = m.package_id.to_lowercase();
        match self.inactive_sort {
            InactiveSort::Default | InactiveSort::Name => None,
            InactiveSort::Subscribers => remote().map(|r| r.subscriptions),
            InactiveSort::Updated => remote().map(|r| r.time_updated),
            InactiveSort::Size => self.mod_sizes.as_ref()?.get(&key).copied(),
            InactiveSort::Added => self.mod_added.as_ref()?.get(&key).copied(),
        }
    }

    /// Puts the available mods in the chosen order (stable: equal ones keep their place).
    pub fn sort_inactive(&self, mods: &mut [&ModInfo]) {
        match self.inactive_sort {
            InactiveSort::Default => {}
            InactiveSort::Name => mods.sort_by(|a, b| a.name_lower.cmp(&b.name_lower)),
            _ => mods.sort_by_key(|m| std::cmp::Reverse(self.inactive_sort_value(m))),
        }
    }

    /// Adds a mod to the end of the load order unless it is already there (IDs are
    /// compared case-insensitively and stored in lower case, like ModsConfig.xml does).
    /// Returns whether it was added.
    pub fn activate_mod(&mut self, id: &str) -> bool {
        self.tell_of_spare(id);
        add_active_id(&mut self.active_mods, id)
    }

    /// "Enable All": every mod, or only the available mods the chips and the search show.
    pub fn activate_all_mods(&mut self) {
        let ids: Vec<_> = self
            .visible_available_rows()
            .1
            .into_iter()
            .filter_map(|row| self.all_mods.get(row).map(|m| m.package_id.clone()))
            .collect();
        // One copy of a mod is enough: the game turns the second one off.
        let one_each = crate::scanner::one_copy_each(&self.all_mods, &self.active_mods);
        let one_each: HashSet<String> = one_each.into_iter().map(|m| m.package_id).collect();
        let ids: Vec<_> = ids.into_iter().filter(|id| one_each.contains(id)).collect();
        let enabled: Vec<String> = ids.into_iter().filter(|id| self.activate_mod(id)).collect();
        self.turn_on_translations_of(&enabled);
        self.validate_deps();
    }

    /// "Disable All": every mod but Core, or only the active mods the chips and the search show.
    pub fn deactivate_all_mods(&mut self) {
        let mut shown = self.visible_active_rows().into_iter().peekable();
        let off: Vec<String> = self
            .active_mods
            .iter()
            .enumerate()
            .filter(|(row, _)| shown.next_if_eq(row).is_some())
            .map(|(_, id)| id.clone())
            .filter(|id| !is_protected_package_id(id))
            .collect();
        self.turn_off(&off);
        self.validate_deps();
    }

    /// Turns one mod off (incompatible pair in the dependency bar).
    pub fn deactivate_mod(&mut self, id: &str) {
        let before = self.active_mods.len();
        self.active_mods.retain(|a| !a.eq_ignore_ascii_case(id));
        if self.active_mods.len() != before {
            let name = self.mod_display_name(id);
            self.status_message = fmt(self.i18n.get(TranslationKey::DepTurnedOff), &[&name]);
            self.turn_off_translations_of(&[id.to_string()]);
            self.validate_deps();
        }
    }

    /// Whether the mod a translation is for is on, or isn't known.
    pub fn original_is_on(&self, translation: &ModInfo) -> bool {
        let of = translation
            .parent_package_id
            .as_deref()
            .map(crate::mod_content::plain_id);
        of.is_none_or(|of| self.active_mods.iter().any(|id| crate::mod_content::plain_id(id) == of))
    }

    /// The switch of an installed translation. One turned on goes to the end, after its mod.
    pub fn turn_translation(&mut self, id: &str, on: bool) {
        if !on {
            self.deactivate_mod(id);
        } else if self.activate_mod(id) {
            self.validate_deps();
            self.status_message = tr!(
                "Включён перевод: {} (порядок не сохранён)",
                "Translation turned on: {} (order not saved)",
                "已启用翻译：{}（排序未保存）",
                self.mod_display_name(id)
            );
        }
    }

    /// Turns `ids` off together with their translations; Core and the DLCs stay.
    pub fn turn_off(&mut self, ids: &[String]) {
        if remove_mods(&mut self.active_mods, ids) > 0 {
            self.turn_off_translations_of(ids);
        }
    }

    /// The mods `off` have just left the list: their translations leave it too, or they would
    /// ask for the mods back. Says so in the status line.
    fn turn_off_translations_of(&mut self, off: &[String]) {
        let left = crate::relations::translations_left_alone(&self.active_mods, off, &self.all_mods);
        if left.is_empty() {
            return;
        }
        remove_mods(&mut self.active_mods, &left);
        self.status_message = tr!(
            "Вместе с модом выключен его перевод: {} (порядок не сохранён)",
            "Turned off together with its translation: {} (order not saved)",
            "已连同其翻译一起关闭：{}（排序未保存）",
            self.short_mod_list(&left)
        );
    }

    /// The mods `ids` were just turned on: their translations into the game's language that
    /// are on disk are turned on with them. Says so in the status line.
    pub fn turn_on_translations_of(&mut self, ids: &[String]) {
        let Some(folder) = self.game_language() else { return };
        let on = self.add_translations_of(ids, |m| has_language_folder(m, &folder));
        if !on.is_empty() {
            self.status_message = tr!(
                "Вместе с модом включён его перевод: {} (порядок не сохранён)",
                "Turned on together with its translation: {} (order not saved)",
                "已连同其翻译一起启用：{}（排序未保存）",
                self.short_mod_list(&on)
            );
        }
    }

    /// Turns on the installed translations of the active mods `ids`, each after its mod.
    pub(super) fn add_translations_of(&mut self, ids: &[String], speaks: impl Fn(&ModInfo) -> bool) -> Vec<String> {
        let game = self.steam_paths.game_major_minor();
        let fits = |m: &ModInfo| crate::version_check::supports_version(m, game.as_deref()) != Some(false);
        let all = crate::scanner::one_copy_each(&self.all_mods, &self.active_mods);
        let on = crate::relations::translations_to_turn_on(&self.active_mods, ids, &all, speaks, fits);
        for id in &on {
            add_active_id(&mut self.active_mods, id);
        }
        on
    }

    /// The language folder the game is set to (`Russian (Русский)`). `None` for English: the
    /// mods are written in it.
    pub(super) fn game_language(&self) -> Option<String> {
        let prefs = self.mods_config_path.as_deref()?.with_file_name("Prefs.xml");
        let text = std::fs::read_to_string(prefs).ok()?;
        let folder = text
            .split_once("<langFolderName>")?
            .1
            .split_once("</langFolderName>")?
            .0;
        let folder = folder.trim();
        (!folder.is_empty() && !folder.eq_ignore_ascii_case("English")).then(|| folder.to_string())
    }

    /// Names of the first three of `ids`, and how many more there are.
    fn short_mod_list(&self, ids: &[String]) -> String {
        let mut names: Vec<String> = ids
            .iter()
            .take(3)
            .map(|id| format!("«{}»", self.mod_display_name(id)))
            .collect();
        if ids.len() > names.len() {
            names.push(format!("+{}", ids.len() - names.len()));
        }
        names.join(", ")
    }

    /// Auto-fix: a translation asks for a mod that is off and that an active mod is
    /// incompatible with. Turning the mod on would bring the conflict back, so the translation
    /// goes instead. Returns the translations turned off.
    pub(super) fn drop_translations_of_conflicting(&mut self) -> Vec<String> {
        use crate::mod_content::plain_id;
        let on: Vec<&ModInfo> = self.active_mods.iter().filter_map(|id| self.find_mod(id)).collect();
        let lists = |m: &ModInfo, id: &str| m.incompatible_with.iter().any(|x| plain_id(x) == plain_id(id));
        let asked: Vec<(&str, &ModInfo)> = self
            .dependency_report
            .problems
            .iter()
            .filter_map(|p| match p {
                DependencyProblem::Disabled {
                    dependent_id,
                    required_id,
                    ..
                } => Some((dependent_id.as_str(), self.find_mod(required_id)?)),
                _ => None,
            })
            .collect();
        // A mod that isn't a translation needs it as well: it is turned on for that one.
        let needed_anyway = |id: &str| {
            asked.iter().any(|(by, m)| {
                m.package_id.eq_ignore_ascii_case(id) && self.find_mod(by).is_some_and(|m| m.translation_of.is_none())
            })
        };
        let off: Vec<String> = asked
            .iter()
            .map(|(_, m)| *m)
            .filter(|m| !needed_anyway(&m.package_id))
            .filter(|m| on.iter().any(|a| lists(a, &m.package_id) || lists(m, &a.package_id)))
            .map(|m| m.package_id.clone())
            .collect();
        let left = crate::relations::translations_left_alone(&self.active_mods, &off, &self.all_mods);
        remove_mods(&mut self.active_mods, &left);
        left
    }

    /// Puts an active mod right after another one (a dependency it has to load after), then
    /// checks the dependencies again. The `_steam` copy of either counts as the same mod.
    pub fn move_mod_after(&mut self, id: &str, after: &str) {
        let same = |a: &str, b: &str| {
            let (a, b) = (a.to_lowercase(), b.to_lowercase());
            a == b || a.strip_suffix("_steam") == Some(&b) || b.strip_suffix("_steam") == Some(&a)
        };
        let Some(from) = self.active_mods.iter().position(|m| same(m, id)) else {
            return;
        };
        let moved = self.active_mods.remove(from);
        let Some(target) = self.active_mods.iter().position(|m| same(m, after)) else {
            self.active_mods.insert(from, moved);
            return;
        };
        self.active_mods.insert(target + 1, moved);
        let pair = (id.to_lowercase(), after.to_lowercase());
        if !self.order_moves.contains(&pair) {
            self.order_moves.push(pair);
        }
        self.validate_deps();
    }

    /// The wrong order of `id` above `required` comes back after "Move after it" already
    /// moved one of the two after the other: the moves go round in a circle.
    pub fn order_goes_round(&self, id: &str, required: &str) -> bool {
        let (id, required) = (id.to_lowercase(), required.to_lowercase());
        self.order_moves
            .iter()
            .any(|(moved, after)| (*moved == id && *after == required) || (*moved == required && *after == id))
    }

    /// "Don't show again": the order of these two mods is never reported again (until the
    /// player takes it back in Settings).
    pub fn ignore_order_for_good(&mut self, a_id: &str, a_name: &str, b_id: &str, b_name: &str) {
        let mut pairs = self.ignored_order.clone();
        crate::dependency_ignore::add(
            &mut pairs,
            crate::dependency_ignore::IgnoredPair::new(a_id, a_name, b_id, b_name),
        );
        if let Err(e) = crate::dependency_ignore::save(&crate::dependency_ignore::path(), &pairs) {
            self.status_message = tr!(
                "Не удалось запомнить: {}",
                "Could not remember it: {}",
                "无法保存：{}",
                e
            );
            return;
        }
        self.ignored_order = pairs;
        self.validate_deps();
        self.status_message = tr!(
            "Порядок «{}» и «{}» больше не проверяется. Вернуть можно в Настройках, «Порядок загрузки»",
            "The order of \"{}\" and \"{}\" is no longer checked. Take it back in Settings, \"Load order\"",
            "不再检查「{}」和「{}」的顺序。可在设置的“加载顺序”中恢复",
            a_name,
            b_name
        );
    }

    /// Settings: the order of the pair at `index` is checked again; `None`, of every pair.
    pub fn unignore_order(&mut self, index: Option<usize>) {
        let mut pairs = self.ignored_order.clone();
        match index {
            Some(i) if i < pairs.len() => {
                pairs.remove(i);
            }
            Some(_) => return,
            None => pairs.clear(),
        }
        if let Err(e) = crate::dependency_ignore::save(&crate::dependency_ignore::path(), &pairs) {
            self.status_message = tr!("Не удалось сохранить: {}", "Could not save: {}", "无法保存：{}", e);
            return;
        }
        self.ignored_order = pairs;
        self.validate_deps();
    }

    /// The load order differs from ModsConfig.xml on disk.
    pub fn has_unsaved_changes(&self) -> bool {
        self.active_mods.len() != self.saved_active_mods.len()
            || self
                .active_mods
                .iter()
                .zip(&self.saved_active_mods)
                .any(|(a, s)| !a.eq_ignore_ascii_case(s))
    }

    pub(super) fn remember_saved_order(&mut self, on_disk: &[String]) {
        self.saved_active_mods = on_disk.iter().map(|s| s.to_lowercase()).collect();
    }

    pub fn validate_deps(&mut self) {
        self.dependency_report = validate_dependencies(&self.active_mods, &self.all_mods);
        let hidden = &self.ignored_order;
        self.dependency_report
            .problems
            .retain(|p| !crate::dependency_ignore::hides(hidden, p));
        self.trigger_vram_check();
        self.refresh_last_good_diff();
    }

    pub fn sort_active_mods(&mut self) {
        self.active_mods = sort_load_order_with_db(&self.active_mods, &self.all_mods, Some(&self.community_db));
        self.dep_alert_ignored.clear();
        self.ignore_needs(false);
        self.validate_deps();
        self.status_message = self.i18n.get(TranslationKey::AppSortedMsg).to_string();
    }

    /// "Ignore" on the dependency alert: hides it for its current problems.
    pub fn ignore_dependency_alert(&mut self) {
        self.dep_alert_ignored = self.dependency_report.problems.clone();
        self.ignore_needs(true);
    }

    /// The dependency alert is shown: there are problems, and not only ignored ones.
    pub fn dependency_alert_shown(&self) -> bool {
        let problems = &self.dependency_report.problems;
        problems.iter().any(|p| !self.dep_alert_ignored.contains(p)) || self.needs_to_tell()
    }

    /// Name of an installed mod, or the ID as given.
    fn mod_name_or_id(&self, id: &str) -> String {
        lookup_mod(&self.mod_index, &self.all_mods, id).map_or_else(|| id.to_string(), |m| m.name.clone())
    }

    /// "Remember this place in the load order": own rules that make every sort leave the
    /// active mod `id` where it stands now (`user_order::pin_place`).
    pub fn pin_mod_place(&mut self, id: &str) {
        use crate::user_order::PinOutcome;
        let name = self.mod_name_or_id(id);
        let t = self.i18n;
        let outcome = crate::user_order::pin_place(&self.active_mods, &self.all_mods, &mut self.community_db, id);
        self.status_message = match outcome {
            PinOutcome::AlreadyThere => fmt(t.get(TranslationKey::OrderPinAlreadyThere), &[&name]),
            PinOutcome::Added(_) => {
                if !self.save_order_rules() {
                    return;
                }
                fmt(
                    t.get(TranslationKey::OrderPinned),
                    &[&name, &self.community_db.user_order.len().to_string()],
                )
            }
            PinOutcome::Blocked { blocker } => fmt(
                t.get(TranslationKey::OrderPinBlocked),
                &[&name, &self.mod_name_or_id(&blocker)],
            ),
            PinOutcome::TooFar => fmt(t.get(TranslationKey::OrderPinTooFar), &[&name]),
        };
    }

    /// Forgets every own order rule that names `id`.
    pub fn forget_order_rules_of(&mut self, id: &str) {
        let removed = crate::user_order::remove_for(&mut self.community_db.user_order, id);
        if removed > 0 && self.save_order_rules() {
            self.status_message = fmt(
                self.i18n.get(TranslationKey::OrderForgot),
                &[&self.mod_name_or_id(id), &removed.to_string()],
            );
        }
    }

    /// Removes one own order rule (the list in Settings).
    pub fn remove_order_rule(&mut self, index: usize) {
        if index < self.community_db.user_order.len() {
            self.community_db.user_order.remove(index);
            self.save_order_rules();
        }
    }

    /// Removes every own order rule (the button at the bottom of their card in Settings).
    pub fn reset_order_rules(&mut self) {
        let removed = self.community_db.user_order.len();
        self.community_db.user_order.clear();
        if self.save_order_rules() {
            self.status_message = fmt(self.i18n.get(TranslationKey::OrderResetDone), &[&removed.to_string()]);
        }
    }

    /// Writes the own order rules; on failure says so in the status line.
    fn save_order_rules(&mut self) -> bool {
        match crate::user_order::save(&crate::user_order::rules_path(), &self.community_db.user_order) {
            Ok(()) => true,
            Err(e) => {
                self.status_message = fmt(self.i18n.get(TranslationKey::OrderSaveFailed), &[&e.to_string()]);
                false
            }
        }
    }

    /// Writes the load order to ModsConfig.xml. Returns whether it was saved.
    pub fn save_config(&mut self) -> bool {
        if self.reload_active_from_disk
            && (self.is_rescanning() || (self.mods_config_path.is_some() && self.config_unread.is_none()))
        {
            self.status_message = tr!(
                "Сначала нужно просканировать моды и загрузить порядок из ModsConfig.xml",
                "Scan the mods and read the load order from ModsConfig.xml before saving",
                "请先扫描模组并读取 ModsConfig.xml 中的加载顺序，再保存"
            )
            .to_string();
            return false;
        }
        // The new mod index is ready, but the selected config could not be read yet.
        if self.reload_active_from_disk && self.mods_config_path.is_some() {
            self.status_message = match self.read_config(0) {
                Ok(()) => self.mods_count_status(),
                Err(e) => e,
            };
            self.validate_deps();
            return false;
        }
        // A game that was never started has no ModsConfig.xml yet: it is made in the game's
        // data folder now (as the game would), and the order goes into it.
        if self.mods_config_path.is_none() {
            if let Some(path) = crate::mods_config::config_path_to_create() {
                let dlcs: Vec<String> = self
                    .all_mods
                    .iter()
                    .filter(|m| self.is_official_mod(m))
                    .map(|m| m.package_id.clone())
                    .collect();
                match crate::mods_config::create_config(&path, self.steam_paths.game_version.as_deref(), &dlcs) {
                    Ok(()) => self.mods_config_path = Some(path),
                    Err(e) => {
                        self.status_message = e;
                        return false;
                    }
                }
            }
        }
        let Some(config_p) = self.mods_config_path.clone() else {
            // Usually a game that was never started: it makes the file on its first start.
            self.status_message = tr!(
                "ModsConfig.xml не найден: запустите RimWorld один раз или укажите файл в Настройках",
                "ModsConfig.xml not found: start RimWorld once or set the file in Settings",
                "找不到 ModsConfig.xml：先启动一次 RimWorld，或在设置中指定文件"
            )
            .to_string();
            return false;
        };
        match save_active_mods(&config_p, &self.active_mods, self.steam_paths.game_version.as_deref()) {
            Ok(_) => {
                let saved = self.active_mods.clone();
                self.remember_saved_order(&saved);
                self.keep_off_until_saved = false;
                self.status_message = if crate::game_install::is_game_running() {
                    tr!(
                        "ModsConfig.xml сохранён, но RimWorld запущен: порядок применится после перезапуска игры, а изменения модов в самой игре перезапишут этот файл",
                        "ModsConfig.xml saved, but RimWorld is running: the order applies after a game restart, and changing mods inside the game will overwrite this file", "ModsConfig.xml 已保存，但 RimWorld 正在运行：排序会在重启游戏后生效，在游戏内修改模组会覆盖此文件"
                    )
                    .to_string()
                } else {
                    tr!(
                        "ModsConfig.xml сохранён",
                        "ModsConfig.xml saved",
                        "ModsConfig.xml 已保存"
                    )
                    .to_string()
                };
                true
            }
            Err(e) => {
                self.status_message = tr!(
                    "Ошибка сохранения ModsConfig.xml: {}",
                    "Could not save ModsConfig.xml: {}",
                    "无法保存 ModsConfig.xml：{}",
                    e
                );
                false
            }
        }
    }

    /// Mouse button released while dragging mods: move, enable or disable them,
    /// depending on where they were dropped. Dropped anywhere else: nothing changes.
    pub fn finish_mod_drag(&mut self) {
        let Some(drag) = self.mod_drag.take() else {
            return;
        };
        match self.drop_target.take() {
            Some(DropTarget::Active(to)) => {
                drag.ids.iter().for_each(|id| self.tell_of_spare(id));
                move_mods(&mut self.active_mods, &drag.ids, to);
                if !drag.from_active {
                    self.turn_on_translations_of(&drag.ids);
                    self.warn_no_version(&drag.ids);
                }
            }
            Some(DropTarget::Available) if drag.from_active => {
                self.turn_off(&drag.ids);
            }
            _ => {}
        }
    }

    // ----- Undo / redo of the active list (F9 of the plan, item 23) -----

    /// Called once a frame: remembers each change of the active list for undo, and warns
    /// when an edit turns off mods the newest save is made with (item 24).
    pub(crate) fn track_active_changes(&mut self) {
        let whole_list = std::mem::take(&mut self.skip_save_check);
        if whole_list {
            // Another list: what was said of the last one doesn't hold for it.
            self.keep_off_until_saved = false;
        }
        if let Some(before) = self.active_history.observe(&self.active_mods) {
            // The line with the number of active mods goes with the list.
            if self.status_message == self.mods_count(before.len()) {
                self.status_message = self.mods_count_status();
            }
            if !whole_list {
                self.warn_removed_from_save(&before);
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        self.active_history.can_undo()
    }

    /// Ctrl+Z: the active list as it was before the last change.
    pub fn undo_active(&mut self) {
        if let Some(prev) = self.active_history.undo(&self.active_mods) {
            self.active_mods = prev;
            self.after_history_jump(TranslationKey::UndoDone, self.active_history.undo.len());
        }
    }

    /// Ctrl+Y / Ctrl+Shift+Z: the change undone last, again.
    pub fn redo_active(&mut self) {
        if let Some(next) = self.active_history.redo(&self.active_mods) {
            self.active_mods = next;
            self.after_history_jump(TranslationKey::RedoDone, self.active_history.redo.len());
        }
    }

    fn after_history_jump(&mut self, key: TranslationKey, left: usize) {
        self.validate_deps();
        self.status_message = fmt(self.i18n.get(key), &[&left.to_string()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #5 as the player meets it: the warning that "Move after it" only turns around is
    /// seen for what it is, and "Don't show again" is remembered.
    #[test]
    fn moves_that_go_round_and_a_pair_hidden_for_good() {
        let _file = crate::dependency_ignore::FILE_IN_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut app = App::build(None);
        app.rescan_rx = None;
        let m = |id: &str, deps: &[&str]| ModInfo {
            package_id: id.into(),
            name: id.into(),
            name_lower: id.into(),
            dependencies: deps.iter().map(|d| d.to_string()).collect(),
            ..Default::default()
        };
        // Two mods that need each other: the check finds the loop by itself.
        app.all_mods = vec![m("round.a", &["round.b"]), m("round.b", &["round.a"])];
        app.active_mods = vec!["round.a".into(), "round.b".into()];
        app.validate_deps();
        assert_eq!(app.dependency_report.loop_list().len(), 1, "a loop is found by itself");
        assert_eq!(app.dependency_report.order_count(), 0);

        // A loop the check can't see (one that runs through a mod it doesn't know of, say):
        // the clicks themselves show that they go round.
        app.all_mods = vec![m("round.a", &["round.b"]), m("round.b", &[])];
        app.active_mods = vec!["round.a".into(), "round.b".into()];
        app.validate_deps();
        assert!(!app.order_goes_round("round.a", "round.b"), "nothing moved yet");
        app.move_mod_after("round.a", "round.b");
        assert_eq!(app.active_mods, ["round.b", "round.a"]);
        // The other mod now needs the moved one: the warning turned around.
        app.all_mods = vec![
            m("round.a", &["round.b"]),
            m("round.b", &["round.c"]),
            m("round.c", &[]),
        ];
        app.active_mods = vec!["round.b".into(), "round.a".into()];
        assert!(
            app.order_goes_round("Round.B", "round.a"),
            "either way round, any letter case"
        );
        assert!(!app.order_goes_round("round.b", "round.c"));

        let before = app.ignored_order.len();
        app.all_mods = vec![m("round.a", &["round.b"]), m("round.b", &["round.a"])];
        app.active_mods = vec!["round.a".into(), "round.b".into()];
        app.ignore_order_for_good("round.a", "A", "round.b_steam", "B");
        assert!(app.dependency_report.is_empty(), "hidden at once");
        app.active_mods = vec!["round.b".into(), "round.a".into()];
        app.validate_deps();
        assert!(app.dependency_report.is_empty(), "in either order");
        let stored = crate::dependency_ignore::load(&crate::dependency_ignore::path());
        assert!(stored.iter().any(|p| p.is("round.b", "round.a")), "remembered");
        assert_eq!(App::build(None).ignored_order.len(), before + 1, "after a restart too");

        let index = app.ignored_order.iter().position(|p| p.is("round.a", "round.b"));
        app.unignore_order(index);
        assert_eq!(app.dependency_report.loop_list().len(), 1, "back again");
        assert!(!crate::dependency_ignore::load(&crate::dependency_ignore::path())
            .iter()
            .any(|p| p.is("round.a", "round.b")));
    }

    #[test]
    fn undo_redo_of_the_active_list() {
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut h = ActiveHistory::default();
        assert_eq!(h.observe(&list(&["a"])), None, "the first look only remembers");
        assert_eq!(h.observe(&list(&["a"])), None);
        assert_eq!(h.observe(&list(&["a", "b"])), Some(list(&["a"])));
        h.observe(&list(&["b", "a"]));

        let back = h.undo(&list(&["b", "a"])).unwrap();
        assert_eq!(back, list(&["a", "b"]));
        assert_eq!(h.observe(&back), None, "undo itself is not a new step");
        assert_eq!(h.undo(&back), Some(list(&["a"])));
        assert_eq!(h.undo(&list(&["a"])), None);
        assert_eq!(h.redo(&list(&["a"])), Some(list(&["a", "b"])));
        // A new edit drops what could be redone.
        h.observe(&list(&["a", "b", "c"]));
        assert_eq!(h.redo(&list(&["a", "b", "c"])), None);

        // A list read from disk is not an edit.
        h.settle(&list(&["x"]));
        assert_eq!(h.observe(&list(&["x"])), None);
        for i in 0..150 {
            h.observe(&[i.to_string()]);
        }
        assert_eq!(h.undo.len(), ActiveHistory::MAX_STEPS);
    }

    /// A mod from the Mods folder and its Workshop copy are two rows, each on or off by itself.
    #[test]
    fn both_copies_of_a_mod_are_rows_of_their_own() {
        let copy = |id: &str, origin, dir: &str| ModInfo {
            package_id: id.into(),
            origin,
            dir_path: dir.into(),
            ..Default::default()
        };
        let mut app = App {
            rescan_rx: None,
            ..App::default()
        };
        let (mods, duplicates) = crate::scanner::dedupe_mods(
            vec![
                copy("my.mod", crate::models::ModOrigin::Workshop, "ws/1"),
                copy("My.Mod", crate::models::ModOrigin::Local, "Mods/Mine"),
            ],
            &[],
        );
        (app.all_mods, app.duplicate_mods) = (mods, duplicates);
        app.rebuild_mod_index();
        let off = |app: &App| -> Vec<String> {
            let rows = app.visible_available_rows().1.into_iter();
            rows.map(|i| app.all_mods[i].package_id.clone()).collect()
        };
        app.active_mods.clear();
        assert_eq!(off(&app), ["my.mod_steam", "My.Mod"]);
        app.active_mods = vec!["my.mod_steam".into()];
        assert_eq!(off(&app), ["My.Mod"]);
        assert_eq!(
            app.find_mod("my.mod_steam").unwrap().dir_path,
            std::path::Path::new("ws/1")
        );
        app.active_mods = vec!["my.mod".into()];
        assert_eq!(off(&app), ["my.mod_steam"]);
        // "Enable All" doesn't turn the second copy on.
        app.activate_all_mods();
        assert_eq!(app.active_mods, ["my.mod"]);
        // The game's list still says `_steam` though the copy in Mods is gone.
        app.all_mods.truncate(1);
        app.all_mods[0].package_id = "my.mod".into();
        app.rebuild_mod_index();
        app.active_mods = vec!["my.mod_steam".into()];
        assert!(off(&app).is_empty());
    }
}
