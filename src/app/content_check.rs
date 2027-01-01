//! What the mods' own files tell about a list before the game is started: code used without a
//! word in About.xml, mods that cover each other, what a save would lose, why a mod stands
//! where it does, and mods somebody else continues.

use super::*;

use rayon::prelude::*;

use crate::hidden_needs::{HiddenNeed, NeedState};
use crate::mod_content::ContentCache;
use crate::replacements::{Replacement, Replacements};
use crate::save_content::Used;
use crate::sorter::PlaceReasons;

/// Two active mods that change the same things.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlapRow {
    /// Lower in the list: what it says counts. `(id, name)`.
    pub winner: (String, String),
    pub loser: (String, String),
    /// What both change, a line each.
    pub lines: Vec<String>,
    /// About.xml of one of them names the other.
    pub intended: bool,
    /// A translation for another version of the game (`overrides::Overlap`).
    pub outdated: bool,
}

/// The mods that can't get the same library, for one line of the alert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedGroup {
    pub state: NeedState,
    pub assembly: String,
    /// The mod that brings it, as `(id, name)`.
    pub provider: Option<(String, String)>,
    pub mods: Vec<(String, String)>,
}

/// What the newest save would lose without the mods just turned off.
#[derive(Debug, Clone, Default)]
pub struct SaveLoss {
    /// `None`: still being counted. Each mod's name with what of it is in the save.
    pub rows: Option<Loss>,
}

struct ContentDone {
    cache: ContentCache,
    found: crate::hidden_needs::Found,
    overlaps: Vec<OverlapRow>,
}

/// What each mod has in the save, or why that can't be told.
type Loss = Result<Vec<(String, Used)>, String>;

#[derive(Default)]
pub struct ContentState {
    /// What was read so far; with the job while one runs.
    cache: Option<ContentCache>,
    rx: Option<Receiver<ContentDone>>,
    /// The list the last check was for.
    checked: Option<Vec<String>>,
    running_for: Vec<String>,
    /// Mods were scanned again: their files may be others.
    look_again: bool,
    needs: Vec<HiddenNeed>,
    /// Hidden with the alert ("Ignore") until the next sort.
    ignored: Vec<HiddenNeed>,
    pub overlaps: Vec<OverlapRow>,

    pub loss: SaveLoss,
    loss_rx: Option<Receiver<Loss>>,

    replacements: Option<Replacements>,
    replacements_rx: Option<Receiver<Option<Replacements>>>,
    /// The player asked for updates: the status line tells what was found.
    tell_replacements: bool,
    /// Lowercase package ID -> the mod to use instead.
    replace_with: HashMap<String, Replacement>,
    /// Mods to swap once the new one is on disk: `(old package ID, new Workshop ID)`.
    swaps: Vec<(String, String)>,

    /// `place_reasons` as last asked for, with what it was asked for.
    place: Option<(String, Vec<String>, usize, PlaceReasons)>,
}

impl ContentState {
    /// The mod somebody else keeps up to date in place of `id`, when `id` isn't made for this
    /// version of the game.
    pub fn replacement_for(&self, id: &str) -> Option<&Replacement> {
        self.replace_with.get(&id.to_lowercase())
    }

    pub fn checking(&self) -> bool {
        self.rx.is_some()
    }

    /// The list was looked through at least once since the start.
    pub fn checked_once(&self) -> bool {
        self.checked.is_some()
    }
}

/// Reads the files and looks through them (a background job).
fn check(
    mods: &[ModInfo],
    active: &[String],
    game_dir: Option<&Path>,
    version: Option<&str>,
    mut cache: ContentCache,
    save_to: Option<&Path>,
) -> ContentDone {
    let ids = crate::mod_content::plain_ids(active);
    let (contents, read) = crate::mod_content::read_mods(mods, &ids, version, &mut cache);
    let gone = crate::mod_content::forget_gone(&mut cache, mods);
    if let Some(path) = save_to.filter(|_| read || gone) {
        // Without it the next start only reads the files once more.
        let _ = cache.save(path);
    }
    let of_the_game = game_dir.map(crate::hidden_needs::game_assemblies).unwrap_or_default();
    let mut found = crate::hidden_needs::find(mods, &contents, active, &of_the_game);
    if !of_the_game.contains("assembly-csharp") {
        // The game's own libraries weren't found: what nobody has may well be one of them.
        found.needs.retain(|n| n.state != NeedState::Nowhere);
    }

    let by_id: HashMap<String, usize> = mods
        .iter()
        .enumerate()
        .map(|(i, m)| (crate::mod_content::plain_id(&m.package_id), i))
        .collect();
    let mut seen = HashSet::new();
    let order: Vec<usize> = active
        .iter()
        .filter_map(|id| by_id.get(&crate::mod_content::plain_id(id)).copied())
        .filter(|i| seen.insert(*i))
        .collect();
    let in_order: Vec<&ModInfo> = order.iter().map(|i| &mods[*i]).collect();
    let their: Vec<_> = order.iter().map(|i| contents[*i].clone()).collect();
    let named = |i: usize| (in_order[i].package_id.clone(), in_order[i].name.clone());
    let overlaps = crate::overrides::find(&in_order, &their, version).into_iter();
    let overlaps = overlaps.map(|o| OverlapRow {
        winner: named(o.winner),
        loser: named(o.loser),
        lines: o.lines(),
        intended: o.intended,
        outdated: o.outdated,
    });
    ContentDone {
        overlaps: overlaps.collect(),
        cache,
        found,
    }
}

/// What `save` has of the mods `off` (package IDs), when the list is `now` and was `before`.
fn count_loss(
    mods: &[ModInfo],
    off: &[String],
    before: &[String],
    now: &[String],
    save: &Path,
    version: Option<&str>,
    cache: &mut ContentCache,
) -> Loss {
    use crate::mod_content::{classes_of, plain_id, plain_ids, read_mods};
    use crate::save_content::{owners, saved_class, Owners};
    let of = |ids: &[String]| -> Vec<ModInfo> {
        let ids = plain_ids(ids);
        let picked = mods.iter().filter(|m| ids.contains(&plain_id(&m.package_id)));
        picked.cloned().collect()
    };
    let (lost, kept) = (of(off), of(now));
    let (theirs, _) = read_mods(&lost, &plain_ids(before), version, cache);
    let (staying, _) = read_mods(&kept, &plain_ids(now), version, cache);
    let staying: HashSet<&str> = staying
        .iter()
        .flat_map(|c| c.defs.iter().map(|d| d.id.name.as_str()))
        .collect();
    let theirs = theirs
        .iter()
        .map(|c| c.defs.iter().map(|d| d.id.name.as_str()).collect::<Vec<_>>());
    let before = plain_ids(before);
    let classes: Vec<Vec<String>> = lost.iter().map(|m| classes_of(m, &before, version)).collect();
    // A class of the same name in a mod that stays would make the thing just as well: a
    // continuation of an old mod keeps the names.
    let now = plain_ids(now);
    let kept: Vec<Vec<String>> = kept.par_iter().map(|m| classes_of(m, &now, version)).collect();
    let kept: HashSet<&str> = kept.iter().flatten().map(|c| saved_class(c)).collect();
    let owners = Owners {
        defs: owners(theirs, &staying),
        classes: owners(
            classes.iter().map(|c| c.iter().map(|c| saved_class(c)).collect()),
            &kept,
        ),
    };
    let used = crate::save_content::count_in(save, &owners, lost.len())?;
    let mut rows: Vec<(String, Used)> = lost.into_iter().map(|m| m.name).zip(used).collect();
    rows.sort_by_key(|(_, u)| std::cmp::Reverse((u.pawns, u.things, u.other)));
    Ok(rows)
}

impl App {
    /// The files of the mods may be others after a scan.
    pub(super) fn content_after_rescan(&mut self) {
        self.content.look_again = true;
        self.refresh_replacements();
        self.finish_swaps();
    }

    /// Called every frame: takes the results and starts a check when the list has changed.
    pub(super) fn poll_content(&mut self) {
        if let Some(result) = take_finished(&mut self.content.rx) {
            let list = std::mem::take(&mut self.content.running_for);
            self.content.checked = Some(list);
            if let Ok(done) = result {
                self.take_content(done);
            }
        }
        if let Some(result) = take_finished(&mut self.content.loss_rx) {
            self.content.loss.rows = Some(result.unwrap_or_else(|TaskLost| Err(task_lost())));
        }
        // Offline: the list kept from before stays.
        if let Some(Ok(Some(list))) = take_finished(&mut self.content.replacements_rx) {
            self.content.replacements = Some(list);
            self.refresh_replacements();
            if std::mem::take(&mut self.content.tell_replacements) {
                self.say_replacements();
            }
        }
        // The tests run the check themselves.
        if cfg!(not(test)) {
            self.start_content_check();
        }
    }

    fn start_content_check(&mut self) {
        let state = &self.content;
        let stale = state.look_again || state.checked.as_ref() != Some(&self.active_mods);
        if !stale || state.rx.is_some() || self.is_rescanning() || self.all_mods.is_empty() {
            return;
        }
        let first = self.content.cache.is_none();
        let mut cache = self.content.cache.take().unwrap_or_default();
        if std::mem::take(&mut self.content.look_again) {
            cache.look_again();
        }
        let (mods, active) = (
            crate::scanner::one_copy_each(&self.all_mods, &self.active_mods),
            self.active_mods.clone(),
        );
        let game_dir = self.steam_paths.game_path.clone();
        let version = self.steam_paths.game_version.clone();
        self.content.running_for.clone_from(&active);
        self.content.rx = Some(self.spawn_task(move || {
            let path = crate::mod_content::cache_path();
            if first {
                cache = ContentCache::load(&path);
            }
            let (game_dir, version) = (game_dir.as_deref(), version.as_deref());
            check(&mods, &active, game_dir, version, cache, Some(&path))
        }));
        if first && self.content.replacements.is_none() && self.content.replacements_rx.is_none() {
            self.content.replacements_rx =
                Some(self.spawn_task(|| crate::replacements::load(&crate::replacements::path())));
        }
    }

    fn take_content(&mut self, done: ContentDone) {
        self.content.cache = Some(done.cache);
        self.content.needs = done.found.needs;
        self.content.overlaps = done.overlaps;
        self.community_db.code_order = done.found.order;
    }

    // ----- Hidden needs -----

    /// What is wrong with the code the active mods use, as far as it still holds: the list may
    /// have changed since the check. Pairs hidden for good are left out.
    fn needs_now(&self) -> impl Iterator<Item = &HiddenNeed> {
        let is_on = |id: &str| {
            let id = crate::mod_content::plain_id(id);
            self.active_mods
                .iter()
                .position(|a| crate::mod_content::plain_id(a) == id)
        };
        self.content.needs.iter().filter(move |n| {
            let hidden = |other: &str| self.ignored_order.iter().any(|p| p.is(&n.mod_id, other));
            let Some(here) = is_on(&n.mod_id) else { return false };
            let places = || n.providers.iter().map(|(id, _)| is_on(id));
            let holds = match n.state {
                NeedState::Nowhere => true,
                NeedState::Off => places().all(|p| p.is_none()),
                NeedState::Below => places().flatten().all(|p| p > here),
            };
            holds && !hidden(&n.assembly) && !n.providers.iter().any(|(id, _)| hidden(id))
        })
    }

    /// What one mod lacks, for its details.
    pub fn needs_of(&self, id: &str) -> Vec<HiddenNeed> {
        let own = self.needs_now().filter(|n| n.mod_id.eq_ignore_ascii_case(id));
        own.cloned().collect()
    }

    /// The mods that can't work, grouped by what they lack. What a mod can do without is only
    /// told in its details.
    pub fn need_groups(&self) -> Vec<NeedGroup> {
        let mut out: Vec<NeedGroup> = Vec::new();
        for n in self.needs_now().filter(|n| n.hard) {
            let provider = n.providers.first().cloned();
            let a_mod = (n.mod_id.clone(), n.mod_name.clone());
            let same = out.iter_mut().find(|g| {
                g.state == n.state && g.provider == provider && (provider.is_some() || g.assembly == n.assembly)
            });
            match same {
                Some(group) if group.mods.contains(&a_mod) => {}
                Some(group) => group.mods.push(a_mod),
                None => out.push(NeedGroup {
                    state: n.state,
                    assembly: n.assembly.clone(),
                    provider,
                    mods: vec![a_mod],
                }),
            }
        }
        out
    }

    /// There is something about hidden needs the player hasn't set aside.
    pub(super) fn needs_to_tell(&self) -> bool {
        self.needs_now().any(|n| n.hard && !self.content.ignored.contains(n))
    }

    pub(super) fn ignore_needs(&mut self, ignore: bool) {
        self.content.ignored = if ignore { self.content.needs.clone() } else { Vec::new() };
    }

    /// Turns the mod with the library on, right above the first mod that is built on it; one
    /// that is on already is moved there.
    pub fn put_library_first(&mut self, group: &NeedGroup) {
        let Some((id, name)) = &group.provider else { return };
        let plain = crate::mod_content::plain_id;
        let on = self.active_mods.iter().position(|a| plain(a) == plain(id));
        let id = on.map_or_else(|| id.clone(), |at| self.active_mods.remove(at));
        let users: HashSet<String> = group.mods.iter().map(|(m, _)| plain(m)).collect();
        let first = self.active_mods.iter().position(|a| users.contains(&plain(a)));
        self.active_mods.insert(first.unwrap_or(self.active_mods.len()), id);
        self.validate_deps();
        self.status_message = tr!(
            "«{}» включён и стоит выше модов, которым он нужен",
            "\"{}\" is on, above the mods that need it",
            "「{}」已启用，并位于需要它的模组之上",
            name
        );
    }

    /// "Don't show again" for a line of the alert: remembered with the hidden pairs.
    pub fn ignore_needs_for_good(&mut self, group: &NeedGroup) {
        let (id, name) = group
            .provider
            .clone()
            .unwrap_or_else(|| (group.assembly.clone(), group.assembly.clone()));
        for (mod_id, mod_name) in &group.mods {
            self.ignore_order_for_good(mod_id, mod_name, &id, &name);
        }
        self.status_message = tr!(
            "Про «{}» больше не напоминаю. Вернуть можно в Настройках, «Порядок загрузки»",
            "No more reminders about \"{}\". Take it back in Settings, \"Load order\"",
            "不再提醒「{}」。可在设置的“加载顺序”中恢复",
            name
        );
    }

    // ----- Overlaps and the place in the list -----

    /// The overlaps of one mod: those it covers, and those that cover it.
    pub fn overlaps_of(&self, id: &str) -> (Vec<&OverlapRow>, Vec<&OverlapRow>) {
        let is = |pair: &(String, String)| pair.0.eq_ignore_ascii_case(id);
        let rows = &self.content.overlaps;
        (
            rows.iter().filter(|o| is(&o.winner)).collect(),
            rows.iter().filter(|o| is(&o.loser)).collect(),
        )
    }

    /// Why the sort puts the active mod `id` where it does (kept until the list or the rules
    /// change).
    pub fn place_reasons(&mut self, id: &str) -> PlaceReasons {
        let db = &self.community_db;
        let rules = db.rules.len() + (db.user_order.len() << 20) + (db.code_order.len() << 40);
        let same = |(of, list, with, _): &&(String, Vec<String>, usize, PlaceReasons)| {
            of == id && *with == rules && *list == self.active_mods
        };
        if let Some((_, _, _, reasons)) = self.content.place.as_ref().filter(same) {
            return reasons.clone();
        }
        let reasons = crate::sorter::explain_place(&self.active_mods, &self.all_mods, Some(db), id);
        self.content.place = Some((id.to_string(), self.active_mods.clone(), rules, reasons.clone()));
        reasons
    }

    // ----- What a save would lose -----

    /// Counts in the background what the save has of the mods `off`.
    pub(super) fn start_loss_count(&mut self, save: PathBuf, off: Vec<String>, before: Vec<String>) {
        self.content.loss = SaveLoss::default();
        let (mods, now) = (
            crate::scanner::one_copy_each(&self.all_mods, &self.active_mods),
            self.active_mods.clone(),
        );
        let version = self.steam_paths.game_version.clone();
        let cache = self.content.cache.clone();
        self.content.loss_rx = Some(self.spawn_task(move || {
            let mut cache = cache.unwrap_or_else(|| ContentCache::load(&crate::mod_content::cache_path()));
            count_loss(&mods, &off, &before, &now, &save, version.as_deref(), &mut cache)
        }));
    }

    // ----- Replacements -----

    /// With a check of the updates: the list of replacements too, when it is a day old.
    pub(super) fn update_replacements(&mut self) {
        let path = crate::replacements::path();
        if self.content.replacements_rx.is_none() && crate::replacements::is_old(&path) {
            self.content.tell_replacements = true;
            self.content.replacements_rx = Some(self.spawn_task(move || crate::replacements::download(&path).ok()));
        }
    }

    fn refresh_replacements(&mut self) {
        let Some(list) = self.content.replacements.as_ref() else {
            return;
        };
        let game = self.steam_paths.game_major_minor();
        let found = self.all_mods.iter().filter_map(|m| {
            let instead = list.for_mod(m, game.as_deref())?;
            Some((m.package_id.to_lowercase(), instead.clone()))
        });
        self.content.replace_with = found.collect();
    }

    fn say_replacements(&mut self) {
        let on = |id: &String| self.content.replace_with.contains_key(&id.to_lowercase());
        let active = self.active_mods.iter().filter(|id| on(id)).count();
        if active > 0 {
            self.status_message.push_str(" | ");
            self.status_message.push_str(&tr!(
                "Есть замена для старых модов: {}",
                "Old mods with a replacement: {}",
                "有替代品的旧模组：{}",
                active
            ));
        }
    }

    /// The installed mod with this Workshop ID.
    fn installed_item(&self, workshop_id: &str) -> Option<&ModInfo> {
        let is = |m: &&ModInfo| m.workshop_id().as_deref() == Some(workshop_id);
        self.all_mods.iter().find(is)
    }

    pub fn replacement_installed(&self, replacement: &Replacement) -> bool {
        self.installed_item(&replacement.new_workshop_id).is_some()
    }

    /// The swap waits for its download. One that was stopped or failed isn't waited for: the
    /// button is there again (and if the mod comes after all, it is swapped).
    pub fn swap_waiting(&self, id: &str) -> bool {
        let mut swaps = self.content.swaps.iter();
        swaps.any(|(old, new)| {
            old.eq_ignore_ascii_case(id) && (self.steam_busy() || self.steam_queue.download_ids().contains(new))
        })
    }

    /// "Replace": the continuation takes the old mod's place in the list, after a download if
    /// it isn't here yet. The old mod stays on disk, turned off.
    pub fn replace_mod(&mut self, id: &str) {
        let Some(new) = self.content.replacement_for(id).cloned() else {
            return;
        };
        if !self.replacement_installed(&new) {
            if self.steam_busy() {
                return;
            }
            self.download_workshop_items(vec![new.new_workshop_id.clone()]);
        }
        // Two mods with one package ID can't be told apart in the list: the game itself asks to
        // keep one of them, and so does the card of duplicates.
        if !new.same_package() {
            self.content.swaps.retain(|(old, _)| !old.eq_ignore_ascii_case(id));
            self.content.swaps.push((id.to_string(), new.new_workshop_id));
            self.finish_swaps();
        }
    }

    /// Swaps the mods whose replacement is on disk by now.
    fn finish_swaps(&mut self) {
        let mut swapped = Vec::new();
        for (old, new) in std::mem::take(&mut self.content.swaps) {
            let Some(new_id) = self.installed_item(&new).map(|m| m.package_id.clone()) else {
                self.content.swaps.push((old, new));
                continue;
            };
            let plain = crate::mod_content::plain_id;
            let Some(at) = self.active_mods.iter().position(|a| plain(a) == plain(&old)) else {
                // Turned off meanwhile: nothing to put it in place of.
                continue;
            };
            if self.active_mods.iter().any(|a| plain(a) == plain(&new_id)) {
                self.active_mods.remove(at);
            } else {
                self.active_mods[at].clone_from(&new_id);
            }
            swapped.push(self.mod_display_name(&new_id));
        }
        if !swapped.is_empty() {
            self.validate_deps();
            self.status_message = tr!(
                "Включена замена: {}. Старый мод выключен, с диска не удалён. Сохраните порядок",
                "Replacement turned on: {}. The old mod is off, still on disk. Save the order",
                "已启用替代模组：{}。旧模组已停用，仍在磁盘上。请保存排序",
                swapped.join(", ")
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_mod(id: &str) -> ModInfo {
        ModInfo {
            package_id: id.into(),
            name: format!("Mod {id}"),
            name_lower: format!("mod {id}"),
            ..Default::default()
        }
    }

    fn app(mods: Vec<ModInfo>, active: &[&str]) -> App {
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.all_mods = mods;
        app.rebuild_mod_index();
        app.active_mods = active.iter().map(|s| s.to_string()).collect();
        app.validate_deps();
        app
    }

    fn need(id: &str, state: NeedState, hard: bool, provider: Option<&str>) -> HiddenNeed {
        HiddenNeed {
            state,
            mod_id: id.into(),
            mod_name: format!("Mod {id}"),
            assembly: "Lib".into(),
            hard,
            providers: provider
                .map(|p| (p.to_string(), format!("Mod {p}")))
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn mods_without_their_library_are_told_about_once_and_put_right() {
        let mods = ["a", "b", "c", "lib"].map(a_mod).to_vec();
        let mut app = app(mods, &["c", "a", "b"]);
        assert!(!app.dependency_alert_shown());
        let off = |id| need(id, NeedState::Off, id != "c", Some("lib"));
        app.content.needs = vec![off("a"), off("b"), off("c"), off("not.active")];
        assert!(app.dependency_alert_shown());
        // One line for both; what "c" can do without is only in its details.
        let groups = app.need_groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0].mods.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(app.needs_of("C").len(), 1);

        // "Ignore" lasts until the next sort.
        app.ignore_dependency_alert();
        assert!(!app.dependency_alert_shown());
        app.ignore_needs(false);
        assert!(app.dependency_alert_shown());

        // Turned on above the first mod that needs it, it is no longer missing, before the
        // files are looked at again.
        app.put_library_first(&groups[0]);
        assert_eq!(app.active_mods, ["c", "lib", "a", "b"]);
        assert!(app.need_groups().is_empty() && app.needs_of("c").is_empty());

        // On, but below: the same button moves it.
        app.active_mods = ["a", "b", "lib_steam"].map(str::to_string).to_vec();
        app.content.needs = vec![need("b", NeedState::Below, true, Some("lib"))];
        let groups = app.need_groups();
        app.put_library_first(&groups[0]);
        assert_eq!(app.active_mods, ["a", "lib_steam", "b"]);
        assert!(app.need_groups().is_empty());
    }

    #[test]
    fn a_need_hidden_for_good_stays_hidden() {
        let _file = crate::dependency_ignore::FILE_IN_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut app = app(vec![a_mod("hide.a"), a_mod("hide.lib")], &["hide.a"]);
        app.content.needs = vec![
            need("hide.a", NeedState::Off, true, Some("hide.lib")),
            need("hide.a", NeedState::Nowhere, true, None),
        ];
        assert_eq!(app.need_groups().len(), 2);
        let before = app.ignored_order.len();
        for group in app.need_groups() {
            app.ignore_needs_for_good(&group);
        }
        assert!(app.need_groups().is_empty() && !app.dependency_alert_shown());
        assert_eq!(app.ignored_order.len(), before + 2);
        // Taken back in Settings.
        for _ in 0..2 {
            app.unignore_order(Some(app.ignored_order.len() - 1));
        }
        assert_eq!(app.need_groups().len(), 2);
    }

    #[test]
    fn a_continuation_takes_the_old_mods_place() {
        let workshop = |id: &str, item: &str, version: &str| ModInfo {
            steam_item_id: Some(item.into()),
            supported_versions: vec![version.into()],
            ..a_mod(id)
        };
        let replacement = |new: &str, package: &str| Replacement {
            old_package_id: "old".into(),
            new_workshop_id: new.into(),
            new_name: "New".into(),
            new_package_id: package.into(),
            ..Default::default()
        };
        let mods = vec![
            a_mod("x"),
            workshop("old", "1", "1.5"),
            workshop("new", "2", "1.7"),
            a_mod("y"),
        ];
        let mut app = app(mods, &["x", "old", "y"]);
        app.content.replace_with = [("old".to_string(), replacement("2", "new"))].into();
        assert!(app.replacement_installed(&replacement("2", "new")));
        app.replace_mod("OLD");
        assert_eq!(app.active_mods, ["x", "new", "y"]);
        assert!(!app.swap_waiting("old"));

        // The new one is on already: the old one only goes.
        app.active_mods = ["new", "old"].map(str::to_string).to_vec();
        app.replace_mod("old");
        assert_eq!(app.active_mods, ["new"]);

        // Not on disk yet: it waits for the download, and a mod turned off meanwhile stays off.
        let there = app.all_mods.remove(2);
        app.rebuild_mod_index();
        app.active_mods = vec!["old".into()];
        app.content.swaps.push(("old".into(), "2".into()));
        app.finish_swaps();
        assert!(app.content.swaps.len() == 1 && app.active_mods == ["old"]);
        app.all_mods.push(there);
        app.rebuild_mod_index();
        app.finish_swaps();
        assert!(app.content.swaps.is_empty() && app.active_mods == ["new"]);
        app.active_mods = vec!["x".into()];
        app.content.swaps.push(("old".into(), "2".into()));
        app.finish_swaps();
        assert!(app.content.swaps.is_empty() && app.active_mods == ["x"]);

        // Under the same package ID the two can't be told apart: nothing is swapped.
        app.active_mods = vec!["old".into()];
        app.content.replace_with = [("old".to_string(), replacement("2", "OLD"))].into();
        app.replace_mod("old");
        assert!(!app.swap_waiting("old") && app.active_mods == ["old"]);
    }

    /// "Download and replace" up to the request Steam gets, and on from the mod's arrival. The
    /// queue of a test has no Steam behind it.
    #[test]
    fn a_replacement_is_asked_for_and_swapped_when_it_comes() {
        let item = |id: &str, workshop: &str| ModInfo {
            steam_item_id: Some(workshop.into()),
            ..a_mod(id)
        };
        let replacement = |package: &str| Replacement {
            old_package_id: "old".into(),
            new_workshop_id: "20".into(),
            new_name: "New".into(),
            new_package_id: package.into(),
            ..Default::default()
        };
        let start = |package: &str| {
            let mut app = app(vec![a_mod("x"), item("old", "10")], &["x", "old"]);
            app.steam_paths.steam_path = Some(PathBuf::from("Steam"));
            app.steam_paths.steam_dll_path = Some(PathBuf::from("steam_api64.dll"));
            app.steamcmd.enabled = false;
            app.content.replace_with = [("old".to_string(), replacement(package))].into();
            app.replace_mod("old");
            assert_eq!(
                app.steam_queue.download_ids(),
                ["20".to_string()].into(),
                "asked for, once"
            );
            assert_eq!(app.active_mods, ["x", "old"], "nothing changes before it is here");
            app
        };
        let mut app = start("new");
        assert!(app.swap_waiting("old"));
        // Stopped by the player: the button comes back, and asks again.
        app.steam_queue.cancel_downloads();
        app.steam_progress = None;
        assert!(!app.swap_waiting("old"));
        app.replace_mod("old");
        assert!(app.swap_waiting("old") && app.content.swaps.len() == 1);
        // The scan after the download finds it.
        app.all_mods.push(item("new", "20"));
        app.rebuild_mod_index();
        app.content_after_rescan();
        assert_eq!(app.active_mods, ["x", "new"]);

        // With the same package ID it is only downloaded: the card of duplicates does the rest.
        let app = start("OLD");
        assert!(app.content.swaps.is_empty());
    }

    /// From the files of real folders to what the player is told.
    #[test]
    fn a_list_is_checked_by_its_files() {
        let dir = std::env::temp_dir().join(format!("rwmm_check_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = |id: &str, defs: &str| {
            let root = dir.join(id);
            std::fs::create_dir_all(root.join("Defs")).unwrap();
            std::fs::write(root.join("Defs").join("a.xml"), format!("<Defs>{defs}</Defs>")).unwrap();
            ModInfo {
                dir_path: root,
                ..a_mod(id)
            }
        };
        let gun = |name: &str, cost: u32| format!("<ThingDef><defName>{name}</defName><cost>{cost}</cost></ThingDef>");
        let mods = vec![
            folder("a", &[gun("X", 1), gun("OnlyA", 1)].concat()),
            folder("b", &gun("X", 2)),
            folder("off", &gun("X", 3)),
        ];
        let list = ["a", "b"].map(str::to_string);
        let done = check(&mods, &list, None, Some("1.7.5041"), ContentCache::default(), None);
        assert_eq!(done.overlaps.len(), 1);
        let row = &done.overlaps[0];
        assert_eq!((row.winner.0.as_str(), row.loser.0.as_str()), ("b", "a"));
        assert_eq!(row.lines, ["ThingDef X"]);
        // The other way round in the list, the other one wins.
        let other = ["b", "a"].map(str::to_string);
        let done = check(&mods, &other, None, Some("1.7.5041"), done.cache, None);
        assert_eq!(done.overlaps[0].winner.0, "a");

        // Without "a" the save loses only what "b" doesn't have.
        let save = dir.join("save.rws");
        let thing = |name: &str, n: u32| format!("<thing><def>{name}</def><id>{name}{n}</id></thing>");
        let things = [thing("X", 1), thing("OnlyA", 2), thing("OnlyA", 3)].concat();
        std::fs::write(&save, format!("<savegame>{things}</savegame>")).unwrap();
        let mut cache = done.cache;
        let version = Some("1.7.5041");
        let mut loss = |off: &str, now: &[String]| {
            count_loss(&mods, &[off.to_string()], &list, now, &save, version, &mut cache).unwrap()
        };
        let only = |things| Used {
            things,
            ..Default::default()
        };
        assert_eq!(loss("a", &list[1..]), [("Mod a".to_string(), only(2))]);
        assert_eq!(loss("a", &[]), [("Mod a".to_string(), only(3))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole panel is drawn with every kind of note, in each language.
    #[test]
    fn the_notes_are_drawn() {
        let mods = ["a", "b", "lib"].map(a_mod).to_vec();
        let mut app = app(mods.clone(), &["a", "b"]);
        app.content.needs = vec![
            need("a", NeedState::Off, true, Some("lib")),
            need("a", NeedState::Off, false, Some("lib")),
            need("b", NeedState::Nowhere, true, None),
        ];
        let named = |id: &str| (id.to_string(), format!("Mod {id}"));
        app.content.overlaps = vec![OverlapRow {
            winner: named("b"),
            loser: named("a"),
            lines: vec!["ThingDef X".into()],
            intended: false,
            outdated: false,
        }];
        let replacement = Replacement {
            new_workshop_id: "2".into(),
            new_name: "New".into(),
            ..Default::default()
        };
        app.content.replace_with = [("a".to_string(), replacement)].into();
        app.content.checked = Some(Vec::new());
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for m in &mods {
                crate::ui::view_content::mod_notes(&mut app, ui, m);
            }
            crate::ui::view_content::need_rows(&mut app, ui);
            crate::ui::view_content::overlaps_page(&app, ui);
            for rows in [
                None,
                Some(Err("no".to_string())),
                Some(Ok(vec![(
                    "Mod a".to_string(),
                    Used {
                        pawns: 1,
                        things: 2,
                        other: 3,
                    },
                )])),
            ] {
                crate::ui::view_content::save_loss(ui, &SaveLoss { rows });
            }
        });
        output.textures_delta.clear();
        let texts = output.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Text(_)));
        assert!(texts.count() > 20);
        assert_eq!(app.active_mods, ["a", "b"], "drawing presses nothing");
    }
}
