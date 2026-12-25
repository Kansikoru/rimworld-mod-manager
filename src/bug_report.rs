//! A bug report as one zip: the versions, the mod list, the mods' About.xml and the logs, which
//! the form on GitHub would ask for one by one from different folders. The name of the player's
//! account on this computer and Steam IDs are taken out of every file.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::i18n::tr;

/// Of a longer log only the beginning and the end go into the report.
const LOG_START: usize = 1024 * 1024;
const LOG_END: usize = 4 * 1024 * 1024;

/// GitHub takes no bigger file in an issue.
pub const GITHUB_LIMIT: u64 = 25 * 1000 * 1000;

/// What the player may leave out of the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// Versions, folders and the program's settings.
    Program,
    Mods,
    About,
    GameLogs,
    CrashLog,
}

impl Part {
    pub const ALL: [Part; 5] = [Part::Program, Part::Mods, Part::About, Part::GameLogs, Part::CrashLog];

    pub fn title(self) -> &'static str {
        match self {
            Part::Program => tr!(
                "Версии, папки и настройки программы",
                "Versions, folders and the app's settings",
                "版本、文件夹和程序设置"
            ),
            Part::Mods => tr!("Список модов", "The mod list", "模组列表"),
            Part::About => tr!(
                "About.xml включённых модов",
                "About.xml of the enabled mods",
                "已启用模组的 About.xml"
            ),
            Part::GameLogs => tr!(
                "Журналы игры (Player.log)",
                "The game's logs (Player.log)",
                "游戏日志 (Player.log)"
            ),
            Part::CrashLog => tr!("Журнал сбоев программы", "The app's crash log", "程序崩溃日志"),
        }
    }
}

/// A file of the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub part: Part,
    pub name: String,
    pub text: String,
}

/// Where the report is made of.
#[derive(Default)]
pub struct Source {
    /// Ready texts: the versions, the mod list.
    pub texts: Vec<(Part, String, String)>,
    /// Files, and how they are called in the report.
    pub files: Vec<(Part, String, PathBuf)>,
}

/// The text without who the player is: any account's folder in a path, folders called like the
/// account, Steam IDs.
fn anonymous(text: &str, user: &str) -> String {
    static HOME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)([\\/](?:users|home)[\\/]+)[^\\/:*?"<>|\r\n]+"#).unwrap());
    static STEAM_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b7656119\d{10}\b").unwrap());
    let text = HOME.replace_all(text, "${1}Player");
    let mut text = STEAM_ID.replace_all(&text, "7656119XXXXXXXXXX").into_owned();
    if !user.is_empty() {
        let folder = Regex::new(&format!(r"(?i)([\\/]){}([\\/])", regex::escape(user)));
        if let Ok(folder) = folder {
            text = folder.replace_all(&text, "${1}Player${2}").into_owned();
        }
    }
    text
}

/// A log as it is, or its beginning and end if it is very long.
fn shortened(text: String) -> String {
    if text.len() <= LOG_START + LOG_END {
        return text;
    }
    let start = text.floor_char_boundary(LOG_START);
    let end = text.ceil_char_boundary(text.len() - LOG_END);
    let cut = (end - start) / 1024;
    format!("{}\n\n[... {cut} KB cut out ...]\n\n{}", &text[..start], &text[end..])
}

/// Reads everything (background thread). A file that isn't there is left out.
pub fn collect(source: Source) -> Vec<Entry> {
    let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER"));
    let user = user.unwrap_or_default();
    let read = |(part, name, path): (Part, String, PathBuf)| {
        let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
        Some((part, name, text))
    };
    let files = source.files.into_iter().filter_map(read);
    source
        .texts
        .into_iter()
        .chain(files)
        .map(|(part, name, text)| Entry {
            part,
            name,
            text: anonymous(&shortened(text), &user),
        })
        .collect()
}

/// Writes the chosen parts into `target`; returns the size of the zip.
pub fn write(entries: &[Entry], chosen: impl Fn(Part) -> bool, target: &Path) -> Result<u64, String> {
    crate::fs_util::write_zip(target, |add| {
        let chosen = entries.iter().filter(|e| chosen(e.part));
        chosen.into_iter().try_for_each(|e| add(&e.name, e.text.as_bytes()))
    })?;
    std::fs::metadata(target).map(|m| m.len()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_is_named_in_a_report() {
        for (text, expected) in [
            (
                r"Log file:  C:\Users\Ann Lee\AppData\Local",
                r"Log file:  C:\Users\Player\AppData\Local",
            ),
            (
                r#""game": "C:\\Users\\Ann Lee\\Games""#,
                r#""game": "C:\\Users\\Player\\Games""#,
            ),
            (r"C:\Users\ANNLE~1\AppData\Temp", r"C:\Users\Player\AppData\Temp"),
            ("at /home/deck/.steam/x", "at /home/Player/.steam/x"),
            ("/Users/ann/Library", "/Users/Player/Library"),
            (r"D:\Games\ann lee\RimWorld", r"D:\Games\Player\RimWorld"),
            ("user 76561198012345678 in", "user 7656119XXXXXXXXXX in"),
            ("Ann Lee's Mod 3833016652", "Ann Lee's Mod 3833016652"),
            (
                "two lines\nC:\\Users\\Ann\nthird",
                "two lines\nC:\\Users\\Player\nthird",
            ),
        ] {
            assert_eq!(anonymous(text, "Ann Lee"), expected);
        }
        assert_eq!(anonymous(r"D:\a\b", ""), r"D:\a\b");
    }

    #[test]
    fn a_very_long_log_keeps_its_beginning_and_end() {
        let short = "ошибка\n".repeat(10);
        assert_eq!(shortened(short.clone()), short);
        let long = format!("first\n{}last", "ошибка\n".repeat(700_000));
        let cut = shortened(long.clone());
        assert!(cut.starts_with("first\n") && cut.ends_with("last") && cut.contains("KB cut out"));
        assert!(cut.len() < LOG_START + LOG_END + 100 && cut.len() < long.len());
    }

    #[test]
    fn only_the_chosen_parts_are_in_the_zip() {
        let dir = std::env::temp_dir().join(format!("rwmm_bug_report_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Player.log"), r"C:\Users\Ann\log").unwrap();
        let entries = collect(Source {
            texts: vec![(Part::Program, "versions.txt".into(), "2.2.8".into())],
            files: vec![
                (Part::GameLogs, "Player.log".into(), dir.join("Player.log")),
                (Part::CrashLog, "crash_log.txt".into(), dir.join("none")),
            ],
        });
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["versions.txt", "Player.log"]);
        assert_eq!(entries[1].text, r"C:\Users\Player\log");

        let zip = dir.join("report.zip");
        assert!(write(&entries, |part| part != Part::Program, &zip).unwrap() > 0);
        let packed = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
        assert_eq!(packed.file_names().collect::<Vec<_>>(), ["Player.log"]);
        assert!(!zip.with_extension("zip.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
