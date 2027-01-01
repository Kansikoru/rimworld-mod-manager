//! Mods related to the selected one, highlighted in both lists: its translations and add-ons
//! (or, for a translation or an add-on, the mod it belongs to), the mods it needs and the mods
//! that need it. Helps to find a translation or an add-on and its mod by hand, even when they
//! declare no dependency.

use crate::mod_content::{plain_id, plain_ids};
use crate::models::{is_protected_package_id, ModInfo};
use std::collections::{HashMap, HashSet};

/// What a highlighted mod is to the selected one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// A translation of the selected mod.
    Translation,
    /// An add-on of the selected mod: its name carries the mod's name ("Wolfein Race Gene Patch").
    Addon,
    /// The mod the selected translation or add-on belongs to.
    Original,
    /// A mod the selected one needs.
    Dependency,
    /// A mod that needs the selected one.
    Dependent,
}

/// Names shorter than this aren't matched inside other names ("UI", "Core"...).
const MIN_NAME: usize = 5;

fn has_id(list: &[String], id: &str) -> bool {
    list.iter().any(|x| x.eq_ignore_ascii_case(id))
}

/// A translation of `original`: says so (`parent_package_id`), loads after it, or carries its
/// name ("Vanilla Expanded Framework Russian Language Pack").
fn translates(tr: &ModInfo, original: &ModInfo) -> bool {
    if !tr.is_translation_mod || original.is_translation_mod {
        return false;
    }
    let id = &original.package_id;
    tr.parent_package_id
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case(id))
        || has_id(&tr.load_after, id)
        || has_id(&tr.dependencies, id)
        || (original.name_lower.chars().count() >= MIN_NAME && tr.name_lower.contains(&original.name_lower))
}

/// An add-on of `base`: another (non-translation) mod whose name carries the base's name.
/// Not by loadAfter: hundreds of mods load after Harmony.
fn extends(addon: &ModInfo, base: &ModInfo) -> bool {
    !addon.is_translation_mod
        && !base.is_translation_mod
        && plain_id(&addon.package_id) != plain_id(&base.package_id)
        && base.name_lower.chars().count() >= MIN_NAME
        && addon.name_lower.contains(&base.name_lower)
}

/// Lowercase package ID -> how the mod relates to `selected`. A stronger relation wins
/// (translation over dependency); the selected mod itself isn't in the map.
pub fn related_mods(selected: &ModInfo, all: &[ModInfo]) -> HashMap<String, Relation> {
    let selected_key = selected.package_id.to_lowercase();
    let mut out: HashMap<String, Relation> = HashMap::new();
    let mut put = |m: &ModInfo, r: Relation| {
        let key = m.package_id.to_lowercase();
        if key != selected_key {
            out.entry(key).or_insert(r);
        }
    };

    if selected.is_translation_mod {
        // The mod it translates: the declared parent first, else the longest name it contains.
        let declared: Vec<&ModInfo> = all.iter().filter(|m| translates(selected, m)).collect();
        let original = declared
            .iter()
            .find(|m| {
                selected
                    .parent_package_id
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(&m.package_id))
            })
            .or_else(|| declared.iter().max_by_key(|m| m.name_lower.chars().count()));
        if let Some(m) = original {
            put(m, Relation::Original);
        }
    } else {
        for m in all.iter().filter(|m| translates(m, selected)) {
            put(m, Relation::Translation);
        }
        for m in all.iter().filter(|m| extends(m, selected)) {
            put(m, Relation::Addon);
        }
        // An add-on itself: the mod whose name it carries (the longest such name).
        if let Some(base) = all
            .iter()
            .filter(|m| extends(selected, m))
            .max_by_key(|m| m.name_lower.chars().count())
        {
            put(base, Relation::Original);
        }
    }
    for m in all {
        if has_id(&selected.dependencies, &m.package_id) {
            put(m, Relation::Dependency);
        }
    }
    for m in all {
        if has_id(&m.dependencies, &selected.package_id) {
            put(m, Relation::Dependent);
        }
    }
    out
}

/// The mods a translation is for: the ones it needs, else the ones it loads after. A library
/// that another of them needs (Harmony, a framework) isn't one of them. Empty for a mod
/// that isn't a translation.
fn originals(tr: &ModInfo, by_id: &HashMap<String, &ModInfo>) -> HashSet<String> {
    let Some(of) = tr.translation_of.as_deref().map(plain_id) else {
        return HashSet::new();
    };
    let mods = |ids: HashSet<String>| -> HashSet<String> {
        ids.into_iter()
            .filter(|id| !is_protected_package_id(id))
            .filter(|id| by_id.get(id).is_none_or(|m| m.translation_of.is_none()))
            .collect()
    };
    let needs = mods(plain_ids(&tr.dependencies));
    let mut all = plain_ids(&tr.load_after);
    all.extend(plain_ids(&tr.force_load_after));
    all.insert(of.clone());
    let mut all = mods(all);
    all.retain(|id| by_id.contains_key(id));
    all.extend(needs.iter().cloned());
    // What a mod of `ids` needs itself, and what half of the mods need.
    let own = |ids: HashSet<String>| -> HashSet<String> {
        let libraries: HashSet<String> = ids
            .iter()
            .filter_map(|id| by_id.get(id))
            .flat_map(|m| plain_ids(&m.dependencies))
            .chain(COMMON_LIBRARIES.map(String::from))
            .collect();
        ids.difference(&libraries).cloned().collect()
    };
    let needs = own(needs);
    if !needs.is_empty() {
        return needs;
    }
    let all = own(all);
    if all.is_empty() {
        HashSet::from([of])
    } else {
        all
    }
}

const COMMON_LIBRARIES: [&str; 3] = ["brrainz.harmony", "unlimitedhugs.hugslib", "zetrith.prepatcher"];

/// The translation's name or package ID has a word of the mod's. One that only needs the
/// framework of a mod that isn't on doesn't name the framework, and one of "Vanilla Cooking
/// Expanded" that also loads after "Vanilla Plants Expanded" isn't a translation of the latter.
fn names(tr: &ModInfo, original: &ModInfo) -> bool {
    let words = |m: &ModInfo| -> HashSet<String> {
        format!("{} {}", m.name, m.package_id)
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| {
                w.chars().count() >= 3
                    && !["the", "and", "for", "mod", "rus", "core", "vanilla", "expanded"].contains(w)
            })
            .map(str::to_string)
            .collect()
    };
    !words(tr).is_disjoint(&words(original))
}

fn index(all: &[ModInfo]) -> HashMap<String, &ModInfo> {
    all.iter().map(|m| (plain_id(&m.package_id), m)).collect()
}

/// Another active mod may stand in for the dependency `id` of `m`.
fn has_stand_in(m: &ModInfo, id: &str, on: &HashSet<String>) -> bool {
    m.dependency_alternatives
        .get(id)
        .is_some_and(|others| others.iter().any(|other| on.contains(&plain_id(other))))
}

/// Active translations with nothing left to translate once the mods `off` were turned off
/// (`active`: the list without them). A translation of several mods stays while one of the
/// others is on.
pub fn translations_left_alone(active: &[String], off: &[String], all: &[ModInfo]) -> Vec<String> {
    let on = plain_ids(active);
    let off: HashSet<String> = plain_ids(off).into_iter().filter(|id| !on.contains(id)).collect();
    if off.is_empty() {
        return Vec::new();
    }
    let by_id = index(all);
    let alone = |tr: &ModInfo| {
        let of = originals(tr, &by_id);
        !of.is_disjoint(&off) && of.is_disjoint(&on) && !of.iter().any(|id| has_stand_in(tr, id, &on))
    };
    active
        .iter()
        .filter(|id| by_id.get(&plain_id(id)).is_some_and(|m| alone(m)))
        .cloned()
        .collect()
}

/// Installed translations, off now, to turn on for the active mods `of`: one for each mod that
/// has no active one and doesn't speak the language itself. Only a translation that has all
/// it needs and that no active mod is incompatible with.
pub fn translations_to_turn_on(
    active: &[String],
    of: &[String],
    all: &[ModInfo],
    speaks: impl Fn(&ModInfo) -> bool,
    fits_game: impl Fn(&ModInfo) -> bool,
) -> Vec<String> {
    let mut on = plain_ids(active);
    let by_id = index(all);
    let translations: Vec<(&ModInfo, HashSet<String>)> = all
        .iter()
        .filter(|m| m.translation_of.is_some() && speaks(m))
        .map(|m| (m, originals(m, &by_id)))
        .collect();
    let barred = |tr: &ModInfo, on: &HashSet<String>| {
        let id = plain_id(&tr.package_id);
        !plain_ids(&tr.incompatible_with).is_disjoint(on)
            || on
                .iter()
                .filter_map(|x| by_id.get(x))
                .any(|m| plain_ids(&m.incompatible_with).contains(&id))
    };
    let mut out = Vec::new();
    for id in of.iter().map(|id| plain_id(id)) {
        let wanted = on.contains(&id)
            && by_id
                .get(&id)
                .is_some_and(|m| m.translation_of.is_none() && !is_protected_package_id(&id) && !speaks(m));
        if !wanted {
            continue;
        }
        let mine = || translations.iter().filter(|(_, of)| of.contains(&id));
        let is_of = |tr: &ModInfo| tr.translation_of.as_deref().map(plain_id).as_deref() == Some(id.as_str());
        let names_it = |tr: &ModInfo| is_of(tr) || by_id.get(&id).is_some_and(|m| names(tr, m));
        if mine().any(|(tr, _)| on.contains(&plain_id(&tr.package_id)) && names_it(tr)) {
            continue;
        }
        let best = mine()
            .map(|(tr, of)| (*tr, of.len()))
            .filter(|(tr, _)| {
                plain_ids(&tr.dependencies)
                    .iter()
                    .all(|d| on.contains(d) || has_stand_in(tr, d, &on))
            })
            .filter(|(tr, _)| !barred(tr, &on) && by_id.get(&id).is_some_and(|m| names(tr, m)))
            // For this version of the game, then nothing but a translation, then for this mod alone.
            .min_by_key(|(tr, mods)| (!fits_game(tr), !tr.is_translation_mod, !is_of(tr), *mods));
        if let Some((tr, _)) = best {
            on.insert(plain_id(&tr.package_id));
            out.push(tr.package_id.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, name: &str) -> ModInfo {
        ModInfo {
            package_id: id.into(),
            name: name.into(),
            name_lower: name.to_lowercase(),
            ..Default::default()
        }
    }

    fn tr(id: &str, name: &str) -> ModInfo {
        ModInfo {
            is_translation_mod: true,
            ..m(id, name)
        }
    }

    #[test]
    fn a_mod_shows_its_translations_dependencies_and_dependents() {
        let mut vef = m(
            "oskarpotocki.vanillafactionsexpanded.core",
            "Vanilla Expanded Framework",
        );
        vef.dependencies = vec!["brrainz.harmony".into()];
        let harmony = m("brrainz.harmony", "Harmony");
        let by_name = tr("ow.ru.core", "Vanilla Expanded Framework Russian Language Pack");
        let mut by_parent = tr("x.ru", "VEF RU");
        by_parent.parent_package_id = Some("OskarPotocki.VanillaFactionsExpanded.Core".into());
        let mut needs_vef = m("vre.android", "Vanilla Races Expanded - Android");
        needs_vef.dependencies = vec!["oskarpotocki.vanillafactionsexpanded.core".into()];
        let unrelated = tr("other.ru", "Some Other Mod RU");
        let all = vec![vef.clone(), harmony, by_name, by_parent, needs_vef, unrelated];

        let rel = related_mods(&vef, &all);
        assert_eq!(rel.get("ow.ru.core"), Some(&Relation::Translation));
        assert_eq!(rel.get("x.ru"), Some(&Relation::Translation));
        assert_eq!(rel.get("brrainz.harmony"), Some(&Relation::Dependency));
        assert_eq!(rel.get("vre.android"), Some(&Relation::Dependent));
        assert!(!rel.contains_key("other.ru"));
        assert!(!rel.contains_key("oskarpotocki.vanillafactionsexpanded.core"));
    }

    #[test]
    fn a_translation_shows_the_mod_it_translates() {
        let vef = m("vef.core", "Vanilla Expanded Framework");
        let vanilla = m("vanilla", "Vanilla");
        let pack = tr("ow.ru.core", "Vanilla Expanded Framework Russian Language Pack");
        let all = vec![vef, vanilla, pack.clone()];
        let rel = related_mods(&pack, &all);
        assert_eq!(rel.get("vef.core"), Some(&Relation::Original), "the longest name wins");
        assert!(!rel.contains_key("vanilla"));
    }

    #[test]
    fn add_ons_and_their_mod() {
        let race = m("melondove.wolfeinrace", "Wolfein Race");
        let fa = m("melondove.wolfeinrace.fa", "Wolfein Race Facial Animation");
        let genes = m("ancot.wolfeinracegenepatch", "Wolfein Race Gene Patch");
        let ru = tr("nanamy.wolfeinraceru", "Wolfein Race (Russian language)");
        let other = m("other", "Rimworld Race Pack");
        let all = vec![race.clone(), fa.clone(), genes, ru, other];

        let rel = related_mods(&race, &all);
        assert_eq!(rel.get("melondove.wolfeinrace.fa"), Some(&Relation::Addon));
        assert_eq!(rel.get("ancot.wolfeinracegenepatch"), Some(&Relation::Addon));
        assert_eq!(rel.get("nanamy.wolfeinraceru"), Some(&Relation::Translation));
        assert!(!rel.contains_key("other"));

        assert_eq!(
            related_mods(&fa, &all).get("melondove.wolfeinrace"),
            Some(&Relation::Original)
        );
    }

    #[test]
    fn a_translation_that_loads_after_its_mod() {
        let achtung = m("brrainz.achtung", "Achtung!");
        let mut ru = tr("ru.pashka.brrainz.achtung", "Achtung! Russian Language");
        ru.load_after = vec!["Brrainz.Achtung".into()];
        let all = vec![achtung.clone(), ru.clone()];
        assert_eq!(
            related_mods(&ru, &all).get("brrainz.achtung"),
            Some(&Relation::Original)
        );
        assert_eq!(
            related_mods(&achtung, &all).get("ru.pashka.brrainz.achtung"),
            Some(&Relation::Translation)
        );
    }

    #[test]
    fn a_translation_goes_with_the_last_mod_it_translates() {
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let of = |id: &str, needs: &[&str], after: &[&str]| ModInfo {
            dependencies: list(needs),
            load_after: list(after),
            translation_of: needs.first().or(after.first()).map(|s| s.to_string()),
            ..tr(id, id)
        };
        let mut arms = m("Pete.Sidearms", "Simple sidearms");
        arms.dependencies = list(&["brrainz.harmony"]);
        let mut fork = of("fork.ru", &["Pete.Sidearms"], &[]);
        fork.dependency_alternatives
            .insert("pete.sidearms".into(), list(&["New.Sidearms"]));
        let all = [
            m("brrainz.harmony", "Harmony"),
            m("other", "Other mod"),
            m("New.Sidearms", "Reworked"),
            arms,
            of("arms.ru", &["Pete.Sidearms"], &["Pete.Sidearms", "other"]),
            of("arms.de", &["brrainz.harmony"], &["Pete.Sidearms"]),
            of("arms.fr", &[], &["Pete.Sidearms"]),
            of("pack.ru", &[], &["Pete.Sidearms", "other"]),
            fork,
        ];
        let active = list(&[
            "brrainz.harmony",
            "other",
            "new.sidearms",
            "arms.ru",
            "arms.de",
            "arms.fr",
            "pack.ru",
            "fork.ru",
        ]);
        let off = list(&["pete.sidearms"]);
        assert_eq!(
            translations_left_alone(&active, &off, &all),
            ["arms.ru", "arms.de", "arms.fr"]
        );
        // The last of the pack's mods goes too; the other copy of a mod is still the mod.
        assert_eq!(
            translations_left_alone(&list(&["brrainz.harmony", "pack.ru"]), &off, &all),
            ["pack.ru"]
        );
        let copy = list(&["pete.sidearms_steam", "arms.ru"]);
        assert!(translations_left_alone(&copy, &off, &all).is_empty());
        assert!(translations_left_alone(&active, &list(&["unrelated"]), &all).is_empty());
    }

    #[test]
    fn a_mod_brings_the_translation_that_is_on_disk() {
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ru = |id: &str, needs: &[&str]| ModInfo {
            dependencies: list(needs),
            translation_of: Some(needs[0].to_string()),
            languages: list(&["Russian"]),
            ..tr(id, id)
        };
        let mut arms = m("arms", "Simple sidearms");
        arms.dependencies = list(&["brrainz.harmony"]);
        let mut speaks = m("speaks", "Has it");
        speaks.languages = list(&["Russian"]);
        let mut enemy = m("enemy", "Enemy");
        enemy.incompatible_with = list(&["arms.ru"]);
        let mut old = ru("arms.old", &["arms"]);
        old.name = "old".into();
        let mut french = ru("arms.fr", &["arms"]);
        french.languages = list(&["French"]);
        let all = [
            m("brrainz.harmony", "Harmony"),
            arms,
            speaks,
            enemy,
            old,
            french,
            ru("arms.ru", &["brrainz.harmony", "arms"]),
            ru("speaks.ru", &["speaks"]),
            ru("pack.ru", &["other", "absent"]),
            m("other", "Other"),
        ];
        let find = |active: &[&str], of: &[&str]| {
            let russian = |m: &ModInfo| m.languages.iter().any(|l| l == "Russian");
            translations_to_turn_on(&list(active), &list(of), &all, russian, |m| m.name != "old")
        };
        assert_eq!(find(&["brrainz.harmony", "Arms"], &["Arms"]), ["arms.ru"]);
        // Harmony is only what the mod needs, not what the translation is for.
        assert!(find(&["brrainz.harmony", "arms"], &["brrainz.harmony"]).is_empty());
        assert!(find(&["brrainz.harmony", "arms", "arms.old"], &["arms"]).is_empty());
        assert!(find(&["speaks"], &["speaks"]).is_empty());
        // Both the race and its add-on are on: the translation is the race's, which it needs.
        let mut addon = m("race.addon", "Race addon");
        addon.dependencies = list(&["race"]);
        let mut race = ru("race.ru", &["race"]);
        race.load_after = list(&["race", "race.addon"]);
        let races = [m("race", "Race"), addon, race];
        let on = list(&["race", "race.ru"]);
        assert!(translations_left_alone(&on, &list(&["race.addon"]), &races).is_empty());
        // Needs only the framework of a mod that isn't here.
        let far = [m("frame.core", "Framework"), ru("author.gardens", &["frame.core"])];
        let on = list(&["frame.core"]);
        assert!(translations_to_turn_on(&on, &on, &far, |m| !m.languages.is_empty(), |_| true).is_empty());
        // The active translation of another mod only loads after this one too.
        let mut cooking = ru("OW.RU.Cooking", &["cooking"]);
        cooking.name = "Vanilla Cooking Expanded Russian".into();
        cooking.dependencies.clear();
        cooking.load_after = list(&["cooking", "plants"]);
        let mut plants = ru("OW.RU.Plants", &["plants"]);
        plants.name = "Vanilla Plants Expanded Russian".into();
        plants.dependencies.clear();
        plants.load_after = list(&["plants", "cooking"]);
        let vanilla = [
            m("cooking", "Vanilla Cooking Expanded"),
            m("plants", "Vanilla Plants Expanded"),
            cooking,
            plants,
        ];
        let on = list(&["cooking", "plants", "ow.ru.cooking"]);
        assert_eq!(
            translations_to_turn_on(&on, &on, &vanilla, |m| !m.languages.is_empty(), |_| true),
            ["OW.RU.Plants"]
        );
        // It needs a mod that isn't on; it conflicts with one that is.
        assert!(find(&["other"], &["other"]).is_empty());
        assert_eq!(find(&["brrainz.harmony", "arms", "enemy"], &["arms"]), ["arms.old"]);
        assert!(find(&["brrainz.harmony"], &["arms"]).is_empty());
    }
}
