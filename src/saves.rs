//! Saves (F7): the mod list a save was made with. A save starts with the same `<meta>`
//! block as a mod list file (game version, mod IDs, Workshop IDs, names), so only the
//! start of the file is read; saves are 15-30 MB. A mod may have packed them (gzip, zstd).
//!
//! RimSaves, a mod, has folders for saves in their file names alone: `Folder#§#Name.rws`. What
//! was deleted in the game stays for some days as `__Trash__#§#Folder__Name.rws`. The picture of
//! the map and the player's note are in `RimSaves` next to the `Saves` folder.

use crate::i18n::tr;
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};

/// The `<meta>` block ends within the first few KB; stop looking after this much.
const META_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SaveInfo {
    /// File name without `.rws` (`shown_name` is for people).
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    /// When the file was last written (unix seconds).
    pub modified: Option<u64>,
    pub game_version: Option<String>,
    /// Package IDs in load order.
    pub ids: Vec<String>,
    pub names: Vec<String>,
    /// Workshop item IDs by lowercase package ID.
    pub steam_ids: HashMap<String, String>,
    /// RimSaves' picture of the map, and when it was taken.
    pub picture: Option<(PathBuf, std::time::SystemTime)>,
    /// What the player wrote about the save in RimSaves.
    pub note: Option<String>,
}

impl SaveInfo {
    pub fn mods(&self) -> impl Iterator<Item = crate::modlists::ListedMod<'_>> {
        crate::modlists::listed_mods(&self.ids, &self.names, &self.steam_ids)
    }

    pub fn steam_id(&self, id: &str) -> Option<&str> {
        self.steam_ids.get(&id.to_lowercase()).map(String::as_str)
    }

    /// The mod's name as the save remembers it.
    pub fn name_of(&self, id: &str) -> Option<&str> {
        self.ids
            .iter()
            .position(|i| i.eq_ignore_ascii_case(id))
            .and_then(|i| self.names.get(i))
            .map(String::as_str)
    }
}

const IN_FOLDER: &str = "#§#";
/// RimSaves' own trash.
pub const TRASH: &str = "__Trash__";

/// The RimSaves folder of a save and its name there, from the file name without `.rws`.
pub fn split_folder(file: &str) -> (Option<&str>, &str) {
    match file.split_once(IN_FOLDER) {
        Some((TRASH, name)) => (Some(TRASH), name.split_once("__").map_or(name, |(_, name)| name)),
        Some((folder, name)) if folder.eq_ignore_ascii_case("default") => (None, name),
        Some((folder, name)) if !folder.is_empty() => (Some(folder), name),
        _ => (None, file),
    }
}

/// Deleted in the game, but still in RimSaves' trash.
pub fn in_trash(file: &str) -> bool {
    split_folder(file).0 == Some(TRASH)
}

pub fn folder_title(folder: Option<&str>) -> &str {
    match folder {
        Some(TRASH) => tr!("Корзина RimSaves", "RimSaves trash", "RimSaves 回收站"),
        Some(folder) => folder,
        None => tr!("Без папки", "No folder", "未分类"),
    }
}

/// How a save is called where its folder isn't seen otherwise.
pub fn shown_name(file: &str) -> String {
    match split_folder(file) {
        (None, name) => name.to_string(),
        (folder, name) => format!("{} / {name}", folder_title(folder)),
    }
}

/// The files RimSaves keeps about a save: the picture (`.jpg` in its old versions), then the rest.
fn rimsaves_files(saves_dir: &Path, file: &str) -> [PathBuf; 3] {
    let root = saves_dir.with_file_name("RimSaves");
    let (previews, meta) = (root.join("Previews"), root.join("Meta"));
    [
        previews.join(format!("{file}.dat")),
        previews.join(format!("{file}.jpg")),
        meta.join(format!("{file}.dat")),
    ]
}

/// The ones of them that are there.
pub fn kept_by_rimsaves(save: &Path) -> Vec<PathBuf> {
    let files = |save: &Path| Some(rimsaves_files(save.parent()?, save.file_stem()?.to_str()?));
    files(save)
        .into_iter()
        .flatten()
        .filter(|file| file.is_file())
        .collect()
}

/// Gives a save another name. Its picture and note go with it.
pub fn rename_save(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)?;
    let name = to.file_stem().unwrap_or_default();
    for file in kept_by_rimsaves(from) {
        // Not `with_extension`: a name may have dots of its own.
        let mut renamed = name.to_os_string();
        renamed.push(".");
        renamed.push(file.extension().unwrap_or_default());
        let _ = std::fs::rename(&file, file.with_file_name(renamed));
    }
    Ok(())
}

/// The note in RimSaves' file about a save: pairs of strings, as .NET's `BinaryWriter` writes
/// them. Older files are plain text and have no note.
fn note_in(meta: &[u8]) -> Option<String> {
    fn string<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
        let (mut len, mut shift) = (0usize, 0);
        loop {
            let (&byte, rest) = bytes.split_first()?;
            *bytes = rest;
            len |= usize::from(byte & 0x7F) << shift;
            shift += 7;
            if byte < 0x80 {
                break;
            }
            if shift > 28 {
                return None;
            }
        }
        let (text, rest) = bytes.split_at_checked(len)?;
        *bytes = rest;
        std::str::from_utf8(text).ok()
    }
    let (count, mut rest) = meta.strip_prefix(b"RSM1")?.split_first_chunk()?;
    for _ in 0..i32::from_le_bytes(*count) {
        let (key, value) = (string(&mut rest)?, string(&mut rest)?);
        if key == "note" {
            return Some(value.trim().to_string()).filter(|note| !note.is_empty());
        }
    }
    None
}

/// `...\RimWorld by Ludeon Studios\Config\ModsConfig.xml` -> `...\RimWorld by Ludeon Studios\Saves`.
pub fn saves_dir(mods_config: &Path) -> Option<PathBuf> {
    Some(mods_config.parent()?.parent()?.join("Saves"))
}

pub fn path_for(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.rws"))
}

/// Destination folder for save backups: `<saves_dir>/Backups` (F12).
pub fn save_backups_dir(saves_dir: &Path) -> PathBuf {
    saves_dir.join("Backups")
}

/// Backs up the most recently modified `.rws` save file to `<saves_dir>/Backups` (F12), unless
/// it was deleted in the game.
///
/// Keeps at most `keep` backups per save stem (e.g. `MyColony.00000000001761480000-000.rws`).
/// If `keep` is 0, no backup is made.
pub fn backup_latest_save(saves_dir: &Path, keep: usize) -> std::io::Result<Option<PathBuf>> {
    if keep == 0 {
        return Ok(None);
    }
    let Ok(entries) = std::fs::read_dir(saves_dir) else {
        return Ok(None);
    };

    // Find the newest .rws file in saves_dir (ignoring subdirectories like Backups)
    let mut newest_save: Option<(PathBuf, std::time::SystemTime)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rws"))
            && !path.file_stem().and_then(|s| s.to_str()).is_some_and(in_trash)
        {
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    if newest_save.as_ref().is_none_or(|(_, best)| mtime > *best) {
                        newest_save = Some((path, mtime));
                    }
                }
            }
        }
    }

    let Some((latest_path, latest_mtime)) = newest_save else {
        return Ok(None);
    };

    let backup_dir = save_backups_dir(saves_dir);
    std::fs::create_dir_all(&backup_dir)?;

    let stem = latest_path.file_stem().and_then(|s| s.to_str()).unwrap_or("Save");

    // Unchanged since its newest backup (launched again without playing): no copy, or a few
    // such launches would push out the older backups that differ.
    let latest_len = std::fs::metadata(&latest_path)?.len();
    if let Some(newest) = list_save_backups(saves_dir, Some(stem)).first() {
        if let Ok(meta) = std::fs::metadata(newest) {
            if meta.len() == latest_len && meta.modified().ok() == Some(latest_mtime) {
                return Ok(None);
            }
        }
    }

    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // A name is taken by creating its file (`create_new`), not by checking that it is free
    // first: two backups in the same second would both pick one name (see
    // `mods_config::backup_config`).
    let mut n = 0u32;
    let (target, mut file) = loop {
        let target = backup_dir.join(format!("{stem}.{secs:020}-{n:03}.rws"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(file) => break (target, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    // The backup keeps the save's own time: that is how an unchanged save is recognized.
    let copied = std::fs::File::open(&latest_path)
        .and_then(|mut from| std::io::copy(&mut from, &mut file))
        .and_then(|_| file.set_modified(latest_mtime));
    drop(file);
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&target);
        return Err(e);
    }

    // Rotate backups of exactly this save: "Colony.2" has its own ("Colony." is a prefix of both).
    let mut backups: Vec<PathBuf> = std::fs::read_dir(&backup_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(parse_backup_stem)
                .is_some_and(|s| s == stem)
        })
        .collect();

    backups.sort();
    if backups.len() > keep {
        for old in &backups[..backups.len() - keep] {
            let _ = std::fs::remove_file(old);
        }
    }

    Ok(Some(target))
}

/// Lists all save backup files in `<saves_dir>/Backups`, newest first.
/// If `stem` is provided, filters to backups of that specific save stem.
pub fn list_save_backups(saves_dir: &Path, stem: Option<&str>) -> Vec<PathBuf> {
    let backup_dir = save_backups_dir(saves_dir);
    let Ok(entries) = std::fs::read_dir(&backup_dir) else {
        return Vec::new();
    };
    let mut list: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            match stem {
                Some(s) => parse_backup_stem(name) == Some(s),
                None => name.ends_with(".rws"),
            }
        })
        .collect();
    list.sort();
    list.reverse();
    list
}

/// Parses the original save name from a backup filename like `MyColony.00000000001761480000-000.rws`.
pub fn parse_backup_stem(backup_name: &str) -> Option<&str> {
    let rest = backup_name.strip_suffix(".rws")?;
    let dot_idx = rest.rfind('.')?;
    let timestamp_part = &rest[dot_idx + 1..];
    if timestamp_part.len() == 24 && timestamp_part.contains('-') {
        Some(&rest[..dot_idx])
    } else {
        Some(rest)
    }
}

/// A copy in `<saves_dir>/Backups`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveBackup {
    pub path: PathBuf,
    /// The save it was made of.
    pub save: String,
    /// Unix time of the copy (from the file name).
    pub saved_at: u64,
    pub size: u64,
}

/// The copies of all saves, newest first. Files that aren't named like ours are left out.
pub fn backups_by_time(saves_dir: &Path) -> Vec<SaveBackup> {
    let mut list: Vec<SaveBackup> = list_save_backups(saves_dir, None)
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            let save = parse_backup_stem(name)?.to_string();
            let time = name.strip_prefix(&save)?.strip_prefix('.')?;
            let saved_at = time.split('-').next()?.parse().ok()?;
            let size = std::fs::metadata(&path).ok()?.len();
            Some(SaveBackup {
                path,
                save,
                saved_at,
                size,
            })
        })
        .collect();
    list.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then_with(|| b.path.cmp(&a.path)));
    list
}

/// Copies a backup into `saves_dir` as the save `name`, or `name 2`... if there is one: no
/// save is ever overwritten. Returns the name it got.
pub fn restore_save_backup(backup_path: &Path, saves_dir: &Path, name: &str) -> std::io::Result<String> {
    let mut from = std::fs::File::open(backup_path)?;
    let mut n = 1u32;
    let (name, target, mut file) = loop {
        let name = if n == 1 {
            name.to_string()
        } else {
            format!("{name} {n}")
        };
        let target = saves_dir.join(format!("{name}.rws"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(file) => break (name, target, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    let copied = std::io::copy(&mut from, &mut file);
    drop(file);
    if let Err(e) = copied {
        // Half a save must not stay in the game's list.
        let _ = std::fs::remove_file(&target);
        return Err(e);
    }
    Ok(name)
}

/// All saves in the folder, newest first (files without a readable header are skipped).
pub fn list_saves(dir: &Path) -> Vec<SaveInfo> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut saves: Vec<SaveInfo> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rws"))
        })
        .filter_map(|p| read_save(&p))
        .collect();
    saves.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.name.cmp(&b.name)));
    saves
}

/// Reads the header of one save.
pub fn read_save(path: &Path) -> Option<SaveInfo> {
    let meta = std::fs::metadata(path).ok()?;
    let head = read_until_meta_end(open_save(path).ok()?)?;
    let mut info = parse_meta(&head)?;
    info.name = path.file_stem()?.to_string_lossy().to_string();
    info.path = path.to_path_buf();
    let [picture, old_picture, about] = rimsaves_files(path.parent()?, &info.name);
    let taken = |file: PathBuf| Some((std::fs::metadata(&file).ok()?.modified().ok()?, file));
    info.picture = taken(picture)
        .or_else(|| taken(old_picture))
        .map(|(when, file)| (file, when));
    info.note = std::fs::read(about).ok().and_then(|about| note_in(&about));
    info.size = meta.len();
    info.modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    Some(info)
}

/// The text of a save, unpacked on the way if a mod has packed it.
pub fn open_save(path: &Path) -> std::io::Result<Box<dyn Read>> {
    let mut file = std::io::BufReader::with_capacity(64 * 1024, std::fs::File::open(path)?);
    Ok(match file.fill_buf()? {
        [0x1F, 0x8B, ..] => Box::new(flate2::bufread::MultiGzDecoder::new(file)),
        [0x28, 0xB5, 0x2F, 0xFD, ..] => {
            let unpacked = ruzstd::decoding::StreamingDecoder::new(file);
            Box::new(unpacked.map_err(std::io::Error::other)?)
        }
        _ => Box::new(file),
    })
}

/// The start of a save up to and including `</meta>`.
fn read_until_meta_end(mut reader: impl Read) -> Option<String> {
    const END: &[u8] = b"</meta>";
    let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        // Search from a little before the new data, in case the tag was split.
        let from = buf.len().saturating_sub(END.len());
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf[from..].windows(END.len()).position(|w| w == END) {
            buf.truncate(from + pos + END.len());
            return Some(String::from_utf8_lossy(&buf).into_owned());
        }
        if buf.len() > META_LIMIT {
            return None;
        }
    }
}

/// Parses `<meta>` (the text may stop right after it). Name and path are left empty.
pub fn parse_meta(text: &str) -> Option<SaveInfo> {
    let mut reader = Reader::from_str(text.trim_start_matches('\u{feff}'));
    reader.config_mut().trim_text(true);
    let mut stack: Vec<String> = Vec::new();
    let (mut ids, mut names, mut steam) = (Vec::new(), Vec::new(), Vec::new());
    let mut game_version = None;
    let mut saw_meta = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
                if tag == "meta" {
                    saw_meta = true;
                }
                stack.push(tag);
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
                stack.pop();
                if tag == "meta" {
                    break;
                }
            }
            Ok(Event::Text(t)) => {
                let value = t.unescape().map(|v| v.trim().to_string()).unwrap_or_default();
                if value.is_empty() {
                    continue;
                }
                let path: Vec<&str> = stack.iter().map(String::as_str).collect();
                match path.as_slice() {
                    [.., "meta", "gameversion"] => game_version = Some(value),
                    [.., "meta", "modids", "li"] => ids.push(value),
                    [.., "meta", "modnames", "li"] => names.push(value),
                    [.., "meta", "modsteamids", "li"] => steam.push(value),
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    if !saw_meta {
        return None;
    }
    let steam_ids = crate::modlists::steam_id_map(&ids, &steam);
    Some(SaveInfo {
        game_version,
        ids,
        names,
        steam_ids,
        ..Default::default()
    })
}

/// How the mods of a save compare with a load order.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SaveCompare {
    /// In the save and in the load order.
    pub enabled: Vec<String>,
    /// In the save, installed, but not in the load order.
    pub disabled: Vec<String>,
    /// In the save, not installed.
    pub missing: Vec<String>,
    /// In the load order, not in the save.
    pub extra: Vec<String>,
    /// Same mods, different order.
    pub reordered: bool,
}

impl SaveCompare {
    /// Loading the save with this load order needs no changes.
    pub fn matches(&self) -> bool {
        self.disabled.is_empty() && self.missing.is_empty() && self.extra.is_empty() && !self.reordered
    }
}

/// Compares the save's mods with `active` (IDs compared without case; `installed` says
/// whether a mod is on disk).
pub fn compare(save_ids: &[String], active: &[String], installed: impl Fn(&str) -> bool) -> SaveCompare {
    use std::collections::HashSet;
    let active_lower: Vec<String> = active.iter().map(|s| s.to_lowercase()).collect();
    let save_lower: Vec<String> = save_ids.iter().map(|s| s.to_lowercase()).collect();
    let active_set: HashSet<&String> = active_lower.iter().collect();
    let save_set: HashSet<&String> = save_lower.iter().collect();
    let mut out = SaveCompare::default();
    for (id, lower) in save_ids.iter().zip(&save_lower) {
        if active_set.contains(lower) {
            out.enabled.push(id.clone());
        } else if installed(id) {
            out.disabled.push(id.clone());
        } else {
            out.missing.push(id.clone());
        }
    }
    for (id, lower) in active.iter().zip(&active_lower) {
        if !save_set.contains(lower) {
            out.extra.push(id.clone());
        }
    }
    // Order of the mods both lists have.
    let common_in_save: Vec<&String> = save_lower.iter().filter(|id| active_set.contains(id)).collect();
    let common_in_active: Vec<&String> = active_lower.iter().filter(|id| save_set.contains(id)).collect();
    out.reordered = common_in_save != common_in_active;
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const HEAD: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<savegame>\n\t<meta>\n\t\t<gameVersion>1.6.4871 rev591</gameVersion>\n\t\t<modIds>\n\t\t\t<li>brrainz.harmony</li>\n\t\t\t<li>ludeon.rimworld</li>\n\t\t\t<li>brrainz.achtung</li>\n\t\t</modIds>\n\t\t<modSteamIds>\n\t\t\t<li>0</li>\n\t\t\t<li>0</li>\n\t\t\t<li>730936602</li>\n\t\t</modSteamIds>\n\t\t<modNames>\n\t\t\t<li>Harmony</li>\n\t\t\t<li>Core</li>\n\t\t\t<li>Achtung!</li>\n\t\t</modNames>\n\t</meta>\n\t<game>\n\t\t<currentMapIndex>0</currentMapIndex>";

    pub(crate) fn zstd(text: &str) -> Vec<u8> {
        ruzstd::encoding::compress_to_vec(text.as_bytes(), ruzstd::encoding::CompressionLevel::Fastest)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_saves_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_the_header_of_a_save() {
        let info = parse_meta(HEAD).unwrap();
        assert_eq!(info.game_version.as_deref(), Some("1.6.4871 rev591"));
        assert_eq!(info.ids, ["brrainz.harmony", "ludeon.rimworld", "brrainz.achtung"]);
        assert_eq!(info.name_of("Brrainz.Achtung"), Some("Achtung!"));
        assert_eq!(info.steam_id("brrainz.achtung"), Some("730936602"));
        assert_eq!(info.steam_id("brrainz.harmony"), None);
        assert!(parse_meta("<savegame><game/></savegame>").is_none());
    }

    #[test]
    fn reads_plain_and_packed_files_without_loading_everything() {
        use std::io::Write;
        let dir = temp_dir("files");
        // A big body after the header: only the start is needed.
        let body = "<thing>x</thing>".repeat(200_000);
        let plain = format!("{HEAD}{body}</game></savegame>");
        std::fs::write(dir.join("Colony.rws"), &plain).unwrap();

        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(plain.as_bytes()).unwrap();
        std::fs::write(dir.join("Old 1.5.rws"), gz.finish().unwrap()).unwrap();
        std::fs::write(dir.join("Zstd.rws"), zstd(&plain)).unwrap();
        std::fs::write(dir.join("broken.rws"), "not a save").unwrap();
        std::fs::write(dir.join("broken zstd.rws"), &zstd(&plain)[..40]).unwrap();
        std::fs::write(dir.join("notes.txt"), HEAD).unwrap();

        let saves = list_saves(&dir);
        let mut names: Vec<&str> = saves.iter().map(|s| s.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Colony", "Old 1.5", "Zstd"]);
        for save in &saves {
            assert_eq!(save.ids.len(), 3);
            assert!(save.size > 0 && save.modified.is_some());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rimsaves_keeps_the_folder_in_the_file_name() {
        for (file, folder, name) in [
            ("Colony", None, "Colony"),
            ("Tribe#§#Autosave-1", Some("Tribe"), "Autosave-1"),
            ("default#§#Colony", None, "Colony"),
            ("#§#Colony", None, "#§#Colony"),
            ("__Trash__#§#Tribe__My__save", Some(TRASH), "My__save"),
        ] {
            assert_eq!(split_folder(file), (folder, name), "{file}");
            assert_eq!(in_trash(file), folder == Some(TRASH), "{file}");
        }
        assert_eq!(shown_name("Tribe#§#Autosave-1"), "Tribe / Autosave-1");
        assert_eq!(shown_name("Colony"), "Colony");
    }

    /// A file about a save as RimSaves writes it.
    fn about(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut out = b"RSM1".to_vec();
        out.extend((pairs.len() as i32).to_le_bytes());
        for text in pairs.iter().flat_map(|(key, value)| [key, value]) {
            let mut len = text.len();
            while len >= 0x80 {
                out.push(len as u8 | 0x80);
                len >>= 7;
            }
            out.push(len as u8);
            out.extend(text.as_bytes());
        }
        out
    }

    #[test]
    fn a_renamed_save_keeps_its_picture_and_note() {
        let root = temp_dir("rimsaves");
        let (dir, kept) = (root.join("Saves"), root.join("RimSaves"));
        for dir in [&dir, &kept.join("Previews"), &kept.join("Meta")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(dir.join("Tribe#§#v1.2 day 5.rws"), HEAD).unwrap();
        std::fs::write(kept.join("Previews/Tribe#§#v1.2 day 5.jpg"), "picture").unwrap();
        let long = "Рейд\n".repeat(200);
        let meta = about(&[("lastIncident", &long), ("note", " До рейда\nна базу ")]);
        std::fs::write(kept.join("Meta/Tribe#§#v1.2 day 5.dat"), &meta).unwrap();
        let read = || list_saves(&dir).remove(0);
        let before = read();
        assert_eq!(before.note.as_deref(), Some("До рейда\nна базу"));
        assert_eq!(kept_by_rimsaves(&before.path).len(), 2);

        rename_save(&before.path, &path_for(&dir, "Tribe#§#v1.3")).unwrap();
        let after = read();
        assert_eq!((after.name.as_str(), &after.note), ("Tribe#§#v1.3", &before.note));
        let picture = after.picture.unwrap().0;
        assert_eq!(picture, kept.join("Previews/Tribe#§#v1.3.jpg"));
        assert_eq!(std::fs::read_to_string(picture).unwrap(), "picture");
        assert!(kept_by_rimsaves(&before.path).is_empty());

        // Cut short, from an older version, or without a note.
        for meta in [
            &meta[..meta.len() - 1],
            b"seed:1,note:x",
            &about(&[("note", " ")]),
            b"RSM1",
        ] {
            assert_eq!(note_in(meta), None);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn meta_end_split_between_chunks() {
        // The closing tag straddles the 64 KB read boundary.
        let pad = " ".repeat(64 * 1024 - HEAD.find("</meta>").unwrap() - 3);
        let text = HEAD.replacen("<savegame>", &format!("<savegame>{pad}"), 1);
        let head = read_until_meta_end(std::io::Cursor::new(text.into_bytes())).unwrap();
        assert!(head.ends_with("</meta>"));
        assert_eq!(parse_meta(&head).unwrap().ids.len(), 3);
    }

    #[test]
    fn compares_save_with_load_order() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let save = ids(&["brrainz.harmony", "ludeon.rimworld", "a.disabled", "b.missing"]);
        let active = ids(&["Ludeon.RimWorld", "brrainz.harmony", "c.extra"]);
        let installed = |id: &str| id != "b.missing";
        let cmp = compare(&save, &active, installed);
        assert_eq!(cmp.enabled, ["brrainz.harmony", "ludeon.rimworld"]);
        assert_eq!(cmp.disabled, ["a.disabled"]);
        assert_eq!(cmp.missing, ["b.missing"]);
        assert_eq!(cmp.extra, ["c.extra"]);
        assert!(cmp.reordered, "Harmony goes before Core in the save");
        assert!(!cmp.matches());

        let same = compare(&ids(&["a", "b"]), &ids(&["A", "b"]), |_| true);
        assert!(same.matches());
    }

    #[cfg(windows)]
    #[test]
    fn saves_folder_is_next_to_config() {
        let cfg =
            Path::new(r"C:\Users\u\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Config\ModsConfig.xml");
        assert_eq!(
            saves_dir(cfg).unwrap(),
            PathBuf::from(r"C:\Users\u\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Saves")
        );
    }

    #[cfg(unix)]
    #[test]
    fn saves_folder_is_next_to_config() {
        let cfg = Path::new("/home/u/.config/unity3d/Ludeon Studios/RimWorld by Ludeon Studios/Config/ModsConfig.xml");
        assert_eq!(
            saves_dir(cfg).unwrap(),
            PathBuf::from("/home/u/.config/unity3d/Ludeon Studios/RimWorld by Ludeon Studios/Saves")
        );
    }

    #[test]
    fn save_backups_rotation_and_restore() {
        let dir = temp_dir("save_backups");
        let save_a = dir.join("ColonyA.rws");
        let save_b = dir.join("ColonyB.rws");

        std::fs::write(&save_a, "data_a").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(&save_b, "data_b").unwrap();

        // Newest is save_b
        let b1 = backup_latest_save(&dir, 2).unwrap().unwrap();
        assert!(b1.exists());
        assert!(b1.file_name().unwrap().to_str().unwrap().starts_with("ColonyB."));

        // Launched again without playing: the unchanged save is not copied again.
        assert_eq!(backup_latest_save(&dir, 2).unwrap(), None);
        assert_eq!(list_save_backups(&dir, Some("ColonyB")).len(), 1);

        // Played and saved twice more: rotation keeps 2.
        let mut b3 = b1.clone();
        for i in 1..=2 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            std::fs::write(&save_b, format!("data_b{i}")).unwrap();
            b3 = backup_latest_save(&dir, 2).unwrap().unwrap();
        }
        let backups_b = list_save_backups(&dir, Some("ColonyB"));
        assert_eq!(backups_b.len(), 2, "rotation keeps at most 2 backups for ColonyB");
        assert_eq!(backups_b[0], b3, "newest first");

        // Touch save_a to make it newer
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(&save_a, "data_a_updated").unwrap();
        let ba = backup_latest_save(&dir, 2).unwrap().unwrap();
        assert!(ba.file_name().unwrap().to_str().unwrap().starts_with("ColonyA."));

        let backups_all = list_save_backups(&dir, None);
        assert_eq!(backups_all.len(), 3, "2 from ColonyB + 1 from ColonyA");

        // Written last, but deleted in the game since.
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(dir.join("__Trash__#§#Default__Gone.rws"), "gone").unwrap();
        assert_eq!(backup_latest_save(&dir, 2).unwrap(), None);

        // "ColonyB.2" starts like "ColonyB.": its backups are its own, never rotated away
        // with ColonyB's.
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(dir.join("ColonyB.2.rws"), "data_b2").unwrap();
        backup_latest_save(&dir, 2).unwrap().unwrap();
        assert_eq!(list_save_backups(&dir, Some("ColonyB.2")).len(), 1);
        assert_eq!(
            list_save_backups(&dir, Some("ColonyB")).len(),
            2,
            "ColonyB.2's backup isn't counted as ColonyB's"
        );

        // All of them by time, whatever the saves are called; other files are left out.
        std::fs::write(save_backups_dir(&dir).join("mine.rws"), "x").unwrap();
        let all = backups_by_time(&dir);
        assert_eq!(all.len(), 4);
        assert!(all.windows(2).all(|w| w[0].saved_at >= w[1].saved_at));
        assert!(all.iter().any(|b| b.save == "ColonyB.2" && b.size == 7));

        // A copy comes back next to the save it was made of, and next to itself.
        std::fs::write(&save_b, "played on").unwrap();
        for expected in ["ColonyB (backup)", "ColonyB (backup) 2"] {
            let name = restore_save_backup(&b3, &dir, "ColonyB (backup)").unwrap();
            assert_eq!(name, expected);
            let restored = std::fs::read_to_string(dir.join(format!("{name}.rws"))).unwrap();
            assert_eq!(restored, "data_b2");
        }
        assert_eq!(std::fs::read_to_string(&save_b).unwrap(), "played on");
        assert!(restore_save_backup(&dir.join("gone.rws"), &dir, "Gone").is_err());
        assert!(!dir.join("Gone.rws").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reads the user's real saves (run by hand: `cargo test live_saves -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_saves() {
        let dir = PathBuf::from(std::env::var("USERPROFILE").unwrap())
            .join(r"AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Saves");
        let started = std::time::Instant::now();
        let saves = list_saves(&dir);
        for s in &saves {
            println!(
                "{} | {:?} | {} mods | {} MB",
                s.name,
                s.game_version,
                s.ids.len(),
                s.size / 1_048_576
            );
        }
        println!("{} saves in {:?}", saves.len(), started.elapsed());
        assert!(!saves.is_empty());
    }
}
