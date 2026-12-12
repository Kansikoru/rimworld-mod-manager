use crate::models::{is_protected_package_id, ModInfo};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DependencyProblem {
    /// The dependency isn't on disk (neither from the Workshop nor local).
    Missing {
        dependent_name: String,
        dependent_id: String,
        required_id: String,
        /// The name and Workshop item the dependent mod's About.xml gives for it, if any.
        required_info: crate::models::DependencyInfo,
        /// The game leaves this dependency out (About.xml doesn't name it in full).
        game_ignores: bool,
    },
    /// The dependency is installed but not in the active list.
    Disabled {
        dependent_name: String,
        dependent_id: String,
        required_id: String,
        required_name: String,
    },
    /// The dependency is active but loads AFTER the mod that needs it.
    WrongOrder {
        dependent_name: String,
        dependent_id: String,
        required_name: String,
        required_id: String,
    },
    /// The dependency, in its turn, needs the mod that needs it: straight away or through
    /// other active mods. No order puts each of them after what it needs, so moving one only
    /// turns the warning around. The game doesn't check the order of dependencies: the mods'
    /// `loadAfter` / `loadBefore` and the sort decide it.
    DependencyLoop {
        dependent_name: String,
        dependent_id: String,
        required_name: String,
        required_id: String,
    },
    /// The mod declares `incompatibleWith` a mod that is also active.
    Incompatible {
        dependent_name: String,
        dependent_id: String,
        other_name: String,
        other_id: String,
    },
    /// Both copies of a mod are on, the one in the Mods folder and the Workshop one
    /// (`<id>_steam`): the game turns the Workshop copy off when it starts.
    BothCopies { name: String, steam_id: String },
}

impl DependencyProblem {
    /// The mod the problem is shown on.
    pub fn dependent_id(&self) -> &str {
        match self {
            DependencyProblem::Missing { dependent_id, .. }
            | DependencyProblem::Disabled { dependent_id, .. }
            | DependencyProblem::WrongOrder { dependent_id, .. }
            | DependencyProblem::DependencyLoop { dependent_id, .. }
            | DependencyProblem::Incompatible { dependent_id, .. } => dependent_id,
            DependencyProblem::BothCopies { steam_id, .. } => steam_id,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DependencyReport {
    pub problems: Vec<DependencyProblem>,
}

impl DependencyReport {
    pub fn is_empty(&self) -> bool {
        self.problems.is_empty()
    }

    pub fn missing_count(&self) -> usize {
        self.problems
            .iter()
            .filter(|p| matches!(p, DependencyProblem::Missing { .. }))
            .count()
    }

    pub fn disabled_count(&self) -> usize {
        self.problems
            .iter()
            .filter(|p| matches!(p, DependencyProblem::Disabled { .. }))
            .count()
    }

    pub fn order_count(&self) -> usize {
        self.problems
            .iter()
            .filter(|p| matches!(p, DependencyProblem::WrongOrder { .. }))
            .count()
    }

    /// Mods on twice (`BothCopies`): (the Workshop copy's ID, the name).
    pub fn both_copies(&self) -> Vec<(String, String)> {
        self.problems
            .iter()
            .filter_map(|p| match p {
                DependencyProblem::BothCopies { name, steam_id } => Some((steam_id.clone(), name.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn incompatible_count(&self) -> usize {
        self.incompatible_pairs().len()
    }

    /// Incompatible pairs, each once even when both mods declare it:
    /// `((id, name), (id, name))`.
    pub fn incompatible_pairs(&self) -> Vec<((String, String), (String, String))> {
        let mut seen = std::collections::HashSet::new();
        self.problems
            .iter()
            .filter_map(|p| match p {
                DependencyProblem::Incompatible {
                    dependent_name,
                    dependent_id,
                    other_name,
                    other_id,
                } => {
                    let (a, b) = (dependent_id.to_lowercase(), other_id.to_lowercase());
                    let key = if a <= b { (a, b) } else { (b, a) };
                    seen.insert(key).then(|| {
                        (
                            (dependent_id.clone(), dependent_name.clone()),
                            (other_id.clone(), other_name.clone()),
                        )
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// Something "Auto-fix" can do: enable installed dependencies or sort them. Not missing
    /// mods (there is nothing on disk to enable) and not incompatibilities (which of two
    /// mods to turn off is the player's choice).
    pub fn auto_fixable(&self) -> bool {
        self.disabled_count() + self.order_count() > 0
    }

    /// Dependencies that aren't installed: `(dependent mod's ID, its name, required ID)`,
    /// each pair once.
    /// Dependencies that load after the mod needing them: `(mod's ID, its name, dependency's
    /// ID, its name)`, each pair once.
    pub fn order_list(&self) -> Vec<(String, String, String, String)> {
        let mut seen = HashSet::new();
        self.problems
            .iter()
            .filter_map(|p| match p {
                DependencyProblem::WrongOrder {
                    dependent_name,
                    dependent_id,
                    required_name,
                    required_id,
                } => seen
                    .insert((dependent_id.to_lowercase(), required_id.to_lowercase()))
                    .then(|| {
                        (
                            dependent_id.clone(),
                            dependent_name.clone(),
                            required_id.clone(),
                            required_name.clone(),
                        )
                    }),
                _ => None,
            })
            .collect()
    }

    /// Pairs of mods that need each other (`DependencyLoop`): `(the upper mod's ID, its name,
    /// the lower one's ID, its name)`.
    pub fn loop_list(&self) -> Vec<(String, String, String, String)> {
        self.problems
            .iter()
            .filter_map(|p| match p {
                DependencyProblem::DependencyLoop {
                    dependent_name,
                    dependent_id,
                    required_name,
                    required_id,
                } => Some((
                    dependent_id.clone(),
                    dependent_name.clone(),
                    required_id.clone(),
                    required_name.clone(),
                )),
                _ => None,
            })
            .collect()
    }

    pub fn missing_list(&self) -> Vec<MissingDependency> {
        let mut seen = HashSet::new();
        self.problems
            .iter()
            .filter_map(|p| match p {
                DependencyProblem::Missing {
                    dependent_name,
                    dependent_id,
                    required_id,
                    required_info,
                    game_ignores,
                } => seen
                    .insert((dependent_id.to_lowercase(), required_id.to_lowercase()))
                    .then(|| MissingDependency {
                        dependent_id: dependent_id.clone(),
                        dependent_name: dependent_name.clone(),
                        required_id: required_id.clone(),
                        required_info: required_info.clone(),
                        game_ignores: *game_ignores,
                    }),
                _ => None,
            })
            .collect()
    }
}

/// A dependency that isn't installed, once per (mod, dependency) pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingDependency {
    pub dependent_id: String,
    pub dependent_name: String,
    pub required_id: String,
    pub required_info: crate::models::DependencyInfo,
    /// The game leaves it out: About.xml doesn't name it in full.
    pub game_ignores: bool,
}

impl MissingDependency {
    /// The name to show: About.xml's `displayName`, else the one the Workshop database
    /// knows, else the bare ID.
    pub fn required_name<'a>(&'a self, index: Option<&'a crate::workshop_db::WorkshopIndex>) -> &'a str {
        if !self.required_info.name.is_empty() {
            return &self.required_info.name;
        }
        index
            .and_then(|idx| idx.name_for_package(&self.required_id))
            .unwrap_or(&self.required_id)
    }
}

/// Mods that satisfy a dependency on another mod.
/// Prepatcher's author: "zetrith.prepatcher (this mod) satisfies dependencies on brrainz.harmony".
pub fn dependency_substitutes(dep_lower: &str) -> &'static [&'static str] {
    match dep_lower {
        "brrainz.harmony" => &["zetrith.prepatcher"],
        _ => &[],
    }
}

/// Checks every dependency of the current active list.
pub fn validate_dependencies(active_package_ids: &[String], all_mods: &[ModInfo]) -> DependencyReport {
    let mut report = DependencyReport::default();

    let installed_map: HashMap<String, &ModInfo> = all_mods.iter().map(|m| (m.package_id.to_lowercase(), m)).collect();

    // RimWorld calls the Workshop copy of a mod that also exists as a local copy
    // `<id>_steam`. For dependencies it is the same mod: `brrainz.harmony_steam` satisfies
    // "needs brrainz.harmony", and its own dependencies are checked too.
    let canonical = |id: &str| -> String {
        let lower = id.to_lowercase();
        if installed_map.contains_key(&lower) {
            return lower;
        }
        match lower.strip_suffix("_steam") {
            Some(base) if installed_map.contains_key(base) => base.to_string(),
            _ => lower,
        }
    };

    let active_indices: HashMap<String, usize> = active_package_ids
        .iter()
        .enumerate()
        .map(|(idx, id)| (canonical(id), idx))
        .collect();

    let mut seen_problems: HashSet<(String, String)> = HashSet::new();

    // What each active mod needs, to find dependencies that need, straight away or through
    // other active mods, the mod that needs them. A mod that is off has no entry: a path
    // ends there.
    let needs_active: HashMap<&str, Vec<String>> = active_indices
        .keys()
        .filter_map(|id| {
            let m = installed_map.get(id)?;
            let deps = m.dependencies.iter().map(|d| d.trim().to_lowercase()).collect();
            Some((id.as_str(), deps))
        })
        .collect();
    let needs = |from: &str, to: &str| -> bool {
        let mut seen: HashSet<&str> = HashSet::from([from]);
        let mut stack = vec![from];
        while let Some(at) = stack.pop() {
            for next in needs_active.get(at).into_iter().flatten() {
                if next == to {
                    return true;
                }
                if seen.insert(next.as_str()) {
                    stack.push(next.as_str());
                }
            }
        }
        false
    };

    // The game turns the second of two enabled copies off (`ModsConfig`: "more than one
    // enabled instance"), and that is the Workshop one: it adds the Mods folder's first.
    let active_lower: HashSet<String> = active_package_ids.iter().map(|id| id.trim().to_lowercase()).collect();
    for id in active_package_ids {
        let lower = id.trim().to_lowercase();
        let Some(base) = lower.strip_suffix("_steam") else {
            continue;
        };
        if active_lower.contains(base) && seen_problems.insert((lower.clone(), "both".into())) {
            let name = installed_map
                .get(base)
                .map_or_else(|| base.to_string(), |m| m.name.clone());
            report.problems.push(DependencyProblem::BothCopies {
                name,
                steam_id: id.clone(),
            });
        }
    }

    for (current_idx, active_id) in active_package_ids.iter().enumerate() {
        let active_lower = canonical(active_id);
        let Some(mod_info) = installed_map.get(&active_lower) else {
            continue;
        };

        for dep_raw in &mod_info.dependencies {
            let dep_lower = dep_raw.trim().to_lowercase();

            if dep_lower.is_empty() || dep_lower == active_lower {
                continue;
            }

            if !seen_problems.insert((active_lower.clone(), dep_lower.clone())) {
                continue;
            }

            // Another active mod can stand in for the dependency: Prepatcher "can be used in
            // place of the Harmony mod", and About.xml may list alternativePackageIds.
            let declared_alternatives = mod_info
                .dependency_alternatives
                .get(&dep_lower)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let substitute_active = dependency_substitutes(&dep_lower)
                .iter()
                .any(|alt| active_indices.contains_key(*alt))
                || declared_alternatives
                    .iter()
                    .any(|alt| active_indices.contains_key(&alt.to_lowercase()));
            if substitute_active && !active_indices.contains_key(&dep_lower) {
                continue;
            }

            // 1. Core and the official DLCs.
            if is_protected_package_id(&dep_lower) {
                if let Some(&dep_idx) = active_indices.get(&dep_lower) {
                    if dep_idx > current_idx {
                        report.problems.push(DependencyProblem::WrongOrder {
                            dependent_name: mod_info.name.clone(),
                            dependent_id: mod_info.package_id.clone(),
                            required_name: dep_raw.clone(),
                            required_id: dep_raw.clone(),
                        });
                    }
                } else {
                    report.problems.push(DependencyProblem::Disabled {
                        dependent_name: mod_info.name.clone(),
                        dependent_id: mod_info.package_id.clone(),
                        required_id: dep_raw.clone(),
                        required_name: dep_raw.clone(),
                    });
                }
                continue;
            }

            // 2. Regular mods.
            if let Some(dep_mod) = installed_map.get(&dep_lower) {
                if let Some(&dep_idx) = active_indices.get(&dep_lower) {
                    if dep_idx > current_idx && needs(&dep_lower, &active_lower) {
                        report.problems.push(DependencyProblem::DependencyLoop {
                            dependent_name: mod_info.name.clone(),
                            dependent_id: mod_info.package_id.clone(),
                            required_name: dep_mod.name.clone(),
                            required_id: dep_mod.package_id.clone(),
                        });
                    } else if dep_idx > current_idx {
                        report.problems.push(DependencyProblem::WrongOrder {
                            dependent_name: mod_info.name.clone(),
                            dependent_id: mod_info.package_id.clone(),
                            required_name: dep_mod.name.clone(),
                            required_id: dep_mod.package_id.clone(),
                        });
                    }
                } else {
                    report.problems.push(DependencyProblem::Disabled {
                        dependent_name: mod_info.name.clone(),
                        dependent_id: mod_info.package_id.clone(),
                        required_id: dep_mod.package_id.clone(),
                        required_name: dep_mod.name.clone(),
                    });
                }
            } else {
                report.problems.push(DependencyProblem::Missing {
                    dependent_name: mod_info.name.clone(),
                    dependent_id: mod_info.package_id.clone(),
                    required_id: dep_raw.clone(),
                    required_info: mod_info.dependency_info.get(&dep_lower).cloned().unwrap_or_default(),
                    game_ignores: mod_info.unchecked_dependencies.contains(&dep_lower),
                });
            }
        }

        // incompatibleWith: both mods are active at the same time
        for other_raw in &mod_info.incompatible_with {
            let other_lower = other_raw.trim().to_lowercase();
            if other_lower.is_empty() || other_lower == active_lower || !active_indices.contains_key(&other_lower) {
                continue;
            }
            if !seen_problems.insert((active_lower.clone(), format!("!{other_lower}"))) {
                continue;
            }
            let other_name = installed_map
                .get(&other_lower)
                .map(|m| m.name.clone())
                .unwrap_or_else(|| other_raw.clone());
            report.problems.push(DependencyProblem::Incompatible {
                dependent_name: mod_info.name.clone(),
                dependent_id: mod_info.package_id.clone(),
                other_name,
                other_id: other_raw.clone(),
            });
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModInfo, ModOrigin};

    fn m(id: &str, deps: &[&str]) -> ModInfo {
        ModInfo {
            package_id: id.to_string(),
            name: id.to_string(),
            name_lower: id.to_lowercase(),
            author: String::new(),
            description: String::new(),
            dir_path: std::path::PathBuf::new(),
            preview_path: None,
            supported_versions: vec![],
            load_after: vec![],
            force_load_after: vec![],
            load_before: vec![],
            force_load_before: vec![],
            dependencies: deps.iter().map(|d| d.to_string()).collect(),
            origin: ModOrigin::Workshop,
            languages: vec![],
            is_translation_mod: false,
            parent_package_id: None,
            steam_item_id: None,
            has_defs: true,
            has_assemblies: true,
            has_other_content: true,
            ..Default::default()
        }
    }

    /// A dependency About.xml doesn't name in full is missing all the same, marked as one the
    /// game doesn't check.
    #[test]
    fn a_missing_dependency_the_game_leaves_out_is_marked() {
        let mut a = m("a.mod", &["Some.Lib", "other.lib"]);
        a.unchecked_dependencies = vec!["some.lib".into()];
        let report = validate_dependencies(&ids(&["a.mod"]), &[a]);
        let marked: Vec<(String, bool)> = report
            .missing_list()
            .into_iter()
            .map(|d| (d.required_id, d.game_ignores))
            .collect();
        assert_eq!(
            marked,
            [("Some.Lib".to_string(), true), ("other.lib".to_string(), false)]
        );
    }

    #[test]
    fn both_copies_on_are_found() {
        let mods = [m("a.lib", &[])];
        let report = validate_dependencies(&ids(&["a.lib", "A.Lib_steam", "a.lib_steam", "b.mod_steam"]), &mods);
        assert_eq!(report.both_copies(), [("A.Lib_steam".to_string(), "a.lib".to_string())]);
        assert!(validate_dependencies(&ids(&["a.lib_steam"]), &mods)
            .both_copies()
            .is_empty());
        // Whatever the letter case of either.
        let report = validate_dependencies(&ids(&["A.LIB", "a.lib_steam"]), &mods);
        assert_eq!(report.both_copies().len(), 1);
    }

    /// Issue #5: Layered Wall Destruction and its Additional Patches need each other, and
    /// "Move after it" only turned the warning around.
    #[test]
    fn mods_that_need_each_other_are_a_loop_in_any_order() {
        let mods = [
            m(
                "keshash.layeredwalldestruction",
                &["seromas.layereddestruction.patches"],
            ),
            m(
                "seromas.layereddestruction.patches",
                &["Keshash.LayeredWallDestruction"],
            ),
            m("other.mod", &["keshash.layeredwalldestruction"]),
        ];
        for order in [
            ["keshash.layeredwalldestruction", "seromas.layereddestruction.patches"],
            ["seromas.layereddestruction.patches", "keshash.layeredwalldestruction"],
        ] {
            let report = validate_dependencies(&ids(&order), &mods);
            assert_eq!(report.order_count(), 0, "{order:?}");
            assert_eq!(
                report.loop_list(),
                [(
                    order[0].to_string(),
                    order[0].to_string(),
                    order[1].to_string(),
                    order[1].to_string()
                )],
                "the upper one is shown, once"
            );
        }
        // Through a third mod too, and the Workshop copy of one is the same mod.
        let mods = [m("a.a", &["b.b"]), m("b.b", &["c.c"]), m("c.c", &["a.a"])];
        let report = validate_dependencies(&ids(&["a.a_steam", "b.b", "c.c"]), &mods);
        assert_eq!((report.order_count(), report.loop_list().len()), (0, 2));
        // A plain wrong order stays one, and a loop through a mod that is off is none yet.
        let mods = [m("a.a", &["b.b"]), m("b.b", &["c.c"]), m("c.c", &["a.a"])];
        let report = validate_dependencies(&ids(&["a.a", "b.b"]), &mods);
        assert_eq!((report.order_count(), report.loop_list().len()), (1, 0));
    }

    #[test]
    fn alternatives_and_incompatibilities() {
        let mut needs_lib = m("someone.mod", &["original.lib"]);
        needs_lib
            .dependency_alternatives
            .insert("original.lib".into(), vec!["fork.lib".into()]);
        needs_lib.incompatible_with = vec!["bad.mod".into()];
        let mods = vec![m("fork.lib", &[]), m("bad.mod", &[]), needs_lib];

        let active: Vec<String> = ["fork.lib", "someone.mod"].iter().map(|s| s.to_string()).collect();
        assert!(
            validate_dependencies(&active, &mods).is_empty(),
            "fork satisfies the dependency"
        );

        let with_bad: Vec<String> = ["fork.lib", "someone.mod", "bad.mod"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let rep = validate_dependencies(&with_bad, &mods);
        assert_eq!(rep.incompatible_count(), 1);
        assert_eq!(rep.problems[0].dependent_id(), "someone.mod");
        assert!(!rep.auto_fixable(), "only the player can pick which mod to turn off");

        // Both mods declare it: still one pair.
        let mut bad = m("bad.mod", &[]);
        bad.incompatible_with = vec!["Someone.Mod".into()];
        let mut needs_lib = mods[2].clone();
        needs_lib.incompatible_with = vec!["bad.mod".into()];
        let both = vec![m("fork.lib", &[]), bad, needs_lib];
        let rep = validate_dependencies(&with_bad, &both);
        assert_eq!(rep.incompatible_pairs().len(), 1);
    }

    #[test]
    fn prepatcher_satisfies_harmony_dependency() {
        let mods = vec![
            m("zetrith.prepatcher", &[]),
            m("brrainz.harmony", &[]),
            m("ludeon.rimworld", &[]),
            m("someone.mod", &["brrainz.harmony"]),
        ];
        let active: Vec<String> = ["zetrith.prepatcher", "ludeon.rimworld", "someone.mod"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(validate_dependencies(&active, &mods).is_empty());

        let without_prepatcher: Vec<String> = ["ludeon.rimworld", "someone.mod"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(validate_dependencies(&without_prepatcher, &mods).disabled_count(), 1);
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn dlc_that_isnt_installed_is_missing_not_disabled() {
        // Biotech is not owned: it isn't among the scanned mods at all.
        let mods = vec![
            m("ludeon.rimworld", &[]),
            m("someone.genes", &["ludeon.rimworld.biotech"]),
        ];
        let report = validate_dependencies(&ids(&["ludeon.rimworld", "someone.genes"]), &mods);
        assert_eq!(report.missing_count(), 1, "reported as not found");
        assert!(!report.auto_fixable(), "auto-fix has nothing on disk to enable");
        let missing = report.missing_list();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].dependent_id, "someone.genes");
        assert_eq!(missing[0].required_id, "ludeon.rimworld.biotech");
        assert_eq!(
            missing[0].required_name(None),
            "ludeon.rimworld.biotech",
            "no name known: the ID"
        );
        assert_eq!(
            report.disabled_count(),
            0,
            "so the auto-fix never adds a DLC the player doesn't have"
        );

        // Owned but turned off: that one is "disabled" and the auto-fix may turn it on.
        let owned = vec![
            m("ludeon.rimworld", &[]),
            m("ludeon.rimworld.biotech", &[]),
            m("someone.genes", &["ludeon.rimworld.biotech"]),
        ];
        let report = validate_dependencies(&ids(&["ludeon.rimworld", "someone.genes"]), &owned);
        assert_eq!((report.missing_count(), report.disabled_count()), (0, 1));
    }

    #[test]
    fn workshop_copy_with_steam_suffix_counts_as_the_mod() {
        let mods = vec![
            m("brrainz.harmony", &[]),
            m("someone.mod", &["brrainz.harmony"]),
            m("other.mod", &["needed.lib"]),
        ];
        // Harmony is enabled as its Workshop copy: the dependency is met, not "disabled".
        let report = validate_dependencies(&ids(&["brrainz.harmony_steam", "someone.mod"]), &mods);
        assert!(report.is_empty(), "{:?}", report.problems);

        // A mod enabled as `_steam` has its own dependencies checked.
        let report = validate_dependencies(&ids(&["Other.Mod_steam"]), &mods);
        assert_eq!(report.missing_count(), 1);
        assert_eq!(report.problems[0].dependent_id(), "other.mod");

        // Order still matters with the suffix.
        let report = validate_dependencies(&ids(&["someone.mod", "brrainz.harmony_steam"]), &mods);
        assert_eq!(report.order_count(), 1);
    }
}
