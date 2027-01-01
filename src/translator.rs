//! Translating mods on this computer: the engine and the models of Firefox (`fxtranslate`),
//! without the internet, keys or limits.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::i18n::tr;
use crate::mod_content::plain_id;
use crate::models::ModInfo;

pub mod guard;
pub mod models;
pub mod names;
pub mod pack;
pub mod texts;

use pack::{Line, ModTranslation};
use texts::{Parents, Text, Translated};

/// What to translate, and with what around it.
pub struct Work {
    pub mods: Vec<ModInfo>,
    /// The game's own content and the active mods: what the texts are inherited from, and what is
    /// translated already.
    pub around: Vec<ModInfo>,
    pub active: Vec<String>,
    pub version: Option<String>,
    /// The game's folder of the language ("Russian") and its code ("ru").
    pub language: String,
    pub code: String,
    /// Where the models are, and the mod the translations go into.
    pub models: PathBuf,
    pub root: PathBuf,
    /// Words not to translate; with a minus, ones to translate whatever they look like.
    pub words: Vec<String>,
    pub threads: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A mod, and how many texts of it there are to translate.
    Mod(String, usize),
    /// So many texts more.
    Texts(usize),
    /// A mod is translated: how many texts of it, and how many stay as they were.
    Done(String, usize, usize),
    Problem(String),
}

/// The texts of a mod nobody has translated yet.
pub struct Reader {
    parents: Parents,
    translated: Translated,
    active: HashSet<String>,
    version: Option<String>,
}

impl Reader {
    pub fn new(mods: &[ModInfo], around: &[ModInfo], active: &[String], version: Option<&str>, language: &str) -> Self {
        let mut active = crate::mod_content::plain_ids(active);
        // Its folders may ask for itself.
        active.extend(mods.iter().map(|m| plain_id(&m.package_id)));
        let own = |m: &&ModInfo| !m.package_id.eq_ignore_ascii_case(pack::PACKAGE_ID);
        let all: Vec<&ModInfo> = around.iter().chain(mods).filter(own).collect();
        let (game, others): (Vec<&ModInfo>, Vec<&ModInfo>) = all.iter().partition(|m| is_game(m));
        Self {
            parents: Parents::read(&all, &active, version),
            translated: Translated::read(&others, language, &active, version),
            active: active
                .into_iter()
                .chain(game.iter().map(|m| plain_id(&m.package_id)))
                .collect(),
            version: version.map(str::to_string),
        }
    }

    pub fn left(&self, m: &ModInfo, code: &str) -> Vec<Text> {
        let mut texts = texts::collect(m, &self.parents, &self.active, self.version.as_deref());
        texts.retain(|t| !self.translated.has(t) && guard::language_of(&t.text) != code);
        texts
    }

    /// How many texts of a mod have no translation, and how many there are.
    fn count(&self, m: &ModInfo, code: &str) -> (usize, usize) {
        let mut texts = texts::collect(m, &self.parents, &self.active, self.version.as_deref());
        texts.retain(|t| guard::language_of(&t.text) != code);
        (texts.iter().filter(|t| !self.translated.has(t)).count(), texts.len())
    }
}

pub fn is_game(m: &ModInfo) -> bool {
    plain_id(&m.package_id).starts_with("ludeon.rimworld")
}

/// Translates the mods one after another (blocking); each is in its place as soon as it is done, so
/// a stop loses nothing.
pub fn run(work: &Work, stop: &AtomicBool, tell: &(dyn Fn(Step) + Sync)) {
    let threads = rayon::ThreadPoolBuilder::new().num_threads(work.threads.max(1)).build();
    match threads {
        Ok(threads) => threads.install(|| translate(work, stop, tell)),
        Err(e) => tell(Step::Problem(e.to_string())),
    }
}

/// Texts without a translation, by the mods' plain IDs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// Ones that came into mods translated here since: an update adds some or rewrites them. One that
    /// was left as it is on purpose isn't new.
    pub new: HashMap<String, usize>,
    /// Ones that somebody else's translation leaves out, if they are a tenth of the mod or more.
    pub partly: HashMap<String, usize>,
}

/// What is missing in the translations of the mods (blocking).
pub fn missing(work: &Work) -> Missing {
    let count = || {
        let version = work.version.as_deref();
        let reader = Reader::new(&work.mods, &work.around, &work.active, version, &work.language);
        let kept: HashMap<String, ModTranslation> = pack::all(&work.root)
            .into_iter()
            .filter(|one| one.language == work.language)
            .map(|one| (plain_id(&one.id), one))
            .collect();
        let of = |m: &ModInfo| {
            let id = plain_id(&m.package_id);
            let Some(one) = kept.get(&id) else {
                let (left, all) = reader.count(m, &work.code);
                return (left < all && left * 10 >= all && left > 0).then_some((id, left, false));
            };
            let lines = one.lines.iter();
            let known: HashSet<(&str, &str, &str)> = lines
                .map(|l| (l.kind.as_str(), l.path.as_str(), l.text.as_str()))
                .collect();
            let new = reader.left(m, &work.code);
            let new = new
                .iter()
                .filter(|t| !known.contains(&(t.kind.as_str(), t.path.as_str(), t.text.as_str())));
            Some((id, new.count(), true)).filter(|(_, n, _)| *n > 0)
        };
        let found: Vec<(String, usize, bool)> = work.mods.par_iter().filter_map(of).collect();
        let (new, partly): (Vec<_>, Vec<_>) = found.into_iter().partition(|(_, _, ours)| *ours);
        let map = |part: Vec<(String, usize, bool)>| part.into_iter().map(|(id, n, _)| (id, n)).collect();
        Missing {
            new: map(new),
            partly: map(partly),
        }
    };
    let threads = rayon::ThreadPoolBuilder::new().num_threads(work.threads.max(1)).build();
    threads.map(|threads| threads.install(count)).unwrap_or_default()
}

fn engine_from(from: &str, work: &Work, tell: &(dyn Fn(Step) + Sync)) -> Option<models::Translator> {
    let pairs = models::pairs(from, &work.code);
    if let Some(pair) = pairs.iter().find(|pair| !models::installed(&work.models, pair)) {
        tell(Step::Problem(tr!(
            "Нет языка {}: тексты на нём пропущены. Скачать: кнопка «Языки»",
            "There is no language {}: the texts in it are left out. Download it: \"Languages\"",
            "缺少语言 {}：已跳过该语言的文本。下载：「语言」按钮",
            pair
        )));
        return None;
    }
    let loaded = models::Translator::load(&work.models, &pairs);
    loaded.map_err(|e| tell(Step::Problem(e))).ok()
}

fn translate(work: &Work, stop: &AtomicBool, tell: &(dyn Fn(Step) + Sync)) {
    let version = work.version.as_deref();
    let reader = Reader::new(&work.mods, &work.around, &work.active, version, &work.language);
    let game: Vec<&ModInfo> = work.around.iter().filter(|m| is_game(m)).collect();
    let glossary = texts::glossary(&game, &work.language);
    let mut engines: HashMap<&'static str, Option<models::Translator>> = HashMap::new();
    // What is told from names: the words the translator knows, and the game's.
    let vocabulary = models::vocabulary(&work.models, &work.code);
    let ordinary = names::Words::new(
        &vocabulary,
        &game
            .iter()
            .flat_map(|m| texts::collect(m, &reader.parents, &reader.active, version))
            .collect::<Vec<_>>(),
    );
    let (anyway, words): (Vec<String>, Vec<String>) =
        work.words.iter().cloned().partition(|word| word.starts_with('-'));
    let anyway: Vec<&str> = anyway.iter().map(|word| word[1..].trim()).collect();
    for m in &work.mods {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if !pack::is_id(&m.package_id) {
            tell(Step::Problem(format!("{}: {}", m.name, m.package_id)));
            continue;
        }
        let texts = reader.left(m, &work.code);
        tell(Step::Mod(m.name.clone(), texts.len()));
        if texts.is_empty() {
            continue;
        }
        let mut names = Vec::new();
        if work.code != "en" {
            let english = engines.entry("en").or_insert_with(|| engine_from("en", work, tell));
            if let Some(english) = english {
                let found = names::find(&texts, &ordinary, &|word| english.translate(word));
                names.extend(
                    found
                        .into_iter()
                        .filter(|name| !anyway.iter().any(|word| word.eq_ignore_ascii_case(name))),
                );
            }
        }
        let kept_words = guard::Kept::new(names.iter().map(String::as_str), &words);
        names.extend(words.iter().cloned());
        let unreadable = |file: PathBuf| {
            tell(Step::Problem(tr!(
                "{}: в файле ошибка, поэтому мод не переведён заново и ваши правки целы. Чаще всего это знак & или < в тексте: пишите &amp; и &lt;. Файл: {}",
                "{}: the file has a mistake, so the mod isn't translated again and your changes are safe. Mostly it is an & or < in a text: write &amp; and &lt;. The file: {}",
                "{}：文件有错误，因此未重新翻译该模组，您的修改仍保留。通常是文本中的 & 或 <：请写成 &amp; 和 &lt;。文件：{}",
                m.name,
                file.display()
            )));
        };
        let load = || pack::load(&work.root, &m.package_id, &work.language).map_err(unreadable);
        let Ok(before) = load() else { continue };
        // A line with a word that is left alone now and wasn't before, or the other way round.
        let other: Vec<&String> = names
            .iter()
            .filter(|name| !before.names.contains(name))
            .chain(before.names.iter().filter(|name| !names.contains(name)))
            .collect();
        let before: HashMap<(&str, &str), &Line> = before
            .lines
            .iter()
            .map(|l| ((l.kind.as_str(), l.path.as_str()), l))
            .collect();
        let kept = |t: &Text| -> Option<Line> {
            let line = before
                .get(&(t.kind.as_str(), t.path.as_str()))
                .filter(|line| line.text == t.text)?;
            let small = t.text.to_lowercase();
            let same = || line.translated.is_some() && !other.iter().any(|name| small.contains(&name.to_lowercase()));
            (line.by_hand || same()).then(|| (*line).clone())
        };

        let mut new: Vec<&str> = texts
            .iter()
            .filter(|t| kept(t).is_none())
            .map(|t| t.text.as_str())
            .collect();
        new.sort_unstable();
        new.dedup();
        let mut known: HashMap<String, Option<String>> = HashMap::new();
        let mut left_out = false;
        tell(Step::Texts(texts.len() - new.len()));
        for from in ["en", "zh", "ru", "ja", "ko"] {
            let part: Vec<&str> = new.iter().copied().filter(|t| guard::language_of(t) == from).collect();
            if part.is_empty() {
                continue;
            }
            let engine = engines.entry(from).or_insert_with(|| engine_from(from, work, tell));
            let Some(engine) = engine else {
                left_out = true;
                continue;
            };
            // Words of the game's translation are found by the English ones.
            let none = HashMap::new();
            let guard = guard::Guard {
                to: &work.code,
                glossary: if from == "en" { &glossary } else { &none },
                kept: &kept_words,
                translate: &|text| engine.translate(text),
            };
            let done: Vec<(String, Option<String>)> = part
                .par_iter()
                .filter(|_| !stop.load(Ordering::Relaxed))
                .map(|text| {
                    let out = guard.text(text);
                    tell(Step::Texts(1));
                    (text.to_string(), out)
                })
                .collect();
            known.extend(done);
        }
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let name = |t: &Text| t.kind == "RulePackDef" && guard::part_of_name(&t.text);
        let mut lines: Vec<Line> = texts
            .iter()
            .map(|t| match kept(t) {
                Some(line) => line,
                None => Line {
                    kind: t.kind.clone(),
                    path: t.path.clone(),
                    text: t.text.clone(),
                    translated: known.get(&t.text).cloned().flatten().filter(|_| !name(t)),
                    by_hand: false,
                },
            })
            .collect();
        // What the player has put right, meanwhile too, stays, even if nothing asks for it now: a mod
        // it depends on may be off for a while.
        let Ok(now) = load() else { continue };
        for own in now.lines.into_iter().filter(|line| line.by_hand) {
            match lines
                .iter_mut()
                .find(|line| line.kind == own.kind && line.path == own.path)
            {
                Some(line) if line.text == own.text => *line = own,
                Some(_) => {}
                None => lines.push(own),
            }
        }
        if left_out && lines.iter().all(|line| line.translated.is_none()) {
            continue;
        }
        let one = ModTranslation {
            id: m.package_id.clone(),
            name: m.name.clone(),
            language: work.language.clone(),
            names,
            lines,
        };
        match pack::save(&work.root, &one) {
            Ok(()) => tell(Step::Done(one.name.clone(), one.done(), one.lines.len() - one.done())),
            Err(e) => tell(Step::Problem(format!("{}: {e}", one.name))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_of_a_translated_mod_brings_new_texts() {
        let dir = std::env::temp_dir().join(format!("rwmm_new_texts_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let keyed = dir.join("mod/Languages/English/Keyed");
        std::fs::create_dir_all(&keyed).unwrap();
        let write = |texts: &str| {
            std::fs::write(keyed.join("a.xml"), format!("<LanguageData>{texts}</LanguageData>")).unwrap();
        };
        let m = ModInfo {
            package_id: "some.mod".into(),
            name: "Some Mod".into(),
            dir_path: dir.join("mod"),
            ..Default::default()
        };
        let mut work = Work {
            around: vec![m.clone()],
            mods: vec![m.clone()],
            active: vec!["some.mod".into()],
            version: Some("1.7".into()),
            language: "Russian".into(),
            code: "ru".into(),
            models: dir.join("models"),
            root: dir.join("made"),
            words: Vec::new(),
            threads: 1,
        };
        write("<Hello>Good morning to you</Hello><Bye>See you later</Bye>");
        assert_eq!(missing(&work), Missing::default(), "it isn't translated at all");
        // Somebody has translated one of the two.
        let russian = dir.join("other/Languages/Russian/Keyed");
        std::fs::create_dir_all(&russian).unwrap();
        std::fs::write(russian.join("a.xml"), "<LanguageData><Bye>Пока</Bye></LanguageData>").unwrap();
        let other = ModInfo {
            package_id: "some.mod.ru".into(),
            dir_path: dir.join("other"),
            ..Default::default()
        };
        work.around.push(other);
        let partly = HashMap::from([("some.mod".to_string(), 1)]);
        assert_eq!(missing(&work).partly, partly);
        work.around.pop();
        let reader = Reader::new(&work.mods, &work.around, &work.active, Some("1.7"), "Russian");
        let lines: Vec<Line> = reader
            .left(&m, "ru")
            .into_iter()
            .enumerate()
            .map(|(n, t)| Line {
                kind: t.kind,
                path: t.path,
                text: t.text,
                // One of them didn't come out and was left.
                translated: (n == 0).then(|| "перевод".into()),
                by_hand: false,
            })
            .collect();
        assert_eq!(lines.len(), 2);
        let one = ModTranslation {
            id: "some.mod".into(),
            name: "Some Mod".into(),
            language: "Russian".into(),
            names: Vec::new(),
            lines,
        };
        pack::save(&work.root, &one).unwrap();
        assert_eq!(missing(&work), Missing::default());
        write("<Hello>Good evening to you</Hello><Bye>See you later</Bye><More>One more line</More>");
        assert_eq!(missing(&work).new, HashMap::from([("some.mod".to_string(), 2)]));
        // New defs count as well.
        let defs: String = (0..50)
            .map(|n| format!("<ThingDef><defName>Gun{n}</defName><label>gun number {n}</label></ThingDef>"))
            .collect();
        std::fs::create_dir_all(dir.join("mod/Defs")).unwrap();
        std::fs::write(dir.join("mod/Defs/new.xml"), format!("<Defs>{defs}</Defs>")).unwrap();
        assert_eq!(missing(&work).new, HashMap::from([("some.mod".to_string(), 52)]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first active mods with something to translate, into a folder of its own:
    /// `RWMM_MODELS=<folder with en-ru> RWMM_OUT=<folder> cargo test --lib live_translate -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_translate_real_mods() {
        let paths = crate::steam::detect_steam_paths();
        let mods = crate::scanner::scan_mods(
            paths.workshop_path.as_deref(),
            paths.local_mods_path.as_deref(),
            paths.game_data_path.as_deref(),
        );
        let (mods, _) = crate::scanner::dedupe_mods(mods, &[]);
        let config = crate::mods_config::get_default_mods_config_path().unwrap();
        let active = crate::mods_config::read_active_mods(&config).unwrap();
        let on = crate::mod_content::plain_ids(&active);
        let around: Vec<ModInfo> = mods
            .iter()
            .filter(|m| is_game(m) || on.contains(&plain_id(&m.package_id)))
            .cloned()
            .collect();
        let count: usize = std::env::var("RWMM_COUNT")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(3);
        let version = Some("1.6");
        let began = std::time::Instant::now();
        let reader = Reader::new(&[], &around, &active, version, "Russian");
        println!("read around in {:?}", began.elapsed());
        let mut left: Vec<(usize, &ModInfo)> = around
            .iter()
            .filter(|m| !is_game(m))
            .map(|m| (reader.left(m, "ru").len(), m))
            .collect();
        left.retain(|(n, _)| *n > 0);
        left.sort_by_key(|(n, _)| *n);
        let all: usize = left.iter().map(|(n, _)| n).sum();
        println!(
            "{} active mods with {all} texts to translate, counted in {:?}",
            left.len(),
            began.elapsed()
        );
        if let Ok(id) = std::env::var("RWMM_ONLY") {
            left.retain(|(_, m)| m.package_id.eq_ignore_ascii_case(&id));
        }
        let step = (left.len() / count).max(1);
        let work = Work {
            mods: left
                .iter()
                .step_by(step)
                .take(count)
                .map(|(_, m)| (*m).clone())
                .collect(),
            around: around.clone(),
            active,
            version: version.map(str::to_string),
            language: "Russian".into(),
            code: "ru".into(),
            models: std::env::var("RWMM_MODELS").unwrap().into(),
            root: std::env::var("RWMM_OUT").unwrap().into(),
            words: Vec::new(),
            threads: 8,
        };
        for pair in ["en-ru", "zh-en", "ja-en"]
            .iter()
            .filter(|pair| !models::installed(&work.models, pair))
        {
            models::download(&work.models, pair, &Default::default(), &AtomicBool::new(false)).unwrap();
        }
        let began = std::time::Instant::now();
        run(&work, &AtomicBool::new(false), &|step| match step {
            Step::Texts(_) => {}
            other => println!("{:.1} s {other:?}", began.elapsed().as_secs_f32()),
        });
        let kept = pack::all(&work.root);
        let letters: usize = kept.iter().flat_map(|m| &m.lines).map(|l| l.text.chars().count()).sum();
        println!("{letters} letters in {:?}", began.elapsed());
    }
}
