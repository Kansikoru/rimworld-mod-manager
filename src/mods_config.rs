use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::reader::Reader;
use quick_xml::writer::Writer;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::i18n::tr;

/// The game's own data folder (`...\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios` on
/// Windows), where it keeps Config and Saves unless started with `-savedatafolder`.
pub fn default_save_data_dir() -> Option<PathBuf> {
    crate::platform::game_data_dir()
}

/// The `-savedatafolder` the game must get so it reads `config` (`<folder>\Config\ModsConfig.xml`):
/// `None` when that is the game's own default folder, or the file isn't in a `Config` folder.
pub fn save_data_folder_for(config: &Path, default_dir: Option<&Path>) -> Option<PathBuf> {
    let config_dir = config.parent()?;
    if !config_dir.file_name()?.to_string_lossy().eq_ignore_ascii_case("config") {
        return None;
    }
    let data_dir = config_dir.parent()?;
    let same = |a: &Path, b: &Path| {
        let key = crate::platform::path_key;
        key(a) == key(b)
    };
    match default_dir {
        Some(default) if same(data_dir, default) => None,
        _ => Some(data_dir.to_path_buf()),
    }
}

/// `Config/ModsConfig.xml` in the game's data folder, the first one that exists.
pub fn get_default_mods_config_path() -> Option<PathBuf> {
    crate::platform::game_data_dirs()
        .into_iter()
        .map(|dir| dir.join("Config").join("ModsConfig.xml"))
        .find(|p| p.exists())
}

/// The active mods of a ModsConfig.xml. An error when nobody can tell which those are: the file
/// can't be read, is cut off (the game is just writing it) or is something else. Not an empty
/// list, which would stand for "every mod is off".
pub fn read_active_mods(config_path: &Path) -> Result<Vec<String>, String> {
    let content = std::fs::read_to_string(config_path).map_err(|e| unreadable(&e))?;
    if !is_whole_config(&content) {
        return Err(damaged());
    }
    Ok(parse_active_mods(&content))
}

/// The active mods of any list that has `activeMods` (a backup, a list of the game): whatever can
/// be read of it.
pub fn load_active_mods(config_path: &Path) -> Vec<String> {
    std::fs::read_to_string(config_path)
        .map(|content| parse_active_mods(&content))
        .unwrap_or_default()
}

fn unreadable(e: &std::io::Error) -> String {
    tr!(
        "Ошибка чтения ModsConfig.xml: {}",
        "Could not read ModsConfig.xml: {}",
        "无法读取 ModsConfig.xml：{}",
        e
    )
}

fn damaged() -> String {
    tr!(
        "ModsConfig.xml пуст или повреждён (нет блока ModsConfigData)",
        "ModsConfig.xml is empty or damaged (missing ModsConfigData)",
        "ModsConfig.xml 为空或已损坏（缺少 ModsConfigData）"
    )
    .to_string()
}

/// One finished `ModsConfigData` and nothing around it. The reader itself takes a file that is
/// cut off between two tags for a finished one.
fn is_whole_config(content: &str) -> bool {
    let mut reader = Reader::from_str(content);
    let mut depth = 0usize;
    let mut roots = 0usize;
    let is_root = |name: &[u8]| name.eq_ignore_ascii_case(b"modsconfigdata");
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if depth == 0 {
                    roots += 1;
                    if !is_root(e.name().as_ref()) {
                        return false;
                    }
                }
                depth += 1;
            }
            Ok(Event::Empty(e)) => {
                if depth == 0 {
                    roots += 1;
                    if !is_root(e.name().as_ref()) {
                        return false;
                    }
                }
            }
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) => return depth == 0 && roots == 1,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
}

fn parse_active_mods(content: &str) -> Vec<String> {
    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(true);

    let mut active_mods = Vec::new();
    let mut in_active_mods = false;
    let mut current_tag = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag.eq_ignore_ascii_case("activemods") {
                    in_active_mods = true;
                }
                current_tag = tag;
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag.eq_ignore_ascii_case("activemods") {
                    in_active_mods = false;
                }
                current_tag.clear();
            }
            Ok(Event::Text(ref e)) => {
                if in_active_mods && current_tag.eq_ignore_ascii_case("li") {
                    let text = e.unescape().unwrap_or_default().trim().to_string();
                    // RimWorld treats IDs case-insensitively: drop repeated entries.
                    if !text.is_empty() && !active_mods.iter().any(|m: &String| m.eq_ignore_ascii_case(&text)) {
                        active_mods.push(text);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    active_mods
}

/// Where to make ModsConfig.xml for a game that was never started (it writes the file on
/// its first start): `Config/ModsConfig.xml` in the game's data folder, when that folder is
/// there (Steam Cloud makes it with the saves). `None` when there is no such folder either.
pub fn config_path_to_create() -> Option<PathBuf> {
    crate::game_install::user_data_dir().map(|dir| dir.join("Config").join("ModsConfig.xml"))
}

/// The DLCs in the order they came out (`ModsConfig.ExpansionsInReleaseOrder`).
const EXPANSIONS_IN_RELEASE_ORDER: [&str; 5] = [
    "ludeon.rimworld.royalty",
    "ludeon.rimworld.ideology",
    "ludeon.rimworld.biotech",
    "ludeon.rimworld.anomaly",
    "ludeon.rimworld.odyssey",
];

/// Makes a ModsConfig.xml the way the game writes it, with no mods yet; saving the order
/// then fills it in as usual. `game_version` is the game's Version.txt line. `dlcs`: the
/// installed DLCs. They go into `knownExpansions`: a DLC the game doesn't know it takes for
/// new and turns on at its start, one the player left off here too.
pub fn create_config(path: &Path, game_version: Option<&str>, dlcs: &[String]) -> Result<(), String> {
    let failed = |e: std::io::Error| {
        tr!(
            "Не удалось создать {}: {}",
            "Could not create {}: {}",
            "无法创建 {}：{}",
            path.display(),
            e
        )
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let version = game_version
        .unwrap_or("")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut known: Vec<String> = dlcs
        .iter()
        .map(|id| id.trim().to_lowercase())
        .filter(|id| id.starts_with("ludeon.rimworld."))
        .collect();
    known.sort_by_key(|id| {
        EXPANSIONS_IN_RELEASE_ORDER
            .iter()
            .position(|e| e == id)
            .unwrap_or(usize::MAX)
    });
    known.dedup();
    let known: String = known.iter().map(|id| format!("    <li>{id}</li>\n")).collect();
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n  <version>{version}</version>\n  <activeMods>\n  </activeMods>\n  <knownExpansions>\n{known}  </knownExpansions>\n</ModsConfigData>\n"
    );
    crate::fs_util::write_atomic(path, text).map_err(failed)
}

/// `game_version`: the installed game's Version.txt line (see `write_active_mods`).
pub fn save_active_mods(config_path: &Path, active_mods: &[String], game_version: Option<&str>) -> Result<(), String> {
    save_active_mods_with_backup(config_path, active_mods, game_version, &backups_dir())
}

/// Folder with copies of ModsConfig.xml made before each save.
pub fn backups_dir() -> PathBuf {
    crate::game_install::manager_data_dir().join("backups")
}

/// A copy of ModsConfig.xml made right before the manager saved a new order.
#[derive(Debug, Clone)]
pub struct ConfigBackup {
    pub path: PathBuf,
    /// Unix time of the save that replaced this list (from the file name).
    pub saved_at: u64,
    pub mods: Vec<String>,
}

/// Backups in `dir`, newest first.
pub fn list_backups(dir: &Path) -> Vec<ConfigBackup> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut list: Vec<ConfigBackup> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let saved_at = backup_time(path.file_name()?.to_str()?)?;
            Some(ConfigBackup {
                mods: load_active_mods(&path),
                path,
                saved_at,
            })
        })
        .collect();
    // Zero-padded names: sorting by name is sorting by time.
    list.sort_by(|a, b| b.path.cmp(&a.path));
    list
}

/// "ModsConfig.00000000001761480000-000.xml" -> 1761480000
fn backup_time(file_name: &str) -> Option<u64> {
    let rest = file_name.strip_prefix("ModsConfig.")?.strip_suffix(".xml")?;
    rest.split('-').next()?.parse().ok()
}

/// What changes when `current` is replaced by `other`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ListDiff {
    /// Mods in `other` that `current` doesn't have.
    pub added: usize,
    /// Mods in `current` that `other` doesn't have.
    pub removed: usize,
    /// The mods both lists have are in a different order.
    pub reordered: bool,
}

impl ListDiff {
    pub fn is_same(&self) -> bool {
        self.added == 0 && self.removed == 0 && !self.reordered
    }
}

pub fn diff_lists(current: &[String], other: &[String]) -> ListDiff {
    let cur: Vec<String> = current.iter().map(|s| s.to_lowercase()).collect();
    let oth: Vec<String> = other.iter().map(|s| s.to_lowercase()).collect();
    let cur_set: std::collections::HashSet<&String> = cur.iter().collect();
    let oth_set: std::collections::HashSet<&String> = oth.iter().collect();
    let common_cur: Vec<&String> = cur.iter().filter(|id| oth_set.contains(id)).collect();
    let common_oth: Vec<&String> = oth.iter().filter(|id| cur_set.contains(id)).collect();
    ListDiff {
        added: oth.iter().filter(|id| !cur_set.contains(id)).count(),
        removed: cur.iter().filter(|id| !oth_set.contains(id)).count(),
        reordered: common_cur != common_oth,
    }
}

/// Writes the active list. IDs are written in lower case, the way RimWorld itself writes
/// them: RimWorld 1.7 compares them case-sensitively, and a mixed-case ID ("Nals.FacialAnimation")
/// shows the mod in both the enabled and the disabled list in the game.
pub fn save_active_mods_with_backup(
    config_path: &Path,
    active_mods: &[String],
    game_version: Option<&str>,
    backup_dir: &Path,
) -> Result<(), String> {
    if !config_path.exists() {
        return Err(tr!(
            "Файл не найден: {}",
            "File not found: {}",
            "找不到文件：{}",
            config_path.display()
        ));
    }
    require_core(active_mods)?;

    backup_config(config_path, backup_dir, MAX_CONFIG_BACKUPS).map_err(|e| {
        tr!(
            "Не удалось сделать копию ModsConfig.xml в {}: {}",
            "Could not back up ModsConfig.xml to {}: {}",
            "无法将 ModsConfig.xml 备份到 {}：{}",
            backup_dir.display(),
            e
        )
    })?;
    write_active_mods(config_path, active_mods, game_version)
}

/// The game doesn't run without Core. A list without it is one that wasn't read (or a mistake),
/// and it would take the place of the real one.
pub(crate) fn require_core(active_mods: &[String]) -> Result<(), String> {
    if active_mods
        .iter()
        .any(|m| m.trim().eq_ignore_ascii_case("ludeon.rimworld"))
    {
        return Ok(());
    }
    Err(tr!(
        "в списке включённых модов нет Core, без него игра не запустится",
        "the list of enabled mods has no Core, and the game can't start without it",
        "启用的模组列表中没有 Core，缺少它游戏无法启动"
    )
    .to_string())
}

fn write_active_mods_block(writer: &mut Writer<Cursor<Vec<u8>>>, active_mods: &[String]) -> Result<(), String> {
    writer
        .write_event(Event::Start(BytesStart::new("activeMods")))
        .map_err(|e| e.to_string())?;
    for m in active_mods {
        writer
            .write_event(Event::Start(BytesStart::new("li")))
            .map_err(|e| e.to_string())?;
        writer
            .write_event(Event::Text(BytesText::new(m)))
            .map_err(|e| e.to_string())?;
        writer
            .write_event(Event::End(BytesEnd::new("li")))
            .map_err(|e| e.to_string())?;
    }
    writer
        .write_event(Event::End(BytesEnd::new("activeMods")))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The version a ModsConfig.xml is marked with: the game's own way of writing it, "1.7.5031
/// rev1344" (Version.txt has the same line). `None` for what is no game version.
fn config_version(game_version: Option<&str>) -> Option<&str> {
    let line = game_version?.trim();
    crate::game_install::major_minor(line).map(|_| line)
}

/// Writes the active list without a backup copy. For the broken-mod search: one backup
/// is made when it starts, so its many test launches don't push real backups out.
///
/// `game_version`: the installed game's Version.txt line. The file is marked with it, as the
/// game marks it when it saves: a game of another version (1.7 after 1.6) resets a list whose
/// version is not its own to Core and the DLCs, the order made here for it included.
pub fn write_active_mods(config_path: &Path, active_mods: &[String], game_version: Option<&str>) -> Result<(), String> {
    let version = config_version(game_version);
    if !config_path.exists() {
        return Err(tr!(
            "Файл не найден: {}",
            "File not found: {}",
            "找不到文件：{}",
            config_path.display()
        ));
    }

    let mut unique: Vec<String> = Vec::with_capacity(active_mods.len());
    for m in active_mods {
        let id = m.trim().to_lowercase();
        if !id.is_empty() && !unique.contains(&id) {
            unique.push(id);
        }
    }
    let active_mods: &[String] = &unique;
    require_core(active_mods)?;

    let content = std::fs::read_to_string(config_path).map_err(|e| unreadable(&e))?;

    let mut reader = Reader::from_str(&content);
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let mut buf = Vec::new();

    let mut in_active_mods = false;
    let mut found_active_mods = false;
    // Inside the root's `version`, whose text is replaced.
    let mut in_version = false;
    // Open tags: the reader itself takes a file that is cut off for a finished one. The list
    // is only the `activeMods` right inside the root, and the root is one `ModsConfigData`.
    let mut depth = 0usize;
    let mut root_seen = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                depth += 1;
                if depth == 1 {
                    if root_seen || !tag.eq_ignore_ascii_case("modsconfigdata") {
                        return Err(damaged());
                    }
                    root_seen = true;
                }
                if depth == 2 && tag.eq_ignore_ascii_case("activemods") {
                    in_active_mods = true;
                    if !found_active_mods {
                        found_active_mods = true;
                        write_active_mods_block(&mut writer, active_mods)?;
                    }
                } else if let Some(version) = version.filter(|_| depth == 2 && tag.eq_ignore_ascii_case("version")) {
                    in_version = true;
                    writer.write_event(Event::Start(e.clone())).map_err(|e| e.to_string())?;
                    writer
                        .write_event(Event::Text(BytesText::new(version)))
                        .map_err(|e| e.to_string())?;
                } else if !in_active_mods {
                    writer.write_event(Event::Start(e.clone())).map_err(|e| e.to_string())?;
                }
            }
            Ok(Event::End(ref e)) => {
                if depth == 2 && in_version {
                    in_version = false;
                    writer.write_event(Event::End(e.clone())).map_err(|e| e.to_string())?;
                } else if depth == 2 && in_active_mods {
                    in_active_mods = false;
                } else if !in_active_mods {
                    if depth == 1 && !found_active_mods {
                        found_active_mods = true;
                        write_active_mods_block(&mut writer, active_mods)?;
                    }
                    writer.write_event(Event::End(e.clone())).map_err(|e| e.to_string())?;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Empty(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if depth == 1 && tag.eq_ignore_ascii_case("activemods") {
                    if !found_active_mods {
                        found_active_mods = true;
                        write_active_mods_block(&mut writer, active_mods)?;
                    }
                } else if let Some(version) = version.filter(|_| depth == 1 && tag.eq_ignore_ascii_case("version")) {
                    // `<version/>`
                    writer
                        .write_event(Event::Start(BytesStart::new(tag.as_str())))
                        .map_err(|e| e.to_string())?;
                    writer
                        .write_event(Event::Text(BytesText::new(version)))
                        .map_err(|e| e.to_string())?;
                    writer
                        .write_event(Event::End(BytesEnd::new(tag.as_str())))
                        .map_err(|e| e.to_string())?;
                } else if depth == 0 {
                    if root_seen || !tag.eq_ignore_ascii_case("modsconfigdata") {
                        return Err(damaged());
                    }
                    root_seen = true;
                    found_active_mods = true;
                    writer.write_event(Event::Start(e.clone())).map_err(|e| e.to_string())?;
                    write_active_mods_block(&mut writer, active_mods)?;
                    writer
                        .write_event(Event::End(BytesEnd::new(tag.as_str())))
                        .map_err(|e| e.to_string())?;
                } else if !in_active_mods {
                    writer.write_event(Event::Empty(e.clone())).map_err(|e| e.to_string())?;
                }
            }
            Ok(Event::Eof) => break,
            Ok(event) => {
                // The old version's text (or comments in it) goes with it.
                if !in_active_mods && !in_version {
                    writer.write_event(event).map_err(|e| e.to_string())?;
                }
            }
            Err(e) => return Err(tr!("Ошибка в XML: {}", "XML error: {}", "XML 错误：{}", e)),
        }
        buf.clear();
    }

    if !found_active_mods || depth != 0 {
        return Err(damaged());
    }

    let result_bytes = writer.into_inner().into_inner();
    crate::fs_util::write_atomic(config_path, result_bytes).map_err(|e| {
        tr!(
            "Ошибка записи ModsConfig.xml: {}",
            "Could not write ModsConfig.xml: {}",
            "无法写入 ModsConfig.xml：{}",
            e
        )
    })?;

    Ok(())
}

/// Copies are a few KB each, so a long history costs nothing.
const MAX_CONFIG_BACKUPS: usize = 30;

/// Copies ModsConfig.xml to `<backup_dir>/ModsConfig.<unix time>-<n>.xml` and keeps the newest
/// `keep` copies.
pub fn backup_config(config_path: &Path, backup_dir: &Path, keep: usize) -> std::io::Result<PathBuf> {
    use std::io::Write;

    std::fs::create_dir_all(backup_dir)?;
    let contents = std::fs::read(config_path)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Zero-padded names sort chronologically. A name is taken by creating its file
    // (`create_new`), not by checking that it is free first: two saves in the same second
    // (two managers, or the tests running side by side) would both see the same name free
    // and copy into one file, and on Windows the second copy then fails.
    let mut n = 0u32;
    let (target, mut file) = loop {
        let target = backup_dir.join(format!("ModsConfig.{secs:020}-{n:03}.xml"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(file) => break (target, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    if let Err(e) = file.write_all(&contents) {
        drop(file);
        let _ = std::fs::remove_file(&target);
        return Err(e);
    }
    drop(file);

    let mut backups: Vec<PathBuf> = std::fs::read_dir(backup_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("ModsConfig.") && n.ends_with(".xml"))
                .unwrap_or(false)
        })
        .collect();
    backups.sort();
    if backups.len() > keep {
        for old in &backups[..backups.len() - keep] {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<ModsConfigData>
  <version>1.7.4985 rev1269</version>
  <activeMods>
    <li>brrainz.harmony</li>
    <li>ludeon.rimworld</li>
    <li>Brrainz.Harmony</li>
    <li>someone.notinstalled</li>
  </activeMods>
  <knownExpansions>
    <li>ludeon.rimworld.royalty</li>
  </knownExpansions>
</ModsConfigData>
"#;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_cfg_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Saved for another version than the one installed (the game was switched from 1.6 to
    /// 1.7): the game would reset the list on its start. Marked as the game marks it.
    #[test]
    fn the_list_is_marked_with_the_installed_games_version() {
        let dir = temp_dir("version");
        let cfg = dir.join("ModsConfig.xml");
        let mods = vec!["brrainz.harmony".to_string(), "ludeon.rimworld".to_string()];
        let old = SAMPLE.replace("1.7.4985 rev1269", "1.6.4871 rev591");
        std::fs::write(&cfg, &old).unwrap();
        write_active_mods(&cfg, &mods, Some(" 1.7.5031 rev1344\n")).unwrap();
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("<version>1.7.5031 rev1344</version>"), "{text}");
        assert!(!text.contains("1.6.4871"));
        assert_eq!(load_active_mods(&cfg), mods);
        assert!(
            text.contains("<knownExpansions>\n    <li>ludeon.rimworld.royalty</li>"),
            "{text}"
        );

        // Nothing is known of the game: the file keeps its own.
        for unknown in [None, Some(""), Some("not a version")] {
            std::fs::write(&cfg, &old).unwrap();
            write_active_mods(&cfg, &mods, unknown).unwrap();
            assert!(std::fs::read_to_string(&cfg)
                .unwrap()
                .contains("<version>1.6.4871 rev591</version>"));
        }
        // An empty one, one with a comment, none at all (then the game resets nothing either).
        for (before, after) in [
            ("<version/>", "<version>1.7.5031 rev1344</version>"),
            ("<version></version>", "<version>1.7.5031 rev1344</version>"),
            (
                "<version>1.6<!-- x --></version>",
                "<version>1.7.5031 rev1344</version>",
            ),
            ("", ""),
        ] {
            let text = format!("<ModsConfigData>{before}<activeMods><li>a.b</li></activeMods></ModsConfigData>");
            std::fs::write(&cfg, text).unwrap();
            write_active_mods(&cfg, &mods, Some("1.7.5031 rev1344")).unwrap();
            let text = std::fs::read_to_string(&cfg).unwrap();
            assert!(
                text.contains(after) && text.matches("version").count() == after.matches("version").count(),
                "{text}"
            );
            assert_eq!(load_active_mods(&cfg), mods, "{before}");
        }
        // Only the root's own: a mod's ID or another tag named so is left alone.
        let text = "<ModsConfigData><version>1.6</version><knownExpansions><li><version>x</version></li></knownExpansions><activeMods/></ModsConfigData>";
        std::fs::write(&cfg, text).unwrap();
        save_active_mods_with_backup(&cfg, &mods, Some("1.7.5031 rev1344"), &dir.join("backups")).unwrap();
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(
            text.contains("<version>1.7.5031 rev1344</version><knownExpansions><li><version>x</version>"),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_made_config_takes_the_order() {
        let dir = std::env::temp_dir().join(format!("rwmm_new_config_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = dir.join("Config").join("ModsConfig.xml");
        let dlcs = ["Ludeon.RimWorld.Biotech", "ludeon.rimworld.royalty", "some.mod"].map(String::from);
        create_config(&config, Some("1.7.5021 rev1365"), &dlcs).unwrap();
        // The installed DLCs, in their order: the game turns on none the player left off.
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(
            text.contains("<knownExpansions>\n    <li>ludeon.rimworld.royalty</li>\n    <li>ludeon.rimworld.biotech</li>\n  </knownExpansions>"),
            "{text}"
        );
        assert!(load_active_mods(&config).is_empty());
        let mods = vec!["brrainz.harmony".to_string(), "ludeon.rimworld".to_string()];
        write_active_mods(&config, &mods, None).unwrap();
        assert_eq!(load_active_mods(&config), mods);
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("<version>1.7.5021 rev1365</version>") && text.contains("<knownExpansions>"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_dedupes_case_insensitively() {
        let dir = temp_dir("load");
        let cfg = dir.join("ModsConfig.xml");
        std::fs::write(&cfg, SAMPLE).unwrap();
        assert_eq!(
            load_active_mods(&cfg),
            vec!["brrainz.harmony", "ludeon.rimworld", "someone.notinstalled"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_roundtrip_keeps_other_sections() {
        let dir = temp_dir("save");
        let cfg = dir.join("ModsConfig.xml");
        std::fs::write(&cfg, SAMPLE).unwrap();
        let mods: Vec<String> = [
            "ludeon.rimworld",
            "brrainz.harmony",
            "BRRAINZ.HARMONY",
            "Nals.FacialAnimation",
            "someone.notinstalled",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        // Backups go to the test folder, never to the user's real backups.
        let backups = dir.join("backups");
        save_active_mods_with_backup(&cfg, &mods, None, &backups).unwrap();

        assert_eq!(
            load_active_mods(&cfg),
            vec![
                "ludeon.rimworld",
                "brrainz.harmony",
                "nals.facialanimation",
                "someone.notinstalled"
            ],
            "written in lower case, like the game does"
        );
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("<knownExpansions>") && text.contains("1.7.4985 rev1269"));
        assert!(!cfg.with_extension("xml.tmp").exists());
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1);

        // Without a backup: the list changes, the backups stay as they were.
        write_active_mods(&cfg, &["ludeon.rimworld".to_string()], None).unwrap();
        assert_eq!(load_active_mods(&cfg), vec!["ludeon.rimworld"]);
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_cannot_be_read_is_no_empty_list() {
        let dir = temp_dir("read");
        let cfg = dir.join("ModsConfig.xml");
        assert!(read_active_mods(&cfg).is_err(), "no file");
        assert!(read_active_mods(&dir).is_err(), "a folder");
        // Not UTF-8: a file of another program, or zeros after a power cut.
        for bytes in [&b"<ModsConfigData>\xff\xfe</ModsConfigData>"[..], &[0u8; 64][..]] {
            std::fs::write(&cfg, bytes).unwrap();
            assert!(read_active_mods(&cfg).is_err());
        }
        // Really empty: the one the manager makes for a game that was never started.
        std::fs::remove_file(&cfg).unwrap();
        create_config(&cfg, None, &[]).unwrap();
        assert_eq!(read_active_mods(&cfg), Ok(Vec::new()));
        std::fs::write(&cfg, format!("\u{feff}{SAMPLE}")).unwrap();
        assert_eq!(
            read_active_mods(&cfg).unwrap(),
            ["brrainz.harmony", "ludeon.rimworld", "someone.notinstalled"],
            "with a byte order mark"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_without_core_is_not_written() {
        let dir = temp_dir("no_core");
        let cfg = dir.join("ModsConfig.xml");
        let backups = dir.join("backups");
        std::fs::write(&cfg, SAMPLE).unwrap();
        for list in [vec![], vec!["brrainz.harmony".to_string()]] {
            assert!(write_active_mods(&cfg, &list, None).is_err());
            assert!(save_active_mods_with_backup(&cfg, &list, None, &backups).is_err());
        }
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), SAMPLE);
        assert!(!backups.exists(), "a refused list pushes no real backup out");
        write_active_mods(&cfg, &["Ludeon.RimWorld".to_string()], None).unwrap();
        assert_eq!(read_active_mods(&cfg).unwrap(), ["ludeon.rimworld"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backups_are_rotated() {
        let dir = temp_dir("backup");
        let cfg = dir.join("ModsConfig.xml");
        std::fs::write(&cfg, SAMPLE).unwrap();
        let bdir = dir.join("backups");
        for _ in 0..5 {
            backup_config(&cfg, &bdir, 3).unwrap();
        }
        assert_eq!(std::fs::read_dir(&bdir).unwrap().count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saves at the same moment (two managers, or the tests running side by side) each get
    /// their own copy: none fails because another one took the same name first.
    #[test]
    fn backups_made_at_the_same_moment_never_collide() {
        let dir = temp_dir("backup_race");
        let cfg = dir.join("ModsConfig.xml");
        std::fs::write(&cfg, SAMPLE).unwrap();
        let bdir = dir.join("backups");
        let start = std::sync::Barrier::new(12);
        let made: Vec<PathBuf> = std::thread::scope(|s| {
            let workers: Vec<_> = (0..12)
                .map(|_| {
                    s.spawn(|| {
                        start.wait();
                        (0..10)
                            .map(|_| backup_config(&cfg, &bdir, 1000).expect("every backup is made"))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
        });
        let unique: std::collections::HashSet<_> = made.iter().collect();
        assert_eq!(unique.len(), made.len(), "two saves got the same backup");
        for path in &made {
            assert_eq!(std::fs::read_to_string(path).unwrap(), SAMPLE);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backups_are_listed_newest_first() {
        let dir = temp_dir("list");
        let one = "<ModsConfigData><activeMods><li>a.one</li></activeMods></ModsConfigData>";
        let two = "<ModsConfigData><activeMods><li>a.one</li><li>a.two</li></activeMods></ModsConfigData>";
        std::fs::write(dir.join("ModsConfig.00000000001700000000-000.xml"), one).unwrap();
        std::fs::write(dir.join("ModsConfig.00000000001800000000-000.xml"), two).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a backup").unwrap();

        let list = list_backups(&dir);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].saved_at, 1_800_000_000);
        assert_eq!(list[0].mods, ["a.one", "a.two"]);
        assert_eq!(list[1].saved_at, 1_700_000_000);
        assert!(list_backups(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_data_folder_only_when_config_is_elsewhere_on_linux() {
        let default = Path::new("/home/u/.config/unity3d/Ludeon Studios/RimWorld by Ludeon Studios");
        let own = default.join("Config").join("ModsConfig.xml");
        assert_eq!(save_data_folder_for(&own, Some(default)), None);
        let portable = Path::new("/games/RimWorld/SaveData/Config/ModsConfig.xml");
        assert_eq!(
            save_data_folder_for(portable, Some(default)),
            Some(PathBuf::from("/games/RimWorld/SaveData"))
        );
        assert_eq!(
            save_data_folder_for(Path::new("/tmp/ModsConfig.xml"), Some(default)),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn save_data_folder_only_when_config_is_elsewhere() {
        let default = Path::new(r"C:\Users\u\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios");
        // The game's own folder (any case, trailing slash): nothing to add.
        let own = default.join("Config").join("ModsConfig.xml");
        assert_eq!(save_data_folder_for(&own, Some(default)), None);
        let upper = PathBuf::from(
            r"C:\USERS\U\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Config\ModsConfig.xml",
        );
        assert_eq!(save_data_folder_for(&upper, Some(default)), None);

        // Config inside the game folder (a game without Steam): the game must be told.
        let portable = Path::new(r"E:\MyG\RimWorld.v1.7.4984\SaveData\Config\ModsConfig.xml");
        assert_eq!(
            save_data_folder_for(portable, Some(default)),
            Some(PathBuf::from(r"E:\MyG\RimWorld.v1.7.4984\SaveData"))
        );

        // A loose ModsConfig.xml that isn't in a Config folder: no guessing.
        assert_eq!(
            save_data_folder_for(Path::new(r"D:\ModsConfig.xml"), Some(default)),
            None
        );
    }

    #[test]
    fn diff_counts_added_removed_and_order() {
        let v = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let current = v(&["core", "a", "b", "c"]);
        assert!(
            diff_lists(&current, &v(&["Core", "A", "B", "C"])).is_same(),
            "case doesn't matter"
        );
        assert_eq!(
            diff_lists(&current, &v(&["core", "a", "b", "d", "e"])),
            ListDiff {
                added: 2,
                removed: 1,
                reordered: false
            }
        );
        assert_eq!(
            diff_lists(&current, &v(&["core", "b", "a", "c"])),
            ListDiff {
                added: 0,
                removed: 0,
                reordered: true
            }
        );
    }

    #[test]
    fn write_active_mods_rejects_empty_or_truncated_and_expands_empty_root() {
        let dir = temp_dir("empty_cfg");
        let cfg = dir.join("ModsConfig.xml");
        let mods = vec!["ludeon.rimworld".to_string(), "brrainz.harmony".to_string()];

        // 0-byte file must return Err instead of silently succeeding with an empty file.
        std::fs::write(&cfg, "").unwrap();
        assert!(write_active_mods(&cfg, &mods, None).is_err());

        // Truncated file with unclosed <activeMods> must return Err and keep original bytes.
        let broken = "<ModsConfigData><activeMods><li>ludeon.rimworld</li>";
        std::fs::write(&cfg, broken).unwrap();
        assert!(write_active_mods(&cfg, &mods, None).is_err());
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), broken);

        // Cut off anywhere, a second root, or the list outside the root: an error, the file stays.
        let full = "<ModsConfigData><activeMods><li>a.b</li></activeMods><knownExpansions><li>x.y</li></knownExpansions></ModsConfigData>";
        let cuts = (0..full.len()).map(|n| full[..n].to_string());
        let wrong = [
            "<activeMods></activeMods>".to_string(),
            "<activeMods/>".to_string(),
            "<other><ModsConfigData/></other>".to_string(),
            format!("{full}{full}"),
            format!("{full}<ModsConfigData/>"),
        ];
        for text in cuts.chain(wrong) {
            std::fs::write(&cfg, &text).unwrap();
            assert!(read_active_mods(&cfg).is_err(), "{text}");
            assert!(write_active_mods(&cfg, &mods, None).is_err(), "{text}");
            assert_eq!(std::fs::read_to_string(&cfg).unwrap(), text);
        }
        std::fs::write(&cfg, full).unwrap();
        assert_eq!(read_active_mods(&cfg).unwrap(), ["a.b"]);
        write_active_mods(&cfg, &mods, None).unwrap();
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("<li>x.y</li>") && !text.contains("a.b"));

        // The closing tag is spelled like the opening one.
        std::fs::write(&cfg, "<modsconfigdata/>").unwrap();
        write_active_mods(&cfg, &mods, None).unwrap();
        assert!(std::fs::read_to_string(&cfg).unwrap().ends_with("</modsconfigdata>"));

        // Self-closing <ModsConfigData/> expands cleanly.
        std::fs::write(&cfg, "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData/>").unwrap();
        write_active_mods(&cfg, &mods, None).unwrap();
        assert_eq!(load_active_mods(&cfg), mods);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
