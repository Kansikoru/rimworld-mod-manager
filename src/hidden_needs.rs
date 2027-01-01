//! Mods that use another mod's code without saying so in `About.xml`.
//!
//! The game checks only the dependencies a mod lists. What its DLLs really use is written in
//! the DLLs themselves (`dotnet`), so a library that comes from a mod that is off, or from no
//! installed mod at all, can be named before the game is started.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::mod_content::{plain_id, ModContent};
use crate::models::ModInfo;

/// What is wrong with the library a mod uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NeedState {
    /// No installed mod has it.
    Nowhere,
    /// The mod that brings it is off.
    Off,
    /// It is on, but below the mod that is built on it.
    Below,
}

/// A library an active mod uses and can't get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenNeed {
    pub state: NeedState,
    pub mod_id: String,
    pub mod_name: String,
    pub assembly: String,
    /// The mod's own classes are built on it: without it the game can't load the mod's DLL.
    /// Otherwise it may be there for the sake of another mod only.
    pub hard: bool,
    /// Installed mods that bring it, as `(id, name)`: off ones, or, for `Below`, those on.
    pub providers: Vec<(String, String)>,
}

/// What every .NET program has, whatever the game's folder looks like.
fn is_system(assembly: &str) -> bool {
    const NAMES: [&str; 4] = ["mscorlib", "netstandard", "system", "windowsbase"];
    const FAMILIES: [&str; 5] = ["system.", "microsoft.", "mono.", "unityengine", "unity."];
    NAMES.contains(&assembly) || FAMILIES.iter().any(|f| assembly.starts_with(f))
}

/// Where the game keeps its own libraries, from its folder: next to `RimWorld.exe` on 1.7; in
/// `<Name>_Data/Managed` on 1.6 (Windows, Linux); inside the bundle on macOS.
fn library_dirs(game_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in std::iter::once(game_dir.to_path_buf()).chain(crate::platform::game_content_dirs(game_dir)) {
        let inside = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path());
        out.extend(inside.filter(|p| p.is_dir()).map(|p| p.join("Managed")));
        for place in [
            "Contents/Resources/Data/Managed",
            "Contents/MacOS",
            "Contents/Resources",
        ] {
            out.push(dir.join(place));
        }
        out.push(dir);
    }
    out
}

/// The names (lower case) of the libraries the game brings itself.
pub fn game_assemblies(game_dir: &Path) -> HashSet<String> {
    let files = library_dirs(game_dir)
        .into_iter()
        .filter_map(|d| std::fs::read_dir(d).ok());
    let files = files.flatten().flatten().map(|e| e.path());
    files
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")))
        .filter_map(|p| Some(p.file_stem()?.to_string_lossy().to_lowercase()))
        .collect()
}

/// What was found in the DLLs of a list of mods.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub needs: Vec<HiddenNeed>,
    /// Mods built on another mod's code: the order the sort has to keep (`OrderWhy::Code`).
    pub order: Vec<crate::user_order::OrderRule>,
}

/// `contents[i]` is what the game loads from `mods[i]`; `active`: the list, in load order.
/// A library of a mod that is named in `About.xml` is left out: the dependency check tells
/// about that mod already. So is one that nobody has and the mod can do without.
pub fn find(mods: &[ModInfo], contents: &[Arc<ModContent>], active: &[String], of_the_game: &HashSet<String>) -> Found {
    let mut providers: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, content) in contents.iter().enumerate() {
        for name in content.assemblies.iter().map(|a| a.name.to_lowercase()) {
            let list = providers.entry(name).or_default();
            if !list.contains(&i) {
                list.push(i);
            }
        }
    }
    let mut places: HashMap<String, usize> = HashMap::new();
    for (place, id) in active.iter().enumerate() {
        places.entry(plain_id(id)).or_insert(place);
    }
    let place: Vec<Option<usize>> = mods
        .iter()
        .map(|m| places.get(&plain_id(&m.package_id)).copied())
        .collect();
    let named = |i: &usize| (mods[*i].package_id.clone(), mods[*i].name.clone());

    let mut out = Found::default();
    for (i, m) in mods.iter().enumerate() {
        let Some(here) = place[i] else { continue };
        let ids = |lists: &[&Vec<String>]| -> BTreeSet<String> {
            lists.iter().copied().flatten().map(|id| plain_id(id)).collect()
        };
        let mut declared = ids(&[&m.dependencies]);
        declared.extend(m.dependency_alternatives.values().flatten().map(|id| plain_id(id)));
        let mut ordered = ids(&[&m.load_after, &m.force_load_after]);
        ordered.extend(declared.iter().cloned());
        // The assembly by its name in lower case: several DLLs of the mod may use one.
        let mut needs: BTreeMap<String, (&str, bool)> = BTreeMap::new();
        for dll in &contents[i].assemblies {
            let used = dll
                .hard
                .iter()
                .map(|n| (n, true))
                .chain(dll.uses.iter().map(|n| (n, false)));
            for (name, hard) in used {
                let need = needs.entry(name.to_lowercase()).or_insert((name, hard));
                need.1 |= hard;
            }
        }
        for (key, (assembly, hard)) in needs {
            let from = providers.get(&key).map(Vec::as_slice).unwrap_or(&[]);
            if is_system(&key) || of_the_game.contains(&key) || from.contains(&i) {
                continue;
            }
            let is_named = |ids: &BTreeSet<String>| from.iter().any(|p| ids.contains(&plain_id(&mods[*p].package_id)));
            let on: Vec<usize> = from.iter().copied().filter(|p| place[*p].is_some()).collect();
            let (state, of) = if !on.is_empty() {
                if !hard {
                    continue;
                }
                // Of several mods with the same library any will do, so no order is asked for.
                if let [one] = on[..] {
                    out.order.push(crate::user_order::OrderRule {
                        before: mods[one].package_id.to_lowercase(),
                        after: m.package_id.to_lowercase(),
                        before_name: mods[one].name.clone(),
                        after_name: m.name.clone(),
                    });
                }
                if is_named(&ordered) || on.iter().any(|p| place[*p] < Some(here)) {
                    continue;
                }
                (NeedState::Below, on)
            } else if is_named(&declared) || (from.is_empty() && !hard) {
                continue;
            } else if from.is_empty() {
                (NeedState::Nowhere, Vec::new())
            } else {
                (NeedState::Off, from.to_vec())
            };
            out.needs.push(HiddenNeed {
                state,
                mod_id: m.package_id.clone(),
                mod_name: m.name.clone(),
                assembly: assembly.to_string(),
                hard,
                providers: of.iter().map(named).collect(),
            });
        }
    }
    // What breaks a mod first.
    out.needs
        .sort_by(|a, b| b.hard.cmp(&a.hard).then_with(|| a.mod_name.cmp(&b.mod_name)));
    out.order.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dotnet::AssemblyInfo;

    fn dll(name: &str, hard: &[&str], uses: &[&str]) -> AssemblyInfo {
        let set = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        AssemblyInfo {
            name: name.into(),
            uses: set(uses),
            hard: set(hard),
        }
    }

    fn a_mod(id: &str, needs: &[&str], dlls: Vec<AssemblyInfo>) -> (ModInfo, Arc<ModContent>) {
        let info = ModInfo {
            package_id: id.into(),
            name: format!("Mod {id}"),
            dependencies: needs.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let content = ModContent {
            assemblies: dlls,
            ..Default::default()
        };
        (info, Arc::new(content))
    }

    fn found(mods: &[(ModInfo, Arc<ModContent>)], active: &[&str]) -> Vec<(String, String, bool, usize)> {
        let (infos, contents): (Vec<_>, Vec<_>) = mods.iter().cloned().unzip();
        let active: Vec<String> = active.iter().map(|s| s.to_string()).collect();
        let game = ["assembly-csharp".to_string()].into();
        let needs = find(&infos, &contents, &active, &game).needs.into_iter();
        needs
            .map(|n| (n.mod_id, n.assembly, n.hard, n.providers.len()))
            .collect()
    }

    #[test]
    fn a_library_of_a_mod_that_is_off_is_found() {
        let mods = [
            a_mod(
                "a",
                &[],
                vec![dll(
                    "A",
                    &["mscorlib", "Assembly-CSharp"],
                    &["Lib", "UnityEngine.CoreModule"],
                )],
            ),
            a_mod("b", &[], vec![dll("B", &["LIB"], &[]), dll("B2", &[], &["Lib"])]),
            a_mod("lib_steam", &[], vec![dll("Lib", &["mscorlib"], &[])]),
        ];
        let need = |id: &str, name: &str, hard| (id.to_string(), name.to_string(), hard, 1);
        // First the one that can't do without it.
        let both = [need("b", "LIB", true), need("a", "Lib", false)];
        assert_eq!(found(&mods, &["a", "b"]), both);
        assert_eq!(found(&mods, &["a"]), both[1..]);
        // On (as its Steam copy too): nothing is missing. A mod that is off needs nothing.
        assert_eq!(found(&mods, &["lib", "a", "b"]), []);
        assert_eq!(found(&mods, &[]), []);
    }

    #[test]
    fn what_about_xml_names_is_left_to_the_dependency_check() {
        let lib = a_mod("author.lib", &[], vec![dll("Lib", &[], &[])]);
        let declared = a_mod("a", &["Author.Lib"], vec![dll("A", &["Lib"], &[])]);
        assert_eq!(found(&[declared, lib.clone()], &["a"]), []);
        let mut other = a_mod("a", &["some.other"], vec![dll("A", &["Lib"], &[])]);
        assert_eq!(found(&[other.clone(), lib.clone()], &["a"]).len(), 1);
        let instead = [("some.other".to_string(), vec!["author.lib".to_string()])];
        other.0.dependency_alternatives = instead.into();
        assert_eq!(found(&[other, lib], &["a"]), []);
    }

    /// A library nobody has: told only when the mod can't work without it, as compatibility
    /// with a mod the player doesn't have is nothing to worry about.
    #[test]
    fn a_library_nobody_has() {
        let soft = a_mod("a", &[], vec![dll("A", &[], &["Elsewhere"])]);
        assert_eq!(found(&[soft], &["a"]), []);
        let hard = a_mod("a", &[], vec![dll("A", &["Elsewhere"], &[])]);
        assert_eq!(found(&[hard], &["a"]), [("a".into(), "Elsewhere".into(), true, 0)]);
        let own = a_mod("a", &[], vec![dll("A", &["Part"], &[]), dll("Part", &[], &[])]);
        assert_eq!(found(&[own], &["a"]), []);
    }

    /// On, but below the mod built on it: the game loads DLLs in the list's order.
    #[test]
    fn a_library_below_its_mod_is_found_and_sorted_up() {
        let (a, lib) = (
            a_mod("a", &[], vec![dll("A", &["Lib"], &[])]),
            a_mod("lib", &[], vec![dll("Lib", &[], &[])]),
        );
        let user = a_mod("b", &[], vec![dll("B", &[], &["Lib"])]);
        let (mods, contents): (Vec<_>, Vec<_>) = [a, lib, user].into_iter().unzip();
        let check = |mods: &[ModInfo], active: &[&str]| {
            let active: Vec<String> = active.iter().map(|s| s.to_string()).collect();
            find(mods, &contents, &active, &HashSet::new())
        };
        let found = check(&mods, &["a", "b", "lib_steam"]);
        let states: Vec<_> = found.needs.iter().map(|n| (n.mod_id.as_str(), n.state)).collect();
        assert_eq!(
            states,
            [("a", NeedState::Below)],
            "what is only used in methods can wait"
        );
        // The sort learns of it, and then all is well.
        let db = crate::community_rules::CommunityDatabase {
            code_order: found.order,
            ..Default::default()
        };
        let sorted = crate::sorter::sort_load_order_with_db(&["a".into(), "b".into(), "lib".into()], &mods, Some(&db));
        assert_eq!(sorted, ["b", "lib", "a"]);
        assert_eq!(check(&mods, &["b", "lib", "a"]).needs, []);
        let why = crate::sorter::explain_place(&sorted, &mods, Some(&db), "a");
        assert_eq!(why.below, [("lib".to_string(), crate::sorter::OrderWhy::Code)]);
        // What About.xml asks for is told about by the check of the order.
        let mut asks = mods.clone();
        asks[0].load_after.push("Lib".into());
        assert_eq!(check(&asks, &["a", "lib"]).needs, []);
    }

    /// Each system and version of the game keeps its libraries elsewhere.
    #[test]
    fn the_games_own_libraries_are_found() {
        let root = std::env::temp_dir().join(format!("rwmm_game_libs_{}", std::process::id()));
        let places = [
            "RimWorld.dll",
            "RimWorldWin64_Data/Managed/RimWorld.dll",
            "RimWorldLinux_Data/Managed/RimWorld.dll",
        ];
        let mac = [
            "Contents/Resources/Data/Managed/RimWorld.dll",
            "Contents/MacOS/RimWorld.dll",
        ];
        // On macOS the bundle is looked for by its name in the game's folder; elsewhere the
        // bundle itself may stand for that folder.
        let mac: Vec<String> = mac
            .iter()
            .flat_map(|p| {
                let inside = cfg!(target_os = "macos").then(|| format!("RimWorldMac.app/{p}"));
                inside.into_iter().chain([p.to_string()])
            })
            .collect();
        for place in places.iter().map(|p| p.to_string()).chain(mac) {
            let _ = std::fs::remove_dir_all(&root);
            let file = root.join(&place);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "").unwrap();
            std::fs::write(file.with_file_name("Assembly-CSharp.DLL"), "").unwrap();
            std::fs::write(file.with_file_name("notes.txt"), "").unwrap();
            let found = game_assemblies(&root);
            assert_eq!(
                found,
                ["rimworld", "assembly-csharp"].map(String::from).into(),
                "{place}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        assert!(game_assemblies(&root).is_empty());
    }

    /// The mods of this computer, each library's mod turned off in turn (run by hand:
    /// `RWMM_REAL_DATA=1 cargo test --release live_hidden_needs -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_hidden_needs() {
        let paths = crate::steam::detect_steam_paths();
        let mods = crate::scanner::scan_mods(
            paths.workshop_path.as_deref(),
            paths.local_mods_path.as_deref(),
            paths.game_data_path.as_deref(),
        );
        let (mut mods, _) = crate::scanner::dedupe_mods(mods, &[]);
        crate::scanner::resolve_versioned_fields(&mut mods, paths.game_major_minor().as_deref());
        let game = game_assemblies(paths.game_path.as_deref().unwrap());
        println!("{} libraries of the game", game.len());
        let all: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        let all = crate::sorter::sort_load_order_with_db(&all, &mods, None);
        let mut cache = crate::mod_content::ContentCache::default();
        let version = paths.game_version.as_deref();
        let mut check = |active: &[String], what: &str| {
            let ids = crate::mod_content::plain_ids(active);
            let (contents, _) = crate::mod_content::read_mods(&mods, &ids, version, &mut cache);
            for n in find(&mods, &contents, active, &game).needs {
                let how = if n.hard { "CAN'T LOAD" } else { "may need" };
                let how = format!("{how} ({:?})", n.state);
                let from: Vec<&str> = n.providers.iter().map(|(_, name)| name.as_str()).collect();
                println!("{what}: {} {how} {} from {from:?}", n.mod_name, n.assembly);
            }
        };
        check(&all, "everything on");
        for m in &mods {
            let mut active = all.clone();
            active.retain(|id| *id != m.package_id);
            check(&active, &format!("without {}", m.name));
        }
    }
}
