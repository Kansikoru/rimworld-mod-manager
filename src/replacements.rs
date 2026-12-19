//! Mods somebody else keeps up to date: an abandoned mod and its continuation.
//!
//! The list is the one of the mod "Use This Instead" by Mlie (MIT licence,
//! https://github.com/emipa606/UseThisInstead): thousands of Workshop items with the item that
//! took over and the game versions of both. It is about 200 KB, downloaded together with the
//! check of mod updates and kept next to the settings.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::models::ModInfo;

pub const URL: &str = "https://raw.githubusercontent.com/emipa606/UseThisInstead/main/replacements.json.gz";

/// Once a day is enough: the list grows by a few mods a day.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);

/// The list unpacked is a few megabytes; anything far bigger is not it.
const MAX_LIST: u64 = 64 * 1024 * 1024;

/// A mod and the one that took over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replacement {
    pub old_workshop_id: String,
    pub old_name: String,
    pub old_package_id: String,
    pub new_workshop_id: String,
    pub new_name: String,
    pub new_author: String,
    pub new_package_id: String,
    pub new_versions: Vec<String>,
}

impl Replacement {
    /// An entry of the list. It is made by hand and by scripts: what isn't known is `null`, and
    /// a Workshop ID may be a number instead of a text. One odd entry doesn't spoil the rest.
    fn read(entry: &serde_json::Value) -> Self {
        let text = |value: &serde_json::Value| match value {
            serde_json::Value::String(text) => text.trim().to_string(),
            serde_json::Value::Number(number) => number.to_string(),
            _ => String::new(),
        };
        let versions = entry["newVersions"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        Replacement {
            old_workshop_id: text(&entry["oldWorkshopId"]),
            old_name: text(&entry["oldName"]),
            old_package_id: text(&entry["oldPackageId"]),
            new_workshop_id: text(&entry["newWorkshopId"]),
            new_name: text(&entry["newName"]),
            new_author: text(&entry["newAuthor"]),
            new_package_id: text(&entry["newPackageId"]),
            new_versions: versions.iter().map(text).collect(),
        }
    }

    /// The new mod goes by the ID of the old one: the game takes them for two copies of one
    /// mod, so the old one has to go.
    pub fn same_package(&self) -> bool {
        !self.new_package_id.is_empty() && self.old_package_id.eq_ignore_ascii_case(&self.new_package_id)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replacements {
    by_workshop_id: HashMap<String, Replacement>,
    /// For a mod without a Workshop ID (copied into the Mods folder): only when one entry has
    /// this package ID.
    by_package: HashMap<String, Option<String>>,
}

#[derive(Deserialize)]
struct List {
    rules: Vec<serde_json::Value>,
}

impl Replacements {
    fn new(rules: Vec<Replacement>) -> Self {
        let mut out = Replacements::default();
        let is_id = |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        for rule in rules {
            if !is_id(&rule.old_workshop_id) || !is_id(&rule.new_workshop_id) || rule.new_name.is_empty() {
                continue;
            }
            if !rule.old_package_id.is_empty() {
                out.by_package
                    .entry(rule.old_package_id.to_lowercase())
                    .and_modify(|one| *one = None)
                    .or_insert_with(|| Some(rule.old_workshop_id.clone()));
            }
            out.by_workshop_id.insert(rule.old_workshop_id.clone(), rule);
        }
        out
    }

    pub fn len(&self) -> usize {
        self.by_workshop_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_workshop_id.is_empty()
    }

    /// The mod to use in place of `m`: only when `m` isn't made for the game's version
    /// (`game_mm`, "1.7") and the other is. Continuations of continuations are followed to
    /// the first that fits.
    pub fn for_mod(&self, m: &ModInfo, game_mm: Option<&str>) -> Option<&Replacement> {
        let game_mm = game_mm?;
        if crate::version_check::supports_version(m, Some(game_mm)) != Some(false) {
            return None;
        }
        let by_package = || self.by_package.get(&m.package_id.to_lowercase())?.as_deref();
        let mut id = m.workshop_id().or_else(|| by_package().map(str::to_string))?;
        for _ in 0..8 {
            let rule = self.by_workshop_id.get(&id)?;
            if rule.new_versions.iter().any(|v| v == game_mm) {
                return Some(rule);
            }
            id.clone_from(&rule.new_workshop_id);
        }
        None
    }
}

pub fn path() -> PathBuf {
    crate::game_install::manager_data_dir().join("replacements.json.gz")
}

fn read(packed: impl Read) -> Result<Replacements, String> {
    let mut text = String::new();
    crate::steam_web::Limited::new(flate2::read::GzDecoder::new(packed), MAX_LIST)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    // The file begins with a byte order mark, which is no JSON.
    let list: List = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let out = Replacements::new(list.rules.iter().map(Replacement::read).collect());
    if out.is_empty() {
        return Err("the list is empty".into());
    }
    Ok(out)
}

/// The list kept from before, if any.
pub fn load(path: &Path) -> Option<Replacements> {
    read(std::fs::File::open(path).ok()?).ok()
}

/// The list kept is older than a day, or there is none.
pub fn is_old(path: &Path) -> bool {
    let age = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    age.and_then(|t| t.elapsed().ok()).is_none_or(|age| age > FRESH)
}

/// Downloads the list and keeps it. What isn't a list is not kept.
pub fn download(path: &Path) -> Result<Replacements, String> {
    let response = ureq::get(URL)
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| e.to_string())?;
    let mut packed = Vec::new();
    crate::steam_web::Limited::new(response.into_reader(), MAX_LIST)
        .read_to_end(&mut packed)
        .map_err(|e| e.to_string())?;
    let out = read(&packed[..])?;
    crate::fs_util::write_atomic(path, &packed).map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"other": 1, "rules": [
        {"oldWorkshopId":"1","oldName":"Old","oldAuthor":"A","oldPackageId":"A.Old","newWorkshopId":"2","newName":"New","newAuthor":"B","newPackageId":"B.New","oldVersions":["1.5"],"newVersions":["1.6"]},
        {"oldWorkshopId":"2","oldName":"New","oldPackageId":"B.New","newWorkshopId":"3","newName":"Newer","newAuthor":"C","newPackageId":"b.new","oldVersions":["1.6"],"newVersions":["1.6","1.7"]},
        {"oldWorkshopId":"7","oldName":"Twin","oldPackageId":"twin","newWorkshopId":8,"newName":"T","newVersions":["1.7"]},
        {"oldWorkshopId":"9","oldName":"Twin 2","oldPackageId":"TWIN","newWorkshopId":"8","newName":"T","newVersions":["1.7"]},
        {"oldWorkshopId":"4","oldName":"Round","newWorkshopId":"5","newName":"X","newVersions":[]},
        {"oldWorkshopId":"5","oldName":"Round","newWorkshopId":"4","newName":"X","newVersions":[]},
        {"oldWorkshopId":"6","oldName":"No heir","oldPackageId":null,"newWorkshopId":null,"newName":null,"newVersions":null},
        "not an entry",
        {"oldWorkshopId":"bad","newWorkshopId":"5","newName":"X"}
    ]}"#;

    fn packed(text: &str) -> Vec<u8> {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(text.as_bytes()).unwrap();
        gz.finish().unwrap()
    }

    fn a_mod(package: &str, workshop: Option<&str>, versions: &[&str]) -> ModInfo {
        ModInfo {
            package_id: package.into(),
            steam_item_id: workshop.map(str::to_string),
            supported_versions: versions.iter().map(|v| v.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_first_continuation_that_fits_the_game_is_offered() {
        let list = read(&packed(SAMPLE)[..]).unwrap();
        assert_eq!(list.len(), 6, "an entry without numbers is left out");
        assert_eq!(
            read(&packed(&format!("\u{feff}{SAMPLE}"))[..]).as_ref(),
            Ok(&list),
            "as the real file"
        );
        let name = |m: &ModInfo, game: &str| list.for_mod(m, Some(game)).map(|r| r.new_name.clone());
        let old = a_mod("A.Old", Some("1"), &["1.5"]);
        assert_eq!(name(&old, "1.6").as_deref(), Some("New"));
        assert_eq!(
            name(&old, "1.7").as_deref(),
            Some("Newer"),
            "through the one that stayed at 1.6"
        );
        assert_eq!(name(&old, "1.5"), None, "it works as it is");
        assert_eq!(name(&old, "1.8"), None, "nobody has one");
        assert_eq!(list.for_mod(&old, None), None);
        // A copy in the Mods folder is known by its package ID, if that tells one mod.
        assert_eq!(name(&a_mod("a.old", None, &[]), "1.6").as_deref(), Some("New"));
        assert_eq!(name(&a_mod("twin", None, &[]), "1.7"), None);
        assert_eq!(name(&a_mod("twin", Some("9"), &[]), "1.7").as_deref(), Some("T"));
        assert_eq!(
            name(&a_mod("twin", Some("7"), &[]), "1.7").as_deref(),
            Some("T"),
            "a number"
        );
        assert_eq!(name(&a_mod("x", Some("4"), &[]), "1.7"), None, "a circle ends");
        assert!(list.by_workshop_id["2"].same_package() && !list.by_workshop_id["1"].same_package());
    }

    #[test]
    fn only_a_real_list_is_taken() {
        assert!(read(&b"404"[..]).is_err());
        assert!(read(&packed("{}")[..]).is_err());
        assert!(read(&packed(r#"{"rules":[]}"#)[..]).is_err());
        let path = std::env::temp_dir().join(format!("rwmm_replacements_{}.gz", std::process::id()));
        assert!(load(&path).is_none() && is_old(&path));
        std::fs::write(&path, packed(SAMPLE)).unwrap();
        assert!(load(&path).is_some() && !is_old(&path));
        let _ = std::fs::remove_file(&path);
    }

    /// The real list against the mods of this computer (run by hand:
    /// `RWMM_REAL_DATA=1 cargo test --release live_replacements -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_replacements() {
        let path = std::env::temp_dir().join("rwmm_live_replacements.gz");
        let list = download(&path).unwrap();
        println!("{} entries", list.len());
        let paths = crate::steam::detect_steam_paths();
        let mods = crate::scanner::scan_mods(paths.workshop_path.as_deref(), paths.local_mods_path.as_deref(), None);
        for game in ["1.6", "1.7", "1.8"] {
            let found: Vec<_> = mods
                .iter()
                .filter_map(|m| Some((m, list.for_mod(m, Some(game))?)))
                .collect();
            println!("for {game}: {}", found.len());
            for (m, r) in found.iter().take(20) {
                println!(
                    "  {} -> {} by {} (#{})",
                    m.name, r.new_name, r.new_author, r.new_workshop_id
                );
            }
        }
        let _ = std::fs::remove_file(&path);
    }
}
