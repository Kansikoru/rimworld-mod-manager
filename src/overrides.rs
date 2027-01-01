//! Which active mods change the same thing, so that only the one lower in the list is seen.
//!
//! The game keeps one def of a type and name, the last one loaded, and applies patches in load
//! order, so a value two mods replace is the last one's. Both are read from the mods' files
//! (`mod_content`), without starting the game. What mods do in code (Harmony) isn't seen here:
//! the companion mod tells about that after a start.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::mod_content::{plain_id, DefId, ModContent};
use crate::models::ModInfo;

/// What one mod covers of another. The mods are given by their place in the list passed to `find`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Overlap {
    /// Lower in the list: what it says counts.
    pub winner: usize,
    pub loser: usize,
    pub defs: Vec<DefId>,
    /// XPaths of the values both replace.
    pub values: Vec<String>,
    /// One of the two names the other in its `About.xml` (a dependency, load after or before
    /// it): most likely it is made to change that mod.
    pub intended: bool,
    /// A translation for another version of the game covers the mod it translates.
    pub outdated: bool,
}

impl Overlap {
    pub fn count(&self) -> usize {
        self.defs.len() + self.values.len()
    }

    /// "ThingDef Steel", "/Defs/…": what is covered, for a list.
    pub fn lines(&self) -> Vec<String> {
        let defs = self.defs.iter().map(|d| format!("{} {}", d.kind, d.name));
        defs.chain(self.values.iter().cloned()).collect()
    }
}

/// `mods`: the active mods in load order; `contents[i]` is what the game loads from `mods[i]`.
/// What is the same in both mods isn't a difference and is left out. Changes of the game's own
/// defs aren't listed: that is what mods are for. The biggest overlaps come first.
pub fn find(mods: &[&ModInfo], contents: &[Arc<ModContent>], version: Option<&str>) -> Vec<Overlap> {
    let active: HashSet<String> = mods.iter().map(|m| plain_id(&m.package_id)).collect();
    let names: HashSet<String> = mods.iter().map(|m| m.name.clone()).collect();
    let ours = |m: &ModInfo| !plain_id(&m.package_id).starts_with("ludeon.rimworld");

    let mut defs: HashMap<&DefId, Vec<(usize, u64)>> = HashMap::new();
    let mut values: HashMap<&str, Vec<(usize, u64)>> = HashMap::new();
    fn add(list: &mut Vec<(usize, u64)>, at: usize, text: u64) {
        match list.last_mut() {
            // Twice in one mod: its own last word.
            Some((mod_index, number)) if *mod_index == at => *number = text,
            _ => list.push((at, text)),
        }
    }
    for (i, content) in contents.iter().enumerate().filter(|(i, _)| ours(mods[*i])) {
        for def in content.defs.iter().filter(|d| d.only_with.holds(&active)) {
            add(defs.entry(&def.id).or_default(), i, def.text);
        }
        let sure = |p: &&crate::mod_content::PatchEntry| !p.conditional && p.applies(&active, &names);
        for patch in content.patches.iter().filter(sure) {
            add(values.entry(&patch.xpath).or_default(), i, patch.value);
        }
    }

    let mut pairs: BTreeMap<(usize, usize), Overlap> = BTreeMap::new();
    let mut pair = |list: &[(usize, u64)], put: &dyn Fn(&mut Overlap)| {
        let Some((&(winner, kept), losers)) = list.split_last() else {
            return;
        };
        for &(loser, _) in losers.iter().filter(|(_, text)| *text != kept) {
            put(pairs.entry((winner, loser)).or_insert_with(|| Overlap {
                winner,
                loser,
                ..Default::default()
            }));
        }
    };
    for (id, list) in &defs {
        pair(list, &|o| o.defs.push((*id).clone()));
    }
    for (xpath, list) in &values {
        pair(list, &|o| o.values.push(xpath.to_string()));
    }

    let mut out: Vec<Overlap> = pairs.into_values().collect();
    for o in &mut out {
        o.defs.sort();
        o.values.sort();
        let (w, l) = (mods[o.winner], mods[o.loser]);
        o.intended = crate::companion_report::pair_is_declared(
            Some(w),
            &plain_id(&w.package_id),
            Some(l),
            &plain_id(&l.package_id),
        ) || w
            .parent_package_id
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(&l.package_id));
        // A translation has no business changing objects. One made for an older version of the
        // game brings that version's objects back over the mod's new ones.
        o.outdated = (w.is_translation_mod || w.translation_of.is_some())
            && crate::version_check::supports_version(w, version) == Some(false);
        o.intended &= !o.outdated;
    }
    out.sort_by_key(|o| (o.intended, std::cmp::Reverse(o.count()), o.winner, o.loser));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mod_content::{parse_defs, parse_patches};

    fn a_mod(id: &str, after: &[&str], defs: &str, patches: &str) -> (ModInfo, Arc<ModContent>) {
        let info = ModInfo {
            package_id: id.into(),
            name: id.to_uppercase(),
            load_after: after.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let content = ModContent {
            defs: parse_defs(&format!("<Defs>{defs}</Defs>")),
            patches: parse_patches(&format!("<Patch>{patches}</Patch>")),
            ..Default::default()
        };
        (info, Arc::new(content))
    }

    fn gun(name: &str, cost: u32) -> String {
        format!("<ThingDef><defName>{name}</defName><cost>{cost}</cost></ThingDef>")
    }

    fn replace(path: &str, value: u32) -> String {
        let value = format!("<xpath>{path}</xpath><value><a>{value}</a></value>");
        format!(r#"<Operation Class="PatchOperationReplace">{value}</Operation>"#)
    }

    /// Each overlap as "winner>loser what", with `*` for an intended one.
    fn found(mods: &[(ModInfo, Arc<ModContent>)]) -> Vec<String> {
        let infos: Vec<&ModInfo> = mods.iter().map(|(m, _)| m).collect();
        let contents: Vec<_> = mods.iter().map(|(_, c)| c.clone()).collect();
        let line = |o: &Overlap| {
            let (w, l) = (&infos[o.winner].package_id, &infos[o.loser].package_id);
            let star = if o.intended { "*" } else { "" };
            format!("{w}>{l}{star} {}", o.lines().join("; "))
        };
        find(&infos, &contents, Some("1.6")).iter().map(line).collect()
    }

    #[test]
    fn the_lower_mod_covers_the_upper_one() {
        let mods = [
            a_mod("ludeon.rimworld", &[], &gun("Steel", 1), ""),
            a_mod(
                "a",
                &[],
                &[gun("X", 1), gun("Y", 1), gun("Same", 1)].concat(),
                &replace("p", 1),
            ),
            a_mod("b", &[], &[gun("X", 2), gun("Same", 1), gun("Steel", 9)].concat(), ""),
            a_mod("c", &["A"], &gun("X", 3), &[replace("p", 2), replace("q", 1)].concat()),
        ];
        // "Same" is the same in both, and Steel is the game's own.
        assert_eq!(found(&mods), ["c>b ThingDef X", "c>a* ThingDef X; p"]);
        assert_eq!(found(&mods[..3]), ["b>a ThingDef X"]);
        assert_eq!(found(&mods[..2]), Vec::<String>::new());
    }

    /// A def of another type with the same name is another def; what isn't loaded with these
    /// mods, and what only the game can decide, doesn't count.
    #[test]
    fn only_what_is_loaded_and_the_same_counts() {
        let other = "<HediffDef><defName>X</defName></HediffDef>";
        let with = r#"<ThingDef MayRequire="not.here"><defName>X</defName></ThingDef>"#;
        let find = |names: &str| {
            let inner = r#"<match Class="PatchOperationReplace"><xpath>p</xpath></match>"#;
            format!(r#"<Operation Class="PatchOperationFindMod"><mods><li>{names}</li></mods>{inner}</Operation>"#)
        };
        let unsure = r#"<Operation Class="PatchOperationConditional"><xpath>z</xpath><match Class="PatchOperationReplace"><xpath>p</xpath></match></Operation>"#;
        let upper = a_mod("a", &[], &gun("X", 1), &replace("p", 1));
        for (defs, patches) in [(other, String::new()), (with, find("Nobody")), ("", unsure.to_string())] {
            assert_eq!(
                found(&[upper.clone(), a_mod("b", &[], defs, &patches)]),
                Vec::<String>::new()
            );
        }
        assert_eq!(found(&[upper, a_mod("b", &[], "", &find("A"))]), ["b>a p"]);
    }

    #[test]
    fn an_old_translation_over_its_mod_is_not_on_purpose() {
        let content = |text: &str| {
            Arc::new(ModContent {
                defs: parse_defs(&format!(
                    "<Defs><ThingDef><defName>A</defName><x>{text}</x></ThingDef></Defs>"
                )),
                ..Default::default()
            })
        };
        let original = ModInfo {
            package_id: "race".into(),
            ..Default::default()
        };
        let words = |version: &str| ModInfo {
            package_id: "race.ru".into(),
            is_translation_mod: true,
            parent_package_id: Some("race".into()),
            supported_versions: vec![version.into()],
            ..Default::default()
        };
        let contents = [content("new"), content("old")];
        let over = |version: &str| {
            let o = find(&[&original, &words(version)], &contents, Some("1.6")).remove(0);
            (o.intended, o.outdated)
        };
        assert_eq!(over("1.6"), (true, false));
        assert_eq!(over("1.4"), (false, true));
    }

    /// The mods of this computer, all on (run by hand:
    /// `RWMM_REAL_DATA=1 cargo test --release live_overrides -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_overrides() {
        let paths = crate::steam::detect_steam_paths();
        let mods = crate::scanner::scan_mods(
            paths.workshop_path.as_deref(),
            paths.local_mods_path.as_deref(),
            paths.game_data_path.as_deref(),
        );
        let (mut mods, _) = crate::scanner::dedupe_mods(mods, &[]);
        crate::scanner::resolve_versioned_fields(&mut mods, paths.game_major_minor().as_deref());
        let ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        let place = crate::sorter::sort_load_order_with_db(&ids, &mods, None);
        mods.sort_by_key(|m| place.iter().position(|id| *id == m.package_id));
        let active = crate::mod_content::plain_ids(&ids);
        let mut cache = crate::mod_content::ContentCache::default();
        let version = paths.game_version.as_deref();
        let (contents, _) = crate::mod_content::read_mods(&mods, &active, version, &mut cache);
        let infos: Vec<&ModInfo> = mods.iter().collect();
        let started = std::time::Instant::now();
        let all = find(&infos, &contents, Some("1.6"));
        let intended = all.iter().filter(|o| o.intended).count();
        println!(
            "{} overlaps, {intended} intended, in {:?}",
            all.len(),
            started.elapsed()
        );
        for o in all.iter().filter(|o| !o.intended).take(60) {
            let lines = o.lines();
            println!(
                "{} > {}: {} — {}",
                infos[o.winner].name,
                infos[o.loser].name,
                o.count(),
                lines[..lines.len().min(3)].join("; ")
            );
        }
    }
}
