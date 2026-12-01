//! Mod updates (F10): which installed Workshop mods are older than the Workshop version.
//!
//! The Workshop side comes from Steam's public `GetPublishedFileDetails` (no key needed):
//! `time_updated` and the version tags ("1.6", "1.7"...). The installed side comes from
//! Steam's own record `appworkshop_294100.acf` (`WorkshopItemsInstalled/<id>/timeupdated`);
//! a game without Steam has no record, so the newest file date of the mod folder is used
//! instead (marked as an estimate).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::steam_web;
use crate::workshop_browse::{attempt, with_retries, Attempt};

/// Items per request (Steam accepts more, but smaller requests fail less).
const BATCH: usize = 100;
/// File dates are rough: only a difference bigger than this counts as "outdated".
const FILE_DATE_SLACK: u64 = 24 * 60 * 60;

/// A Workshop item as Steam describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteItem {
    pub time_updated: u64,
    /// Game versions from the tags: "1.6", "1.7"...
    pub versions: Vec<String>,
    pub title: String,
    /// Current subscribers, people who added it to favourites, size in bytes
    /// (sorting the available mods).
    pub subscriptions: u64,
    pub favorited: u64,
    pub file_size: u64,
}

/// One installed mod to check.
#[derive(Debug, Clone)]
pub struct CheckItem {
    pub package_id: String,
    pub workshop_id: String,
    pub dir: PathBuf,
    /// Versions the installed copy declares in About.xml.
    pub local_versions: Vec<String>,
}

/// What the check found for one mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModUpdate {
    pub workshop_id: String,
    /// The Workshop copy is newer than the installed one.
    pub outdated: bool,
    /// Compared by file dates (no Steam record), so only an estimate.
    pub estimated: bool,
    /// The Workshop copy supports the installed game version, the installed one doesn't:
    /// the author updated it, Steam hasn't downloaded it yet.
    pub newer_supports_game: bool,
    pub remote_time: u64,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateReport {
    /// By lowercase package ID; only mods with something to report.
    pub mods: HashMap<String, ModUpdate>,
    pub checked: usize,
    /// Items Steam doesn't know (removed from the Workshop, or hidden).
    pub not_found: usize,
    /// Those mods: lowercase package ID -> Workshop ID. They get no updates, and a deleted
    /// copy can't be downloaded again.
    pub gone: HashMap<String, String>,
    /// Mods the author hasn't brought to the installed game version: neither the copy on
    /// disk nor the Workshop one lists it. Lowercase package ID -> the Workshop copy's date.
    pub not_for_game: HashMap<String, u64>,
    /// Unix time of the check.
    pub checked_at: u64,
}

impl UpdateReport {
    pub fn outdated_count(&self) -> usize {
        self.mods.values().filter(|u| u.outdated).count()
    }
}

/// Reads `publishedfiledetails` of a `GetPublishedFileDetails` answer: Workshop ID -> item.
pub fn parse_details(json: &str) -> Result<HashMap<String, RemoteItem>, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let list = value["response"]["publishedfiledetails"]
        .as_array()
        .ok_or("no publishedfiledetails")?;
    let mut out = HashMap::new();
    for item in list {
        // result 1 = OK; 9 = not found or hidden.
        if item["result"].as_i64() != Some(1) {
            continue;
        }
        let Some(id) = item["publishedfileid"].as_str() else {
            continue;
        };
        let time_updated = item["time_updated"].as_u64().unwrap_or(0);
        let versions = item["tags"]
            .as_array()
            .map(|tags| {
                tags.iter()
                    .filter_map(|t| t["tag"].as_str())
                    .filter(|t| steam_web::is_version_tag(t))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let title = item["title"].as_str().unwrap_or_default().to_string();
        // Steam sends some numbers as strings ("file_size": "123").
        let number = |key: &str| {
            item[key]
                .as_u64()
                .or_else(|| item[key].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0)
        };
        out.insert(
            id.to_string(),
            RemoteItem {
                time_updated,
                versions,
                title,
                subscriptions: number("subscriptions"),
                favorited: number("favorited"),
                file_size: number("file_size"),
            },
        );
    }
    Ok(out)
}

/// Asks Steam about the items, in batches.
pub fn fetch_details(ids: &[String]) -> Result<HashMap<String, RemoteItem>, String> {
    fetch_details_from(steam_web::DETAILS_URL, ids, |call| with_retries(call))
}

/// `fetch_details` with one try: for what nobody should wait long for.
pub fn fetch_details_once(ids: &[String]) -> Result<HashMap<String, RemoteItem>, String> {
    fetch_details_from(steam_web::DETAILS_URL, ids, |call| match call() {
        Attempt::Body(text) => Ok(text),
        Attempt::Again(e, _) | Attempt::Stop(e) => Err(e),
    })
}

fn fetch_details_from(
    url: &str,
    ids: &[String],
    send: impl Fn(&mut dyn FnMut() -> Attempt) -> Result<String, String>,
) -> Result<HashMap<String, RemoteItem>, String> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(BATCH) {
        let form = steam_web::ids_form("itemcount", chunk);
        let pairs = steam_web::form_pairs(&form);
        let text = send(&mut || attempt(steam_web::agent().post(url).send_form(&pairs)))?;
        out.extend(parse_details(&text)?);
    }
    Ok(out)
}

/// A Steam Workshop collection (or a list of Workshop items) with its title and items in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCollection {
    pub title: String,
    /// `(workshop_id, title)` in order.
    pub items: Vec<(String, String)>,
}

/// Extracts Workshop item IDs from a URL, a text with Workshop links, or raw IDs, keeping order.
pub fn extract_workshop_ids(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut rest = input;
    while let Some(pos) = rest.find("id=") {
        rest = &rest[pos + 3..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if crate::modlists::is_workshop_id(&digits) && seen.insert(digits.clone()) {
            out.push(digits);
        }
    }
    if !out.is_empty() {
        return out;
    }
    for token in input.split(|c: char| !c.is_ascii_digit()) {
        if crate::modlists::is_workshop_id(token) && seen.insert(token.to_string()) {
            out.push(token.to_string());
        }
    }
    out
}

/// Reads `collectiondetails[0].children` of a `GetCollectionDetails` answer: Workshop IDs in
/// order. `None`: Steam knows no such collection (the ID may be a mod's).
pub fn parse_collection_children(json: &str) -> Result<Option<Vec<String>>, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let col = value["response"]["collectiondetails"]
        .as_array()
        .and_then(|a| a.first())
        .ok_or("no collectiondetails")?;
    match col["result"].as_i64() {
        Some(1) => {}
        Some(9) => return Ok(None),
        other => return Err(format!("GetCollectionDetails: result {}", other.unwrap_or(0))),
    }
    let children = col["children"].as_array().ok_or("no children")?;
    let mut indexed: Vec<(usize, i64, String)> = children
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let id = c["publishedfileid"].as_str()?;
            if !crate::modlists::is_workshop_id(id) {
                return None;
            }
            let order = c["sortorder"].as_i64().unwrap_or(i as i64);
            Some((i, order, id.to_string()))
        })
        .collect();
    indexed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let mut seen = std::collections::HashSet::new();
    let out: Vec<String> = indexed
        .into_iter()
        .filter_map(|(_, _, id)| seen.insert(id.clone()).then_some(id))
        .collect();
    if out.is_empty() {
        return Err("empty collection".into());
    }
    Ok(Some(out))
}

/// Fetches a Steam collection (by URL or ID) or a list of Workshop items (from text with links).
pub fn fetch_collection_or_items(input: &str) -> Result<RemoteCollection, String> {
    let ask = |id: &str| {
        let pairs = [("collectioncount", "1"), ("publishedfileids[0]", id)];
        with_retries(|| attempt(steam_web::agent().post(steam_web::COLLECTION_URL).send_form(&pairs)))
    };
    collection_or_items(input, &ask, &fetch_details)
}

type FetchDetailsFn<'a> = &'a dyn Fn(&[String]) -> Result<HashMap<String, RemoteItem>, String>;

/// `ask`: the `GetCollectionDetails` answer. When it fails, nobody knows whether the ID is a
/// collection's, and so it is not taken for a mod's.
fn collection_or_items(
    input: &str,
    ask: &dyn Fn(&str) -> Result<String, String>,
    fetch_details: FetchDetailsFn<'_>,
) -> Result<RemoteCollection, String> {
    let ids = extract_workshop_ids(input);
    if ids.is_empty() {
        return Err("no Workshop ID".into());
    }
    if ids.len() == 1 {
        let col_id = &ids[0];
        if let Some(children) = parse_collection_children(&ask(col_id)?)? {
            let mut all_ids = vec![col_id.clone()];
            all_ids.extend(children.iter().cloned());
            // Without them the mods are still the right ones.
            let details = fetch_details(&all_ids).unwrap_or_default();
            let title = details
                .get(col_id)
                .map(|d| d.title.trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| format!("Collection {col_id}"));
            let items = children
                .into_iter()
                .map(|id| {
                    let name = details
                        .get(&id)
                        .map(|d| d.title.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| id.clone());
                    (id, name)
                })
                .collect();
            return Ok(RemoteCollection { title, items });
        }
    }
    let details = fetch_details(&ids)?;
    // Neither a collection nor a mod: removed, or hidden (a private collection, too).
    if ids.len() == 1 && details.is_empty() {
        return Err(crate::i18n::tr!(
            "в Workshop нет доступного мода или коллекции {}",
            "the Workshop has no mod or collection {} open to everyone",
            "创意工坊中没有可访问的模组或合集 {}",
            ids[0]
        ));
    }
    let items: Vec<(String, String)> = ids
        .iter()
        .map(|id| {
            let name = details
                .get(id)
                .map(|d| d.title.trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| id.clone());
            (id.clone(), name)
        })
        .collect();
    let title = if ids.len() == 1 {
        items[0].1.clone()
    } else {
        String::new()
    };
    Ok(RemoteCollection { title, items })
}

/// `...\steamapps\workshop\content\294100` -> `...\steamapps\workshop\appworkshop_294100.acf`.
pub fn acf_path(workshop_content_dir: &Path) -> Option<PathBuf> {
    let workshop = workshop_content_dir.parent()?.parent()?;
    let path = workshop.join("appworkshop_294100.acf");
    path.is_file().then_some(path)
}

/// `WorkshopItemsInstalled` of Steam's record: Workshop ID -> `timeupdated` of the copy on disk.
pub fn parse_acf_installed(text: &str) -> HashMap<String, u64> {
    use crate::vdf::Value;
    let file = crate::vdf::parse(text);
    let installed = file
        .block("AppWorkshop")
        .and_then(|b| b.block("WorkshopItemsInstalled"));
    let items = installed.map(|b| b.0.as_slice()).unwrap_or_default();
    items
        .iter()
        .filter_map(|(id, item)| match item {
            Value::Block(item) => Some((id.clone(), item.text("timeupdated")?.parse().ok()?)),
            Value::Text(_) => None,
        })
        .collect()
}

/// The newest modification time of the files in a mod folder (unix seconds).
pub fn newest_file_time(dir: &Path) -> Option<u64> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .max()
}

/// Compares installed copies with the Workshop. `installed` is Steam's record (may be empty);
/// `file_time` gives a folder's newest file date when Steam has no record of the item.
pub fn compare(
    items: &[CheckItem],
    remote: &HashMap<String, RemoteItem>,
    installed: &HashMap<String, u64>,
    game_version: Option<&str>,
    file_time: impl Fn(&Path) -> Option<u64>,
) -> UpdateReport {
    let mut report = UpdateReport {
        checked: items.len(),
        ..Default::default()
    };
    for item in items {
        let Some(online) = remote.get(&item.workshop_id) else {
            report.not_found += 1;
            report
                .gone
                .insert(item.package_id.to_lowercase(), item.workshop_id.clone());
            continue;
        };
        let lists = |versions: &[String], v: &str| versions.iter().any(|t| t == v);
        if game_version.is_some_and(|v| !lists(&online.versions, v) && !lists(&item.local_versions, v)) {
            report
                .not_for_game
                .insert(item.package_id.to_lowercase(), online.time_updated);
        }
        let (outdated, estimated) = match installed.get(&item.workshop_id) {
            Some(&local) => (online.time_updated > local, false),
            None => match file_time(&item.dir) {
                Some(local) => (online.time_updated > local + FILE_DATE_SLACK, true),
                None => (false, true),
            },
        };
        // If Steam's record says the copy is the latest, a tag alone changes nothing:
        // downloading would bring the same files.
        let confirmed_current = !outdated && !estimated;
        let newer_supports_game = !confirmed_current
            && game_version
                .is_some_and(|v| online.versions.iter().any(|t| t == v) && !item.local_versions.iter().any(|t| t == v));
        if outdated || newer_supports_game {
            report.mods.insert(
                item.package_id.to_lowercase(),
                ModUpdate {
                    workshop_id: item.workshop_id.clone(),
                    outdated: outdated || newer_supports_game,
                    estimated,
                    newer_supports_game,
                    remote_time: online.time_updated,
                },
            );
        }
    }
    report.checked_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    report
}

/// The whole check (network): asks Steam about every item and compares.
pub fn check(items: Vec<CheckItem>, acfs: Vec<PathBuf>, game_version: Option<String>) -> Result<UpdateReport, String> {
    let ids: Vec<String> = {
        let mut ids: Vec<String> = items.iter().map(|i| i.workshop_id.clone()).collect();
        ids.sort();
        ids.dedup();
        ids
    };
    let remote = fetch_details(&ids)?;
    let mut installed = HashMap::new();
    for path in acfs {
        if let Ok(text) = std::fs::read_to_string(path) {
            for (id, t) in parse_acf_installed(&text) {
                let entry = installed.entry(id).or_insert(0);
                *entry = (*entry).max(t);
            }
        }
    }
    Ok(compare(
        &items,
        &remote,
        &installed,
        game_version.as_deref(),
        newest_file_time,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAILS: &str = r#"{"response":{"result":1,"resultcount":3,"publishedfiledetails":[
        {"publishedfileid":"2009463077","result":1,"title":"Harmony","time_updated":1792065891,
         "subscriptions":412345,"favorited":9100,"file_size":"8306239",
         "tags":[{"tag":"Mod"},{"tag":"1.7"},{"tag":"1.6"}]},
        {"publishedfileid":"730936602","result":1,"title":"Achtung!","time_updated":1786739756,
         "tags":[{"tag":"Mod"},{"tag":"1.6"},{"tag":"1.5"}]},
        {"publishedfileid":"111","result":9}]}}"#;

    const ACF: &str = "\"AppWorkshop\"\n{\n\t\"appid\"\t\t\"294100\"\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"2009463077\"\n\t\t{\n\t\t\t\"size\"\t\t\"8306239\"\n\t\t\t\"timeupdated\"\t\t\"1792065891\"\n\t\t\t\"manifest\"\t\t\"376\"\n\t\t}\n\t\t\"730936602\"\n\t\t{\n\t\t\t\"size\"\t\t\"6311551\"\n\t\t\t\"timeupdated\"\t\t\"1780000000\"\n\t\t}\n\t}\n\t\"WorkshopItemDetails\"\n\t{\n\t\t\"2009463077\"\n\t\t{\n\t\t\t\"timeupdated\"\t\t\"1\"\n\t\t}\n\t}\n}";

    fn item(pkg: &str, ws: &str, versions: &[&str]) -> CheckItem {
        CheckItem {
            package_id: pkg.into(),
            workshop_id: ws.into(),
            dir: PathBuf::from(format!("mods/{ws}")),
            local_versions: versions.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn reads_steam_answer() {
        let items = parse_details(DETAILS).unwrap();
        assert_eq!(items.len(), 2, "not-found items are skipped");
        assert_eq!(items["2009463077"].versions, ["1.7", "1.6"]);
        assert_eq!(items["730936602"].time_updated, 1786739756);
        let harmony = &items["2009463077"];
        assert_eq!((harmony.subscriptions, harmony.favorited), (412345, 9100));
        assert_eq!(harmony.file_size, 8306239, "Steam sends the size as a string");
        assert_eq!(items["730936602"].subscriptions, 0, "missing numbers are 0");
        assert!(parse_details("not json").is_err());
    }

    #[test]
    fn reads_installed_times_from_steam_record_only() {
        let installed = parse_acf_installed(ACF);
        assert_eq!(installed.len(), 2);
        assert_eq!(
            installed["2009463077"], 1792065891,
            "WorkshopItemDetails is not mixed in"
        );
        assert_eq!(installed["730936602"], 1780000000);
        assert!(parse_acf_installed("\"AppWorkshop\" { }").is_empty());
        // Names that look like keys, escaped quotes, a block inside an item.
        let odd = r#""AppWorkshop" {
            "note" "\"WorkshopItemsInstalled\" { \"1\" { \"timeupdated\" \"1\" } }"
            "WorkshopItemsInstalled" {
                "2" { "title" "timeupdated" "quoted" "a \"b\" }" "more" { "timeupdated" "5" } "timeupdated" "7" }
                "3" { "more" { "timeupdated" "5" } }
                "4" "timeupdated"
                "5" { "timeupdated" "not a number" }
                "6" { "timeupdated" "8" }
            }
        }"#;
        let expected: HashMap<String, u64> = [("2".to_string(), 7), ("6".to_string(), 8)].into();
        assert_eq!(parse_acf_installed(odd), expected);
    }

    #[test]
    fn finds_outdated_mods_and_new_version_support() {
        let remote = parse_details(DETAILS).unwrap();
        let installed = parse_acf_installed(ACF);
        let items = vec![
            item("brrainz.harmony", "2009463077", &["1.6", "1.7"]),
            item("brrainz.achtung", "730936602", &["1.6"]),
            item("gone.mod", "111", &[]),
        ];
        let report = compare(&items, &remote, &installed, Some("1.7"), |_| None);
        assert_eq!(report.checked, 3);
        assert_eq!(report.not_found, 1);
        assert_eq!(report.gone["gone.mod"], "111");
        // Achtung lists 1.7 neither on disk nor in the Workshop; Harmony does.
        assert_eq!(report.not_for_game.len(), 1);
        assert_eq!(report.not_for_game["brrainz.achtung"], 1786739756);
        assert!(!report.mods.contains_key("brrainz.harmony"), "up to date");
        let achtung = &report.mods["brrainz.achtung"];
        assert!(achtung.outdated && !achtung.estimated && !achtung.newer_supports_game);
        assert_eq!(report.outdated_count(), 1);
    }

    #[test]
    fn workshop_has_the_game_version_the_copy_lacks() {
        let remote = parse_details(DETAILS).unwrap();
        // Installed Harmony is older and declares only 1.6; the Workshop one has 1.7.
        let installed: HashMap<String, u64> = [("2009463077".to_string(), 1_700_000_000)].into();
        let items = vec![item("brrainz.harmony", "2009463077", &["1.6"])];
        let report = compare(&items, &remote, &installed, Some("1.7"), |_| None);
        assert!(report.mods["brrainz.harmony"].newer_supports_game);

        // The copy is the latest already: the tag alone is not reported.
        let current = parse_acf_installed(ACF);
        let report = compare(&items, &remote, &current, Some("1.7"), |_| None);
        assert!(report.mods.is_empty());
    }

    #[test]
    fn without_steam_record_file_dates_are_an_estimate() {
        let remote = parse_details(DETAILS).unwrap();
        let empty = HashMap::new();
        let items = vec![item("brrainz.achtung", "730936602", &["1.6"])];
        // Files a week older than the Workshop version: outdated (estimate).
        let old = compare(&items, &remote, &empty, None, |_| Some(1786739756 - 7 * 86400));
        assert!(old.mods["brrainz.achtung"].outdated && old.mods["brrainz.achtung"].estimated);
        // A few hours apart: copying shifts dates, so not counted.
        let close = compare(&items, &remote, &empty, None, |_| Some(1786739756 - 3600));
        assert!(close.mods.is_empty());
    }

    #[test]
    fn steam_record_next_to_workshop_content() {
        let dir = std::env::temp_dir().join(format!("rwmm_acf_{}", std::process::id()));
        let content = dir.join("steamapps").join("workshop").join("content").join("294100");
        std::fs::create_dir_all(&content).unwrap();
        assert!(acf_path(&content).is_none());
        std::fs::write(
            dir.join("steamapps").join("workshop").join("appworkshop_294100.acf"),
            ACF,
        )
        .unwrap();
        assert!(acf_path(&content).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracts_workshop_ids_and_parses_collection_json() {
        assert_eq!(
            extract_workshop_ids("https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077&searchtext="),
            vec!["2009463077"]
        );
        assert_eq!(
            extract_workshop_ids(
                "1. Harmony — https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n2. Achtung — https://steamcommunity.com/sharedfiles/filedetails/?id=730936602"
            ),
            vec!["2009463077", "730936602"]
        );
        assert_eq!(extract_workshop_ids("2009463077"), vec!["2009463077"]);

        let col_json = r#"{"response":{"result":1,"resultcount":1,"collectiondetails":[
            {"publishedfileid":"999","result":1,"children":[
                {"publishedfileid":"730936602","sortorder":1,"filetype":0},
                {"publishedfileid":"2009463077","sortorder":0,"filetype":0}
            ]}
        ]}}"#;
        assert_eq!(
            parse_collection_children(col_json).unwrap().unwrap(),
            vec!["2009463077", "730936602"]
        );
    }

    #[test]
    fn a_collection_that_could_not_be_asked_about_is_no_mod() {
        let collection = r#"{"response":{"collectiondetails":[{"publishedfileid":"2009463077","result":1,
            "children":[{"publishedfileid":"730936602","sortorder":0}]}]}}"#;
        let result = |n: u32| format!(r#"{{"response":{{"collectiondetails":[{{"result":{n}}}]}}}}"#);
        let known = |_: &[String]| parse_details(DETAILS);
        let import = |answer: Result<String, String>| collection_or_items("2009463077", &|_| answer.clone(), &known);

        assert_eq!(import(Err("HTTP 429".into())), Err("HTTP 429".into()));
        let no_result = "{\"response\":{\"collectiondetails\":[{}]}}";
        for broken in ["<html>".into(), "{}".into(), result(2), result(1), no_result.into()] {
            assert!(import(Ok(broken.clone())).is_err(), "{broken}");
        }
        let items = |col: RemoteCollection| col.items.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(items(import(Ok(collection.into())).unwrap()), ["730936602"]);
        // Steam says it is no collection: a mod.
        assert_eq!(items(import(Ok(result(9))).unwrap()), ["2009463077"]);
        // Nor a mod.
        let nothing = |_: &[String]| Ok(HashMap::new());
        assert!(collection_or_items("2009463077", &|_| Ok(result(9)), &nothing).is_err());
        // Several IDs are a list: no collection is asked about.
        let list = collection_or_items("2009463077 730936602", &|_| panic!("asked"), &known);
        assert_eq!(items(list.unwrap()), ["2009463077", "730936602"]);
    }

    /// A web server on this computer that gives the answers in turn, one for each request. It
    /// doesn't wait for ever for a request that isn't made.
    fn server(answers: &[&str]) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let answers: Vec<String> = answers.iter().map(|a| a.to_string()).collect();
        listener.set_nonblocking(true).unwrap();
        let thread = std::thread::spawn(move || {
            let started = std::time::Instant::now();
            for answer in answers {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if started.elapsed().as_secs() > 20 => panic!("not asked again"),
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                let mut request = Vec::new();
                let mut part = [0; 1024];
                // The form ends with the last ID.
                while !String::from_utf8_lossy(&request).ends_with("=7") {
                    let n = stream.read(&mut part).unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&part[..n]);
                }
                let (status, body) = answer.split_once(' ').unwrap();
                let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}", body.len());
                let text = format!("{head}\r\nConnection: close\r\n\r\n{body}");
                stream.write_all(text.as_bytes()).unwrap();
            }
        });
        (url, thread)
    }

    #[test]
    fn the_details_are_asked_for_again() {
        const BUSY: &str = "429 too many";
        const ITEM: &str = r#"200 {"response":{"publishedfiledetails":[{"publishedfileid":"7","result":1,"title":"Seven","time_updated":5}]}}"#;
        let ids = ["7".to_string()];
        let ask = |answers: &[&str]| {
            let (url, thread) = server(answers);
            let got = fetch_details_from(&url, &ids, |call| with_retries(call));
            assert!(got.is_err() || thread.join().is_ok());
            got
        };
        assert_eq!(ask(&[BUSY, ITEM]).unwrap()["7"].title, "Seven");
        // Not found: no second request (the server would wait for it).
        assert!(ask(&["404 no"]).is_err());
        // What the app calls has the same retries; only the names for SteamCMD have none.
        let source = include_str!("mod_updates.rs").replace("\r\n", "\n");
        let body = |name: &str| {
            let start = source.find(&format!("pub fn {name}(")).unwrap();
            let end = source[start..].find("\n}\n").unwrap();
            source[start..start + end].to_string()
        };
        assert!(body("fetch_details").contains("with_retries"));
        assert!(!body("fetch_details_once").contains("with_retries"));
    }

    /// Asks the real Steam (run by hand: `cargo test live_workshop_details -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_workshop_details() {
        let items = fetch_details(&["2009463077".into(), "730936602".into()]).unwrap();
        println!("{items:?}");
        assert_eq!(items.len(), 2);
    }
}
