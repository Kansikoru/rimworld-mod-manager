//! The mod that most likely kept the game from starting: what failed in the log, and whose
//! broken files or code are behind it. A guess, and it is shown as one.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rayon::prelude::*;
use regex::Regex;

use super::{frame_class, is_engine_frame, LogReport, ModMatcher};
use crate::i18n::tr;
use crate::mod_content::{plain_id, ContentCache};
use crate::models::ModInfo;

/// What the game could not do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// Nothing: the mod only has the most errors in the log.
    Nothing,
    Loading,
    NewGame,
    LoadingSave,
    Crash,
}

impl Failed {
    pub fn text(self) -> &'static str {
        match self {
            Self::Loading => tr!(
                "Игра не смогла загрузиться с этими модами",
                "The game could not load with these mods",
                "游戏无法加载这些模组"
            ),
            Self::NewGame => tr!(
                "Игра не смогла создать мир",
                "The game could not create a world",
                "游戏无法创建世界"
            ),
            Self::LoadingSave => tr!(
                "Игра не смогла загрузить сейв",
                "The game could not load the save",
                "游戏无法加载存档"
            ),
            Self::Crash => tr!("Игра вылетела", "The game crashed", "游戏崩溃"),
            Self::Nothing => tr!(
                "Игра запустилась, но больше всего ошибок от одного мода",
                "The game started, but one mod has most of the errors",
                "游戏已启动，但大部分错误来自一个模组"
            ),
        }
    }
}

/// The failure as the log tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub what: Failed,
    pub line: String,
    /// The package ID of the mod whose code was running.
    pub code_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suspect {
    pub package_id: String,
    pub name: String,
    pub failed: Failed,
    /// Why this mod, the strongest first.
    pub reasons: Vec<String>,
}

impl Suspect {
    pub fn text(&self) -> String {
        tr!(
            "Вероятнее всего, дело в моде «{}»",
            "Most likely it is the mod \"{}\"",
            "最可能的原因是模组「{}」",
            self.name
        )
    }
}

/// How long the stack of a failure may be.
const FAILURE_LINES: usize = 60;

/// The last failure in the log that stopped the game from going on.
pub(super) fn failure(lines: &[&str], matcher: &ModMatcher) -> Option<Failure> {
    let (start, loading) = lines.iter().enumerate().rev().find_map(|(i, line)| {
        if line.contains("Caught exception while loading play data") {
            return Some((i, true));
        }
        let long = line.contains("Exception from asynchronous event:") || line.contains("Exception from long event:");
        long.then_some((i, false))
    })?;
    let stack = lines[start..].iter().take(FAILURE_LINES);
    let stack: Vec<&str> = stack.copied().take_while(|line| !line.trim().is_empty()).collect();
    let has = |names: &[&str]| stack.iter().any(|line| names.iter().any(|name| line.contains(name)));
    let what = if loading || has(&["PlayDataLoader"]) {
        Failed::Loading
    } else if has(&["SavedGameLoader", "Game.LoadGame", "Game:LoadGame"]) {
        Failed::LoadingSave
    } else if has(&[
        "Game..ctor",
        "InitNewGame",
        "SetupForQuickTestPlay",
        "WorldGenerator",
        "MapGenerator",
    ]) {
        Failed::NewGame
    } else {
        // Some other long job of the game: nothing says that the game didn't go on.
        return None;
    };
    let frames = stack.iter().filter_map(|line| line.trim_start().strip_prefix("at "));
    let method = |frame: &str| frame.split([' ', '(']).next().unwrap_or_default().to_string();
    let code_of = frames
        .map(method)
        .filter(|frame| !is_engine_frame(frame))
        .find_map(|frame| matcher.find_mod(frame_class(&frame)).map(|m| m.package_id.clone()));
    Some(Failure {
        what,
        line: stack[0].trim().chars().take(300).collect(),
        code_of,
    })
}

/// A broken file or object the log names, the worst kind last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Trouble {
    /// A file with something the game could not read.
    Unread,
    /// It asks for a class that no mod has.
    NoClass,
    /// An object made from one that isn't there, or without its class: the game stumbles over it
    /// later, wherever it goes through all of them.
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Named {
    Def(String),
    File(String),
}

fn troubles(lines: &[&str]) -> Vec<(Trouble, Named)> {
    static NO_PARENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"Could not find parent node named .*?<defName>\s*([^<\s]+)").unwrap());
    static NO_THING_CLASS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"Config error in (\S+): has null thingClass").unwrap());
    static BAD_FILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"Exception loading def from file ([^:]+?\.xml):").unwrap());
    let first = |re: &Regex, line: &str| Some(re.captures(line)?.get(1)?.as_str().to_string());
    let mut out = Vec::new();
    for line in lines {
        if let Some(def) = first(&NO_PARENT, line).or_else(|| first(&NO_THING_CLASS, line)) {
            out.push((Trouble::Broken, Named::Def(def)));
        } else if let Some(file) = first(&BAD_FILE, line) {
            let no_class = line.contains("Could not find type named");
            let kind = if no_class { Trouble::NoClass } else { Trouble::Unread };
            out.push((kind, Named::File(file)));
        }
    }
    out
}

/// Which of `mods` have the named objects and files, as the game loads them.
fn owners<'a>(
    wanted: &HashSet<Named>,
    mods: &[&'a ModInfo],
    active: &HashSet<String>,
    version: Option<&str>,
    cache: &mut ContentCache,
) -> HashMap<Named, Vec<&'a ModInfo>> {
    let mut found: HashMap<Named, Vec<&ModInfo>> = HashMap::new();
    if wanted.iter().any(|w| matches!(w, Named::File(_))) {
        for m in mods {
            let files = crate::mod_content::def_files(m, active, version);
            let names = files.iter().filter_map(|path| path.file_name());
            let names: HashSet<String> = names.map(|name| name.to_string_lossy().to_lowercase()).collect();
            for file in wanted
                .iter()
                .filter(|w| matches!(w, Named::File(f) if names.contains(&f.to_lowercase())))
            {
                found.entry(file.clone()).or_default().push(m);
            }
        }
    }
    if wanted.iter().any(|w| matches!(w, Named::Def(_))) {
        let list: Vec<ModInfo> = mods.iter().map(|m| (*m).clone()).collect();
        let (contents, _) = crate::mod_content::read_mods(&list, active, version, cache);
        for (m, content) in mods.iter().zip(contents) {
            let names: HashSet<&str> = content.defs.iter().map(|d| d.id.name.as_str()).collect();
            for def in wanted
                .iter()
                .filter(|w| matches!(w, Named::Def(d) if names.contains(d.as_str())))
            {
                found.entry(def.clone()).or_default().push(m);
            }
        }
    }
    found
}

/// The one mod of several with a file of that name that it must be: the only one made for
/// another version of the game.
fn the_one<'a>(owners: &[&'a ModInfo], version: Option<&str>) -> Option<&'a ModInfo> {
    let old = |m: &&&ModInfo| crate::version_check::supports_version(m, version) == Some(false);
    match owners {
        [only] => Some(only),
        many => {
            let mut old = many.iter().filter(old);
            old.next().filter(|_| old.next().is_none()).copied()
        }
    }
}

#[derive(Default)]
struct Case {
    code: bool,
    /// How many times, and one of the names.
    troubles: BTreeMap<Trouble, (usize, HashSet<String>)>,
}

impl Case {
    fn total(&self) -> usize {
        self.troubles.values().map(|(n, _)| n).sum()
    }

    /// What weighs more goes first: the code that was running, then the worst kind of trouble.
    fn weight(&self) -> (bool, Option<(Trouble, usize)>, usize) {
        let worst = self.troubles.iter().next_back().map(|(kind, (n, _))| (*kind, *n));
        (self.code, worst, self.total())
    }
}

/// Finds the suspect. `active`: the mods that are on now; the log may be of a run with others, so
/// what none of them has is looked for in the rest of `mods`. `any`: a mod with a lot of errors is
/// told of even when nothing failed.
pub fn find(report: &LogReport, mods: &[ModInfo], active: &[String], any: bool) -> Option<Suspect> {
    // The graphics card or the memory gave up: no mod to name.
    if report.system_issue.is_some() || (report.failure.is_none() && !report.has_hard_crash && !any) {
        return None;
    }
    let version = crate::load_profile::game_version_in_log(&report.raw_content);
    let version = version.as_deref();
    let on = crate::mod_content::plain_ids(active);
    let lines: Vec<&str> = report.raw_content.lines().collect();
    let troubles = troubles(&lines);
    let (now, rest): (Vec<&ModInfo>, Vec<&ModInfo>) = mods
        .iter()
        .filter(|m| !crate::models::is_protected_package_id(&m.package_id) && !is_dlc(m))
        .partition(|m| on.contains(&plain_id(&m.package_id)));

    let mut cache = ContentCache::load(&crate::mod_content::cache_path());
    let mut wanted: HashSet<Named> = troubles.iter().map(|(_, named)| named.clone()).collect();
    let mut found = owners(&wanted, &now, &on, version, &mut cache);
    wanted.retain(|named| !found.contains_key(named));
    if !wanted.is_empty() && report.failure.is_some() {
        found.extend(owners(&wanted, &rest, &on, version, &mut cache));
    }

    let mut cases: HashMap<String, Case> = HashMap::new();
    let crashed = report
        .culprits
        .iter()
        .find(|c| c.severity == super::ErrorSeverity::HardCrash);
    let code_of = report.failure.as_ref().and_then(|f| f.code_of.clone());
    if let Some(id) = code_of.or_else(|| crashed.and_then(|c| c.package_id.clone())) {
        cases.entry(id.to_lowercase()).or_default().code = true;
    }
    for (kind, named) in &troubles {
        let Some(m) = found.get(named).and_then(|owners| the_one(owners, version)) else {
            continue;
        };
        let (Named::Def(name) | Named::File(name)) = named;
        let case = cases.entry(m.package_id.to_lowercase()).or_default();
        let (n, names) = case.troubles.entry(*kind).or_default();
        *n += 1;
        names.insert(name.clone());
    }

    let failed = match &report.failure {
        Some(failure) => failure.what,
        None if report.has_hard_crash => Failed::Crash,
        None => Failed::Nothing,
    };
    let best = cases.into_iter().max_by(|(a_id, a), (b_id, b)| match failed {
        Failed::Nothing => a.total().cmp(&b.total()).then_with(|| b_id.cmp(a_id)),
        _ => a.weight().cmp(&b.weight()).then_with(|| b_id.cmp(a_id)),
    });
    let (id, case) = best?;
    // A crash of the engine tells nothing of broken files.
    let enough = match failed {
        Failed::Nothing => case.total() >= 10,
        Failed::Crash => case.code,
        _ => true,
    };
    let m = mods
        .iter()
        .find(|m| m.package_id.eq_ignore_ascii_case(&id))
        .filter(|_| enough)?;
    Some(Suspect {
        package_id: m.package_id.clone(),
        name: m.name.clone(),
        failed,
        reasons: reasons(&case, m, version),
    })
}

/// For the cards about an object that isn't there: which of the active mods asks for it.
pub fn name_who_asks(report: &mut LogReport, mods: &[ModInfo], active: &[String]) {
    let version = crate::load_profile::game_version_in_log(&report.raw_content);
    let version = version.as_deref();
    let on = crate::mod_content::plain_ids(active);
    let missing = |c: &super::CrashCulprit| -> Option<String> {
        let found = super::RE_CROSS_REF.captures(&c.stack_trace_excerpt)?;
        let unnamed = c.package_id.is_none() && c.severity == super::ErrorSeverity::CrossReferenceError;
        unnamed.then(|| found.get(2).map(|name| name.as_str().to_string()))?
    };
    let wanted: Vec<String> = report.culprits.iter().filter_map(missing).collect();
    if wanted.is_empty() {
        return;
    }
    let now: Vec<&ModInfo> = mods
        .iter()
        .filter(|m| on.contains(&plain_id(&m.package_id)) && !is_dlc(m))
        .collect();
    let tags: Vec<String> = wanted.iter().map(|name| format!(">{name}<")).collect();
    let asks: Vec<Vec<bool>> = now
        .par_iter()
        .map(|m| {
            let mut asks = vec![false; tags.len()];
            for path in crate::mod_content::def_files(m, &on, version) {
                let bytes = std::fs::read(path).unwrap_or_default();
                let text = String::from_utf8_lossy(&bytes);
                for (asks, tag) in asks.iter_mut().zip(&tags) {
                    *asks |= text.contains(tag.as_str());
                }
            }
            asks
        })
        .collect();
    // "li" is no object: a list where the game expects the name itself, the way it was written
    // for an older version. Its file is one of those the game could not read.
    let files: HashSet<Named> = troubles(&report.raw_content.lines().collect::<Vec<_>>())
        .into_iter()
        .map(|(_, named)| named)
        .filter(|named| matches!(named, Named::File(_)))
        .collect();
    let of_file = owners(&files, &now, &on, version, &mut ContentCache::default());
    let mut old: Vec<&ModInfo> = of_file.values().filter_map(|owners| the_one(owners, version)).collect();
    old.sort_by(|a, b| a.package_id.cmp(&b.package_id));
    old.dedup_by(|a, b| a.package_id == b.package_id);

    for culprit in &mut report.culprits {
        let Some(name) = missing(culprit) else { continue };
        let mut who: Vec<&ModInfo> = Vec::new();
        if name == "li" {
            who.clone_from(&old);
            culprit.explanation = tr!(
                "Список записан так, как его понимала старая версия игры: вместо названия она прочитала тег `li`.",
                "The list is written the way an older version of the game read it: the tag `li` was taken for a name.",
                "该列表采用旧版游戏的写法：标签 `li` 被当成了名称。"
            )
            .to_string();
        } else if let Some(i) = wanted.iter().position(|w| *w == name) {
            who.extend(now.iter().zip(&asks).filter(|(_, asks)| asks[i]).map(|(m, _)| *m));
        }
        if let [only] = who[..] {
            culprit.package_id = Some(only.package_id.clone());
            culprit.mod_dir = Some(only.dir_path.clone());
        }
        if !who.is_empty() {
            let mut names: Vec<String> = who.iter().take(3).map(|m| format!("`{}`", m.name)).collect();
            if who.len() > 3 {
                names.push(format!("+{}", who.len() - 3));
            }
            culprit.explanation.push(' ');
            culprit.explanation.push_str(&tr!(
                "Скорее всего, это из мода {}.",
                "Most likely it is from the mod {}.",
                "很可能来自模组 {}。",
                names.join(", ")
            ));
        }
    }
}

/// Says of each error in the list which mod it is from, when its objects, files or texts tell;
/// after `name_who_asks`.
pub fn name_owners(report: &mut LogReport, mods: &[ModInfo], active: &[String]) {
    static CONFIG_ERROR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Config error in ([^\s:]+):").unwrap());
    let version = crate::load_profile::game_version_in_log(&report.raw_content);
    let version = version.as_deref();
    let on = crate::mod_content::plain_ids(active);
    let now: Vec<&ModInfo> = mods
        .iter()
        .filter(|m| on.contains(&plain_id(&m.package_id)) && !is_dlc(m))
        .collect();
    let named = |text: &str| -> Option<Named> {
        let of_config = CONFIG_ERROR.captures(text).map(|c| Named::Def(c[1].to_string()));
        of_config.or_else(|| Some(troubles(&[text.lines().next()?]).pop()?.1))
    };
    let wanted: HashSet<Named> = report.errors.iter().filter_map(|e| named(&e.text)).collect();
    let mut cache = ContentCache::load(&crate::mod_content::cache_path());
    let found = owners(&wanted, &now, &on, version, &mut cache);
    let cards: Vec<(String, String)> = report
        .culprits
        .iter()
        .filter_map(|c| {
            let m = mods.iter().find(|m| Some(&m.package_id) == c.package_id.as_ref())?;
            Some((c.stack_trace_excerpt.lines().next()?.to_string(), m.name.clone()))
        })
        .collect();
    let game: Vec<&ModInfo> = mods.iter().filter(|m| is_dlc(m)).collect();
    for error in &mut report.errors {
        let first = error.text.lines().next().unwrap_or_default();
        let owner = named(&error.text).and_then(|named| the_one(found.get(&named)?, version));
        let card = || {
            cards
                .iter()
                .find(|(line, _)| line.starts_with(first))
                .map(|(_, name)| name.clone())
        };
        let rule = || rule_owner(first.strip_prefix(super::BAD_RULE)?, &now, &game);
        error.of = owner.map(|m| m.name.clone()).or_else(card).or_else(rule);
    }
}

/// Whose texts have the rule: a mod's, or the game's own translation, which lies in a `.tar` that
/// isn't compressed.
fn rule_owner(rule: &str, mods: &[&ModInfo], game: &[&ModInfo]) -> Option<String> {
    let rule = rule.trim();
    // In XML between its tags; in a `.txt` of rules, a line of its own.
    let wanted = format!(r"(?m)(?:>|^)\s*{}\s*(?:<|$)", regex::escape(rule));
    let wanted = regex::bytes::Regex::new(&wanted).ok()?;
    let has = |path: &Path| std::fs::read(path).is_ok_and(|bytes| wanted.is_match(&bytes));
    let texts = |m: &ModInfo| -> Vec<PathBuf> {
        let languages = walkdir::WalkDir::new(&m.dir_path).max_depth(3).into_iter().flatten();
        let languages = languages.filter(|e| e.file_type().is_dir() && e.file_name().eq_ignore_ascii_case("Languages"));
        let files = languages.flat_map(|e| walkdir::WalkDir::new(e.path()).into_iter().flatten());
        files
            .map(|e| e.into_path())
            .filter(|p| p.extension().is_some_and(|e| e == "xml" || e == "txt" || e == "tar"))
            .collect()
    };
    let owner = |list: &[&ModInfo]| {
        list.par_iter().find_map_first(|m| {
            texts(m)
                .into_par_iter()
                .find_any(|path| has(path))
                .map(|path| (m.name.clone(), path))
        })
    };
    if let Some((name, _)) = owner(mods) {
        return Some(name);
    }
    let (name, file) = owner(game)?;
    let language = file.file_stem().unwrap_or_default().to_string_lossy().to_string();
    Some(tr!(
        "перевод самой игры, моды ни при чём ({}, {})",
        "the game's own translation, not a mod ({}, {})",
        "游戏自带的翻译，与模组无关（{}，{}）",
        name,
        language
    ))
}

fn is_dlc(m: &ModInfo) -> bool {
    m.package_id.to_lowercase().starts_with("ludeon.rimworld")
}

fn reasons(case: &Case, m: &ModInfo, version: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if case.code {
        out.push(
            tr!(
                "в момент сбоя работал код этого мода",
                "this mod's code was running when it failed",
                "失败时正在运行该模组的代码"
            )
            .to_string(),
        );
    }
    for (kind, (n, names)) in case.troubles.iter().rev() {
        let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
        names.sort_unstable();
        let more = names.len().saturating_sub(3);
        let mut list = names.iter().take(3).copied().collect::<Vec<_>>().join(", ");
        if more > 0 {
            list.push_str(&format!(" +{more}"));
        }
        out.push(match kind {
            Trouble::Broken => tr!(
                "его объекты загрузились сломанными: {}",
                "its objects were loaded broken: {}",
                "其对象加载后已损坏：{}",
                list
            ),
            Trouble::NoClass => tr!(
                "его файлам нужен код, которого нет в игре и модах ({})",
                "its files need code that neither the game nor the mods have ({})",
                "其文件需要游戏和模组中都不存在的代码（{}）",
                list
            ),
            Trouble::Unread => tr!(
                "игра не смогла прочитать его файлы ({} раз): {}",
                "the game could not read its files ({} times): {}",
                "游戏无法读取其文件（{} 次）：{}",
                n,
                list
            ),
        });
    }
    if crate::version_check::supports_version(m, version) == Some(false) {
        let newest = crate::version_check::newest_supported(m).unwrap_or_else(|| "?".into());
        out.push(tr!(
            "сделан для версии {}, а запущена {}",
            "made for version {}, and {} was started",
            "适用于 {} 版本，而启动的是 {}",
            newest,
            version.unwrap_or("?")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::analyze_rimworld_log;
    use super::*;

    const ABOUT: &str = "[Ref 1]\n  at Verse.GenTypes.SameOrSubclassOf (System.Type a) [0x0] in <6>:0 \n";

    fn setup(name: &str) -> (PathBuf, Vec<ModInfo>) {
        let dir = std::env::temp_dir().join(format!("rwmm_suspect_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mods = [
            ("old.guns", "Old guns", "1.5", "Guns.xml", "OG_Gun"),
            ("base.guns", "Base guns", "1.6", "Guns.xml", "BG_Gun"),
            ("old.words", "Old words", "1.4", "Stories.xml", "OW_Story"),
            ("race", "Race", "1.6", "Stories.xml", "R_Story"),
        ];
        let mods = mods.map(|(id, name, version, file, def)| {
            let root = dir.join(id);
            std::fs::create_dir_all(root.join("Defs")).unwrap();
            let xml = format!("<Defs><ThingDef><defName>{def}</defName></ThingDef></Defs>");
            std::fs::write(root.join("Defs").join(file), xml).unwrap();
            ModInfo {
                package_id: id.into(),
                name: name.into(),
                supported_versions: vec![version.into()],
                dir_path: root,
                ..Default::default()
            }
        });
        (dir, mods.to_vec())
    }

    fn analyze(dir: &Path, mods: &[ModInfo], log: &str) -> LogReport {
        let path = dir.join("Player.log");
        std::fs::write(&path, format!("RimWorld 1.6.4871 rev591\n{log}")).unwrap();
        analyze_rimworld_log(&path, mods)
    }

    #[test]
    fn a_new_game_that_failed_is_put_down_to_the_mod_with_broken_objects() {
        let (dir, mods) = setup("world");
        let unread =
            "Exception loading def from file Stories.xml: System.ArgumentNullException: Value cannot be null.\n\n";
        let log = format!(
            "{}XML error: Could not find parent node named \"X\" for node \"ThingDef\". Full node: <ThingDef ParentName=\"X\"><defName>OG_Gun</defName></ThingDef>\n\
             Config error in OG_Gun: has null thingClass.\n\
             Exception from asynchronous event: System.NullReferenceException: Object reference not set\n{ABOUT}\
             Verse.Game..ctor()\n  at Verse.Root_Play.SetupForQuickTestPlay () [0x0] in <6>:0 \n\n",
            unread.repeat(30)
        );
        let report = analyze(&dir, &mods, &log);
        assert_eq!(report.failure.as_ref().unwrap().what, Failed::NewGame);
        let all: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        let suspect = find(&report, &mods, &all, true).unwrap();
        assert_eq!(
            (suspect.package_id.as_str(), suspect.failed),
            ("old.guns", Failed::NewGame)
        );
        assert!(suspect.reasons[0].contains("OG_Gun") && suspect.reasons[1].contains("1.5"));
        // Turned off since: it is still that one, not the next in line.
        assert_eq!(find(&report, &mods, &all[1..], true).unwrap().package_id, "old.guns");

        // The game starts: a mod with many errors is told of only when asked, as such.
        let report = analyze(&dir, &mods, &unread.repeat(30));
        assert!(report.failure.is_none() && find(&report, &mods, &all, false).is_none());
        let suspect = find(&report, &mods, &all, true).unwrap();
        assert_eq!(
            (suspect.package_id.as_str(), suspect.failed),
            ("old.words", Failed::Nothing)
        );
        // Two mods have the file and nothing tells them apart: nobody is named.
        let mut same = mods.clone();
        same[2].supported_versions = vec!["1.6".into()];
        assert!(find(&report, &same, &all, true).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_code_that_was_running_weighs_more_than_broken_files() {
        let (dir, mods) = setup("code");
        std::fs::create_dir_all(mods[3].dir_path.join("Assemblies")).unwrap();
        std::fs::write(mods[3].dir_path.join("Assemblies/RaceCode.dll"), "").unwrap();
        let log = "Config error in OG_Gun: has null thingClass.\n\
             Exception from long event: System.Exception: no\n  at RaceCode.Patch.Prefix (System.Object a) [0x0] in <6>:0 \n  \
             at Verse.SavedGameLoaderNow.LoadGameFromSaveFileNow (System.String f) [0x0] in <6>:0 \n\n";
        let report = analyze(&dir, &mods, log);
        let suspect = find(&report, &mods, &["race".into(), "old.guns".into()], false).unwrap();
        assert_eq!(
            (suspect.package_id.as_str(), suspect.failed),
            ("race", Failed::LoadingSave)
        );
        // Another job of the game that broke: it says nothing about starting.
        let other = "Exception from long event: System.Exception: no\n  at Verse.Something.Else () [0x0] in <6>:0 \n\n";
        assert!(analyze(&dir, &mods, other).failure.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn who_asks_for_a_missing_object_is_named() {
        let (dir, mods) = setup("asks");
        let uses = "<Defs><ThingDef><defName>R_Thing</defName><sound>Gone_Sound</sound></ThingDef></Defs>";
        std::fs::write(mods[3].dir_path.join("Defs/Things.xml"), uses).unwrap();
        let log = "Exception loading def from file Stories.xml: System.ArgumentNullException: Value cannot be null.\n\n\
             Could not resolve cross-reference: No Verse.SoundDef named Gone_Sound found to give to Verse.Race Verse.Race\n\
             Could not resolve cross-reference: No RimWorld.SkillDef named li found to give to RimWorld.SkillGain x\n";
        let mut report = analyze(&dir, &mods, log);
        let all: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        name_who_asks(&mut report, &mods, &all);
        let of = |what: &str| {
            let card = report.culprits.iter().find(|c| c.mod_name.contains(what)).unwrap();
            (
                card.package_id.as_deref(),
                card.explanation.contains("Race") || card.explanation.contains("Old words"),
            )
        };
        assert_eq!(of("Gone_Sound"), (Some("race"), true));
        assert_eq!(of("li"), (Some("old.words"), true));
        assert!(report.culprits.iter().all(|c| !c.harmless()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_error_of_the_list_tells_whose_it_is() {
        let (dir, mut mods) = setup("owners");
        let core = dir.join("Core/Languages");
        std::fs::create_dir_all(&core).unwrap();
        std::fs::write(core.join("Russian.tar"), "head\0\0<li>[adj] [noun]</li>\0").unwrap();
        mods.push(ModInfo {
            package_id: "Ludeon.RimWorld".into(),
            name: "Core".into(),
            dir_path: dir.join("Core"),
            ..Default::default()
        });
        let words = mods[1].dir_path.join("Languages/Russian/DefInjected");
        std::fs::create_dir_all(&words).unwrap();
        std::fs::write(words.join("Rules.xml"), "<L><li>[own] rule</li></L>").unwrap();
        let failed = "Failed to resolve text. Trying again with English. Exception: System.ArgumentNullException: no";
        let log = format!(
            "Config error in BG_Gun: no label\nBad string pass when reading rule [adj] [noun]\n{failed}\n\n\
             Bad string pass when reading rule [own] rule\n{failed} way\n\nConfig error in Nobodys: no label\n"
        );
        let mut report = analyze(&dir, &mods, &log);
        let all: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        name_owners(&mut report, &mods, &all);
        let of = |what: &str| {
            let error = report.errors.iter().find(|e| e.text.contains(what)).unwrap();
            error.of.clone().unwrap_or_default()
        };
        assert_eq!(
            (of("BG_Gun").as_str(), of("[own]").as_str()),
            ("Base guns", "Base guns")
        );
        assert!(of("[adj]").contains("Core, Russian"), "{}", of("[adj]"));
        assert_eq!(of("Nobodys"), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `RWMM_LOG=<Player.log> cargo test --lib live_suspect -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_suspect() {
        let paths = crate::steam::detect_steam_paths();
        let mods = crate::scanner::scan_mods(
            paths.workshop_path.as_deref(),
            paths.local_mods_path.as_deref(),
            paths.game_data_path.as_deref(),
        );
        let (mods, _) = crate::scanner::dedupe_mods(mods, &[]);
        let config = crate::mods_config::get_default_mods_config_path().unwrap();
        let active = crate::mods_config::read_active_mods(&config).unwrap();
        let report = analyze_rimworld_log(Path::new(&std::env::var("RWMM_LOG").unwrap()), &mods);
        println!("failure: {:?}", report.failure);
        let began = std::time::Instant::now();
        println!("{:#?} in {:?}", find(&report, &mods, &active, true), began.elapsed());
        let mut report = report;
        report.suspect = find(&report, &mods, &active, true);
        name_who_asks(&mut report, &mods, &active);
        name_owners(&mut report, &mods, &active);
        println!(
            "{}",
            super::super::generate_ai_diagnostic_prompt(&report, crate::i18n::Language::Russian)
        );
    }
}
