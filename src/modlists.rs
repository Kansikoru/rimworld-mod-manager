//! Mod sets (F4): saved load orders in the game's own `ModLists\*.rml` files, so sets made
//! here show up in the game's "Mod lists" menu and the game's lists show up here.

use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::path::{Path, PathBuf};

/// One saved set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModList {
    /// File name without `.rml`.
    pub name: String,
    pub path: PathBuf,
    pub game_version: Option<String>,
    /// Package IDs in load order.
    pub ids: Vec<String>,
    /// Mod names in the same order (may be shorter in hand-made files).
    pub names: Vec<String>,
    /// When the file was last written (unix seconds).
    pub modified: Option<u64>,
    /// Workshop item IDs by lowercase package ID (from `meta`; local mods, Core and DLC have none).
    pub steam_ids: std::collections::HashMap<String, String>,
}

impl ModList {
    /// The mod's Workshop item ID, if the set knows one.
    pub fn steam_id(&self, id: &str) -> Option<&str> {
        self.steam_ids.get(&id.to_lowercase()).map(String::as_str)
    }

    pub fn mods(&self) -> impl Iterator<Item = ListedMod<'_>> {
        listed_mods(&self.ids, &self.names, &self.steam_ids)
    }

    /// Takes the mods `ids` (lower case) out of the list in memory; the file stays as it is.
    pub fn remove(&mut self, ids: &std::collections::HashSet<String>) {
        for i in (0..self.ids.len()).rev() {
            if ids.contains(&self.ids[i].to_lowercase()) {
                self.ids.remove(i);
                if i < self.names.len() {
                    self.names.remove(i);
                }
            }
        }
    }
}

/// A mod as the file of a modpack or a save names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListedMod<'a> {
    pub id: &'a str,
    /// Hand-made files may lack some names.
    pub name: Option<&'a str>,
    /// Its Workshop item ID, if the file knows one.
    pub steam_id: Option<&'a str>,
}

/// The mods of such a file in load order. `steam_ids`: Workshop IDs by lowercase package ID.
pub fn listed_mods<'a>(
    ids: &'a [String],
    names: &'a [String],
    steam_ids: &'a std::collections::HashMap<String, String>,
) -> impl Iterator<Item = ListedMod<'a>> {
    ids.iter().enumerate().map(|(i, id)| ListedMod {
        id,
        name: names.get(i).map(String::as_str),
        steam_id: steam_ids.get(&id.to_lowercase()).map(String::as_str),
    })
}

/// A mod to write into a set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModListEntry {
    pub id: String,
    pub name: String,
    /// Workshop item ID; `None` for local mods, Core and DLC (the game writes 0).
    pub steam_id: Option<String>,
}

/// Why a set name can't be used as a file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    BadCharacters,
    TooLong,
}

/// `...\RimWorld by Ludeon Studios\Config\ModsConfig.xml` -> `...\RimWorld by Ludeon Studios\ModLists`.
pub fn modlists_dir(mods_config: &Path) -> Option<PathBuf> {
    Some(mods_config.parent()?.parent()?.join("ModLists"))
}

/// The trimmed name, or why it can't be a file name on Windows.
pub fn check_name(name: &str) -> Result<String, NameProblem> {
    let clean = crate::fs_util::safe_component(name).map_err(|p| match p {
        crate::fs_util::ComponentProblem::Empty => NameProblem::Empty,
        crate::fs_util::ComponentProblem::BadCharacters => NameProblem::BadCharacters,
    })?;
    // A file name has at most 255 bytes on Linux; ".rml.tmp" must fit too.
    if clean.chars().count() > 80 || clean.len() > 240 {
        return Err(NameProblem::TooLong);
    }
    Ok(clean)
}

pub fn path_for(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.rml"))
}

/// All sets in the folder, sorted by name (unreadable files are skipped).
pub fn list_modlists(dir: &Path) -> Vec<ModList> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut lists: Vec<ModList> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rml"))
        })
        .filter_map(|p| read_rml(&p))
        .collect();
    lists.sort_by_key(|l| l.name.to_lowercase());
    lists
}

/// Reads a `.rml` file: the order from `modList/ids`, or from `meta/modIds` in older files.
pub fn read_rml(path: &Path) -> Option<ModList> {
    let text = std::fs::read_to_string(path).ok()?;
    let name = path.file_stem()?.to_string_lossy().to_string();
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    parse_rml_str(&text, name, path.to_path_buf(), modified)
}

pub fn parse_rml_str(text: &str, name: String, path: PathBuf, modified: Option<u64>) -> Option<ModList> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);

    let mut stack: Vec<String> = Vec::new();
    let (mut ids, mut names, mut meta_ids, mut meta_names) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut meta_steam: Vec<String> = Vec::new();
    let mut game_version = None;
    let mut saw_root = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
                if stack.is_empty() && tag == "savedmodlist" {
                    saw_root = true;
                }
                stack.push(tag);
            }
            Ok(Event::End(_)) => {
                stack.pop();
            }
            Ok(Event::Text(t)) => {
                let value = t.unescape().map(|v| v.trim().to_string()).unwrap_or_default();
                if value.is_empty() {
                    continue;
                }
                let path: Vec<&str> = stack.iter().map(String::as_str).collect();
                match path.as_slice() {
                    [.., "modlist", "ids", "li"] => ids.push(value),
                    [.., "modlist", "names", "li"] => names.push(value),
                    [.., "meta", "modids", "li"] => meta_ids.push(value),
                    [.., "meta", "modnames", "li"] => meta_names.push(value),
                    [.., "meta", "modsteamids", "li"] => meta_steam.push(value),
                    [.., "meta", "gameversion"] => game_version = Some(value),
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    if !saw_root {
        return None;
    }
    let steam_ids = steam_id_map(&meta_ids, &meta_steam);
    if ids.is_empty() {
        ids = meta_ids;
        names = meta_names;
    }
    Some(ModList {
        name,
        path,
        game_version,
        ids,
        names,
        modified,
        steam_ids,
    })
}

/// A set from a file someone shared: a `.rml`, or a `ModsConfig.xml` (its active mods,
/// without Workshop IDs). The name comes from the file name.
pub fn read_shared(path: &Path) -> Option<ModList> {
    if let Some(list) = read_rml(path) {
        return Some(list);
    }
    let text = std::fs::read_to_string(path).ok()?;
    if !text.contains("<ModsConfigData") {
        return None;
    }
    let ids = crate::mods_config::load_active_mods(path);
    if ids.is_empty() {
        return None;
    }
    let game_version = text
        .split_once("<version>")
        .and_then(|(_, rest)| rest.split_once("</version>"))
        .map(|(v, _)| v.trim().to_string())
        .filter(|v| !v.is_empty());
    Some(ModList {
        name: path.file_stem()?.to_string_lossy().to_string(),
        path: path.to_path_buf(),
        game_version,
        ids,
        names: Vec::new(),
        modified: None,
        steam_ids: Default::default(),
    })
}

/// `name` if no set has it yet, else "name (2)", "name (3)", ...
pub fn unique_name(dir: &Path, name: &str) -> String {
    if !path_for(dir, name).exists() {
        return name.to_string();
    }
    (2..)
        .map(|n| format!("{name} ({n})"))
        .find(|candidate| !path_for(dir, candidate).exists())
        .unwrap_or_else(|| name.to_string())
}

/// Both sets in one (F9 of the plan): every mod of `first` in its order, then the mods only
/// `second` has. The caller puts them in load order. Letter case doesn't matter.
pub fn merge(first: &ModList, second: &ModList) -> Vec<ModListEntry> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for list in [first, second] {
        for (i, id) in list.ids.iter().enumerate() {
            let lower = id.to_lowercase();
            if !seen.insert(lower.clone()) {
                continue;
            }
            out.push(ModListEntry {
                name: list
                    .names
                    .get(i)
                    .cloned()
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| id.clone()),
                steam_id: list
                    .steam_id(&lower)
                    .or_else(|| first.steam_id(&lower))
                    .map(str::to_string),
                id: lower,
            });
        }
    }
    out
}

/// The set as plain text for a chat or forum: one mod per line, with its Workshop link
/// when it has one.
pub fn share_text(title: &str, mods: &[(String, Option<String>)]) -> String {
    let mut out = format!("{title} ({})\n", mods.len());
    for (i, (name, steam_id)) in mods.iter().enumerate() {
        match steam_id {
            Some(id) => out.push_str(&format!(
                "{}. {name} — https://steamcommunity.com/sharedfiles/filedetails/?id={id}\n",
                i + 1
            )),
            None => out.push_str(&format!("{}. {name}\n", i + 1)),
        }
    }
    out
}

/// `meta`'s ID and Steam ID lists go side by side; "0" means "not from the Workshop".
/// Returns Workshop IDs by lowercase package ID.
pub fn steam_id_map(ids: &[String], steam_ids: &[String]) -> std::collections::HashMap<String, String> {
    ids.iter()
        .zip(steam_ids)
        .filter(|(_, steam)| is_workshop_id(steam))
        .map(|(id, steam)| (id.to_lowercase(), steam.clone()))
        .collect()
}

/// A Workshop item ID: digits, not 0.
pub fn is_workshop_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && s.bytes().any(|b| b != b'0')
}

/// A free name for a copy: "Name (copy)", "Name (copy 2)", ... `copy_word` is the
/// translated word for "copy".
pub fn copy_name(dir: &Path, name: &str, copy_word: &str) -> String {
    let first = format!("{name} ({copy_word})");
    if !path_for(dir, &first).exists() {
        return first;
    }
    (2..)
        .map(|n| format!("{name} ({copy_word} {n})"))
        .find(|candidate| !path_for(dir, candidate).exists())
        .unwrap_or(first)
}

fn escape(s: &str) -> String {
    quick_xml::escape::escape(s).to_string()
}

/// The file as the game writes it: `<meta>` with the game version and the mods, then
/// `<modList>` with the order the game loads.
pub fn rml_text(game_version: &str, entries: &[ModListEntry]) -> String {
    let li = |values: &mut dyn Iterator<Item = String>, indent: &str| -> String {
        values.map(|v| format!("{indent}<li>{}</li>\n", escape(&v))).collect()
    };
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<savedModList>\n\t<meta>\n");
    out.push_str(&format!("\t\t<gameVersion>{}</gameVersion>\n", escape(game_version)));
    out.push_str("\t\t<modIds>\n");
    out.push_str(&li(&mut entries.iter().map(|e| e.id.clone()), "\t\t\t"));
    out.push_str("\t\t</modIds>\n\t\t<modSteamIds>\n");
    out.push_str(&li(
        &mut entries.iter().map(|e| e.steam_id.clone().unwrap_or_else(|| "0".into())),
        "\t\t\t",
    ));
    out.push_str("\t\t</modSteamIds>\n\t\t<modNames>\n");
    out.push_str(&li(&mut entries.iter().map(|e| e.name.clone()), "\t\t\t"));
    out.push_str("\t\t</modNames>\n\t</meta>\n\t<modList>\n\t\t<ids>\n");
    out.push_str(&li(&mut entries.iter().map(|e| e.id.clone()), "\t\t\t"));
    out.push_str("\t\t</ids>\n\t\t<names>\n");
    out.push_str(&li(&mut entries.iter().map(|e| e.name.clone()), "\t\t\t"));
    out.push_str("\t\t</names>\n\t</modList>\n</savedModList>");
    out
}

/// Writes a set through a temporary file, so a crash never leaves half a file.
pub fn write_rml(path: &Path, game_version: &str, entries: &[ModListEntry]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("rml.tmp");
    std::fs::write(&tmp, rml_text(game_version, entries))?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// How two mod lists differ (IDs are compared without letter case).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    /// Mods only the first list has, in its order.
    pub only_first: Vec<String>,
    /// Mods only the second list has, in its order.
    pub only_second: Vec<String>,
    /// Mods both lists have that sit at another place among the shared mods: the fewest
    /// mods that would have to move to make the two orders the same. In the first list's order.
    pub moved: Vec<String>,
    /// How many mods both lists have.
    pub shared: usize,
}

impl Comparison {
    pub fn is_same(&self) -> bool {
        self.only_first.is_empty() && self.only_second.is_empty() && self.moved.is_empty()
    }
}

pub fn compare(first: &[String], second: &[String]) -> Comparison {
    let lower = |ids: &[String]| ids.iter().map(|id| id.to_lowercase()).collect::<Vec<_>>();
    let (a, b) = (lower(first), lower(second));
    let place_in_b: std::collections::HashMap<&str, usize> =
        b.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
    let in_a: std::collections::HashSet<&str> = a.iter().map(String::as_str).collect();

    // Shared mods in the first list's order, each with its place in the second list. The
    // mods that keep their relative order are the longest run of rising places; the rest moved.
    let shared: Vec<(usize, usize)> = a
        .iter()
        .enumerate()
        .filter_map(|(i, id)| place_in_b.get(id.as_str()).map(|&place| (i, place)))
        .collect();
    let mut tails: Vec<usize> = Vec::new(); // index in `shared` of the smallest tail per length
    let mut previous: Vec<Option<usize>> = vec![None; shared.len()];
    for (i, &(_, place)) in shared.iter().enumerate() {
        let len = tails.partition_point(|&t| shared[t].1 < place);
        previous[i] = len.checked_sub(1).map(|l| tails[l]);
        if len == tails.len() {
            tails.push(i);
        } else {
            tails[len] = i;
        }
    }
    let mut kept = vec![false; shared.len()];
    let mut at = tails.last().copied();
    while let Some(i) = at {
        kept[i] = true;
        at = previous[i];
    }

    Comparison {
        only_first: first
            .iter()
            .zip(&a)
            .filter(|(_, id)| !place_in_b.contains_key(id.as_str()))
            .map(|(id, _)| id.clone())
            .collect(),
        only_second: second
            .iter()
            .zip(&b)
            .filter(|(_, id)| !in_a.contains(id.as_str()))
            .map(|(id, _)| id.clone())
            .collect(),
        moved: shared
            .iter()
            .zip(&kept)
            .filter(|(_, kept)| !**kept)
            .map(|((i, _), _)| first[*i].clone())
            .collect(),
        shared: shared.len(),
    }
}

/// A safe `Mod_*.xml` settings file name in RimWorld's `Config` folder.
pub fn is_mod_config_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with("mod_")
        && lower.ends_with(".xml")
        && lower != "modsconfig.xml"
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && name.chars().all(|c| !c.is_control())
}

/// F5: a ZIP pack with a `.rml` modlist and `Config/Mod_*.xml` mod settings files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipPack {
    pub list: ModList,
    /// `(file_name, bytes)` for `Config/Mod_*.xml`.
    pub configs: Vec<(String, Vec<u8>)>,
}

/// F5: writes a ZIP pack containing `<name>.rml` and `Config/Mod_*.xml` from `config_dir`.
/// Returns how many `Mod_*.xml` files were packed.
pub fn write_zip_pack(
    zip_path: &Path,
    rml_name: &str,
    rml_content: &str,
    config_dir: Option<&Path>,
) -> Result<usize, String> {
    let safe_rml = check_name(rml_name).unwrap_or_else(|_| "Modpack".to_string());
    let mut files: Vec<(String, PathBuf)> = config_dir
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .filter(|(name, _)| is_mod_config_name(name))
        .collect();
    files.sort();
    crate::fs_util::write_zip(zip_path, |add| {
        add(&format!("{safe_rml}.rml"), rml_content.as_bytes())?;
        let mut packed = 0;
        for (name, path) in &files {
            if let Ok(bytes) = std::fs::read(path) {
                add(&format!("Config/{name}"), &bytes)?;
                packed += 1;
            }
        }
        Ok(packed)
    })
}

/// F5: reads a ZIP pack (`.rml` + `Config/Mod_*.xml`).
pub fn read_zip_pack(zip_path: &Path) -> Option<ZipPack> {
    use std::io::Read;
    const MAX_ENTRY_BYTES: u64 = 10 * 1024 * 1024;
    let file = std::fs::File::open(zip_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut list: Option<ModList> = None;
    let mut configs: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).ok()?;
        if !entry.is_file() || entry.size() > MAX_ENTRY_BYTES {
            continue;
        }
        let raw_name = entry.name().replace('\\', "/");
        let base_name = raw_name.rsplit('/').next().unwrap_or(&raw_name).to_string();
        if list.is_none() && base_name.to_lowercase().ends_with(".rml") {
            let mut text = String::new();
            if entry.read_to_string(&mut text).is_ok() {
                let stem = base_name
                    .strip_suffix(".rml")
                    .or_else(|| base_name.strip_suffix(".RML"))
                    .unwrap_or(&base_name)
                    .to_string();
                list = parse_rml_str(&text, stem, zip_path.to_path_buf(), None);
            }
        } else if is_mod_config_name(&base_name) {
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            if entry.read_to_end(&mut bytes).is_ok() {
                configs.push((base_name, bytes));
            }
        }
    }
    Some(ZipPack { list: list?, configs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_modlists_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entry(id: &str, name: &str, steam: Option<&str>) -> ModListEntry {
        ModListEntry {
            id: id.into(),
            name: name.into(),
            steam_id: steam.map(str::to_string),
        }
    }

    #[test]
    fn write_then_read_keeps_order_names_and_version() {
        let dir = temp_dir("roundtrip");
        let path = path_for(&dir, "Vampires & co");
        let entries = vec![
            entry("brrainz.harmony", "Harmony", Some("2009463077")),
            entry("ludeon.rimworld", "Core", None),
            entry("someone.mod", "A <weird> & \"quoted\" name", Some("123")),
        ];
        write_rml(&path, "1.7.4985 rev1269", &entries).unwrap();
        let read = read_rml(&path).unwrap();
        assert_eq!(read.name, "Vampires & co");
        assert_eq!(read.game_version.as_deref(), Some("1.7.4985 rev1269"));
        assert_eq!(read.ids, ["brrainz.harmony", "ludeon.rimworld", "someone.mod"]);
        assert_eq!(read.names[2], "A <weird> & \"quoted\" name");
        assert_eq!(read.steam_id("BrrAinz.Harmony"), Some("2009463077"));
        assert_eq!(read.steam_id("ludeon.rimworld"), None, "0 is not a Workshop ID");
        assert_eq!(read.steam_id("someone.mod"), Some("123"));
        assert!(!path.with_extension("rml.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_game_layout_and_old_meta_only_files() {
        let dir = temp_dir("game");
        // As the game writes it: meta lists only some mods, the order is in modList.
        let game = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<savedModList>\n\t<meta>\n\t\t<gameVersion>1.6.4871 rev591</gameVersion>\n\t\t<modIds>\n\t\t\t<li>ludeon.rimworld</li>\n\t\t</modIds>\n\t</meta>\n\t<modList>\n\t\t<ids>\n\t\t\t<li>zetrith.prepatcher</li>\n\t\t\t<li>brrainz.harmony</li>\n\t\t\t<li>ludeon.rimworld</li>\n\t\t</ids>\n\t\t<names>\n\t\t\t<li>Prepatcher</li>\n\t\t\t<li>Harmony</li>\n\t\t\t<li>Core</li>\n\t\t</names>\n\t</modList>\n</savedModList>";
        std::fs::write(dir.join("1.rml"), game).unwrap();
        let meta_only = "<savedModList><meta><modIds><li>a.b</li><li>c.d</li></modIds></meta></savedModList>";
        std::fs::write(dir.join("old.rml"), meta_only).unwrap();
        std::fs::write(dir.join("broken.rml"), "not xml at all").unwrap();
        std::fs::write(dir.join("notes.txt"), "<savedModList/>").unwrap();

        let lists = list_modlists(&dir);
        let names: Vec<&str> = lists.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["1", "old"], "broken and non-.rml files are skipped");
        assert_eq!(
            lists[0].ids,
            ["zetrith.prepatcher", "brrainz.harmony", "ludeon.rimworld"]
        );
        assert_eq!(lists[0].game_version.as_deref(), Some("1.6.4871 rev591"));
        assert_eq!(lists[1].ids, ["a.b", "c.d"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_lists_compared() {
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let first = list(&["Harmony", "core", "a", "b", "c", "only.first"]);
        let second = list(&["harmony", "Core", "only.second", "c", "a", "b"]);
        let diff = compare(&first, &second);
        assert_eq!(diff.only_first, ["only.first"]);
        assert_eq!(diff.only_second, ["only.second"]);
        // One mod moved, not the two it jumped over.
        assert_eq!(diff.moved, ["c"]);
        assert_eq!(diff.shared, 5);
        assert!(!diff.is_same());

        // Letter case alone is no difference; a reversed list moves all but one.
        assert!(compare(&first, &list(&["HARMONY", "CORE", "A", "B", "C", "ONLY.FIRST"])).is_same());
        assert_eq!(compare(&list(&["a", "b", "c"]), &list(&["c", "b", "a"])).moved.len(), 2);
        assert!(compare(&[], &[]).is_same());
    }

    #[test]
    fn two_lists_merged() {
        let list = |ids: &[&str], steam: &[(&str, &str)]| ModList {
            name: "x".into(),
            path: PathBuf::new(),
            game_version: None,
            ids: ids.iter().map(|s| s.to_string()).collect(),
            names: ids.iter().map(|s| s.to_uppercase()).collect(),
            modified: None,
            steam_ids: steam.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        };
        let first = list(&["ludeon.rimworld", "A.Mod", "b.mod"], &[("a.mod", "11")]);
        let second = list(
            &["ludeon.rimworld", "c.mod", "a.mod"],
            &[("c.mod", "33"), ("a.mod", "99")],
        );
        let merged = merge(&first, &second);
        let ids: Vec<&str> = merged.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            ["ludeon.rimworld", "a.mod", "b.mod", "c.mod"],
            "first's order, then second's extras"
        );
        assert_eq!(
            merged[1].name, "A.MOD",
            "names come from the list that has the mod first"
        );
        assert_eq!(merged[1].steam_id.as_deref(), Some("11"));
        assert_eq!(merged[3].steam_id.as_deref(), Some("33"));
        assert_eq!(merged[0].steam_id, None);
    }

    #[test]
    fn names_must_be_valid_file_names() {
        assert_eq!(check_name("  My set  "), Ok("My set".into()));
        assert_eq!(check_name("Вампиры 1.7"), Ok("Вампиры 1.7".into()));
        assert_eq!(check_name("   "), Err(NameProblem::Empty));
        assert_eq!(check_name("a/b"), Err(NameProblem::BadCharacters));
        assert_eq!(check_name("what?"), Err(NameProblem::BadCharacters));
        assert_eq!(check_name(&"x".repeat(81)), Err(NameProblem::TooLong));
        assert_eq!(check_name(&"🚀".repeat(80)), Err(NameProblem::TooLong));
        assert!(check_name(&"模".repeat(80)).is_ok());
        assert_eq!(check_name("ends with dots..."), Ok("ends with dots".into()));
    }

    #[test]
    fn copies_get_free_names_and_dates() {
        let dir = temp_dir("copy");
        write_rml(&path_for(&dir, "Main"), "1.6", &[entry("a.b", "A", None)]).unwrap();
        assert_eq!(copy_name(&dir, "Main", "copy"), "Main (copy)");
        write_rml(&path_for(&dir, "Main (copy)"), "1.6", &[]).unwrap();
        assert_eq!(copy_name(&dir, "Main", "copy"), "Main (copy 2)");
        assert!(read_rml(&path_for(&dir, "Main")).unwrap().modified.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_files_rml_or_mods_config() {
        let dir = temp_dir("shared");
        let config = dir.join("ModsConfig.xml");
        std::fs::write(
            &config,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n  <version>1.6.4633 rev1261</version>\n  <activeMods>\n    <li>brrainz.harmony</li>\n    <li>ludeon.rimworld</li>\n  </activeMods>\n</ModsConfigData>",
        )
        .unwrap();
        let from_config = read_shared(&config).unwrap();
        assert_eq!(from_config.name, "ModsConfig");
        assert_eq!(from_config.ids, ["brrainz.harmony", "ludeon.rimworld"]);
        assert_eq!(from_config.game_version.as_deref(), Some("1.6.4633 rev1261"));

        let rml = path_for(&dir, "Friend");
        write_rml(&rml, "1.7", &[entry("a.b", "A", Some("42"))]).unwrap();
        let from_rml = read_shared(&rml).unwrap();
        assert_eq!(from_rml.steam_id("a.b"), Some("42"));

        std::fs::write(dir.join("junk.xml"), "<Defs/>").unwrap();
        assert!(read_shared(&dir.join("junk.xml")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_names_and_share_text() {
        let dir = temp_dir("unique");
        assert_eq!(unique_name(&dir, "Friend"), "Friend");
        write_rml(&path_for(&dir, "Friend"), "1.7", &[]).unwrap();
        assert_eq!(unique_name(&dir, "Friend"), "Friend (2)");
        let _ = std::fs::remove_dir_all(&dir);

        let text = share_text(
            "My pack",
            &[("Harmony".into(), Some("2009463077".into())), ("Core".into(), None)],
        );
        assert_eq!(
            text,
            "My pack (2)\n1. Harmony — https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n2. Core\n"
        );
    }

    #[test]
    fn workshop_ids() {
        assert!(is_workshop_id("2009463077"));
        assert!(!is_workshop_id("0"));
        assert!(!is_workshop_id("000"));
        assert!(!is_workshop_id(""));
        assert!(!is_workshop_id("12a"));
    }

    #[cfg(windows)]
    #[test]
    fn modlists_folder_is_next_to_config() {
        let cfg =
            Path::new(r"C:\Users\u\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Config\ModsConfig.xml");
        assert_eq!(
            modlists_dir(cfg).unwrap(),
            PathBuf::from(r"C:\Users\u\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\ModLists")
        );
    }

    #[cfg(unix)]
    #[test]
    fn modlists_folder_is_next_to_config() {
        let cfg = Path::new("/home/u/.config/unity3d/Ludeon Studios/RimWorld by Ludeon Studios/Config/ModsConfig.xml");
        assert_eq!(
            modlists_dir(cfg).unwrap(),
            PathBuf::from("/home/u/.config/unity3d/Ludeon Studios/RimWorld by Ludeon Studios/ModLists")
        );
    }

    #[test]
    fn zip_pack_roundtrip_with_mod_configs() {
        let dir = temp_dir("zip_pack");
        let cfg_dir = dir.join("Config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("Mod_2009463077_Harmony.xml"), b"<ModSettings/>").unwrap();
        std::fs::write(cfg_dir.join("ModsConfig.xml"), b"<ModsConfigData/>").unwrap();
        std::fs::write(cfg_dir.join("Prefs.xml"), b"<Prefs/>").unwrap();

        let entries = vec![
            entry("brrainz.harmony", "Harmony", Some("2009463077")),
            entry("ludeon.rimworld", "Core", None),
        ];
        let rml = rml_text("1.7", &entries);
        let zip_path = dir.join("MyPack.zip");
        let packed = write_zip_pack(&zip_path, "MyPack", &rml, Some(&cfg_dir)).unwrap();
        assert_eq!(packed, 1, "only Mod_*.xml files are packed");

        let unpacked = read_zip_pack(&zip_path).unwrap();
        assert_eq!(unpacked.list.name, "MyPack");
        assert_eq!(unpacked.list.ids, ["brrainz.harmony", "ludeon.rimworld"]);
        assert_eq!(
            unpacked.configs,
            vec![("Mod_2009463077_Harmony.xml".to_string(), b"<ModSettings/>".to_vec())]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
