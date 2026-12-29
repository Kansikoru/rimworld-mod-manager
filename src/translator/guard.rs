//! Translating one text without breaking what the game puts in it: `{0}`, `[PAWN_nameDef]`, color
//! tags, line ends, the arrow of a rule. A text that doesn't come out whole stays as it was.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

const TOKENS: &str = r"<[^<>]*>|\{[^{}]*\}|\[[^\[\]]*\]|\(\*[^()]*\)|\(/[^()]*\)|\$\w+|\bTarget[A-C]\b|%\w\b";
/// Names of models: `AK-U 6767`, `M4A1`, `Kar98k`, `MK-II`. In Latin letters alone: Chinese goes on
/// right after a name, with no space.
const MODELS: &str = r"(?-u:\b)[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+(?: [0-9]+)?(?-u:\b)|(?-u:\b)[A-Za-z]+[0-9][A-Za-z0-9_]*(?:-[A-Za-z0-9_]+)*|(?-u:\b)[0-9]+[A-Z]+[0-9]*(?-u:\b)";

/// The game's unit of time, not the insects.
static TICKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bticks\b").unwrap());
static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(TOKENS).unwrap());

/// What stays in a translation as it is: what the game puts in, models, and names.
pub struct Kept {
    in_sentence: Regex,
    /// In a label capitals alone are a name, too: `SVD rifle`. In a sentence they may be a shout.
    in_label: Regex,
}

impl Kept {
    /// `names`: the ones of the mod, letter for letter. `words`: the player's, in any case.
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>, words: &[String]) -> Self {
        let whole = |word: &str| {
            let edge = |c: Option<char>| {
                if c.is_some_and(|c| c.is_ascii_alphanumeric()) {
                    r"(?-u:\b)"
                } else {
                    ""
                }
            };
            format!(
                "{}{}{}",
                edge(word.chars().next()),
                regex::escape(word),
                edge(word.chars().last())
            )
        };
        let mut all = format!("{TOKENS}|{MODELS}");
        let mut words: Vec<&String> = words.iter().filter(|word| !word.is_empty()).collect();
        // `Black Widow` before `Black`.
        words.sort_by_key(|word| std::cmp::Reverse(word.len()));
        for word in words {
            all.push_str(&format!("|(?i:{})", whole(word)));
        }
        for name in names {
            all.push_str(&format!("|{}", whole(name)));
        }
        Self {
            in_label: Regex::new(&format!(r"{all}|(?-u:\b)[A-Z]{{2,}}(?: [0-9]+)?(?-u:\b)")).unwrap(),
            in_sentence: Regex::new(&all).unwrap(),
        }
    }

    fn of(&self, text: &str) -> &Regex {
        let sentence = text.split_whitespace().count() > 6 || text.trim_end().ends_with(['.', '!', '?', ':']);
        if sentence {
            &self.in_sentence
        } else {
            &self.in_label
        }
    }
}

fn tokens(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = TOKEN.find_iter(text).map(|m| m.as_str()).collect();
    out.sort_unstable();
    out
}

/// The translator likes to write `AK-47` in Russian letters, by their looks or their sound, and
/// `Aliaile` the way it is said.
fn in_latin_again(kept: &Regex, text: &str, mut out: String) -> String {
    const LATIN: &str = "ABCDEFGHIKLMNOPRSTUVXZ";
    const RUSSIAN: [&str; 2] = ["АВСДЕФГНИКЛМНОРРСТУВХЗ", "АБСДЕФГХИКЛМНОПРСТУВХЗ"];
    for name in kept
        .find_iter(text)
        .map(|m| m.as_str())
        .filter(|name| !TOKEN.is_match(name))
    {
        for letters in RUSSIAN {
            let russian = |c: char| LATIN.find(c).and_then(|at| letters.chars().nth(at)).unwrap_or(c);
            let name_there: String = name.chars().map(russian).collect();
            if name_there != name && !out.contains(name) {
                out = out.replace(&name_there, name);
            }
        }
        if !out.contains(name) {
            if let Some((at, end)) = said(name, &out) {
                out.replace_range(at..end, name);
            }
        }
    }
    out
}

/// Where in a translation a name is written by its sound: `Aliaile` as `Алиайлы`.
fn said(name: &str, out: &str) -> Option<(usize, usize)> {
    let mut words = out.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty());
    // Short words sound like anything: `Yuna` is not `на`.
    let word = words.find(|word| {
        let (long, there) = (name.chars().count(), word.chars().count());
        let large = word.starts_with(char::is_uppercase) || long > 5;
        large && there > 2 && long.abs_diff(there) < 4 && super::names::only_respelled(name, word)
    })?;
    let at = word.as_ptr() as usize - out.as_ptr() as usize;
    Some((at, at + word.len()))
}

/// Whether `text` has letters of the language `code` writes in.
fn of_script(text: &str, code: &str) -> bool {
    let has = |from: char, to: char| text.chars().any(|c| (from..=to).contains(&c));
    match code {
        "ru" | "uk" => has('\u{400}', '\u{52f}'),
        "zh" => has('\u{4e00}', '\u{9fff}'),
        "ja" => has('\u{3040}', '\u{30ff}') || has('\u{4e00}', '\u{9fff}'),
        "ko" => has('\u{ac00}', '\u{d7af}'),
        _ => text.chars().any(char::is_alphabetic),
    }
}

/// The language a text is written in, as far as its letters tell.
pub fn language_of(text: &str) -> &'static str {
    let share = |code: &str| {
        let letters = text.chars().filter(|c| c.is_alphabetic());
        let (mut all, mut own) = (0, 0);
        for c in letters {
            all += 1;
            own += usize::from(of_script(&c.to_string(), code));
        }
        own * 3 > all
    };
    // Kana first: Japanese has Chinese characters, too.
    let kana = text.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c));
    match () {
        () if kana => "ja",
        () if share("ko") => "ko",
        () if share("zh") => "zh",
        () if share("ru") => "ru",
        () => "en",
    }
}

fn first_letter(text: &str) -> Option<char> {
    text.chars().find(|c| c.is_alphabetic())
}

fn no_own_stop<'a>(original: &str, out: &'a str) -> &'a str {
    let cut = out.strip_suffix(['.', '。']).filter(|cut| !cut.ends_with('.'));
    cut.filter(|_| !original.trim_end().ends_with(['.', '。']))
        .unwrap_or(out)
}

/// Something to translate: `s` in `{0}s` is a unit, not a word. A Chinese word may be one sign.
fn has_word(text: &str) -> bool {
    text.split(|c: char| !c.is_alphabetic()).any(|word| word.len() > 1)
}

/// The first letter as large or small as in the original, and no full stop of its own.
fn like(original: &str, translated: &str) -> String {
    let mut out = no_own_stop(original, translated.trim()).to_string();
    let starts = |text: &str| text.chars().next().is_some_and(char::is_alphabetic);
    if let (Some(from), Some(to), true, true) = (
        first_letter(original),
        first_letter(&out),
        starts(original),
        starts(&out),
    ) {
        let new: String = if from.is_uppercase() {
            to.to_uppercase().collect()
        } else if out.chars().filter(|c| c.is_uppercase()).count() == 1 {
            to.to_lowercase().collect()
        } else {
            to.to_string()
        };
        out.replace_range(..to.len_utf8(), &new);
    }
    out
}

/// A rule with a word or two on the right: parts of names other rules put together, which another
/// language does its own way.
pub fn part_of_name(text: &str) -> bool {
    text.split_once("->")
        .is_some_and(|(_, says)| TOKEN.replace_all(says, " ").split_whitespace().count() < 3)
}

pub struct Guard<'a> {
    /// The language translated into: "ru".
    pub to: &'a str,
    pub glossary: &'a HashMap<String, String>,
    pub kept: &'a Kept,
    /// The translator itself.
    pub translate: &'a (dyn Fn(&str) -> String + Sync),
}

impl Guard<'_> {
    /// `None`: it did not come out whole, or there is nothing to translate.
    pub fn text(&self, text: &str) -> Option<String> {
        // A rule: only what is on the right of the arrow is read by people.
        if let Some((rule, says)) = text.split_once("->") {
            return Some(format!("{rule}->{}", self.lines(says)?));
        }
        self.lines(text)
    }

    fn lines(&self, text: &str) -> Option<String> {
        let mut out = String::new();
        // The game writes a line end as `\n` in two characters; some mods, as a real one.
        for (i, line) in text.split("\\n").enumerate() {
            if i > 0 {
                out.push_str("\\n");
            }
            for (j, line) in line.split('\n').enumerate() {
                if j > 0 {
                    out.push('\n');
                }
                out.push_str(&self.line(line)?);
            }
        }
        (out != text).then_some(out)
    }

    fn line(&self, line: &str) -> Option<String> {
        let inside = line.trim();
        let words = self.kept.of(inside).replace_all(inside, "");
        if let Some(done) = self.shouted(inside) {
            return Some(line.replace(inside, &done));
        }
        // `AR 23`: a name of a model, not words.
        if !has_word(&words) || !words.chars().any(|c| c.is_alphabetic() && !c.is_uppercase()) {
            return Some(line.to_string());
        }
        let at = line.find(inside).unwrap_or(0);
        let (before, after) = (&line[..at], &line[at + inside.len()..]);
        let done = self
            .known(inside)
            .or_else(|| self.state(inside))
            .or_else(|| self.whole(inside))
            .or_else(|| self.by_parts(inside))?;
        Some(format!("{before}{done}{after}"))
    }

    fn known(&self, text: &str) -> Option<String> {
        Some(like(text, self.glossary.get(&text.to_lowercase())?))
    }

    /// `Auto milking: off`: the end is a word of the game's interface.
    fn state(&self, text: &str) -> Option<String> {
        let (what, state) = text.rsplit_once(": ")?;
        let state = self.known(state)?;
        Some(format!("{}: {state}", self.known(what).or_else(|| self.whole(what))?))
    }

    /// `PRIVATE CHANNEL`: ordinary words in capitals, unlike `SVD` or `AR 23`.
    fn shouted(&self, text: &str) -> Option<String> {
        let words = || text.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty());
        let plain = text.is_ascii() && !text.contains(|c: char| c.is_ascii_digit() || c.is_ascii_lowercase());
        if !plain || TOKEN.is_match(text) || !words().any(|word| word.len() > 4) {
            return None;
        }
        let small = text.to_lowercase();
        let out = self.known(&small).or_else(|| self.whole(&small))?;
        let name = words().count() == 1 && super::names::only_respelled(text, &out);
        (!name).then(|| out.to_uppercase())
    }

    /// The line at once: the translator knows best where a name goes in its sentence.
    fn whole(&self, text: &str) -> Option<String> {
        self.once(text, text).or_else(|| {
            // A few words by themselves may come back untouched or doubled: they get two tries more.
            let mut letters = text.chars();
            let first = letters.next().filter(|c| c.is_alphabetic())?;
            if text.split_whitespace().count() > 6 || text.ends_with(['.', '!', '?', ':']) {
                return None;
            }
            let large = format!("{}{}", first.to_uppercase(), letters.as_str());
            self.once(text, &large)
                .or_else(|| self.once(text, &format!("{large}.")))
        })
    }

    fn once(&self, text: &str, asked: &str) -> Option<String> {
        let kept = self.kept.of(text);
        let out = in_latin_again(kept, text, (self.translate)(&TICKS.replace_all(asked, "moments")));
        // `AK-47 rifle`: the first letter that counts is the one after the name.
        let after = |text: &str| kept.find(text).filter(|m| m.start() == 0).map_or(0, |m| m.end());
        let (from, to) = (after(text), after(&out));
        let out = format!(
            "{}{}",
            &out[..to],
            if to > 0 {
                no_own_stop(text, out[to..].trim_end()).to_string()
            } else {
                like(text[from..].trim_start(), &out)
            }
        );
        self.good(text, &out).then_some(out)
    }

    /// What is between the tokens, each part by itself.
    fn by_parts(&self, text: &str) -> Option<String> {
        let kept = self.kept.of(text);
        if !kept.is_match(text) {
            return None;
        }
        let mut out = String::new();
        let mut end = 0;
        let ends: Vec<_> = kept
            .find_iter(text)
            .map(|m| (m.start(), m.end()))
            .chain([(text.len(), text.len())])
            .collect();
        for (start, stop) in ends {
            let part = &text[end..start];
            let inside = part.trim();
            if has_word(inside) {
                let at = part.find(inside).unwrap_or(0);
                out.push_str(&part[..at]);
                out.push_str(&self.known(inside).or_else(|| self.whole(inside))?);
                out.push_str(&part[at + inside.len()..]);
            } else {
                out.push_str(part);
            }
            out.push_str(&text[start..stop]);
            end = stop;
        }
        self.good(text, &out).then_some(out)
    }

    fn good(&self, text: &str, out: &str) -> bool {
        // A loop the translator got into makes a text much longer than its original.
        let long = out.chars().count() > text.chars().count() * 3 + 40;
        let kept = self.kept.of(text);
        let words = kept.replace_all(out, "");
        !long
            && of_script(&words, self.to)
            && tokens(text) == tokens(out)
            && kept.find_iter(text).all(|name| out.contains(name.as_str()))
            && !out.contains("->")
            && !loops(text, out)
    }
}

/// The same word twice in a row, or a part of a line over and over.
fn loops(text: &str, out: &str) -> bool {
    let doubled = |text: &str| {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        words
            .windows(2)
            .any(|w| w[0] == w[1] && w[0].chars().all(char::is_alphabetic))
    };
    let words: Vec<&str> = out.split_whitespace().collect();
    (doubled(out) && !doubled(text))
        || (1..=4).any(|n| {
            words
                .windows(n * 3)
                .any(|w| w[..n] == w[n..2 * n] && w[..n] == w[2 * n..])
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(text: &str, translate: &(dyn Fn(&str) -> String + Sync)) -> Option<String> {
        let glossary = HashMap::from([("bed".to_string(), "кровать".to_string())]);
        let kept = Kept::new(["Aliaile"], &["black widow".to_string()]);
        Guard {
            to: "ru",
            glossary: &glossary,
            kept: &kept,
            translate,
        }
        .text(text)
    }

    #[test]
    fn what_the_game_puts_into_a_text_stays_in_it() {
        let words = |text: &str| {
            text.replace("died from", "умер от")
                .replace("Hot", "Жарко")
                .replace("Hello", "Привет")
        };
        assert_eq!(guard("{0} died from [X]", &words).as_deref(), Some("{0} умер от [X]"));
        assert_eq!(guard("Hot\\n\\nHot", &words).as_deref(), Some("Жарко\\n\\nЖарко"));
        assert_eq!(
            guard("Bed", &words).as_deref(),
            Some("Кровать"),
            "the game's own word, as large"
        );
        // The translator loses a token: the parts around it are translated by themselves.
        let loses = |text: &str| words(&text.replace("{0}", ""));
        assert_eq!(guard("Hello <b>{0}</b>", &loses).as_deref(), Some("Привет <b>{0}</b>"));
        // And there is no way at all: the text stays as it was.
        assert_eq!(guard("Hello {0}", &|_| "".into()), None);
        assert_eq!(guard("Hello", &|_| "Hello".into()), None, "not translated");
        assert_eq!(guard("Hello", &|_| "да да да да".into()), None, "a loop");
        assert_eq!(guard("{0} / [X]", &words), None, "nothing to translate");
        assert_eq!(guard("AR 23", &|_| "АР 23".into()), None, "a name");
    }

    #[test]
    fn short_texts_get_another_try_and_capitals_are_words() {
        let large = |text: &str| {
            if text.starts_with('M') {
                "Управление модом"
            } else {
                text
            }
            .to_string()
        };
        assert_eq!(guard("mod control", &large).as_deref(), Some("управление модом"));
        assert_eq!(
            guard("Aliaile mod control", &large).as_deref(),
            Some("Aliaile управление модом")
        );
        let twice = |text: &str| {
            if text.ends_with('.') {
                "Переезд."
            } else {
                "мигрень Мигрень"
            }
            .to_string()
        };
        let stop = |text: &str| {
            if text.contains("Aliaile") {
                "Aliaile мод-контроль."
            } else {
                "?"
            }
            .to_string()
        };
        assert_eq!(
            guard("Aliaile mod control", &stop).as_deref(),
            Some("Aliaile мод-контроль")
        );
        assert_eq!(guard("{0}% / {1}s", &|_| "ю".into()), None, "a unit");
        assert_eq!(guard("migration", &twice).as_deref(), Some("переезд"));
        let small = |text: &str| {
            if text == "private channel" {
                "личный канал"
            } else {
                "?"
            }
            .to_string()
        };
        assert_eq!(guard("PRIVATE CHANNEL", &small).as_deref(), Some("ЛИЧНЫЙ КАНАЛ"));
        let milk = |text: &str| if text == "Milk" { "Молоко" } else { "?" }.to_string();
        assert_eq!(guard("Milk: bed", &milk).as_deref(), Some("Молоко: кровать"));
    }

    #[test]
    fn names_of_models_are_not_translated() {
        for name in ["AK-U 6767", "M4A1", "Kar98k", "SVD", "MK-II", "AR 23A"] {
            assert_eq!(guard(name, &|_| "перевод".into()), None, "{name}");
        }
        let looks = |_: &str| "винтовка АК-47".to_string();
        assert_eq!(guard("AK-47 rifle", &looks).as_deref(), Some("винтовка AK-47"));
        let sounds = |_: &str| "винтовка СВД".to_string();
        assert_eq!(guard("SVD rifle", &sounds).as_deref(), Some("винтовка SVD"));
        // Translated away: the words around it are translated by themselves.
        let loses = |text: &str| {
            if text == "rifle" {
                "винтовка"
            } else {
                "автомат"
            }
            .to_string()
        };
        assert_eq!(guard("AK-U 6767 rifle", &loses).as_deref(), Some("AK-U 6767 винтовка"));
        // Made up by the author, and named by the player.
        let said = |_: &str| "Гордые алиайлы не сдаются.".to_string();
        assert_eq!(
            guard("Proud Aliaile never yield.", &said).as_deref(),
            Some("Гордые Aliaile не сдаются.")
        );
        let gift = |_: &str| "Подарок на день рождения Алиайле".to_string();
        assert_eq!(
            guard("Gift for Aliaile", &gift).as_deref(),
            Some("Подарок на день рождения Aliaile")
        );
        assert_eq!(
            super::said("Yuna", "Подарок на день рождения Юне").map(|(at, _)| at),
            "Подарок на день рождения Юне".find("Юне")
        );
        assert_eq!(super::said("Aoi", "и я"), None);
        // Chinese goes on right after the model.
        let chinese = |text: &str| text.replace("突击步枪", " штурмовая винтовка");
        assert_eq!(
            guard("AK47突击步枪", &chinese).as_deref(),
            Some("AK47 штурмовая винтовка")
        );
        assert_eq!(guard("Black Widow", &|_| "Чёрная вдова".into()), None);
        let time = |text: &str| {
            if text.contains("moments") {
                "60 мгновений"
            } else {
                "60 клещей"
            }
            .to_string()
        };
        assert_eq!(guard("60 ticks", &time).as_deref(), Some("60 мгновений"));
        let shout = |_: &str| "Не трогайте это никогда.".to_string();
        assert!(
            guard("Do NOT ever touch this.", &shout).is_some(),
            "capitals in a sentence"
        );
    }

    #[test]
    fn a_rule_keeps_its_arrow_and_parts_of_words_are_left_alone() {
        let says = |_: &str| "Он пришёл из леса".to_string();
        assert_eq!(
            guard("r_text->He came from a forest", &says).as_deref(),
            Some("r_text->Он пришёл из леса")
        );
        assert!(part_of_name("adjective->red [x]") && !part_of_name("r_text->He came from a forest"));
    }

    #[test]
    fn letters_and_the_stop_are_as_in_the_original() {
        assert_eq!(like("red wall", "Красная стена."), "красная стена");
        assert_eq!(like("Wall.", "стена."), "Стена.");
        assert_eq!(like("wait...", "ждите..."), "ждите...");
    }

    #[test]
    fn a_language_is_told_by_its_letters() {
        let texts = [
            ("Charge rifle", "en"),
            ("Боевая винтовка", "ru"),
            ("电荷步枪 MK2", "zh"),
            ("チャージ", "ja"),
            ("소총", "ko"),
        ];
        for (text, code) in texts {
            assert_eq!(language_of(text), code);
        }
    }
}
