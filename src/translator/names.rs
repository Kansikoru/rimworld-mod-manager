//! Names an author has made up: `Aliaile`, `Excalibur`. A translator makes nonsense of them, so
//! they stay as they are. A made-up word gives itself away: it isn't among ordinary words, and it
//! is written with a capital where an ordinary one wouldn't be.

use std::collections::{BTreeSet, HashMap, HashSet};

use rayon::prelude::*;

use super::texts::Text;

/// Ordinary English words, in lower case.
pub struct Words(HashSet<String>);

impl Words {
    /// The words the translator knows whole, from its file, and the ones of the game itself.
    pub fn new(vocabulary: &[u8], game: &[Text]) -> Self {
        // The file has each piece of a word as it is; one that starts a word, after this sign.
        const START: &[u8] = "\u{2581}".as_bytes();
        let mut words = HashSet::new();
        let starts = vocabulary
            .windows(START.len())
            .enumerate()
            .filter(|(_, part)| *part == START);
        for (at, _) in starts {
            let rest = &vocabulary[at + START.len()..];
            let letters = rest.iter().take_while(|b| b.is_ascii_alphabetic()).count();
            if letters > 1 {
                words.insert(String::from_utf8_lossy(&rest[..letters]).to_lowercase());
            }
        }
        for text in game {
            words.extend(words_of(&text.text).map(|(word, _)| word.to_lowercase()));
        }
        Self(words)
    }

    fn ordinary(&self, word: &str) -> bool {
        let word = word.to_lowercase();
        let has = |word: &str| self.0.contains(word);
        // `forges`, `forging`, `forged`: of `forge`; `stopped`: of `stop`.
        let of_another = |word: &str| {
            const ENDS: [&str; 14] = [
                "s", "es", "ed", "d", "ing", "er", "r", "ers", "ly", "ness", "less", "ful", "able", "y",
            ];
            ENDS.iter()
                .filter_map(|end| word.strip_suffix(end))
                .filter(|stem| stem.len() > 2)
                .any(|stem| {
                    let doubled = stem.as_bytes().ends_with(&[stem.as_bytes()[stem.len() - 1]; 2]);
                    has(stem) || has(&format!("{stem}e")) || (doubled && has(&stem[..stem.len() - 1]))
                })
                || word
                    .strip_suffix("ies")
                    .or(word.strip_suffix("ied"))
                    .is_some_and(|stem| has(&format!("{stem}y")))
        };
        let plain = |word: &str| has(word) || of_another(word);
        // `warhammer`, `unreadable`.
        plain(&word)
            || (3..word.len().saturating_sub(3)).any(|at| has(&word[..at]) && plain(&word[at..]))
            || [
                "un", "re", "non", "pre", "sub", "dis", "mis", "anti", "over", "bio", "mini",
            ]
            .iter()
            .filter_map(|start| word.strip_prefix(start))
            .any(|rest| rest.len() > 3 && plain(rest))
    }
}

/// The words of a text, and whether each begins a sentence.
fn words_of(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut end = 0;
    text.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| word.len() > 1)
        .map(move |word| {
            let at = word.as_ptr() as usize - text.as_ptr() as usize;
            let between = &text[end..at];
            let first = end == 0 || between.contains(['.', '!', '?', ':', '\n', '\\', '>', '-', '"', '(']);
            end = at + word.len();
            (word, first)
        })
}

/// The sounds of a word that a language can't write its own way much: its consonants, in Latin.
fn sounds(word: &str) -> Vec<char> {
    const RUSSIAN: &str = "бвгґджзйклмнпрстфхцчшщ";
    const LATIN: &str = "bvggdjzjklmnprstfhccss";
    let word = word
        .to_lowercase()
        .replace("ph", "f")
        .replace("th", "t")
        .replace("sh", "s")
        .replace("ch", "c");
    let word = word.replace('x', "ks").replace("ck", "k");
    let letter = |c: char| {
        RUSSIAN
            .chars()
            .position(|r| r == c)
            .and_then(|at| LATIN.chars().nth(at))
            .unwrap_or(c)
    };
    let alike = |c: char| match c {
        'c' | 'q' | 'g' | 'h' => 'k',
        'z' => 's',
        'w' => 'v',
        'j' => 'y',
        c => c,
    };
    let mut out: Vec<char> = word
        .chars()
        .map(letter)
        .map(alike)
        .filter(|c| "bdfklmnprstv".contains(*c))
        .collect();
    out.dedup();
    out
}

/// The translator has only written the word down by its sound, or left it: it doesn't know it.
pub fn only_respelled(word: &str, translated: &str) -> bool {
    let (from, to) = (sounds(word), sounds(translated));
    let mut row: Vec<usize> = (0..=to.len()).collect();
    for (i, a) in from.iter().enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for (j, b) in to.iter().enumerate() {
            let changed = before + usize::from(a != b);
            before = row[j + 1];
            row[j + 1] = changed.min(before + 1).min(row[j] + 1);
        }
    }
    translated.split_whitespace().count() == 1 && row[to.len()] * 3 <= from.len().max(to.len())
}

/// The made-up names in the texts of a mod; `translate` is asked about each word that may be one.
pub fn find(texts: &[Text], words: &Words, translate: &(dyn Fn(&str) -> String + Sync)) -> BTreeSet<String> {
    let (mut found, mut large, mut small) = (BTreeSet::new(), HashMap::new(), HashMap::new());
    for text in texts {
        let label = text.path.to_lowercase().ends_with("label");
        for (word, first) in words_of(&text.text) {
            let mut letters = word.chars();
            let capital = letters.next().is_some_and(|c| c.is_ascii_uppercase());
            if !capital {
                *small.entry(word.to_string()).or_insert(0) += 1;
                continue;
            }
            *large.entry(word.to_string()).or_insert(0) += 1;
            if word.len() > 2 && letters.any(|c| c.is_ascii_lowercase()) && (!first || label) {
                found.insert(word.to_string());
            }
        }
    }
    // A name may be written small now and then: `Mugirl milk`, `mugirl`.
    let count = |of: &HashMap<String, usize>, word: &str| of.get(word).copied().unwrap_or(0);
    found
        .retain(|word: &String| count(&large, word) > 3 * count(&small, &word.to_lowercase()) && !words.ordinary(word));
    // Two capitals inside a word, `StK`, `MainTab`: nobody writes an ordinary one so.
    let joined = |word: &str| word.chars().skip(1).any(char::is_uppercase);
    let asked = |word: &String| joined(word) || only_respelled(word, &translate(&word.to_lowercase()));
    found.into_par_iter().filter(asked).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_up_names_are_told_from_ordinary_words() {
        let text = |path: &str, text: &str| Text {
            kind: "ThingDef".into(),
            path: path.into(),
            text: text.into(),
        };
        let vocabulary = "\n\u{b}\u{2581}rifle\u{15}xx\u{2581}forge\u{15}\u{2581}hammer\u{15}\u{2581}the\u{15}";
        let words = Words::new(vocabulary.as_bytes(), &[text("Beer.label", "warm beer, stop, war")]);
        let texts = [
            text("A.label", "Zorblax Rifle"),
            text(
                "A.description",
                "Forged by the Aliaile. Someword begins it. The Warhammer of Beer, Stopped. arquebus of the Midnight",
            ),
            text("B.label", "Arquebus"),
        ];
        let translate = |word: &str| match word {
            "aliaile" => "алиаиле".to_string(),
            "zorblax" => "зорблакс".to_string(),
            _ => "полночь".to_string(),
        };
        let found: Vec<String> = find(&texts, &words, &translate).into_iter().collect();
        assert_eq!(found, ["Aliaile", "Zorblax"]);
    }
}
