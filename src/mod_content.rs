//! What the game really loads from each mod with the current list: its DLLs, the defs it adds
//! and the values its patches replace. `hidden_needs`, `overrides` and `save_content` work on it.
//!
//! Which folders count depends on the game's version and on the other mods that are on
//! (`LoadFolders.xml`), so this is read for a list of mods, not once for a mod. A file that
//! hasn't changed isn't read again: what was in it is kept in memory and on disk.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::dotnet::AssemblyInfo;
use crate::models::ModInfo;

/// A def as its file names it. Both names are the game's: `ThingDef`, `Steel`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DefId {
    pub kind: String,
    pub name: String,
}

/// A def in a file, and the mods it is only loaded with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefEntry {
    pub id: DefId,
    /// A number of what is written in the def: two defs with the same text are the same.
    pub text: u64,
    #[serde(default, skip_serializing_if = "OnlyWith::is_always")]
    pub only_with: OnlyWith,
}

/// `MayRequire` (all of them) and `MayRequireAnyOf`: package IDs in lower case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnlyWith {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub all: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub any: Vec<String>,
}

impl OnlyWith {
    fn is_always(&self) -> bool {
        self.all.is_empty() && self.any.is_empty()
    }

    fn of(e: &BytesStart) -> Self {
        let list = |name: &str| -> Vec<String> {
            let value = e.try_get_attribute(name).ok().flatten();
            let value = value.and_then(|a| a.unescape_value().ok().map(|v| v.to_lowercase()));
            let ids = value.as_deref().unwrap_or("").split(',').map(str::trim);
            ids.filter(|id| !id.is_empty()).map(str::to_string).collect()
        };
        OnlyWith {
            all: list("MayRequire"),
            any: list("MayRequireAnyOf"),
        }
    }

    /// `active`: the IDs of the mods that are on, in lower case and without `_steam`.
    pub fn holds(&self, active: &HashSet<String>) -> bool {
        self.all.iter().all(|id| active.contains(id))
            && (self.any.is_empty() || self.any.iter().any(|id| active.contains(id)))
    }
}

/// A value an XML patch replaces, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchEntry {
    /// The XPath without its extra spaces.
    pub xpath: String,
    /// A number of the new value's text.
    pub value: u64,
    /// The `PatchOperationFindMod`s around it: names of mods, and whether the patch is for
    /// the case when one of them is on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub find_mod: Vec<(Vec<String>, bool)>,
    /// It is under another condition, which only the game can check.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conditional: bool,
    #[serde(default, skip_serializing_if = "OnlyWith::is_always")]
    pub only_with: OnlyWith,
}

impl PatchEntry {
    /// Whether the patch is applied; `names`: the names of the mods that are on.
    pub fn applies(&self, active: &HashSet<String>, names: &HashSet<String>) -> bool {
        self.only_with.holds(active)
            && self
                .find_mod
                .iter()
                .all(|(mods, found)| mods.iter().any(|m| names.contains(m)) == *found)
    }
}

/// What one file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileContent {
    /// `None`: not a .NET assembly.
    Dll(Option<AssemblyInfo>),
    Defs(Vec<DefEntry>),
    Patches(Vec<PatchEntry>),
}

/// What the game loads from a mod.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModContent {
    pub assemblies: Vec<AssemblyInfo>,
    pub defs: Vec<DefEntry>,
    pub patches: Vec<PatchEntry>,
}

/// A file as it was when it was read.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedFile {
    size: u64,
    modified: u64,
    content: Arc<FileContent>,
}

/// What was in the files read so far. A mod's files are looked at again (their size and time)
/// only after a scan of the mods, or when its load folders are others.
#[derive(Debug, Default, Clone)]
pub struct ContentCache {
    files: HashMap<PathBuf, CachedFile>,
    mods: HashMap<PathBuf, (Vec<PathBuf>, Arc<ModContent>)>,
}

#[derive(Serialize, Deserialize)]
struct SavedCache {
    format: u32,
    files: Vec<(PathBuf, CachedFile)>,
}

/// Changes with what is kept about a file: an older cache is then read anew.
const CACHE_FORMAT: u32 = 1;

pub fn cache_path() -> PathBuf {
    crate::game_install::manager_data_dir()
        .join("cache")
        .join("mod_content.json.gz")
}

impl ContentCache {
    /// The cache kept from before; an empty one if there is none or it can't be read.
    pub fn load(path: &Path) -> Self {
        let read = || -> Option<SavedCache> {
            let file = std::fs::File::open(path).ok()?;
            let reader = std::io::BufReader::new(flate2::read::GzDecoder::new(file));
            serde_json::from_reader(reader).ok()
        };
        let files = read().filter(|s| s.format == CACHE_FORMAT).map(|s| s.files);
        ContentCache {
            files: files.unwrap_or_default().into_iter().collect(),
            mods: HashMap::new(),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let saved = SavedCache {
            format: CACHE_FORMAT,
            files: self.files.iter().map(|(p, f)| (p.clone(), f.clone())).collect(),
        };
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        serde_json::to_writer(&mut gz, &saved)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::fs_util::write_atomic(path, gz.finish()?)
    }

    /// The mods were scanned again: their files may be others now.
    pub fn look_again(&mut self) {
        self.mods.clear();
    }
}

/// An ID as the conditions compare it: lower case, without the game's `_steam` and the folder of
/// a spare copy.
pub fn plain_id(id: &str) -> String {
    let lower = crate::scanner::without_folder(id.trim()).to_lowercase();
    lower.strip_suffix("_steam").map_or(lower.clone(), str::to_string)
}

pub fn plain_ids(ids: &[String]) -> HashSet<String> {
    ids.iter().map(|id| plain_id(id)).collect()
}

/// Reads what the game loads from every mod of `mods` while `active` are on; the second value:
/// whether any file had to be read (the cache is worth saving). The answers are in the order
/// of `mods`.
pub fn read_mods(
    mods: &[ModInfo],
    active: &HashSet<String>,
    game_version: Option<&str>,
    cache: &mut ContentCache,
) -> (Vec<Arc<ModContent>>, bool) {
    type Read = (Vec<PathBuf>, Arc<ModContent>, Vec<(PathBuf, CachedFile)>);
    let known = &*cache;
    let read: Vec<Read> = mods
        .par_iter()
        .map(|m| {
            // A mod that is off is looked at as if it were on: its folders may ask for itself.
            let own = plain_id(&m.package_id);
            let with_own: HashSet<String>;
            let on = if active.contains(&own) {
                active
            } else {
                with_own = active.iter().cloned().chain([own]).collect();
                &with_own
            };
            let folders = crate::optimizer::mod_load_folders(&m.dir_path, game_version, Some(on));
            if let Some((before, content)) = known.mods.get(&m.dir_path) {
                if *before == folders {
                    return (folders, content.clone(), Vec::new());
                }
            }
            let (content, files) = read_mod(&folders, known);
            (folders, Arc::new(content), files)
        })
        .collect();
    let mut changed = false;
    let mut out = Vec::with_capacity(read.len());
    for (m, (folders, content, files)) in mods.iter().zip(read) {
        changed |= !files.is_empty();
        cache.files.extend(files);
        cache.mods.insert(m.dir_path.clone(), (folders, content.clone()));
        out.push(content);
    }
    (out, changed)
}

/// The classes in the DLLs the game loads from a mod that is on together with `active`.
pub fn classes_of(m: &ModInfo, active: &HashSet<String>, game_version: Option<&str>) -> Vec<String> {
    let folders = crate::optimizer::mod_load_folders(&m.dir_path, game_version, Some(active));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for path in folders.iter().flat_map(|folder| files_of(folder, 0)) {
        if seen.insert(path.1) {
            out.extend(crate::dotnet::class_names(&std::fs::read(path.0).unwrap_or_default()));
        }
    }
    out
}

/// The def files the game loads from a mod.
pub fn def_files(m: &ModInfo, active: &HashSet<String>, game_version: Option<&str>) -> Vec<PathBuf> {
    let folders = crate::optimizer::mod_load_folders(&m.dir_path, game_version, Some(active));
    let files = folders.iter().flat_map(|folder| files_of(folder, 1));
    files.map(|(path, _)| path).collect()
}

/// Forgets the files of mods that aren't installed any more.
pub fn forget_gone(cache: &mut ContentCache, mods: &[ModInfo]) -> bool {
    let dirs: HashSet<&Path> = mods.iter().map(|m| m.dir_path.as_path()).collect();
    let before = cache.files.len();
    cache
        .files
        .retain(|path, _| path.ancestors().any(|dir| dirs.contains(dir)));
    cache.mods.retain(|dir, _| dirs.contains(dir.as_path()));
    cache.files.len() != before
}

/// The three kinds of folders, each with the files of it that count.
const KINDS: [(&str, &str); 3] = [("assemblies", "dll"), ("defs", "xml"), ("patches", "xml")];

/// The files of one kind (`KINDS`) in a load folder, each with its place under the kind's own
/// folder in lower case.
fn files_of(folder: &Path, kind: usize) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if !entry.file_name().eq_ignore_ascii_case(KINDS[kind].0) {
            continue;
        }
        let root = entry.path();
        for file in walkdir::WalkDir::new(&root).sort_by_file_name().into_iter().flatten() {
            let path = file.path();
            let wanted = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(KINDS[kind].1));
            if wanted && file.file_type().is_file() {
                let place = path.strip_prefix(&root).unwrap_or(path);
                out.push((path.to_path_buf(), place.to_string_lossy().to_lowercase()));
            }
        }
    }
    out
}

/// `folders`: the mod's load folders, most important first. Of two files with the same place
/// under `Defs` (or another kind) the game takes the one from the more important folder.
fn read_mod(folders: &[PathBuf], known: &ContentCache) -> (ModContent, Vec<(PathBuf, CachedFile)>) {
    let mut content = ModContent::default();
    let mut read = Vec::new();
    let mut seen: HashSet<(usize, String)> = HashSet::new();
    for folder in folders {
        for kind in 0..KINDS.len() {
            for (path, place) in files_of(folder, kind) {
                if !seen.insert((kind, place)) {
                    continue;
                }
                let Ok(meta) = std::fs::metadata(&path) else { continue };
                let modified = meta.modified().ok();
                let modified = modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                let modified = modified.map_or(0, |d| d.as_secs());
                let same = |f: &&CachedFile| f.size == meta.len() && f.modified == modified;
                let file = match known.files.get(&path).filter(same) {
                    Some(file) => file.content.clone(),
                    None => {
                        let Ok(bytes) = std::fs::read(&path) else { continue };
                        let file = Arc::new(read_file(kind, &bytes));
                        let cached = CachedFile {
                            size: meta.len(),
                            modified,
                            content: file.clone(),
                        };
                        read.push((path, cached));
                        file
                    }
                };
                match &*file {
                    FileContent::Dll(info) => content.assemblies.extend(info.clone()),
                    FileContent::Defs(defs) => content.defs.extend_from_slice(defs),
                    FileContent::Patches(patches) => content.patches.extend_from_slice(patches),
                }
            }
        }
    }
    (content, read)
}

fn read_file(kind: usize, bytes: &[u8]) -> FileContent {
    match kind {
        0 => FileContent::Dll(crate::dotnet::read_assembly(bytes)),
        1 => FileContent::Defs(parse_defs(&String::from_utf8_lossy(bytes))),
        _ => FileContent::Patches(parse_patches(&String::from_utf8_lossy(bytes))),
    }
}

/// FNV-1a: the same on every computer and in every version of the program, as the numbers are
/// kept in the cache.
struct TextNumber(u64);

impl TextNumber {
    fn new() -> Self {
        TextNumber(0xCBF2_9CE4_8422_2325)
    }

    fn add(&mut self, bytes: &[u8]) {
        for b in bytes.iter().chain(&[0]) {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01B3);
        }
    }

    /// What an event adds: names, attributes and text, without spaces around them.
    fn event(&mut self, event: &Event) {
        match event {
            Event::Start(e) | Event::Empty(e) => self.add(e),
            Event::Text(t) => self.add(t),
            Event::CData(t) => self.add(t),
            Event::End(_) => self.add(b"/"),
            _ => {}
        }
    }
}

fn reader(xml: &str) -> Reader<&[u8]> {
    let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));
    reader.config_mut().trim_text(true);
    reader
}

/// The defs of a file. A template (`Abstract="True"`) is no def, and neither is one without a
/// `defName`.
pub fn parse_defs(xml: &str) -> Vec<DefEntry> {
    let mut reader = reader(xml);
    let mut out = Vec::new();
    let mut depth = 0usize;
    // The def being read: its type, its conditions, and its name once it was there.
    let mut current: Option<(String, OnlyWith, String)> = None;
    let mut number = TextNumber::new();
    let mut in_name = false;
    loop {
        let event = reader.read_event();
        if let Ok(event) = &event {
            if depth <= 1 {
                number = TextNumber::new();
            }
            number.event(event);
        }
        match event {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth == 2 {
                    let is_abstract = e.try_get_attribute("Abstract").ok().flatten();
                    let is_abstract = is_abstract.is_some_and(|a| a.value.eq_ignore_ascii_case(b"true"));
                    let kind = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    current = (!is_abstract).then(|| (kind, OnlyWith::of(&e), String::new()));
                }
                in_name = depth == 3 && e.name().as_ref() == b"defName";
            }
            Ok(Event::Text(text)) if in_name => {
                if let (Some((_, _, name)), Ok(text)) = (current.as_mut(), text.unescape()) {
                    name.push_str(text.trim());
                }
            }
            Ok(Event::End(_)) => {
                in_name = false;
                if depth == 2 {
                    if let Some((kind, only_with, name)) = current.take().filter(|(_, _, n)| !n.is_empty()) {
                        out.push(DefEntry {
                            id: DefId { kind, name },
                            text: number.0,
                            only_with,
                        });
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// An element around the place being read in a patch file.
struct Open {
    tag: String,
    class: String,
    /// `PatchOperationReplace`: where its entry is in the list, once its `xpath` was read, and
    /// the number of its `value`.
    entry: Option<usize>,
    value: u64,
    only_with: OnlyWith,
    /// `PatchOperationFindMod`: the mods it looks for, `None` until its list ended.
    mods: Vec<String>,
}

impl Open {
    fn replaces(&self) -> bool {
        self.class.rsplit('.').next() == Some("PatchOperationReplace")
    }
}

/// The values a patch file replaces (`PatchOperationReplace`). What adds, inserts or removes
/// doesn't fight with another mod over a value.
pub fn parse_patches(xml: &str) -> Vec<PatchEntry> {
    let mut reader = reader(xml);
    let mut open: Vec<Open> = Vec::new();
    let mut out: Vec<PatchEntry> = Vec::new();
    let mut text = String::new();
    // Inside a `<value>` of a replacing patch: how deep it is, and its number.
    let mut value: Option<(usize, TextNumber)> = None;
    loop {
        let event = reader.read_event();
        if let Some((depth, number)) = value.as_mut() {
            match &event {
                Ok(Event::Start(_)) => *depth += 1,
                Ok(Event::End(_)) => *depth -= 1,
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            if *depth > 0 {
                if let Ok(event) = &event {
                    number.event(event);
                }
                continue;
            }
            let number = number.0;
            value = None;
            if let Some(operation) = open.last_mut() {
                operation.value = number;
                if let Some(entry) = operation.entry {
                    out[entry].value = number;
                }
            }
            continue;
        }
        match event {
            Ok(Event::Start(e)) if e.name().as_ref() == b"value" && open.last().is_some_and(Open::replaces) => {
                value = Some((1, TextNumber::new()));
            }
            Ok(Event::Start(e)) => {
                let class = e.try_get_attribute("Class").ok().flatten();
                let class = class.and_then(|a| a.unescape_value().ok().map(|v| v.to_string()));
                open.push(Open {
                    tag: String::from_utf8_lossy(e.name().as_ref()).into_owned(),
                    class: class.unwrap_or_default(),
                    entry: None,
                    value: 0,
                    only_with: OnlyWith::of(&e),
                    mods: Vec::new(),
                });
                text.clear();
            }
            Ok(Event::Text(t)) => {
                if let Ok(t) = t.unescape() {
                    text.push_str(&t);
                }
            }
            Ok(Event::CData(t)) => text.push_str(&String::from_utf8_lossy(&t)),
            Ok(Event::End(_)) => {
                let Some(closed) = open.pop() else { break };
                let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
                text.clear();
                let Some(parent) = open.last() else { continue };
                match closed.tag.as_str() {
                    // <Operation Class="PatchOperationFindMod"><mods><li>A mod</li></mods>
                    "li" if parent.tag == "mods" => {
                        let finder = open.len().checked_sub(2);
                        if let Some(finder) = finder.filter(|_| !words.is_empty()) {
                            open[finder].mods.push(words);
                        }
                    }
                    "xpath" if !words.is_empty() && parent.replaces() => {
                        let entry = PatchEntry {
                            value: parent.value,
                            ..patch_entry(words, &open)
                        };
                        out.push(entry);
                        if let Some(operation) = open.last_mut() {
                            operation.entry = Some(out.len() - 1);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn patch_entry(xpath: String, open: &[Open]) -> PatchEntry {
    let mut entry = PatchEntry {
        xpath,
        value: 0,
        find_mod: Vec::new(),
        conditional: false,
        only_with: OnlyWith::default(),
    };
    for (outer, inner) in open.iter().zip(&open[1..]) {
        entry.only_with.all.extend(inner.only_with.all.iter().cloned());
        entry.only_with.any.extend(inner.only_with.any.iter().cloned());
        let branch = matches!(inner.tag.as_str(), "match" | "nomatch");
        match outer.class.rsplit('.').next().unwrap_or("") {
            "PatchOperationFindMod" if branch => entry.find_mod.push((outer.mods.clone(), inner.tag == "match")),
            "" | "PatchOperationSequence" => {}
            // `PatchOperationConditional`, or an operation of a mod's own.
            _ => entry.conditional = true,
        }
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defs_are_read_with_their_conditions() {
        let xml = r#"<?xml version="1.0"?>
            <Defs>
              <ThingDef ParentName="Base"><label>a</label><defName> Gun_A </defName>
                <comps><li><defName>NotThis</defName></li></comps></ThingDef>
              <ThingDef Name="Base" Abstract="True"><defName>Nope</defName></ThingDef>
              <My.GunDef MayRequire="Ludeon.RimWorld.Biotech, other.mod"><defName>B</defName></My.GunDef>
              <ThingDef MayRequireAnyOf="a.a,b.b"><defName>C</defName></ThingDef>
              <RecipeDef/><HediffDef><label>no name</label></HediffDef>
            </Defs>"#;
        let defs = parse_defs(xml);
        let names: Vec<_> = defs.iter().map(|d| (d.id.kind.as_str(), d.id.name.as_str())).collect();
        assert_eq!(names, [("ThingDef", "Gun_A"), ("My.GunDef", "B"), ("ThingDef", "C")]);
        assert!(defs[0].only_with.holds(&ids(&[])));
        assert!(!defs[1].only_with.holds(&ids(&["other.mod"])));
        assert!(defs[1].only_with.holds(&ids(&["other.mod", "ludeon.rimworld.biotech"])));
        assert!(!defs[2].only_with.holds(&ids(&[])));
        assert!(defs[2].only_with.holds(&ids(&["b.b"])));
    }

    #[test]
    fn patches_are_read_with_their_conditions() {
        let xml = r#"<Patch>
              <Operation Class="PatchOperationReplace"><xpath>/Defs/ThingDef[defName="A"]/cost </xpath><value><cost>1</cost></value></Operation>
              <Operation Class="PatchOperationAdd"><xpath>/Defs/ThingDef[defName="B"]</xpath></Operation>
              <Operation Class="PatchOperationFindMod">
                <mods><li>Some Mod</li><li>Another</li></mods>
                <match Class="PatchOperationSequence"><operations>
                  <li Class="PatchOperationReplace"><xpath>x</xpath></li>
                  <li Class="PatchOperationReplace" MayRequire="Need.This"><xpath>y</xpath></li>
                </operations></match>
                <nomatch Class="PatchOperationReplace"><xpath>z</xpath></nomatch>
              </Operation>
              <Operation Class="PatchOperationConditional"><xpath>q</xpath>
                <match Class="PatchOperationReplace"><xpath>w</xpath></match></Operation>
            </Patch>"#;
        let patches = parse_patches(xml);
        let paths: Vec<&str> = patches.iter().map(|p| p.xpath.as_str()).collect();
        assert_eq!(paths, [r#"/Defs/ThingDef[defName="A"]/cost"#, "x", "y", "z", "w"]);
        let applied = |active: &[&str], names: &[&str]| -> Vec<&str> {
            let (active, names) = (ids(active), ids(names));
            let on = patches.iter().filter(|p| p.applies(&active, &names));
            on.map(|p| p.xpath.as_str()).skip(1).collect()
        };
        assert_eq!(applied(&[], &[]), ["z", "w"]);
        assert_eq!(applied(&[], &["Another"]), ["x", "w"]);
        assert_eq!(applied(&["need.this"], &["Some Mod"]), ["x", "y", "w"]);
        let conditional: Vec<bool> = patches.iter().map(|p| p.conditional).collect();
        assert_eq!(conditional, [false, false, false, false, true]);
    }

    /// The same text with other spaces is the same def and the same value.
    #[test]
    fn equal_texts_have_equal_numbers() {
        let def = |cost: &str, pad: &str| {
            let xml = format!("<Defs>{pad}<A><defName>X</defName>{pad}<cost>{cost}</cost></A></Defs>");
            parse_defs(&xml)[0].text
        };
        assert_eq!(def("1", ""), def("1", "\n  "));
        assert_ne!(def("1", ""), def("2", ""));
        // Each def has its own number, wherever it is in the file.
        let two = parse_defs(
            "<Defs><A><defName>X</defName><cost>1</cost></A><A><defName>X</defName><cost>1</cost></A></Defs>",
        );
        assert_eq!((two[0].text, two[1].text), (def("1", ""), def("1", "")));

        let patch = |inner: &str| {
            let xml = format!(r#"<Patch><Operation Class="PatchOperationReplace">{inner}</Operation></Patch>"#);
            let found = parse_patches(&xml);
            assert_eq!((found.len(), found[0].xpath.as_str()), (1, "a"));
            found[0].value
        };
        let one = patch("<xpath>a</xpath><value><cost>1</cost></value>");
        assert_eq!(one, patch("<value> <cost>1</cost> </value> <xpath>a</xpath>"));
        assert_ne!(one, patch("<xpath>a</xpath><value><cost>2</cost></value>"));
        // An `xpath` inside the value is a part of it.
        patch("<xpath>a</xpath><value><xpath>b</xpath></value>");
    }

    /// The folders the game takes, one file of each place, and nothing read twice.
    #[test]
    fn a_mod_is_read_as_the_game_loads_it() {
        let dir = std::env::temp_dir().join(format!("rwmm_content_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let def = |name: &str| format!("<Defs><ThingDef><defName>{name}</defName></ThingDef></Defs>");
        let write = |path: &str, text: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("1.7/Defs/a.xml", &def("New"));
        write("Defs/A.xml", &def("Old"));
        write("Defs/b.xml", &def("Both"));
        write("1.5/Defs/c.xml", &def("Gone"));
        write("Compat/Defs/d.xml", &def("Extra"));
        write("Assemblies/native.dll", "MZ");
        let m = ModInfo {
            package_id: "a.mod".into(),
            dir_path: dir.clone(),
            ..Default::default()
        };
        let mods = [m];
        let mut cache = ContentCache::default();
        let names = |c: &ModContent| -> Vec<String> { c.defs.iter().map(|d| d.id.name.clone()).collect() };

        let (read, changed) = read_mods(&mods, &ids(&["a.mod"]), Some("1.7.5041"), &mut cache);
        assert_eq!(names(&read[0]), ["New", "Both"]);
        assert!(changed && read[0].assemblies.is_empty());
        assert!(!read_mods(&mods, &ids(&["a.mod"]), Some("1.7.5041"), &mut cache).1);

        // Kept on disk, it is the same after a restart.
        let saved = dir.join("cache").join("content.json.gz");
        cache.save(&saved).unwrap();
        let mut cache = ContentCache::load(&saved);
        let (again, changed) = read_mods(&mods, &ids(&["a.mod"]), Some("1.7.5041"), &mut cache);
        assert!(!changed && again[0] == read[0]);

        // Other load folders with another mod on.
        write(
            "LoadFolders.xml",
            r#"<loadFolders><v1.7><li>/</li><li IfModActive="b.mod">Compat</li></v1.7></loadFolders>"#,
        );
        let (read, _) = read_mods(&mods, &ids(&["a.mod"]), Some("1.7.5041"), &mut cache);
        assert_eq!(names(&read[0]), ["Old", "Both"]);
        let (read, _) = read_mods(&mods, &ids(&["a.mod", "b.mod"]), Some("1.7.5041"), &mut cache);
        assert_eq!(names(&read[0]), ["Extra", "Old", "Both"]);

        assert!(!forget_gone(&mut cache, &mods));
        assert!(forget_gone(&mut cache, &[]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_cache_is_an_empty_one() {
        let path = std::env::temp_dir().join(format!("rwmm_content_broken_{}", std::process::id()));
        std::fs::write(&path, "not a cache").unwrap();
        assert!(ContentCache::load(&path).files.is_empty());
        let _ = std::fs::remove_file(&path);
        assert!(ContentCache::load(&path).files.is_empty());
    }

    /// The mods of this computer: how long reading takes and what is in them (run by hand:
    /// `RWMM_REAL_DATA=1 cargo test --release live_mod_content -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_mod_content() {
        let paths = crate::steam::detect_steam_paths();
        let mods = crate::scanner::scan_mods(
            paths.workshop_path.as_deref(),
            paths.local_mods_path.as_deref(),
            paths.game_data_path.as_deref(),
        );
        let (mods, _) = crate::scanner::dedupe_mods(mods, &[]);
        let active: HashSet<String> = mods.iter().map(|m| plain_id(&m.package_id)).collect();
        let version = paths.game_version.as_deref();
        let mut cache = ContentCache::default();
        for round in ["cold", "same folders", "files looked at again"] {
            if round == "files looked at again" {
                cache.look_again();
            }
            let started = std::time::Instant::now();
            let (read, _) = read_mods(&mods, &active, version, &mut cache);
            let sum = |f: fn(&ModContent) -> usize| read.iter().map(|c| f(c)).sum::<usize>();
            println!(
                "{round}: {} mods in {:?}: {} DLLs, {} defs, {} replacing patches",
                mods.len(),
                started.elapsed(),
                sum(|c| c.assemblies.len()),
                sum(|c| c.defs.len()),
                sum(|c| c.patches.len())
            );
        }
        let file = std::env::temp_dir().join("rwmm_live_content.json.gz");
        let started = std::time::Instant::now();
        cache.save(&file).unwrap();
        let size = std::fs::metadata(&file).unwrap().len();
        println!("saved {} KB in {:?}", size / 1024, started.elapsed());
        let started = std::time::Instant::now();
        println!(
            "loaded {} files in {:?}",
            ContentCache::load(&file).files.len(),
            started.elapsed()
        );
        let _ = std::fs::remove_file(&file);
    }
}
