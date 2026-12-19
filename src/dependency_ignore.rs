//! Order warnings the player turned off for good ("Don't show again"): pairs of mods whose
//! order the dependency check no longer reports, a wrong order or a loop of mods that need
//! each other. The game doesn't check the order of dependencies, so a pair whose order can't
//! be right, or is right as it stands, may be hidden without harm. Kept in
//! `ignored_order_warnings.json` in the program's data folder, listed in Settings.

use crate::dependencies::DependencyProblem;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Two mods, in either order. IDs in lower case without the `_steam` of a Workshop copy;
/// the names are what the mods were called, for the list once a mod isn't installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoredPair {
    pub a: String,
    pub b: String,
    #[serde(default)]
    pub a_name: String,
    #[serde(default)]
    pub b_name: String,
}

fn key(id: &str) -> String {
    let lower = id.trim().to_lowercase();
    lower.strip_suffix("_steam").map(str::to_string).unwrap_or(lower)
}

impl IgnoredPair {
    pub fn new(a_id: &str, a_name: &str, b_id: &str, b_name: &str) -> Self {
        Self {
            a: key(a_id),
            b: key(b_id),
            a_name: a_name.to_string(),
            b_name: b_name.to_string(),
        }
    }

    pub fn is(&self, x: &str, y: &str) -> bool {
        let (x, y) = (key(x), key(y));
        (self.a == x && self.b == y) || (self.a == y && self.b == x)
    }
}

pub fn path() -> PathBuf {
    crate::game_install::manager_data_dir().join("ignored_order_warnings.json")
}

/// Held by the tests that write the file at `path()`: they run side by side and share it.
#[cfg(test)]
pub static FILE_IN_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Pairs in the file; none when it's missing or unreadable.
pub fn load(path: &Path) -> Vec<IgnoredPair> {
    let pairs: Vec<IgnoredPair> = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let mut out = Vec::with_capacity(pairs.len());
    for p in pairs {
        if !p.a.is_empty() && !p.b.is_empty() {
            add(&mut out, IgnoredPair::new(&p.a, &p.a_name, &p.b, &p.b_name));
        }
    }
    out
}

pub fn save(path: &Path, pairs: &[IgnoredPair]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(pairs).map_err(std::io::Error::other)?;
    crate::fs_util::write_atomic(path, text)
}

/// Adds the pair unless it is there already, in either order.
pub fn add(pairs: &mut Vec<IgnoredPair>, pair: IgnoredPair) {
    if !pairs.iter().any(|p| p.is(&pair.a, &pair.b)) {
        pairs.push(pair);
    }
}

/// The problem is the order of a pair the player hid.
pub fn hides(pairs: &[IgnoredPair], problem: &DependencyProblem) -> bool {
    match problem {
        DependencyProblem::WrongOrder {
            dependent_id,
            required_id,
            ..
        }
        | DependencyProblem::DependencyLoop {
            dependent_id,
            required_id,
            ..
        } => pairs.iter().any(|p| p.is(dependent_id, required_id)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(kind: fn(String, String) -> DependencyProblem, a: &str, b: &str) -> DependencyProblem {
        kind(a.to_string(), b.to_string())
    }

    fn wrong(a: String, b: String) -> DependencyProblem {
        DependencyProblem::WrongOrder {
            dependent_name: a.clone(),
            dependent_id: a,
            required_name: b.clone(),
            required_id: b,
        }
    }

    fn looped(a: String, b: String) -> DependencyProblem {
        DependencyProblem::DependencyLoop {
            dependent_name: a.clone(),
            dependent_id: a,
            required_name: b.clone(),
            required_id: b,
        }
    }

    #[test]
    fn a_hidden_pair_hides_its_order_either_way_and_nothing_else() {
        let mut pairs = Vec::new();
        add(
            &mut pairs,
            IgnoredPair::new("Keshash.LWD", "LWD", "seromas.patches_steam", "Patches"),
        );
        add(&mut pairs, IgnoredPair::new("SEROMAS.PATCHES", "", "keshash.lwd", ""));
        assert_eq!(pairs.len(), 1, "the same pair once");

        assert!(hides(&pairs, &order(wrong, "keshash.lwd", "seromas.patches")));
        assert!(hides(&pairs, &order(looped, "Seromas.Patches_steam", "KESHASH.LWD")));
        assert!(!hides(&pairs, &order(wrong, "keshash.lwd", "other.mod")));
        let incompatible = DependencyProblem::Incompatible {
            dependent_name: String::new(),
            dependent_id: "keshash.lwd".into(),
            other_name: String::new(),
            other_id: "seromas.patches".into(),
        };
        assert!(!hides(&pairs, &incompatible), "only the order");
    }

    #[test]
    fn the_pairs_come_back_from_the_file() {
        let dir = std::env::temp_dir().join(format!("rmm_order_ignore_{}", std::process::id()));
        let file = dir.join("ignored_order_warnings.json");
        assert!(load(&file).is_empty(), "no file, nothing hidden");
        let pairs = vec![IgnoredPair::new("A.A", "Mod A", "b.b_steam", "Mod B")];
        save(&file, &pairs).unwrap();
        assert_eq!(load(&file), pairs);
        std::fs::write(&file, "not json").unwrap();
        assert!(load(&file).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
