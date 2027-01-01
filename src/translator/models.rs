//! The translation models of Firefox: which one a pair of languages needs, its download from
//! Mozilla's open registry, and the engine that runs it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use fxtranslate::engine::Engine;

use crate::i18n::tr;

/// Every model Mozilla has trained: where it is, how good, and the hash of its file.
const REGISTRY: &str =
    "https://storage.googleapis.com/moz-fx-translations-data--303e-prod-translations-data/db/models.json";

/// In the program's own folder, like SteamCMD: the game's data may be anywhere.
pub fn folder() -> PathBuf {
    crate::game_install::manager_data_dir().join("translator")
}

/// The models from one language to another: Mozilla's all go to English or from it.
pub fn pairs(from: &str, to: &str) -> Vec<String> {
    match (from, to) {
        _ if from == to => Vec::new(),
        ("en", _) | (_, "en") => vec![format!("{from}-{to}")],
        _ => vec![format!("{from}-en"), format!("en-{to}")],
    }
}

const MODEL: &str = "model.bin";
/// The words of the original and of the translation; one file for both with most models.
const WORDS: [&str; 2] = ["from.spm", "to.spm"];

pub fn installed(folder: &Path, pair: &str) -> bool {
    let dir = folder.join(pair);
    [MODEL, WORDS[0], WORDS[1]].iter().all(|file| dir.join(file).is_file())
}

/// How many bytes the model of a pair takes, if it is there.
pub fn size(folder: &Path, pair: &str) -> Option<u64> {
    let dir = folder.join(pair);
    let of = |file: &str| Some(std::fs::metadata(dir.join(file)).ok()?.len());
    Some(of(MODEL)? + of(WORDS[0])? + of(WORDS[1])?)
}

/// Deletes the model of a pair; it can be downloaded again.
pub fn remove(folder: &Path, pair: &str) -> Result<(), String> {
    let dir = folder.join(pair);
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The engine's fast code asks nothing of the processor itself: a PC has what it needs since about
/// 2013, a Mac since the M2.
pub fn processor_fits() -> bool {
    #[cfg(target_arch = "x86_64")]
    let fits = std::arch::is_x86_feature_detected!("avx2");
    #[cfg(target_arch = "aarch64")]
    let fits = std::arch::is_aarch64_feature_detected!("i8mm");
    fits
}

/// Bytes come and all of them, for a bar.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

/// A model of the registry: the best of the ones Firefox itself uses.
struct Found {
    base: String,
    model: String,
    words: [String; 2],
    sha256: String,
}

fn find(registry: &str, pair: &str) -> Option<Found> {
    let all: serde_json::Value = serde_json::from_str(registry).ok()?;
    let rank = |m: &serde_json::Value| {
        let of = |key: &str| m[key].as_str().unwrap_or_default().to_string();
        let size = ["tiny", "base-memory", "base"]
            .iter()
            .position(|a| *a == of("architecture"));
        (of("releaseStatus").starts_with("Release"), size)
    };
    let best = all["models"][pair].as_array()?.iter().max_by_key(|m| rank(m))?;
    let file = |name: &str| best["files"][name]["path"].as_str().map(str::to_string);
    let one = file("vocab");
    Some(Found {
        base: all["baseUrl"]
            .as_str()
            .filter(|url| url.starts_with("https://"))?
            .to_string(),
        model: file("model")?,
        words: [file("srcVocab").or_else(|| one.clone())?, file("trgVocab").or(one)?],
        sha256: best["files"]["model"]["uncompressedHash"].as_str()?.to_string(),
    })
}

/// Reads an address whole, counting it.
fn get(url: &str, progress: &Progress, stop: &AtomicBool) -> Result<Vec<u8>, String> {
    const LIMIT: u64 = 300 * 1024 * 1024;
    let failed = |e: &dyn std::fmt::Display| format!("{e}");
    // No limit on the whole time: the file is big, and a line may be slow.
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(15))
        .build();
    let answer = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        other => failed(&other),
    })?;
    let size = answer
        .header("Content-Length")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    progress.total.fetch_add(size, Ordering::Relaxed);
    let mut reader = answer.into_reader().take(LIMIT);
    let (mut out, mut part) = (Vec::new(), vec![0; 64 * 1024]);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(tr!("остановлено", "stopped", "已停止").to_string());
        }
        match reader.read(&mut part).map_err(|e| failed(&e))? {
            0 => return Ok(out),
            n => {
                out.extend_from_slice(&part[..n]);
                progress.done.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
    }
}

fn unpack(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut inside = flate2::read::GzDecoder::new(bytes).take(1024 * 1024 * 1024);
    inside.read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Downloads the model of a pair (blocking). It is in its place only when all of it is.
pub fn download(folder: &Path, pair: &str, progress: &Progress, stop: &AtomicBool) -> Result<(), String> {
    let registry = get(REGISTRY, &Progress::default(), stop)?;
    let registry = String::from_utf8_lossy(&registry);
    let found = find(&registry, pair).ok_or_else(|| {
        tr!(
            "для пары {} модели нет",
            "there is no model for {}",
            "没有适用于 {} 的模型",
            pair
        )
    })?;
    let file = |path: &str| unpack(&get(&format!("{}/{path}", found.base), progress, stop)?);
    let model = file(&found.model)?;
    let digest = ring::digest::digest(&ring::digest::SHA256, &model);
    let hash: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if !hash.eq_ignore_ascii_case(&found.sha256) {
        return Err(tr!(
            "файл модели пришёл повреждённым",
            "the model's file came damaged",
            "模型文件已损坏"
        )
        .to_string());
    }
    let from = file(&found.words[0])?;
    let to = if found.words[0] == found.words[1] {
        from.clone()
    } else {
        file(&found.words[1])?
    };

    let place = folder.join(pair);
    let fresh = folder.join(format!("{pair}.new"));
    let failed = |e: std::io::Error| format!("{}: {e}", place.display());
    let _ = std::fs::remove_dir_all(&fresh);
    std::fs::create_dir_all(&fresh).map_err(failed)?;
    for (name, bytes) in [(MODEL, &model), (WORDS[0], &from), (WORDS[1], &to)] {
        std::fs::write(fresh.join(name), bytes).map_err(failed)?;
    }
    let _ = std::fs::remove_dir_all(&place);
    std::fs::rename(&fresh, &place).map_err(failed)
}

/// The file with the words the translator from English knows.
pub fn vocabulary(folder: &Path, to: &str) -> Vec<u8> {
    std::fs::read(folder.join(format!("en-{to}")).join(WORDS[0])).unwrap_or_default()
}

/// The player's words not to translate, one for all mods.
pub fn words_file() -> PathBuf {
    folder().join("words.txt")
}

/// The engines of the pairs on the way from one language to another.
pub struct Translator(Vec<Engine>);

impl Translator {
    /// Without the list of likely words that comes with a model: with it the engine is no faster on
    /// short texts, and picks wrong endings (29 December 2026, `fxtranslate` 0.5.1).
    pub fn load(folder: &Path, pairs: &[String]) -> Result<Self, String> {
        let engine = |pair: &String| {
            let dir = folder.join(pair);
            let read = |file: &str| std::fs::read(dir.join(file)).map_err(|e| format!("{pair}: {e}"));
            Engine::from_bytes(&read(MODEL)?, &read(WORDS[0])?, &read(WORDS[1])?).map_err(|e| format!("{pair}: {e}"))
        };
        Ok(Self(pairs.iter().map(engine).collect::<Result<_, _>>()?))
    }

    pub fn translate(&self, text: &str) -> String {
        self.0
            .iter()
            .fold(text.to_string(), |text, engine| engine.translate_long(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_tells_its_size_and_can_be_deleted() {
        let dir = std::env::temp_dir().join(format!("rwmm_models_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (pair, bytes) in [("en-ru", 10), ("zh-en", 20)] {
            std::fs::create_dir_all(dir.join(pair)).unwrap();
            for file in [MODEL, WORDS[0], WORDS[1]] {
                std::fs::write(dir.join(pair).join(file), vec![0; bytes]).unwrap();
            }
        }
        assert_eq!(size(&dir, "en-ru"), Some(30));
        remove(&dir, "en-ru").unwrap();
        assert_eq!((size(&dir, "en-ru"), size(&dir, "zh-en")), (None, Some(60)));
        assert!(remove(&dir, "en-ru").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pair_goes_through_english_and_takes_the_best_model() {
        assert_eq!(pairs("en", "ru"), ["en-ru"]);
        assert_eq!(pairs("zh", "ru"), ["zh-en", "en-ru"]);
        assert!(pairs("ru", "ru").is_empty());
        let model = |status: &str, size: &str, words: &str| {
            format!(
                r#"{{"architecture":"{size}","releaseStatus":{status},"files":{{"model":{{"path":"{size}.gz","uncompressedHash":"ab"}},{words}}}}}"#
            )
        };
        let one = r#""vocab":{"path":"v.gz"}"#;
        let two = r#""srcVocab":{"path":"s.gz"},"trgVocab":{"path":"t.gz"}"#;
        let list = [
            model("null", "base", one),
            model("\"Release\"", "tiny", one),
            model("\"Release Android\"", "base-memory", two),
        ];
        let registry = format!(
            r#"{{"baseUrl":"https://a.b","models":{{"en-ru":[{}]}}}}"#,
            list.join(",")
        );
        let found = find(&registry, "en-ru").unwrap();
        assert_eq!(
            (found.model.as_str(), found.words),
            ("base-memory.gz", ["s.gz".to_string(), "t.gz".to_string()])
        );
        assert!(find(&registry, "en-xx").is_none());
        assert!(find(&registry.replace("https:", "http:"), "en-ru").is_none());
    }
}
