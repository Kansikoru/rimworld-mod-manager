//! Load folders and textures selected by the installed version of RimWorld.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use super::path_key;

/// A version as the game compares them (`System.Version`): a missing part counts as less than
/// any number, so 1.7 < 1.7.0 < 1.7.5031.
type GameVersion = [i64; 4];

/// `VersionControl.TryParseVersionString`: the first two numbers ("1.6", "1.6.4633" -> 1.6).
fn two_numbers(text: &str) -> Option<GameVersion> {
    let mut parts = text.split('.');
    let major = parts.next()?.trim().parse::<u32>().ok()?;
    let minor = parts.next()?.trim().parse::<u32>().ok()?;
    Some([i64::from(major), i64::from(minor), -1, -1])
}

/// `VersionControl.VersionFromString`: up to three numbers, the missing ones 0.
fn up_to_three_numbers(text: &str) -> Option<GameVersion> {
    let parts: Vec<&str> = text.split('.').collect();
    if text.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut v = [0, 0, 0, -1];
    for (i, part) in parts.iter().enumerate() {
        v[i] = i64::from(part.trim().parse::<u32>().ok()?);
    }
    Some(v)
}

/// One `<li>` of `loadFolders.xml`, with its conditions on other mods.
#[derive(Debug, Clone, PartialEq)]
struct LoadFolder {
    /// As written ("" for the mod's own folder).
    folder: String,
    any_of: Option<Vec<String>>,
    all_of: Option<Vec<String>>,
    none_of: Option<Vec<String>>,
}

impl LoadFolder {
    /// `LoadFolder.ShouldLoad`. `active`: the IDs of the mods on, in lower case and without
    /// `_steam`; without it every folder is taken.
    fn should_load(&self, active: Option<&HashSet<String>>) -> bool {
        let Some(active) = active else {
            return true;
        };
        let on = |id: &String| active.contains(&id.trim().to_lowercase());
        let any = self
            .any_of
            .as_ref()
            .is_none_or(|ids| ids.is_empty() || ids.iter().any(on));
        let all = self
            .all_of
            .as_ref()
            .is_none_or(|ids| ids.is_empty() || ids.iter().all(on));
        let none = self
            .none_of
            .as_ref()
            .is_none_or(|ids| ids.is_empty() || !ids.iter().any(on));
        any && all && none
    }
}

/// `ModLoadFolders.LoadDataFromXmlCustom`: the version names (lower case, without a leading
/// "v") in the file's order, each with its folders. `None`: not a file the game can read.
fn parse_load_folders(xml: &str) -> Option<Vec<(String, Vec<LoadFolder>)>> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml.trim_start_matches('\u{feff}'));
    let mut sections: Vec<(String, Vec<LoadFolder>)> = Vec::new();
    let mut depth = 0usize;
    let mut current: Option<usize> = None;
    let mut folder: Option<(LoadFolder, usize)> = None;
    /// A version's element (depth 2) becomes `current`; a folder's (depth 3) is returned.
    fn start(
        e: &quick_xml::events::BytesStart,
        depth: usize,
        sections: &mut Vec<(String, Vec<LoadFolder>)>,
        current: &mut Option<usize>,
    ) -> Option<LoadFolder> {
        let ids = |name: &str| -> Option<Vec<String>> {
            let value = e.try_get_attribute(name).ok()??.unescape_value().ok()?;
            Some(value.split(',').map(|s| s.trim().to_string()).collect())
        };
        if depth == 2 {
            let name = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
            let key = name.strip_prefix('v').unwrap_or(&name).to_string();
            *current = Some(match sections.iter().position(|(k, _)| *k == key) {
                Some(i) => i,
                None => {
                    sections.push((key, Vec::new()));
                    sections.len() - 1
                }
            });
        }
        (depth == 3).then(|| LoadFolder {
            folder: String::new(),
            any_of: ids("IfModActive"),
            all_of: ids("IfModActiveAll"),
            none_of: ids("IfModNotActive"),
        })
    }
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                depth += 1;
                if let Some(f) = start(&e, depth, &mut sections, &mut current) {
                    folder = Some((f, depth));
                }
            }
            Event::Empty(e) => {
                if let Some(f) = start(&e, depth + 1, &mut sections, &mut current) {
                    if let Some(i) = current {
                        sections[i].1.push(f);
                    }
                }
            }
            Event::Text(text) => {
                if let Some((f, _)) = folder.as_mut() {
                    f.folder.push_str(&text.unescape().ok()?);
                }
            }
            Event::CData(text) => {
                if let Some((f, _)) = folder.as_mut() {
                    f.folder.push_str(&String::from_utf8_lossy(&text));
                }
            }
            Event::End(_) => {
                if folder.as_ref().is_some_and(|(_, d)| *d == depth) {
                    let (mut f, _) = folder.take()?;
                    // The mod's own folder; else its path with this system's separators.
                    if f.folder == "/" || f.folder == "\\" {
                        f.folder.clear();
                    }
                    if let Some(i) = current {
                        sections[i].1.push(f);
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Some(sections)
}

/// The folders the game loads from a mod, most important first (`ModContentPack.InitLoadFolders`):
/// those `loadFolders.xml` names for this game (the exact version, else the newest one not after
/// it, else `default`), else the folder of the game's version (or the best other one), `Common`
/// and the mod's own folder. `active`: see `LoadFolder::should_load`.
pub fn mod_load_folders(mod_dir: &Path, game_version: Option<&str>, active: Option<&HashSet<String>>) -> Vec<PathBuf> {
    // "1.7.5031 rev1344" -> "1.7.5031" (`CurrentVersionString`) and 1.7.5031.
    let full = game_version.and_then(|v| v.split_whitespace().next()).unwrap_or("");
    let current = up_to_three_numbers(full).map(|[a, b, c, _]| [a, b, c, 0]);
    let join = |folder: &str| {
        if folder.is_empty() {
            mod_dir.to_path_buf()
        } else {
            mod_dir.join(folder)
        }
    };
    let xml = std::fs::read_dir(mod_dir)
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("loadfolders.xml"))
        .and_then(|e| std::fs::read_to_string(e.path()).ok());
    let sections = xml.and_then(|x| parse_load_folders(&x)).unwrap_or_default();
    if !sections.is_empty() {
        let get = |key: &str| sections.iter().find(|(k, _)| k == key).map(|(_, f)| f);
        let exact = get(full).filter(|folders| !folders.is_empty());
        let not_after = || {
            sections
                .iter()
                .filter(|(k, _)| k != "default" && k.contains('.'))
                .filter(|(k, _)| match (up_to_three_numbers(k), current) {
                    (Some(v), Some(cur)) => v <= cur,
                    (Some(_), None) => true,
                    _ => false,
                })
                .max_by(|(a, _), (b, _)| a.cmp(b))
                .map(|(_, f)| f)
        };
        if let Some(folders) = exact.or_else(not_after).or_else(|| get("default")) {
            // Added from the last to the first: the last one wins.
            return folders
                .iter()
                .rev()
                .filter(|f| f.should_load(active))
                .map(|f| join(&f.folder))
                .collect();
        }
    }
    let mut out = Vec::new();
    let own = full.split('.').take(2).collect::<Vec<_>>().join(".");
    if !own.is_empty() && mod_dir.join(&own).is_dir() {
        out.push(mod_dir.join(&own));
    } else {
        // The newest not after the game, else the oldest after it.
        let mut versions: Vec<(GameVersion, PathBuf)> = std::fs::read_dir(mod_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| Some((two_numbers(&e.file_name().to_string_lossy())?, e.path())))
            .collect();
        versions.sort();
        let current = current.unwrap_or([i64::MAX; 4]);
        let mut best: Option<(GameVersion, PathBuf)> = None;
        for (v, dir) in versions {
            let chosen = best.as_ref().map_or([0, 0, -1, -1], |(b, _)| *b);
            if (v > chosen || chosen > current) && (v <= current || chosen[0] == 0) {
                best = Some((v, dir));
            }
        }
        if let Some((_, dir)) = best.filter(|(v, _)| v[0] > 0) {
            out.push(dir);
        }
    }
    let common = mod_dir.join("Common");
    if common.is_dir() {
        out.push(common);
    }
    out.push(mod_dir.to_path_buf());
    out
}

/// Texture files the game loads from one mod: everything under `<load folder>/Textures`
/// (apparel, bodies and UI too: they fill video memory like any other).
pub(super) fn mod_texture_files(
    mod_dir: &Path,
    game_version: Option<&str>,
    active: Option<&HashSet<String>>,
) -> Vec<(PathBuf, std::fs::Metadata)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for folder in mod_load_folders(mod_dir, game_version, active) {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let textures = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("textures"));
        let Some(textures) = textures else { continue };
        for entry in WalkDir::new(textures.path()).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let ext = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "dds") {
                continue;
            }
            if seen.insert(path_key(entry.path())) {
                if let Ok(meta) = entry.metadata() {
                    out.push((entry.into_path(), meta));
                }
            }
        }
    }
    out
}
