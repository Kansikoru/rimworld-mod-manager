use crate::models::{is_protected_package_id, ModInfo};
use std::collections::HashMap;

/// Main classification and linking method for RimWorld mods.
/// Evaluates folder structure, packageId patterns, title keywords, and loadAfter dependencies
/// to accurately distinguish base/content mods from translation mods.
pub fn classify_and_link_translations(mods: &mut [ModInfo]) {
    // 1. Build map of package_id -> index and cleaned_name -> package_id
    let mut id_to_index = HashMap::new();
    let mut name_to_id = HashMap::new();

    for (i, m) in mods.iter().enumerate() {
        let id_lower = m.package_id.to_lowercase();
        id_to_index.insert(id_lower.clone(), i);
        // A translation names its mod without the `_steam` of a second copy.
        let steam_copy = id_lower.ends_with("_steam") && m.origin == crate::models::ModOrigin::Workshop;
        if steam_copy {
            name_to_id.entry(clean_name(&m.name)).or_insert(id_lower);
        } else {
            name_to_id.insert(clean_name(&m.name), id_lower);
        }
    }

    // 2. Identify translation mods
    for m in mods.iter_mut() {
        // The one for all mods goes with none of them.
        let ours = m.package_id.eq_ignore_ascii_case(crate::translator::pack::PACKAGE_ID);
        if is_protected_package_id(&m.package_id) || ours {
            m.is_translation_mod = false;
            m.translation_of = None;
            m.parent_package_id = None;
            continue;
        }

        m.is_translation_mod = detect_is_translation(m);
        m.translation_of = (m.is_translation_mod || reads_like_translation(m))
            .then(|| find_parent_package_id(m, &id_to_index, &name_to_id))
            .flatten();
        m.parent_package_id = m.translation_of.clone().filter(|_| m.is_translation_mod);
    }
}

/// A translation by its name that the strict rule doesn't take for one, because it brings a
/// compatibility patch, translated textures or whole Defs along. Good enough for the category
/// and for knowing that a mod is translated: nothing is deleted by it. It also needs a mod on disk it belongs to.
fn reads_like_translation(m: &ModInfo) -> bool {
    let name = m.name.to_lowercase();
    let marked = crate::models::has_translation_keyword(&name) || crate::models::is_mod_name_translation_tagged(&name);
    // "ru", "Russian": a flag, a faction or a weapon pack may be called that too, so there
    // must be a language inside, and no Defs.
    let language = crate::models::has_ru_tag_or_keyword(&name)
        || crate::models::has_zh_tag_or_keyword(&name)
        || crate::models::has_de_tag_or_keyword(&name)
        || crate::models::has_fr_tag_or_keyword(&name);
    if m.has_defs {
        marked && !m.has_assemblies
    } else {
        marked || (language && !m.languages.is_empty())
    }
}

/// Determines whether a mod is a pure translation/localization mod.
///
/// The result is used to offer deleting the mod, so the rules are strict:
/// a false "not a translation" is harmless, a false "translation" deletes a working mod.
/// 1. A mod with Defs/, Patches/, Textures/, Sounds/, AssetBundles/... is never a translation.
/// 2. A translation always ships a Languages/ folder.
/// 3. Without DLLs (only About/ + Languages/) it is a translation.
/// 4. With DLLs it is a translation only if the title says so explicitly
///    (translation, русификатор, 汉化, zh-pack) or the package ID is translation-tagged and has a keyword.
pub fn detect_is_translation(m: &ModInfo) -> bool {
    if m.has_defs || m.has_other_content {
        return false;
    }
    if m.languages.is_empty() {
        return false;
    }
    if !m.has_assemblies {
        return true;
    }

    let name_lower = m.name.to_lowercase();
    let id_lower = m.package_id.to_lowercase();
    crate::models::has_explicit_translation_title_marker(&name_lower)
        || (crate::models::is_package_id_translation(&id_lower) && crate::models::has_translation_keyword(&name_lower))
}

/// Finds the parent / mother mod that this translation mod translates.
pub fn find_parent_package_id(
    m: &ModInfo,
    id_to_index: &HashMap<String, usize>,
    name_to_id: &HashMap<String, String>,
) -> Option<String> {
    let id_lower = m.package_id.to_lowercase();

    // 0. What it needs, then what it loads after. A translation often lists what its mod needs as
    // well, Harmony first: the mod is the one it is called after, or the first that isn't a library.
    let named = m.dependencies.iter().chain(&m.load_after).chain(&m.force_load_after);
    let mods: Vec<(&String, String)> = named
        .map(|id| (id, id.to_lowercase()))
        .filter(|(_, id)| !is_protected_package_id(id) && *id != id_lower && id_to_index.contains_key(id))
        .collect();
    let own_name = clean_name(&m.name);
    let called = |id: &String| {
        let names = name_to_id.iter().filter(|(_, of)| *of == id).map(|(name, _)| name);
        names
            .filter(|name| own_name.contains(name.as_str()))
            .map(|name| name.chars().count())
            .find(|n| *n > 3)
    };
    let library = |id: &str| id.starts_with("ludeon.rimworld") || crate::models::OPTIMIZER_BLACKLIST.contains(&id);
    let best = mods
        .iter()
        .rev()
        .filter_map(|one| Some((called(&one.1)?, one)))
        .max_by_key(|(n, _)| *n)
        .map(|(_, one)| one);
    let best = best
        .or_else(|| mods.iter().find(|(_, id)| !library(id)))
        .or(mods.first());
    if let Some((id, _)) = best {
        return Some((*id).clone());
    }

    // 2. Strip package ID suffixes (e.g. "latta.devl10n.zh" -> "latta.devl10n")
    for suffix in &[
        ".zh.hc",
        ".zh",
        ".ru",
        ".chs",
        ".cht",
        ".translation",
        "_zh",
        "_ru",
        ".trans",
        ".locale",
    ] {
        if let Some(stripped) = id_lower.strip_suffix(suffix) {
            if id_to_index.contains_key(stripped) && stripped != id_lower {
                return Some(stripped.to_string());
            }
        }
    }

    // 3. Strip package ID prefixes (e.g. "zh.rh2bcdfirstaid" -> "rh2.bcd.first.aid" via stripped check)
    for prefix in &["zh.", "rwzh.", "ru.", "chs."] {
        if let Some(stripped) = id_lower.strip_prefix(prefix) {
            // Direct stripped match
            if id_to_index.contains_key(stripped) && stripped != id_lower {
                return Some(stripped.to_string());
            }
            // Dot-ignoring match: compare alphanumeric
            let stripped_clean = clean_name(stripped);
            for existing_id in id_to_index.keys() {
                if existing_id != &id_lower && clean_name(existing_id) == stripped_clean {
                    return Some(existing_id.clone());
                }
            }
        }
    }

    // 4. Strip name suffixes (e.g. "Down For Me_zh" -> "Down For Me")
    let cleaned_name = extract_base_mod_name(&m.name);
    if let Some(parent_id) = name_to_id.get(&cleaned_name) {
        if parent_id != &id_lower {
            return Some(parent_id.clone());
        }
    }

    None
}

/// Normalizes a name by keeping only alphanumeric characters in lowercase.
pub fn clean_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

static BRACKET_TAG_RE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\[(ru|zh|cn|chs|cht|fr|de)\]|\((ru|zh|cn)\)").unwrap());

/// Extracts the candidate base mod title by stripping translation tags and suffixes.
pub fn extract_base_mod_name(name: &str) -> String {
    let mut s = BRACKET_TAG_RE.replace_all(name, "").into_owned();

    // Strip suffixes like _zh, _ru, CHS, Translation
    let lower = s.to_lowercase();
    for suffix in &[
        "_zh",
        "_ru",
        " chs",
        " cht",
        " zh",
        " ru",
        " translation",
        " перевод",
        " русификатор",
    ] {
        if let Some(idx) = lower.rfind(suffix) {
            // Lower case may take more or fewer bytes ("İ", "ẞ"): the place in `lower` is not
            // the one in `s`, and may even be inside a letter of it.
            let mut lower_at = 0;
            let cut = s.char_indices().find_map(|(at, c)| {
                let reached = lower_at >= idx;
                lower_at += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                reached.then_some(at)
            });
            s.truncate(cut.unwrap_or(s.len()));
            break;
        }
    }

    clean_name(&s)
}

static GENERIC_MOD_WORDS: &[&str] = &[
    "the",
    "a",
    "an",
    "and",
    "or",
    "of",
    "for",
    "in",
    "on",
    "at",
    "to",
    "mod",
    "edition",
    "version",
    "pack",
    "framework",
    "expanded",
    "core",
    "repack",
    "updated",
    "continued",
    "unofficial",
    "addon",
];

static BRACKET_STRIP_RE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\[[^\]]*\]|\([^\)]*\)").unwrap());

/// Extracts core meaningful keywords from a mod name, ignoring stop words and bracket tags.
pub fn extract_key_tokens(name: &str) -> Vec<String> {
    let stripped = BRACKET_STRIP_RE.replace_all(name, " ");
    let words: Vec<String> = stripped
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();

    let meaningful: Vec<String> = words
        .iter()
        .filter(|w| w.len() >= 2 && !GENERIC_MOD_WORDS.contains(&w.as_str()))
        .cloned()
        .collect();

    if meaningful.is_empty() {
        words.into_iter().filter(|w| w.len() >= 2).collect()
    } else {
        meaningful
    }
}

/// Checks if a candidate translation title matches the base mod's title using token overlap.
pub fn matches_base_mod_title(base_mod_name: &str, candidate_title: &str) -> (bool, i32) {
    let base_lower = base_mod_name.trim().to_lowercase();
    let cand_lower = candidate_title.trim().to_lowercase();

    // Direct whole phrase match
    if cand_lower.contains(&base_lower) {
        return (true, 100);
    }

    let base_tokens = extract_key_tokens(base_mod_name);
    if base_tokens.is_empty() {
        return (false, 0);
    }

    let cand_tokens: std::collections::HashSet<String> = candidate_title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();

    let mut matched_count = 0;
    for t in &base_tokens {
        if cand_tokens.contains(t) || (t.len() >= 4 && cand_tokens.iter().any(|cw| cw.contains(t.as_str()))) {
            matched_count += 1;
        }
    }

    let total = base_tokens.len();
    let match_ok = if total == 1 {
        matched_count == 1
    } else if total == 2 {
        matched_count == 2
    } else {
        (matched_count as f32 / total as f32) >= 0.65
    };

    if !match_ok {
        return (false, 0);
    }

    let mut score = 50;
    if matched_count == total {
        score += 30;
    }
    if !base_tokens.is_empty() && cand_lower.contains(&base_tokens[0]) {
        score += 20;
    }

    (true, score)
}

/// Checks whether the candidate Workshop item is simply the base mod itself.
pub fn is_candidate_base_mod_itself(
    candidate_title: &str,
    candidate_steam_id: &str,
    base_name: &str,
    base_steam_id: Option<&str>,
) -> bool {
    if let Some(base_sid) = base_steam_id {
        if !candidate_steam_id.is_empty() && base_sid == candidate_steam_id {
            return true;
        }
    }
    candidate_title.trim().eq_ignore_ascii_case(base_name.trim())
}

/// Checks whether a title contains indicators of being a translation mod.
pub fn is_translation_title(title: &str) -> bool {
    let lower = title.to_lowercase();
    crate::models::has_translation_keyword(&lower)
        || crate::models::is_mod_name_translation_tagged(&lower)
        || crate::models::has_ru_tag_or_keyword(&lower)
        || crate::models::has_zh_tag_or_keyword(&lower)
        || crate::models::has_de_tag_or_keyword(&lower)
        || crate::models::has_fr_tag_or_keyword(&lower)
        || lower.contains("übersetzung")
        || lower.contains("traduction")
        || crate::models::contains_cyrillic(title)
        // A language marker of any language on offer ("日本語", "[PL]", "Português").
        || crate::models::TranslationTargetLang::POPULAR
            .iter()
            .any(|lang| lang.matches_workshop_item(title, &[]))
}

/// Stricter name check for the modpack-wide search: the whole mod name is in the title
/// ("Vanilla Expanded Framework" in "Vanilla Expanded Framework - Russian"), or every
/// meaningful word of it is. Partial overlaps like "Alpha Beta Gamma" vs "Alpha Delta" don't count.
pub fn title_names_mod(base_mod_name: &str, candidate_title: &str) -> bool {
    let base = clean_name(base_mod_name);
    if base.len() >= 3 && clean_name(candidate_title).contains(&base) {
        return true;
    }
    // Every word counts here ("Expanded", "Framework" tell mods apart), only function words are skipped.
    const SKIP: &[&str] = &["the", "a", "an", "and", "or", "of", "for", "in", "on", "at", "to", "by"];
    let tokens: Vec<String> = BRACKET_STRIP_RE
        .replace_all(base_mod_name, " ")
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| !w.is_empty() && !SKIP.contains(&w.as_str()))
        .collect();
    if tokens.is_empty() {
        return false;
    }
    let cand: std::collections::HashSet<String> = candidate_title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    tokens.iter().all(|t| cand.contains(t))
}

/// Translations of one mod for the modpack-wide search: the usual language and translation
/// checks, a strict name match, and nothing the user is already subscribed to.
pub fn translations_for_mod(
    items: Vec<crate::workshop_search::WorkshopItemResult>,
    base_name: &str,
    base_steam_id: Option<&str>,
    target_lang: crate::models::TranslationTargetLang,
    installed_steam_ids: &std::collections::HashSet<String>,
) -> Vec<crate::workshop_search::WorkshopItemResult> {
    filter_and_rank_workshop_translations(items, base_name, base_steam_id, target_lang)
        .into_iter()
        .filter(|item| title_names_mod(base_name, &item.title) && !installed_steam_ids.contains(&item.id))
        .collect()
}

/// One of the mod's translations among these Workshop items is already on disk.
pub fn translation_installed(
    items: &[crate::workshop_search::WorkshopItemResult],
    base_name: &str,
    base_steam_id: Option<&str>,
    target_lang: crate::models::TranslationTargetLang,
    installed_steam_ids: &std::collections::HashSet<String>,
) -> bool {
    let on_disk: Vec<_> = items
        .iter()
        .filter(|i| installed_steam_ids.contains(&i.id))
        .cloned()
        .collect();
    filter_and_rank_workshop_translations(on_disk, base_name, base_steam_id, target_lang)
        .iter()
        .any(|item| title_names_mod(base_name, &item.title))
}

/// Strictly filters and ranks Workshop translation items against a base mod and target language.
pub fn filter_and_rank_workshop_translations(
    items: Vec<crate::workshop_search::WorkshopItemResult>,
    base_name: &str,
    base_steam_id: Option<&str>,
    target_lang: crate::models::TranslationTargetLang,
) -> Vec<crate::workshop_search::WorkshopItemResult> {
    let mut valid_items = Vec::new();

    for mut item in items {
        // 1. Must not be the base mod itself
        if is_candidate_base_mod_itself(&item.title, &item.id, base_name, base_steam_id) {
            continue;
        }

        // 2. Must match the target language
        if !target_lang.matches_workshop_item(&item.title, &item.tags) {
            continue;
        }

        // 3. Must match the base mod title
        let (matches_name, mut score) = matches_base_mod_title(base_name, &item.title);
        if !matches_name {
            continue;
        }

        // 4. Must have translation indicators
        if !item.is_translation && !is_translation_title(&item.title) {
            continue;
        }

        // Add bonus score
        if item.tags.iter().any(|t| t.eq_ignore_ascii_case("Translation")) {
            score += 15;
        }
        let suffix = target_lang.search_suffix().to_lowercase();
        if !suffix.is_empty() && item.title.to_lowercase().contains(&suffix) {
            score += 15;
        }
        if crate::models::contains_cyrillic(&item.title) && target_lang == crate::models::TranslationTargetLang::Ru {
            score += 15;
        }

        item.score = score;
        valid_items.push(item);
    }

    // Sort descending by relevance score
    valid_items.sort_by_key(|b| std::cmp::Reverse(b.score));

    valid_items
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 31.12.2026: the translation of Mana Odyssey was taken for one of Harmony, and the mod for one
    /// without a translation.
    #[test]
    fn a_translation_belongs_to_the_mod_it_is_called_after() {
        let a_mod = |id: &str, name: &str, needs: &[&str]| ModInfo {
            package_id: id.into(),
            name: name.into(),
            dependencies: needs.iter().map(|id| id.to_string()).collect(),
            ..Default::default()
        };
        let translation = |id: &str, name: &str, needs: &[&str]| ModInfo {
            languages: vec!["Russian".into()],
            ..a_mod(id, name, needs)
        };
        let (harmony, dlc) = ("brrainz.harmony", "Ludeon.RimWorld.Royalty");
        let mut mods = vec![
            a_mod(harmony, "Harmony", &[]),
            a_mod(dlc, "Royalty", &[]),
            a_mod("jc.mana", "MANA ODYSSEY", &[]),
            a_mod("jc.addon", "Mana Odyssey: Addon", &[]),
            a_mod("x.terrors", "Terrors of the Rim", &[]),
            translation(
                "ru.a",
                "MANA ODYSSEY [RU] — Русский перевод",
                &[harmony, dlc, "JC.Mana"],
            ),
            translation("ru.b", "Mana Odyssey: Addon RU", &["jc.mana", "jc.addon"]),
            translation("ru.c", "Ужасы", &[dlc, "x.terrors"]),
            translation("ru.d", "Harmony RU", &[harmony]),
        ];
        classify_and_link_translations(&mut mods);
        let of: Vec<Option<&str>> = mods[5..].iter().map(|m| m.translation_of.as_deref()).collect();
        assert_eq!(
            of,
            [Some("JC.Mana"), Some("jc.addon"), Some("x.terrors"), Some(harmony)]
        );
    }

    /// Real mods of 30.11.2026 that the strict rule doesn't take for translations:
    /// name, languages, Defs, DLLs, whether a mod they depend on is there.
    #[test]
    fn translations_with_patches_get_the_category() {
        let translations = [
            ("World Domination 2.0 RUS", 1, false, false),
            ("Vanilla Books Expanded Russian Language Pack", 1, false, false),
            ("Русский язык для Alpha Animals", 1, false, false),
            ("Vanilla Backstories Expanded Russian Language Pack", 1, true, false),
            (
                "Big and Small Races и Prerequisites Framework (Russian Language Pack)",
                0,
                false,
                false,
            ),
            ("Vanilla Quests Expanded - Cryptoforge[RU]", 0, true, false),
            ("Vanilla Gravship Expanded - Chapter 1 Russian", 1, false, false),
            ("Alpha Random ru", 1, false, false),
            ("ISEKAI RPG LEVELING ru th pr", 4, false, true),
            ("Big and Small - Vampires and the Undead [rus]", 1, false, false),
            ("Leo - Events Russian Language", 1, false, false),
            ("ISEKAI RPG LEVELING - Full Russian Translation", 1, false, true),
            ("Alpha Props - Ship Parts - Русский перевод", 0, false, false),
            (
                "Vanilla Storytellers Expanded - Winston Waves - Русский перевод",
                0,
                false,
                true,
            ),
            ("[RUS] Big and Small - Framework", 2, false, true),
        ];
        let others = [
            (
                "The Dead Man's Switch - GuardianCorps 失能机关扩展-戍卫兵团",
                3,
                true,
                true,
            ),
            ("[KCB] Liftoff Effects (이륙 이펙트)", 6, true, true),
            ("LunarFramework Harmony 3 兼容修复", 0, false, true),
            ("Rimsenal Style Pack - French", 1, true, false),
            ("Russian: Adaptive Storage Framework", 3, true, true),
            // Made up: content that is Russian, not in Russian.
            ("Russian Weapons", 0, true, false),
            ("Rus Flags Retexture", 0, false, false),
        ];
        let parent = make_test_mod("some.parent", "Some Parent");
        let make = |(name, langs, defs, dll): (&str, usize, bool, bool)| ModInfo {
            languages: vec!["Russian".to_string(); langs],
            has_defs: defs,
            has_assemblies: dll,
            has_other_content: true,
            has_patches: true,
            load_after: vec!["some.parent".into()],
            ..make_test_mod("some.translation", name)
        };
        for (case, expected) in translations
            .map(|c| (c, true))
            .into_iter()
            .chain(others.map(|c| (c, false)))
        {
            let mut mods = vec![parent.clone(), make(case)];
            classify_and_link_translations(&mut mods);
            assert_eq!(mods[1].translation_of.is_some(), expected, "{}", case.0);
            let translation = vec![crate::categories::ModCategory::Translation];
            assert_eq!(
                crate::categories::compute_categories(&mods[1], 0) == translation,
                expected,
                "{}",
                case.0
            );
            // Never to be deleted with "all translations": it has more than a language inside.
            assert!(!mods[1].is_translation_mod, "{}", case.0);
            // Without the mod it belongs to, it's a mod of its own.
            let mut alone = vec![make(case)];
            classify_and_link_translations(&mut alone);
            assert!(alone[0].translation_of.is_none(), "{}", case.0);
        }
    }

    /// Live, read-only: `cargo test real_unrecognized_translations -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_unrecognized_translations() {
        let paths = crate::steam::detect_steam_paths();
        let mut mods =
            crate::scanner::scan_mods(paths.workshop_path.as_deref(), paths.local_mods_path.as_deref(), None);
        classify_and_link_translations(&mut mods);
        let strict = mods.iter().filter(|m| m.is_translation_mod).count();
        println!("{} mods, {strict} translations by the strict rule", mods.len());
        for m in mods.iter().filter(|m| !m.is_translation_mod) {
            let name = m.name.to_lowercase();
            let marked = is_translation_title(&m.name)
                || crate::models::is_package_id_translation(&m.package_id.to_lowercase())
                || crate::models::has_translation_keyword(&name);
            if marked {
                println!(
                    "{} {} | {} | langs {} defs {} ({}) dll {} patches {} textures {} other {} | deps {} after {} cat {:?}",
                    if m.translation_of.is_some() { "+" } else { "-" },
                    m.name,
                    m.package_id,
                    m.languages.len(),
                    m.has_defs,
                    m.def_stats.total_defs,
                    m.has_assemblies,
                    m.has_patches,
                    m.has_textures,
                    m.has_other_content,
                    m.dependencies.len(),
                    m.load_after.len(),
                    crate::categories::compute_categories(m, 0)
                );
            }
        }
    }
    use crate::models::{ModInfo, ModOrigin};
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn make_test_mod(id: &str, name: &str) -> ModInfo {
        ModInfo {
            package_id: id.to_string(),
            name: name.to_string(),
            name_lower: name.to_lowercase(),
            author: "Author".to_string(),
            description: "Desc".to_string(),
            dir_path: PathBuf::new(),
            preview_path: None,
            supported_versions: vec![],
            load_after: vec![],
            force_load_after: vec![],
            load_before: vec![],
            force_load_before: vec![],
            dependencies: vec![],
            origin: ModOrigin::Local,
            languages: vec![],
            is_translation_mod: false,
            parent_package_id: None,
            steam_item_id: None,
            has_defs: false,
            has_assemblies: false,
            has_other_content: false,
            ..Default::default()
        }
    }

    fn with_langs(mut m: ModInfo) -> ModInfo {
        m.languages = vec!["Russian".to_string()];
        m
    }

    #[test]
    fn test_detect_is_translation() {
        let m = with_langs(make_test_mod("foo.bar", "Foo Bar"));
        assert!(detect_is_translation(&m), "Pure language mod");

        let mut m = make_test_mod("foo.bar", "Foo Bar");
        m.has_defs = true;
        m.has_assemblies = true;
        assert!(!detect_is_translation(&m), "Normal content mod");

        let m = make_test_mod("foo.bar.ru", "Foo Bar 汉化");
        assert!(!detect_is_translation(&m), "No Languages folder -> never a translation");

        let m = with_langs(make_test_mod("foo.bar.ru", "Foo Bar"));
        assert!(detect_is_translation(&m), "Package ID suffix .ru, only Languages");

        let mut m = with_langs(make_test_mod("foo.bar.ru", "Foo Bar"));
        m.has_assemblies = true;
        assert!(
            !detect_is_translation(&m),
            "Package ID suffix .ru WITH assemblies (no kw)"
        );

        m.name = "Foo Bar русификатор".to_string();
        assert!(
            detect_is_translation(&m),
            "Package ID suffix .ru WITH assemblies (with kw)"
        );

        let m = with_langs(make_test_mod("foo.bar", "Foo Bar 汉化"));
        assert!(detect_is_translation(&m), "Keyword in name 汉化");

        let mut m = with_langs(make_test_mod("foo.bar.trans", "Foo Bar translation"));
        m.has_assemblies = true;
        assert!(detect_is_translation(&m), "Mod with DLL but translation in name");
    }

    #[test]
    fn content_mods_are_never_translations() {
        let mut patch_mod = with_langs(make_test_mod("someone.compatpatch", "Some Compatibility Patch"));
        patch_mod.has_other_content = true; // Patches/
        assert!(!detect_is_translation(&patch_mod), "Patches + Languages is a patch mod");

        let mut retexture = with_langs(make_test_mod("someone.retexture.ru", "Retexture [RU]"));
        retexture.has_other_content = true; // Textures/
        assert!(
            !detect_is_translation(&retexture),
            "Textures + Languages is a retexture"
        );

        let mut defs_mod = with_langs(make_test_mod("someone.translation.tools", "Translation Tools"));
        defs_mod.has_defs = true;
        assert!(
            !detect_is_translation(&defs_mod),
            "Defs make it a content mod despite the name"
        );
    }

    #[test]
    fn test_find_parent_package_id() {
        let mut id_to_index = HashMap::new();
        let mut name_to_id = HashMap::new();

        id_to_index.insert("foo.bar".to_string(), 0);
        name_to_id.insert("foobar".to_string(), "foo.bar".to_string());

        let mut m = make_test_mod("foo.bar.ru", "Foo Bar Ru");
        m.load_after = vec!["foo.bar".to_string()];
        assert_eq!(
            find_parent_package_id(&m, &id_to_index, &name_to_id),
            Some("foo.bar".to_string()),
            "Via loadAfter"
        );

        let m = make_test_mod("foo.bar.ru", "Foo Bar Ru");
        assert_eq!(
            find_parent_package_id(&m, &id_to_index, &name_to_id),
            Some("foo.bar".to_string()),
            "Via suffix stripping"
        );

        let m = make_test_mod("zh.foo.bar", "Foo Bar ZH");
        assert_eq!(
            find_parent_package_id(&m, &id_to_index, &name_to_id),
            Some("foo.bar".to_string()),
            "Via prefix stripping"
        );

        let m = make_test_mod("unknown.mod.ru", "Unknown Mod");
        assert_eq!(
            find_parent_package_id(&m, &id_to_index, &name_to_id),
            None,
            "No match found"
        );
    }

    fn item(id: &str, title: &str, tags: &[&str]) -> crate::workshop_search::WorkshopItemResult {
        crate::workshop_search::WorkshopItemResult {
            id: id.into(),
            title: title.into(),
            preview_url: None,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            is_translation: tags.contains(&"Translation"),
            score: 0,
        }
    }

    #[test]
    fn modpack_search_shows_only_this_mod_in_this_language() {
        use crate::models::TranslationTargetLang as L;
        let found = vec![
            item("1", "Vanilla Expanded Framework - Russian", &["Translation"]),
            item("2", "Vanilla Expanded Framework", &["Mod"]), // the mod itself
            item("3", "Vanilla Expanded Framework - German", &["Translation"]),
            item("4", "Vanilla Furniture Expanded [RU]", &["Translation"]), // another mod
            item("5", "Vanilla Expanded Framework (Русский перевод)", &[]),
            item("6", "VEF Russian", &["Translation"]), // abbreviation: not the mod name
            item("7", "Vanilla Expanded Framework RU", &["Translation"]), // already subscribed
            item("8", "Rus Vanilla Expanded Framework", &["Translation"]),
        ];
        let installed: std::collections::HashSet<String> = ["7".to_string()].into_iter().collect();
        let ids: Vec<String> = translations_for_mod(found, "Vanilla Expanded Framework", Some("2"), L::Ru, &installed)
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
        for id in ["1", "5", "8"] {
            assert!(ids.contains(&id.to_string()), "{id} missing: {ids:?}");
        }
    }

    /// Live check against the Steam Workshop: `cargo test live_modpack_search -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_modpack_search() {
        use crate::models::TranslationTargetLang as L;
        let none = std::collections::HashSet::new();
        for (name, lang) in [
            ("Dubs Bad Hygiene", L::Ru),
            ("Vanilla Expanded Framework", L::Ru),
            ("Humanoid Alien Races", L::Ru),
            ("RimHUD", L::De),
            ("Allow Tool", L::Zh),
        ] {
            let raw = crate::workshop_search::search_steam_workshop(
                &format!("{name} {}", lang.search_suffix()),
                &Default::default(),
            )
            .unwrap();
            let total = raw.len();
            let kept = translations_for_mod(raw, name, None, lang, &none);
            println!("{name} [{}]: {total} found, kept {}", lang.label(), kept.len());
            for k in kept {
                println!("    {}  ({})", k.title, k.id);
            }
        }
    }

    #[test]
    fn languages_are_told_apart() {
        use crate::models::TranslationTargetLang as L;
        let is = |lang: L, title: &str| lang.matches_workshop_item(title, &[]);
        // Japanese uses Chinese characters too: kana decides.
        assert!(is(L::Ja, "Dubs Bad Hygiene 日本語化パッチ"));
        assert!(!is(L::Zh, "Dubs Bad Hygiene 日本語化パッチ"));
        assert!(is(L::Zh, "Dubs Bad Hygiene 简体中文汉化"));
        // Cyrillic alone is not Russian.
        assert!(is(L::Uk, "Dubs Bad Hygiene - Українська локалізація"));
        assert!(!is(L::Ru, "Dubs Bad Hygiene - Українська локалізація"));
        assert!(is(L::Ru, "Dubs Bad Hygiene - Русский перевод"));
        // Short codes count only as tags, not as English words.
        assert!(is(L::It, "Dubs Bad Hygiene [IT]"));
        assert!(!is(L::It, "Make it work: Dubs Bad Hygiene"));
        assert!(is(L::PtBr, "Dubs Bad Hygiene - Tradução PT-BR"));
        assert!(is(L::Pl, "Dubs Bad Hygiene - spolszczenie"));
        assert!(is(L::Ko, "Dubs Bad Hygiene 한국어 번역"));
        assert!(!is(L::Ko, "Dubs Bad Hygiene Russian"));
    }

    #[test]
    fn new_languages_find_their_translations() {
        use crate::models::TranslationTargetLang as L;
        let found = vec![
            item(
                "1",
                "Vanilla Expanded Framework - Japanese Translation",
                &["Translation"],
            ),
            item("2", "Vanilla Expanded Framework 日本語化", &[]),
            item("3", "Vanilla Expanded Framework - Russian", &["Translation"]),
        ];
        let none = std::collections::HashSet::new();
        let ids: Vec<String> = translations_for_mod(found, "Vanilla Expanded Framework", None, L::Ja, &none)
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(!ids.contains(&"3".to_string()));
    }

    #[test]
    fn title_must_name_the_whole_mod() {
        assert!(title_names_mod("Dubs Bad Hygiene", "Dubs Bad Hygiene [RU]"));
        assert!(title_names_mod("Dubs Bad Hygiene", "Перевод Dubs Bad Hygiene"));
        assert!(title_names_mod("Hygiene: Dubs Bad", "Dubs Bad Hygiene - Russian"));
        assert!(!title_names_mod("Dubs Bad Hygiene", "Dubs Mint Menus [RU]"));
        assert!(!title_names_mod("Alpha Beta Gamma", "Alpha Delta Epsilon [RU]"));
    }

    #[test]
    fn built_in_language_needs_no_translation() {
        use crate::models::TranslationTargetLang as L;
        let mut m = make_test_mod("a.b", "A B");
        m.languages = vec!["Russian (Русский)".into(), "German".into()];
        assert!(L::Ru.is_built_into(&m));
        assert!(L::De.is_built_into(&m));
        assert!(!L::Zh.is_built_into(&m));
    }

    /// Letters whose lower case is longer (İ, Ⱥ) or shorter (ẞ, K) in bytes.
    #[test]
    fn a_name_is_cut_where_its_suffix_is() {
        for (name, base) in [
            ("ẞẞя_ru", "ßßя"),
            ("ẞẞẞ перевод", "ßßß"),
            ("\u{212A}\u{212A}模组 chs", "kk模组"),
            ("ȺȺȺ_zh", "ⱥⱥⱥ"),
            ("[RU] Моды ẞ русификатор", "модыß"),
            ("Down For Me_zh", "downforme"),
        ] {
            assert_eq!(extract_base_mod_name(name), base, "{name}");
        }
        // A letter of two code points in lower case: still the key the mod itself is found by.
        assert_eq!(extract_base_mod_name("İİ模组_zh"), clean_name("İİ模组"));
    }

    #[test]
    fn test_matches_base_mod_title() {
        let (matches, score) = matches_base_mod_title("My Mod", "My Mod [RU]");
        assert!(matches);
        assert!(score >= 100);

        let (matches, score) = matches_base_mod_title("Super Weapon", "Weapon Super [ZH]");
        assert!(matches);
        assert!(score >= 80);

        let (matches, score) = matches_base_mod_title("Alpha Beta Gamma", "Alpha Delta Epsilon [RU]");
        assert!(!matches);
        assert_eq!(score, 0);
    }
}
