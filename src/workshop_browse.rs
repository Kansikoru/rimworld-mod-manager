//! The Workshop tab: RimWorld's Steam Workshop browsed inside the manager. The browse page
//! (search, sort, game version, page) gives the item IDs; `GetPublishedFileDetails` (no key
//! needed) gives titles, descriptions, previews, subscriber counts and version tags.
//! When the website refuses (see `steam::ugc_query_pages`), the same lists come through the
//! Steam client.

use crate::mod_updates::CollectionChildren;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use crate::steam;
use crate::steam_web;

const BROWSE_URL: &str = "https://steamcommunity.com/workshop/browse/";
pub const PER_PAGE: usize = 30;

/// RimWorld's own Workshop tags (as its browse page lists them, 26.11.2026): the item type,
/// then every game version, newest first.
pub const TYPE_TAGS: [&str; 3] = ["Mod", "Translation", "Scenario"];
pub const VERSION_TAGS: [&str; 14] = [
    "1.7", "1.6", "1.5", "1.4", "1.3", "1.2", "1.1", "1.0", "0.19", "0.18", "0.17", "0.16", "0.15", "0.14",
];

/// How the catalog is sorted (a search is always by relevance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowseSort {
    #[default]
    TrendWeek,
    TrendMonth,
    MostSubscribed,
    Recent,
    Updated,
}

impl BrowseSort {
    pub const ALL: [BrowseSort; 5] = [
        BrowseSort::TrendWeek,
        BrowseSort::TrendMonth,
        BrowseSort::MostSubscribed,
        BrowseSort::Recent,
        BrowseSort::Updated,
    ];

    /// `browsesort` and the trend period in days (0 = none).
    fn param(self) -> (&'static str, u32) {
        match self {
            BrowseSort::TrendWeek => ("trend", 7),
            BrowseSort::TrendMonth => ("trend", 30),
            BrowseSort::MostSubscribed => ("totaluniquesubscribers", 0),
            BrowseSort::Recent => ("mostrecent", 0),
            BrowseSort::Updated => ("lastupdated", 0),
        }
    }
}

/// Mods or collections (lists of mods people put together).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Mods,
    Collections,
    /// The collections downloaded with the manager: kept on this computer, not browsed.
    Downloaded,
}

impl Section {
    fn param(self) -> &'static str {
        match self {
            Section::Mods => "readytouseitems",
            Section::Collections | Section::Downloaded => "collections",
        }
    }
}

/// What to show: one page of a search or of the sorted catalog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BrowseQuery {
    pub section: Section,
    pub text: String,
    pub sort: BrowseSort,
    /// Only items tagged with this game version ("1.6"...).
    pub version: Option<String>,
    /// Only items with all of these type tags ("Mod", "Translation", "Scenario").
    pub tags: Vec<String>,
    /// From 1.
    pub page: u32,
}

/// A Workshop item as the tab shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkshopItem {
    pub id: String,
    pub title: String,
    /// Plain text (BBCode removed).
    pub description: String,
    pub preview_url: Option<String>,
    pub subscriptions: u64,
    pub file_size: u64,
    pub time_updated: u64,
    /// Game versions from the tags: "1.6", "1.7"...
    pub versions: Vec<String>,
    /// Other tags ("Mod", "Translation"...).
    pub tags: Vec<String>,
    /// How many people added it to favorites (collections have no subscriber count).
    pub favorited: u64,
    pub is_collection: bool,
    /// A collection's mods in its order.
    pub children: Vec<String>,
    /// The other collections it links to.
    pub linked: Vec<String>,
    /// A downloaded collection's mods as the player last saw them; empty: nothing to compare with.
    pub known: Vec<String>,
}

impl WorkshopItem {
    /// The mods the author has added to and taken out of a downloaded collection since.
    pub fn changes(&self) -> (Vec<&String>, Vec<&String>) {
        if self.known.is_empty() {
            return Default::default();
        }
        let added = self.children.iter().filter(|id| !self.known.contains(id)).collect();
        let gone = self.known.iter().filter(|id| !self.children.contains(id)).collect();
        (added, gone)
    }

    /// What Steam says now of this downloaded collection; what the player knew of it stays, for
    /// `changes`.
    pub fn renew(&mut self, mut now: WorkshopItem) {
        // Without its mods (made private, say) there is nothing to compare.
        if now.children.is_empty() && now.linked.is_empty() && !self.children.is_empty() {
            return;
        }
        let known = if self.known.is_empty() {
            &self.children
        } else {
            &self.known
        };
        now.known = known.iter().filter(|id| !now.linked.contains(id)).cloned().collect();
        if now.known.is_empty() {
            now.known.clone_from(&now.children);
        }
        *self = now;
    }

    /// Takes `collections` out of the mods of this one. Returns whether there were any.
    pub fn move_linked(&mut self, collections: &[String]) -> bool {
        let before = self.children.len();
        let (linked, mods) = std::mem::take(&mut self.children)
            .into_iter()
            .partition(|id| collections.contains(id));
        self.children = mods;
        self.known.retain(|id| !collections.contains(id));
        self.linked.extend::<Vec<String>>(linked);
        self.children.len() < before
    }
}

pub fn browse_url(q: &BrowseQuery) -> String {
    let mut url = format!(
        "{BROWSE_URL}?appid=294100&section={}&numperpage={PER_PAGE}",
        q.section.param()
    );
    let text = q.text.trim();
    if text.is_empty() {
        let (sort, days) = q.sort.param();
        url.push_str(&format!("&browsesort={sort}&actualsort={sort}"));
        if days > 0 {
            url.push_str(&format!("&days={days}"));
        }
    } else {
        url.push_str(&format!(
            "&searchtext={}&browsesort=textsearch",
            steam_web::encode(text)
        ));
    }
    for tag in q.tags.iter().chain(q.version.iter()) {
        url.push_str(&format!("&requiredtags%5B%5D={}", steam_web::encode(tag)));
    }
    url.push_str(&format!("&p={}", q.page.max(1)));
    url
}

/// The page keeps its items in embedded JSON (`\"publishedfileid\":\"123\"`); older pages
/// had links. IDs come in page order, each once.
pub fn parse_browse_ids(html: &str) -> Vec<String> {
    static JSON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\\"publishedfileid\\":\\"(\d+)\\""#).unwrap());
    static HREF_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"href="https://steamcommunity\.com/sharedfiles/filedetails/\?id=(\d+)""#).unwrap()
    });
    let mut seen = std::collections::HashSet::new();
    let mut ids: Vec<String> = JSON_RE
        .captures_iter(html)
        .map(|c| c[1].to_string())
        .filter(|id| seen.insert(id.clone()))
        .collect();
    if ids.is_empty() {
        ids = HREF_RE
            .captures_iter(html)
            .map(|c| c[1].to_string())
            .filter(|id| seen.insert(id.clone()))
            .collect();
    }
    ids.truncate(PER_PAGE);
    ids
}

/// Steam shows this many pages of a list at most.
pub const MAX_PAGES: u32 = 1000;

/// Which page of how many this is, from the same embedded JSON.
pub fn parse_pages(html: &str) -> Option<Pages> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\\"current_page\\":(\d+),\\"total_pages\\":(\d+)"#).unwrap());
    let found = RE.captures(html)?;
    let (current, total) = (found[1].parse().ok()?, found[2].parse().ok()?);
    (total > 0).then_some(Pages { current, total })
}

/// The collections page embeds each collection's items too, so only the top-level entries
/// (followed by `creator`) are taken; older pages had links.
pub fn parse_collection_ids(html: &str) -> Vec<String> {
    static TOP_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\\"publishedfileid\\":\\"(\d+)\\",\\"creator\\""#).unwrap());
    static HREF_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"href="https://steamcommunity\.com/sharedfiles/filedetails/\?id=(\d+)""#).unwrap()
    });
    let mut seen = std::collections::HashSet::new();
    let mut ids: Vec<String> = TOP_RE
        .captures_iter(html)
        .map(|c| c[1].to_string())
        .filter(|id| seen.insert(id.clone()))
        .collect();
    if ids.is_empty() {
        ids = HREF_RE
            .captures_iter(html)
            .map(|c| c[1].to_string())
            .filter(|id| seen.insert(id.clone()))
            .collect();
    }
    ids.truncate(PER_PAGE);
    ids
}

/// Every collection of a `GetCollectionDetails` answer, by its ID.
pub fn parse_collections(json: &str) -> Result<std::collections::HashMap<String, CollectionChildren>, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let list = value["response"]["collectiondetails"]
        .as_array()
        .ok_or("no collectiondetails")?;
    let mut out = std::collections::HashMap::new();
    for col in list {
        let Some(id) = col["publishedfileid"].as_str() else {
            continue;
        };
        if col["result"].as_i64() != Some(1) {
            continue;
        }
        out.insert(id.to_string(), CollectionChildren::read(col));
    }
    Ok(out)
}

/// BBCode -> plain text: tags dropped, `[url=x]text[/url]` keeps the text, images and
/// empty lines in a row removed.
pub fn bbcode_to_text(s: &str) -> String {
    static IMG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)\[img\].*?\[/img\]").unwrap());
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[/?[a-zA-Z0-9*]+(=[^\]]*)?\]").unwrap());
    static BLANK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n[ \t]*(\n[ \t]*){2,}").unwrap());
    let s = s.replace("\r\n", "\n");
    let s = IMG_RE.replace_all(&s, "");
    let s = TAG_RE.replace_all(&s, "");
    let s = BLANK_RE.replace_all(&s, "\n\n");
    s.trim().to_string()
}

/// Reads a `GetPublishedFileDetails` answer, in the order of `ids`; hidden or removed items
/// are left out.
pub fn parse_items(json: &str, ids: &[String]) -> Result<Vec<WorkshopItem>, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let list = value["response"]["publishedfiledetails"]
        .as_array()
        .ok_or("no publishedfiledetails")?;
    let mut by_id = std::collections::HashMap::new();
    for item in list {
        if item["result"].as_i64() != Some(1) {
            continue;
        }
        let Some(id) = item["publishedfileid"].as_str() else {
            continue;
        };
        let number = |key: &str| {
            item[key]
                .as_u64()
                .or_else(|| item[key].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0)
        };
        let (versions, tags): (Vec<String>, Vec<String>) = item["tags"]
            .as_array()
            .map(|tags| {
                tags.iter()
                    .filter_map(|t| t["tag"].as_str())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
            .into_iter()
            .partition(|t| steam_web::is_version_tag(t));
        by_id.insert(
            id.to_string(),
            WorkshopItem {
                id: id.to_string(),
                title: item["title"].as_str().unwrap_or_default().trim().to_string(),
                description: bbcode_to_text(item["description"].as_str().unwrap_or_default()),
                preview_url: item["preview_url"]
                    .as_str()
                    .filter(|u| u.starts_with("https://"))
                    .map(str::to_string),
                subscriptions: number("subscriptions"),
                file_size: number("file_size"),
                time_updated: number("time_updated"),
                versions,
                tags,
                favorited: number("favorited"),
                // Collections are made with Steam's own Workshop tool, not with the game.
                is_collection: number("creator_app_id") == WORKSHOP_TOOL_APP_ID,
                children: Vec::new(),
                linked: Vec::new(),
                known: Vec::new(),
            },
        );
    }
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

/// What a failed request shows: "HTTP 500" for an answer with an error status (the whole
/// URL is in the "Open in the browser" button anyway), ureq's text otherwise.
fn request_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(t) => t.to_string(),
    }
}

/// Steam's own server failed (5xx): usually it passes in a few minutes.
pub fn is_server_error(message: &str) -> bool {
    message.starts_with("HTTP 5")
}

/// One try of a request: the body, or what went wrong and whether another try may help.
pub(crate) enum Attempt {
    Body(String),
    /// With the pause the server asks for, if it does.
    Again(String, Option<Duration>),
    Stop(String),
}

/// A 4xx answer won't change on a retry, except "too many requests" (429) and "timed out"
/// (408); a 5xx, a dropped connection or a cut body may.
pub(crate) fn attempt(result: Result<ureq::Response, ureq::Error>) -> Attempt {
    match result {
        Ok(resp) => match resp.into_string() {
            Ok(body) => Attempt::Body(body),
            Err(e) => Attempt::Again(e.to_string(), None),
        },
        Err(e @ ureq::Error::Status(code, _)) if code < 500 && !matches!(code, 408 | 429) => {
            Attempt::Stop(request_error(&e))
        }
        Err(e) => {
            let asked = match &e {
                ureq::Error::Status(_, resp) => resp.header("Retry-After"),
                ureq::Error::Transport(_) => None,
            };
            let pause = asked.and_then(|value| retry_after(value, chrono::Utc::now()));
            Attempt::Again(request_error(&e), pause)
        }
    }
}

/// `Retry-After`: seconds, or the date to wait for.
fn retry_after(value: &str, now: chrono::DateTime<chrono::Utc>) -> Option<Duration> {
    let value = value.trim();
    if let Ok(secs) = value.parse() {
        return Some(Duration::from_secs(secs));
    }
    let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    // A date that has passed: no need to wait.
    let left = at.with_timezone(&chrono::Utc) - now;
    Some(left.to_std().unwrap_or_default())
}

/// Nobody waits longer than this between two tries, whatever the server asks for.
const MAX_PAUSE: Duration = Duration::from_secs(15);

/// Steam's sites now and then answer 5xx, have enough of requests, or drop the connection for a
/// moment: up to three tries, with a pause that doubles (or the one the server asks for).
pub(crate) fn with_retries(call: impl FnMut() -> Attempt) -> Result<String, String> {
    retry_every(Duration::from_millis(800), &mut std::thread::sleep, call)
}

fn retry_every(
    pause: Duration,
    sleep: &mut dyn FnMut(Duration),
    mut call: impl FnMut() -> Attempt,
) -> Result<String, String> {
    let mut last = (String::new(), None);
    for n in 0..3u32 {
        if n > 0 {
            let own = pause * 2u32.pow(n - 1);
            sleep(last.1.map_or(own, |asked: Duration| asked.max(own)).min(MAX_PAUSE));
        }
        match call() {
            Attempt::Body(body) => return Ok(body),
            Attempt::Stop(e) => return Err(e),
            Attempt::Again(e, asked) => last = (e, asked),
        }
    }
    Err(last.0)
}

/// Where a list came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// The Steam website and Web API, without signing in.
    #[default]
    Web,
    /// The Steam client, as the signed-in user.
    SteamClient,
}

/// Items and where they came from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Loaded {
    pub items: Vec<WorkshopItem>,
    pub source: Source,
    /// Only the website tells it.
    pub pages: Option<Pages>,
}

/// The page the website gave and how many there are. Asked for a page past the end, it gives the
/// last one of the catalog, and an empty one of a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pages {
    pub current: u32,
    pub total: u32,
}

/// How to reach Steam: the game's `steam_api64.dll` (no Steam client route without it), and
/// whether the client goes first (the website already refused this session).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Route {
    pub steam_dll: Option<std::path::PathBuf>,
    pub prefer_steam: bool,
}

/// The website (or the client first, when it refused before); the other one when the first
/// fails. With both failing the error says what each answered.
fn with_fallback(
    route: &Route,
    web: impl FnOnce() -> Result<Vec<WorkshopItem>, String>,
    client: impl FnOnce(&Path) -> Result<Vec<WorkshopItem>, String>,
) -> Result<Loaded, String> {
    let Some(dll) = route.steam_dll.as_deref() else {
        return web().map(|items| Loaded {
            items,
            source: Source::Web,
            pages: None,
        });
    };
    let loaded = |source| {
        move |items| Loaded {
            items,
            source,
            pages: None,
        }
    };
    let both_failed = |web_error: String, client_error: String| {
        format!(
            "{web_error}\n{}",
            crate::i18n::fmt(
                crate::i18n::text(crate::i18n::TranslationKey::WsSteamClientAlsoFailed),
                &[&client_error]
            )
        )
    };
    if route.prefer_steam {
        match client(dll) {
            Ok(items) => Ok(loaded(Source::SteamClient)(items)),
            Err(client_error) => web()
                .map(loaded(Source::Web))
                .map_err(|web_error| both_failed(web_error, client_error)),
        }
    } else {
        match web() {
            Ok(items) => Ok(loaded(Source::Web)(items)),
            Err(web_error) => client(dll)
                .map(loaded(Source::SteamClient))
                .map_err(|client_error| both_failed(web_error, client_error)),
        }
    }
}

/// One page of the tab, from the website or through the Steam client.
pub fn load_page(q: &BrowseQuery, route: &Route) -> Result<Loaded, String> {
    let mut pages = None;
    let web = || {
        let (items, told) = fetch_page(q)?;
        pages = told;
        Ok(items)
    };
    let loaded = with_fallback(route, web, |dll| fetch_page_via_steam(dll, q))?;
    Ok(Loaded { pages, ..loaded })
}

/// Given items (a mod opened from another tab), from the Web API or through the Steam client.
pub fn load_items(ids: &[String], route: &Route) -> Result<Loaded, String> {
    with_fallback(route, || fetch_items(ids), |dll| fetch_items_via_steam(dll, ids))
}

/// A collection's mods in its order, from the Web API or through the Steam client.
pub fn load_collection_mods(children: &[String], route: &Route) -> Result<Vec<WorkshopItem>, String> {
    with_fallback(
        route,
        || fetch_collection_mods(children),
        |dll| fetch_items_via_steam(dll, children),
    )
    .map(|loaded| loaded.items)
}

/// The mods a mod needs that aren't here yet, with what those need in their turn. The Steam client
/// knows it for sure; the database (`index`) may be some weeks old.
pub fn load_missing_needs(
    id: &str,
    steam_dll: Option<&Path>,
    index: Option<&crate::workshop_db::WorkshopIndex>,
    here: impl Fn(&WorkshopItem) -> bool,
) -> Result<Vec<WorkshopItem>, String> {
    let by_steam = steam_dll.map(|dll| missing_needs(id, &here, |ids| fetch_items_via_steam(dll, ids)));
    let error = match by_steam {
        Some(Ok(needs)) => return Ok(needs),
        Some(Err(e)) => e,
        None => crate::i18n::tr!(
            "база Workshop ещё не загружена",
            "the Workshop database isn't loaded yet",
            "创意工坊数据库尚未加载"
        )
        .to_string(),
    };
    let Some(index) = index else { return Err(error) };
    let item = |id: &String| WorkshopItem {
        id: id.clone(),
        title: index.name_for_id(id).map_or_else(|| format!("#{id}"), str::to_string),
        children: index.dependencies.get(id).cloned().unwrap_or_default(),
        ..Default::default()
    };
    missing_needs(id, &here, |ids| Ok(ids.iter().map(item).collect()))
}

/// `ask`: items with what each needs in `children`.
fn missing_needs(
    id: &str,
    here: impl Fn(&WorkshopItem) -> bool,
    ask: impl Fn(&[String]) -> Result<Vec<WorkshopItem>, String>,
) -> Result<Vec<WorkshopItem>, String> {
    let mut asked = std::collections::HashSet::from([id.to_string()]);
    let mut above = ask(&[id.to_string()])?;
    let mut found = Vec::new();
    loop {
        let below = above.iter().flat_map(|item| item.children.iter().cloned());
        let below: Vec<String> = below.filter(|id| asked.insert(id.clone())).collect();
        if below.is_empty() {
            return Ok(found);
        }
        above = ask(&below)?;
        above.retain(|item| !here(item));
        found.extend(above.iter().cloned());
    }
}

/// The Steam client query for a page of the tab, and which of its pages (50 items each)
/// hold the tab's page (30 items): one or two of them, and how many items to skip in the first.
fn steam_query(q: &BrowseQuery) -> (steam::UgcPageQuery<'_>, std::ops::RangeInclusive<u32>, usize) {
    let text = q.text.trim();
    let (query_type, trend_days) = if !text.is_empty() {
        (steam::UGC_RANKED_BY_TEXT_SEARCH, 0)
    } else {
        match q.sort {
            BrowseSort::TrendWeek => (steam::UGC_RANKED_BY_TREND, 7),
            BrowseSort::TrendMonth => (steam::UGC_RANKED_BY_TREND, 30),
            BrowseSort::MostSubscribed => (steam::UGC_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS, 0),
            BrowseSort::Recent => (steam::UGC_RANKED_BY_PUBLICATION_DATE, 0),
            BrowseSort::Updated => (steam::UGC_RANKED_BY_LAST_UPDATED_DATE, 0),
        }
    };
    let matching = match q.section {
        Section::Mods => steam::UGC_MATCHING_READY_TO_USE,
        Section::Collections | Section::Downloaded => steam::UGC_MATCHING_COLLECTIONS,
    };
    let start = (q.page.max(1) as usize - 1) * PER_PAGE;
    let first = start / steam::UGC_PER_PAGE + 1;
    let last = (start + PER_PAGE - 1) / steam::UGC_PER_PAGE + 1;
    (
        steam::UgcPageQuery {
            query_type,
            matching,
            trend_days,
            text,
            required_tags: q.tags.iter().chain(q.version.iter()).map(String::as_str).collect(),
        },
        first as u32..=last as u32,
        start % steam::UGC_PER_PAGE,
    )
}

fn item_from_steam(item: steam::UgcItem) -> WorkshopItem {
    let (versions, tags) = item.tags.into_iter().partition(|t| steam_web::is_version_tag(t));
    WorkshopItem {
        id: item.id.to_string(),
        title: item.title,
        description: bbcode_to_text(&item.description),
        preview_url: item.preview_url.filter(|u| u.starts_with("https://")),
        subscriptions: item.subscriptions,
        file_size: item.file_size,
        time_updated: item.time_updated,
        versions,
        tags,
        favorited: item.favorited,
        is_collection: item.is_collection,
        // Collections among them are told apart when their details come (`move_linked`).
        children: item.children.iter().map(u64::to_string).collect(),
        linked: Vec::new(),
        known: Vec::new(),
    }
}

fn fetch_page_via_steam(dll: &Path, q: &BrowseQuery) -> Result<Vec<WorkshopItem>, String> {
    let (query, pages, skip) = steam_query(q);
    let found = steam::ugc_query_pages(dll, &query, pages)?;
    Ok(found
        .into_iter()
        .skip(skip)
        .take(PER_PAGE)
        .map(item_from_steam)
        .map(|mut item| {
            item.is_collection |= q.section == Section::Collections;
            item
        })
        .collect())
}

/// In the order of `ids`, like the Web API's answer.
fn fetch_items_via_steam(dll: &Path, ids: &[String]) -> Result<Vec<WorkshopItem>, String> {
    let numbers: Vec<u64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    let mut by_id: std::collections::HashMap<String, WorkshopItem> = steam::ugc_item_details(dll, &numbers)?
        .into_iter()
        .map(|item| (item.id.to_string(), item_from_steam(item)))
        .collect();
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

/// One page: the browse page for the IDs, then their details.
pub fn fetch_page(q: &BrowseQuery) -> Result<(Vec<WorkshopItem>, Option<Pages>), String> {
    let agent = steam_web::agent();
    let url = browse_url(q);
    // The headers a browser sends: the page is made for one.
    let html = with_retries(|| {
        attempt(
            agent
                .get(&url)
                .set(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                )
                .set(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                )
                .set("Accept-Language", "en-US,en;q=0.9")
                .call(),
        )
    })?;
    let ids = match q.section {
        Section::Mods => parse_browse_ids(&html),
        Section::Collections | Section::Downloaded => parse_collection_ids(&html),
    };
    // The catalog's first page is never empty: this is some other page (an age check, say).
    if ids.is_empty() && q.text.trim().is_empty() && q.page <= 1 {
        return Err(crate::i18n::text(crate::i18n::TranslationKey::WsPageWithoutItems).to_string());
    }
    if q.section == Section::Mods {
        return Ok((fetch_details(&ids, DETAILS_TIMEOUT)?, parse_pages(&html)));
    }
    Ok((fetch_collections(&ids)?, parse_pages(&html)))
}

/// `GetCollectionDetails` for the given collections.
fn fetch_children(ids: &[String]) -> Result<std::collections::HashMap<String, CollectionChildren>, String> {
    if ids.is_empty() {
        return Ok(Default::default());
    }
    let form = steam_web::ids_form("collectioncount", ids);
    let pairs = steam_web::form_pairs(&form);
    let json = with_retries(|| attempt(steam_web::agent().post(steam_web::COLLECTION_URL).send_form(&pairs)))?;
    parse_collections(&json)
}

// ----- Collections downloaded with the manager -----

/// `creator_app_id` of a collection.
const WORKSHOP_TOOL_APP_ID: u64 = 766;

/// How many are remembered, the newest first.
const DOWNLOADED_MAX: usize = 100;

pub fn downloaded_path() -> std::path::PathBuf {
    crate::game_install::manager_data_dir().join("downloaded_collections.json")
}

/// The same list next to the game's own data (`config` is its ModsConfig.xml): it is still
/// there when the program's folder was deleted or the program came to a clean one.
pub fn downloaded_copy_path(config: &Path) -> Option<std::path::PathBuf> {
    let game = config.parent()?.parent()?;
    Some(game.join("RimWorldModManager").join("downloaded_collections.json"))
}

/// `None`: there is no list in the file. An entry another version of the program wrote in a way
/// this one can't read keeps at least its ID, which is its link.
fn read_downloaded(path: &Path) -> Option<Vec<WorkshopItem>> {
    let text = std::fs::read_to_string(path).ok()?;
    let entries: Vec<serde_json::Value> = serde_json::from_str(&text).ok()?;
    let item = |entry: serde_json::Value| {
        let text = |name: &str| entry.get(name).and_then(|v| v.as_str()).map(str::to_string);
        let bare = text("id").map(|id| bare_collection(&id, &text("title").unwrap_or_default()));
        serde_json::from_value(entry).ok().or(bare)
    };
    Some(
        entries
            .into_iter()
            .filter_map(item)
            .filter(|i| !i.id.is_empty())
            .collect(),
    )
}

/// A collection only its link is known of; `fetch_collections` brings the rest.
pub fn bare_collection(id: &str, title: &str) -> WorkshopItem {
    let title = if title.trim().is_empty() {
        format!("#{id}")
    } else {
        title.trim().to_string()
    };
    WorkshopItem {
        id: id.to_string(),
        title,
        is_collection: true,
        ..Default::default()
    }
}

/// The list from the program's folder, or the copy when there is none.
pub fn load_downloaded(path: &Path, copy: Option<&Path>) -> Vec<WorkshopItem> {
    read_downloaded(path)
        .or_else(|| read_downloaded(copy?))
        .unwrap_or_default()
}

/// Writes both; only the program's own file has to succeed.
pub fn save_downloaded(path: &Path, copy: Option<&Path>, list: &[WorkshopItem]) -> Result<(), String> {
    let json = serde_json::to_string(list).map_err(|e| e.to_string())?;
    if let Some((copy, dir)) = copy.and_then(|copy| Some((copy, copy.parent()?))) {
        // Only where the game's data is: a folder isn't made for a game that isn't there.
        if dir.parent().is_some_and(Path::is_dir) && std::fs::create_dir_all(dir).is_ok() {
            let _ = crate::fs_util::write_atomic(copy, json.clone());
        }
    }
    crate::fs_util::write_atomic(path, json).map_err(|e| e.to_string())
}

/// Collections by their IDs, with their mods.
pub fn fetch_collections(ids: &[String]) -> Result<Vec<WorkshopItem>, String> {
    let mut items = fetch_details(ids, DETAILS_TIMEOUT)?;
    let mut children = fetch_children(ids)?;
    for item in &mut items {
        item.is_collection = true;
        let found = children.remove(&item.id).unwrap_or_default();
        (item.children, item.linked) = (found.mods, found.linked);
    }
    Ok(items)
}

/// Puts the collection first in the list, in place of what was known about it before.
pub fn remember_downloaded(list: &mut Vec<WorkshopItem>, item: &WorkshopItem) {
    list.retain(|i| i.id != item.id);
    list.insert(0, item.clone());
    list.truncate(DOWNLOADED_MAX);
}

/// Given items by their IDs (a mod opened from another tab).
pub fn fetch_items(ids: &[String]) -> Result<Vec<WorkshopItem>, String> {
    let mut items = fetch_details(ids, DETAILS_TIMEOUT)?;
    let collections: Vec<String> = items.iter().filter(|i| i.is_collection).map(|i| i.id.clone()).collect();
    let mut children = fetch_children(&collections)?;
    for item in &mut items {
        if let Some(found) = children.remove(&item.id) {
            (item.children, item.linked) = (found.mods, found.linked);
        }
    }
    Ok(items)
}

/// A collection's mods in its order (hidden or removed ones left out), 100 per request.
pub fn fetch_collection_mods(children: &[String]) -> Result<Vec<WorkshopItem>, String> {
    fetch_details(children, Duration::from_secs(30))
}

/// How long one `GetPublishedFileDetails` request may take.
pub(crate) const DETAILS_TIMEOUT: Duration = Duration::from_secs(20);

/// `GetPublishedFileDetails` for the IDs, 100 per request, in the order of `ids`.
pub(crate) fn fetch_details(ids: &[String], timeout: Duration) -> Result<Vec<WorkshopItem>, String> {
    let mut out = Vec::new();
    for chunk in ids.chunks(100) {
        let form = steam_web::ids_form("itemcount", chunk);
        let pairs = steam_web::form_pairs(&form);
        let json = with_retries(|| {
            attempt(
                steam_web::agent()
                    .post(steam_web::DETAILS_URL)
                    .timeout(timeout)
                    .send_form(&pairs),
            )
        })?;
        out.extend(parse_items(&json, chunk)?);
    }
    Ok(out)
}

/// The preview at a given width (Steam's image server scales it), for thumbnails.
pub fn sized_preview(url: &str, width: u32) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}imw={width}&ima=fit&impolicy=Letterbox&letterbox=false")
}

/// The biggest preview file, the longest side and the most memory a decoded one may have.
const PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
const PREVIEW_SIDE: u32 = 8192;
const PREVIEW_ALLOC: u64 = 128 * 1024 * 1024;
const PREVIEW_REDIRECTS: usize = 3;

/// Steam's image servers, over HTTPS. The address comes from whoever published the item's data:
/// no other computer (or one in the local network) is asked because of it.
fn is_preview_host(url: &str) -> bool {
    const HOSTS: [&str; 5] = [
        "media.steampowered.com",
        "steamuserimages-a.akamaihd.net",
        "steamusercontent-a.akamaihd.net",
        "steamcdn-a.akamaihd.net",
        "steamcommunity-a.akamaihd.net",
    ];
    // The last one: Steam's image servers in China.
    const DOMAINS: [&str; 3] = [".steamusercontent.com", ".steamstatic.com", ".st.dl.eccdnx.com"];
    // As the request itself will read it.
    let Ok(url) = preview_agent().get(url).request_url() else {
        return false;
    };
    let host = url.host().to_lowercase();
    let known = HOSTS.contains(&host.as_str()) || DOMAINS.iter().any(|d| host.ends_with(d));
    known && url.scheme() == "https" && matches!(url.port(), None | Some(443))
}

/// Follows no redirects by itself: each address is checked first.
fn preview_agent() -> &'static ureq::Agent {
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(20))
            .redirects(0)
            .build()
    });
    &AGENT
}

enum Hop {
    Body(Vec<u8>),
    Redirect(String),
}

fn follow_preview(url: &str, get: &mut dyn FnMut(&str) -> Option<Hop>) -> Option<Vec<u8>> {
    let mut url = url.to_string();
    for _ in 0..=PREVIEW_REDIRECTS {
        if !is_preview_host(&url) {
            return None;
        }
        let to = match get(&url)? {
            Hop::Body(bytes) => return Some(bytes),
            Hop::Redirect(to) => to,
        };
        url = if to.starts_with("//") {
            format!("https:{to}")
        } else if to.starts_with('/') {
            let host = preview_agent().get(&url).request_url().ok()?.host().to_string();
            format!("https://{host}{to}")
        } else {
            to
        };
    }
    None
}

pub fn preview_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(PREVIEW_SIDE);
    limits.max_image_height = Some(PREVIEW_SIDE);
    limits.max_alloc = Some(PREVIEW_ALLOC);
    limits
}

/// Downloads a preview and makes an RGBA image no wider than `max_width`.
pub fn load_preview(url: &str, max_width: u32) -> Option<image::RgbaImage> {
    let bytes = follow_preview(url, &mut |url| preview_hop(url, PREVIEW_BYTES))?;
    decode_preview(&bytes, max_width, preview_limits())
}

/// One request of a preview: a file of no more than `limit` bytes, or where it is.
fn preview_hop(url: &str, limit: u64) -> Option<Hop> {
    let request = preview_agent().get(url).set("Accept", "image/png,image/jpeg,image/gif");
    let response = request.call().ok()?;
    if (300..400).contains(&response.status()) {
        return response.header("Location").map(|to| Hop::Redirect(to.to_string()));
    }
    steam_web::read_limited(response.into_reader(), limit)
        .ok()
        .map(Hop::Body)
}

/// An RGBA image no wider than `max_width` from the bytes of a picture.
pub fn decode_preview(bytes: &[u8], max_width: u32, limits: image::Limits) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let img = if img.width() > max_width {
        img.resize(max_width, u32::MAX, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    Some(img.to_rgba8())
}

/// "1.2 MB", "340 KB".
pub fn human_size(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (MB * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// "1 234 567" -> "1.2M", "45 300" -> "45.3K".
pub fn short_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_mod_needs_is_followed_down() {
        // 1 needs 2 and 3; 2 needs 4, and 4 goes round to 1; 5 is below 3.
        let needs = [("1", "2 3"), ("2", "4 3"), ("3", "5"), ("4", "1 2")];
        let index = crate::workshop_db::WorkshopIndex {
            dependencies: needs
                .map(|(id, of)| (id.to_string(), of.split(' ').map(str::to_string).collect()))
                .into(),
            by_id: [(
                "4".to_string(),
                ("some.library".to_string(), "Some Library".to_string()),
            )]
            .into(),
            ..Default::default()
        };
        let names = |here: &dyn Fn(&WorkshopItem) -> bool| {
            let found = load_missing_needs("1", None, Some(&index), here).unwrap();
            found.into_iter().map(|i| i.title).collect::<Vec<_>>()
        };
        assert_eq!(names(&|_| false), ["#2", "#3", "Some Library", "#5"]);
        assert_eq!(
            names(&|i| i.id == "3"),
            ["#2", "Some Library"],
            "5 is for 3, and 3 works"
        );
        assert!(load_missing_needs("1", None, None, |_| false).is_err());
    }

    /// `cargo test --lib live_needs -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_needs() {
        let dll = steam::detect_steam_paths().steam_dll_path;
        for id in ["3848099569", "2023507013", "2009463077"] {
            let began = std::time::Instant::now();
            let needs = load_missing_needs(id, dll.as_deref(), None, |_| false).unwrap();
            let names: Vec<&str> = needs.iter().map(|i| i.title.as_str()).collect();
            println!("{id}: {names:?} in {:?}", began.elapsed());
        }
    }

    #[test]
    fn downloaded_collections_are_kept_newest_first() {
        let item = |id: &str, children: usize| WorkshopItem {
            id: id.into(),
            is_collection: true,
            children: (0..children).map(|i| i.to_string()).collect(),
            ..Default::default()
        };
        let mut list = Vec::new();
        remember_downloaded(&mut list, &item("a", 1));
        remember_downloaded(&mut list, &item("b", 2));
        // Again, with a mod more: one entry, the new one, first.
        remember_downloaded(&mut list, &item("a", 3));
        assert_eq!(list, [item("a", 3), item("b", 2)]);
        for i in 0..DOWNLOADED_MAX {
            remember_downloaded(&mut list, &item(&format!("c{i}"), 0));
        }
        assert_eq!(list.len(), DOWNLOADED_MAX);

        let path = std::env::temp_dir().join(format!("rwmm_downloaded_{}.json", std::process::id()));
        let game = path.with_extension("game");
        std::fs::create_dir_all(&game).unwrap();
        let copy = downloaded_copy_path(&game.join("Config").join("ModsConfig.xml")).unwrap();
        save_downloaded(&path, Some(&copy), &list).unwrap();
        assert_eq!(load_downloaded(&path, None), list);
        // The program's folder was deleted, or its file is broken: the copy has them.
        std::fs::write(&path, "[{").unwrap();
        assert_eq!(load_downloaded(&path, Some(&copy)), list);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(load_downloaded(&path, Some(&copy)), list);
        // One entry of another version doesn't take the others along.
        let odd = r#"[{"id":"7","title":"Odd","children":5},{"id":"8","title":"Fine"},{"title":"No link"}]"#;
        std::fs::write(&path, odd).unwrap();
        let read = load_downloaded(&path, Some(&copy));
        let names: Vec<_> = read.iter().map(|i| (i.id.as_str(), i.title.as_str())).collect();
        assert_eq!(names, [("7", "Odd"), ("8", "Fine")]);
        // An emptied list stays empty.
        save_downloaded(&path, None, &[]).unwrap();
        assert!(load_downloaded(&path, Some(&copy)).is_empty());
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&game);
        assert!(load_downloaded(&path, Some(&copy)).is_empty());
    }

    #[test]
    fn urls_for_catalog_and_search() {
        let q = BrowseQuery {
            version: Some("1.6".into()),
            page: 2,
            ..Default::default()
        };
        assert_eq!(
            browse_url(&q),
            "https://steamcommunity.com/workshop/browse/?appid=294100&section=readytouseitems&numperpage=30&browsesort=trend&actualsort=trend&days=7&requiredtags%5B%5D=1.6&p=2"
        );
        let q = BrowseQuery {
            text: " Hugs Lib ".into(),
            sort: BrowseSort::Recent,
            page: 0,
            ..Default::default()
        };
        assert_eq!(
            browse_url(&q),
            "https://steamcommunity.com/workshop/browse/?appid=294100&section=readytouseitems&numperpage=30&searchtext=Hugs+Lib&browsesort=textsearch&p=1"
        );
    }

    #[test]
    fn ids_from_the_page() {
        let html = r#"x \"publishedfileid\":\"111\",\"title\":\"A\" ... \"publishedfileid\":\"222\" \"publishedfileid\":\"111\"
            <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=999">"#;
        assert_eq!(parse_browse_ids(html), ["111", "222"]);
        let old = r#"<a href="https://steamcommunity.com/sharedfiles/filedetails/?id=5"></a><a href="https://steamcommunity.com/sharedfiles/filedetails/?id=6">"#;
        assert_eq!(parse_browse_ids(old), ["5", "6"]);
    }

    #[test]
    fn how_many_pages_there_are() {
        let html = r#"{\"eresult\":1,\"current_page\":50,\"total_pages\":279,\"total_count\":8355,\"results\":["#;
        assert_eq!(
            parse_pages(html),
            Some(Pages {
                current: 50,
                total: 279
            })
        );
        assert_eq!(
            parse_pages(r#"\"current_page\":1,\"total_pages\":0,"#),
            None,
            "nothing found"
        );
        assert_eq!(parse_pages("<html>"), None);
    }

    #[test]
    fn steam_server_errors_are_tried_again() {
        let status = |code: u16| {
            attempt(Err(ureq::Error::Status(
                code,
                ureq::Response::new(code, "x", "").unwrap(),
            )))
        };
        let mut calls = 0;
        let got = retry_every(Duration::ZERO, &mut |_| {}, || {
            calls += 1;
            if calls < 3 {
                status(500)
            } else {
                attempt(ureq::Response::new(200, "OK", "page"))
            }
        });
        assert_eq!((got, calls), (Ok("page".into()), 3));

        let mut calls = 0;
        let got = retry_every(Duration::ZERO, &mut |_| {}, || {
            calls += 1;
            status(503)
        });
        assert_eq!(calls, 3);
        assert!(is_server_error(&got.unwrap_err()));

        // A client error won't change on a retry.
        let mut calls = 0;
        let got = retry_every(Duration::ZERO, &mut |_| {}, || {
            calls += 1;
            status(404)
        });
        assert_eq!((got, calls), (Err("HTTP 404".into()), 1));
        assert!(!is_server_error("HTTP 404"));
    }

    #[test]
    fn too_many_requests_are_tried_again_after_the_pause_asked_for() {
        // The pauses between the tries, the number of tries, the result.
        let run = |code: u16, header: &str| {
            let (mut pauses, mut calls) = (Vec::new(), 0);
            let got = retry_every(Duration::from_millis(800), &mut |p| pauses.push(p.as_millis()), || {
                calls += 1;
                let answer = format!("HTTP/1.1 {code} No\r\n{header}\r\n\r\n");
                attempt(Err(ureq::Error::Status(code, answer.parse().unwrap())))
            });
            (pauses, calls, got)
        };
        for code in [408, 429] {
            let error = Err(format!("HTTP {code}"));
            assert_eq!(run(code, "X: y"), (vec![800, 1600], 3, error.clone()));
            assert_eq!(run(code, "Retry-After: 7"), (vec![7000, 7000], 3, error.clone()));
            // Less than the usual pause, more than anybody waits, not a time at all.
            assert_eq!(run(code, "Retry-After: 0").0, [800, 1600]);
            assert_eq!(run(code, "Retry-After: 86400").0, [15_000, 15_000]);
            assert_eq!(run(code, "Retry-After: soon").0, [800, 1600]);
        }
        assert_eq!(run(503, "Retry-After: 2").0, [2000, 2000]);
        for code in [400, 403, 404] {
            assert_eq!(run(code, "Retry-After: 7"), (vec![], 1, Err(format!("HTTP {code}"))));
        }

        let now = chrono::DateTime::parse_from_rfc3339("2026-12-01T10:00:00Z").unwrap();
        let now = now.with_timezone(&chrono::Utc);
        let at = |value| retry_after(value, now).map(|d| d.as_secs());
        assert_eq!(at("Tue, 01 Dec 2026 10:00:05 GMT"), Some(5));
        assert_eq!(at("Tue, 01 Dec 2026 09:00:00 GMT"), Some(0));
        assert_eq!((at(" 3 "), at("-3"), at("")), (Some(3), None, None));
    }

    #[test]
    fn previews_come_from_steams_servers_only() {
        for url in [
            "https://images.steamusercontent.com/ugc/1/2/?imw=320",
            "https://IMAGES.steamusercontent.com/ugc/1/2/",
            "https://steamuserimages-a.akamaihd.net/ugc/1/2/",
            "https://shared.akamai.steamstatic.com/x.jpg",
            "https://media.steampowered.com/x.jpg",
        ] {
            assert!(is_preview_host(url), "{url}");
        }
        for url in [
            "http://images.steamusercontent.com/x",
            "https://images.steamusercontent.com:8443/x",
            "https://images.steamusercontent.com.evil.com/x",
            "https://evilsteamusercontent.com/x",
            "https://images.steamusercontent.com@evil.com/x",
            "https://evil.com/images.steamusercontent.com",
            "https://evil.akamaihd.net/x",
            "https://127.0.0.1/x",
            "file:///C:/x.png",
            "",
        ] {
            assert!(!is_preview_host(url), "{url}");
        }
    }

    #[test]
    fn redirects_of_previews_are_checked() {
        const A: &str = "https://images.steamusercontent.com/a";
        let body = |n: usize| Some(Hop::Body(vec![n as u8]));
        // Redirects to each of `to` in turn, then the picture: what came, and what was asked for.
        let fetch = |to: &[&str]| {
            let mut asked = Vec::new();
            let got = follow_preview(A, &mut |url| {
                asked.push(url.to_string());
                match to.get(asked.len() - 1) {
                    Some(to) => Some(Hop::Redirect(to.to_string())),
                    None => body(asked.len()),
                }
            });
            (got, asked)
        };
        assert_eq!(fetch(&[]), (Some(vec![1]), vec![A.to_string()]));
        let (got, asked) = fetch(&["/b", "//media.steampowered.com/c"]);
        assert_eq!(got, Some(vec![3]));
        assert_eq!(
            asked[1..],
            [
                "https://images.steamusercontent.com/b",
                "https://media.steampowered.com/c"
            ]
        );
        for bad in [
            "https://evil.com/x",
            "//evil.com/x",
            "http://media.steampowered.com/x",
            "b",
            "",
        ] {
            let (got, asked) = fetch(&["/b", bad]);
            assert_eq!((got, asked.len()), (None, 2), "{bad}: never asked for");
        }
        assert!(fetch(&["/b"; PREVIEW_REDIRECTS]).0.is_some());
        let (got, asked) = fetch(&["/b"; PREVIEW_REDIRECTS + 1]);
        assert_eq!((got, asked.len()), (None, PREVIEW_REDIRECTS + 1));
        assert_eq!(follow_preview("https://evil.com/x", &mut |_| panic!("asked")), None);
    }

    /// A web server on this computer that answers one request.
    fn one_answer(text: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut part = [0; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut part).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&part[..n]);
            }
            stream.write_all(text.as_bytes()).unwrap();
        });
        url
    }

    #[test]
    fn a_preview_request_goes_no_further_and_takes_no_more() {
        let hop = |text: &'static str, limit: u64| match preview_hop(&one_answer(text), limit) {
            Some(Hop::Body(bytes)) => format!("body {}", bytes.len()),
            Some(Hop::Redirect(to)) => format!("to {to}"),
            None => "none".to_string(),
        };
        // Nothing answers there: followed, it would be no redirect any more.
        let moved =
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/y\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        assert_eq!(hop(moved, 10), "to http://127.0.0.1:1/y");
        let file = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789";
        assert_eq!((hop(file, 10), hop(file, 9)), ("body 10".into(), "none".into()));
        // As long as it likes to be.
        let endless = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n0123456789";
        assert_eq!((hop(endless, 10), hop(endless, 9)), ("body 10".into(), "none".into()));
        assert_eq!(hop("HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n", 10), "none");
        const { assert!(PREVIEW_BYTES <= 20 * 1024 * 1024) };
    }

    #[test]
    fn previews_too_big_to_show() {
        let png = |width, height| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(width, height)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        };
        let decoded = |bytes: &[u8]| decode_preview(bytes, 320, preview_limits()).map(|i| i.dimensions());
        assert_eq!(decoded(&png(640, 320)), Some((320, 160)));
        assert_eq!(decoded(&png(100, 50)), Some((100, 50)));
        assert_eq!(decoded(&png(PREVIEW_SIDE + 1, 1)), None);
        assert_eq!(decoded(&png(1, PREVIEW_SIDE + 1)), None);
        assert_eq!(decoded(b"<html>"), None);
        // Within the sides, but too much memory.
        let mut tight = preview_limits();
        tight.max_alloc = Some(1000);
        assert_eq!(decode_preview(&png(100, 100), 320, tight), None);
    }

    #[test]
    fn steam_client_pages_cover_the_tab_page() {
        // The tab shows 30 items a page, a Steam client query gives 50.
        let page = |n: u32| {
            let q = BrowseQuery {
                page: n,
                ..Default::default()
            };
            let (_, pages, skip) = steam_query(&q);
            (pages, skip)
        };
        assert_eq!(page(0), (1..=1, 0));
        assert_eq!(page(1), (1..=1, 0));
        assert_eq!(page(2), (1..=2, 30));
        assert_eq!(page(3), (2..=2, 10));
        assert_eq!(page(5), (3..=3, 20));
        assert_eq!(page(6), (4..=4, 0));

        let q = BrowseQuery {
            section: Section::Collections,
            sort: BrowseSort::TrendMonth,
            version: Some("1.6".into()),
            page: 1,
            ..Default::default()
        };
        let (query, _, _) = steam_query(&q);
        assert_eq!(
            query,
            steam::UgcPageQuery {
                query_type: steam::UGC_RANKED_BY_TREND,
                matching: steam::UGC_MATCHING_COLLECTIONS,
                trend_days: 30,
                text: "",
                required_tags: vec!["1.6"],
            }
        );
        // A search is by relevance whatever the sort.
        let q = BrowseQuery {
            text: " HugsLib ".into(),
            sort: BrowseSort::Updated,
            ..Default::default()
        };
        let (query, _, _) = steam_query(&q);
        assert_eq!(
            (query.query_type, query.matching, query.text),
            (
                steam::UGC_RANKED_BY_TEXT_SEARCH,
                steam::UGC_MATCHING_READY_TO_USE,
                "HugsLib"
            )
        );
    }

    #[test]
    fn steam_client_when_the_site_refuses() {
        let item = |id: &str| WorkshopItem {
            id: id.into(),
            ..Default::default()
        };
        let ok = |id: &'static str| move || -> Result<Vec<WorkshopItem>, String> { Ok(vec![item(id)]) };
        let fail = |e: &'static str| move || -> Result<Vec<WorkshopItem>, String> { Err(e.into()) };
        let dll = Some(std::path::PathBuf::from("steam_api64.dll"));
        let web_first = Route {
            steam_dll: dll.clone(),
            prefer_steam: false,
        };

        let got = with_fallback(&web_first, ok("web"), |_| ok("client")()).unwrap();
        assert_eq!((got.items[0].id.as_str(), got.source), ("web", Source::Web));

        let got = with_fallback(&web_first, fail("HTTP 500"), |_| ok("client")()).unwrap();
        assert_eq!((got.items[0].id.as_str(), got.source), ("client", Source::SteamClient));

        // Once the site refused, the client goes first, and the site is still the way back.
        let client_first = Route {
            steam_dll: dll,
            prefer_steam: true,
        };
        let got = with_fallback(&client_first, ok("web"), |_| ok("client")()).unwrap();
        assert_eq!(got.source, Source::SteamClient);
        let got = with_fallback(&client_first, ok("web"), |_| fail("no Steam")()).unwrap();
        assert_eq!(got.source, Source::Web);

        let both = with_fallback(&web_first, fail("HTTP 500"), |_| fail("no Steam")()).unwrap_err();
        assert!(both.starts_with("HTTP 500\n") && both.ends_with("no Steam"), "{both}");
        assert!(is_server_error(&both));

        // Without the game's Steam DLL there is only the site.
        let got = with_fallback(&Route::default(), fail("HTTP 500"), |_| ok("client")());
        assert_eq!(got, Err("HTTP 500".into()));
    }

    #[test]
    fn items_from_the_steam_client() {
        let item = item_from_steam(steam::UgcItem {
            id: 10,
            title: "Pack".into(),
            description: "[b]Best[/b] mods".into(),
            tags: vec!["Mod".into(), "1.6".into(), "1.5".into()],
            preview_url: Some("http://insecure/x.png".into()),
            is_collection: true,
            children: vec![3, 1],
            ..Default::default()
        });
        assert_eq!(item.id, "10");
        assert_eq!(item.description, "Best mods");
        assert_eq!(
            (item.versions, item.tags),
            (vec!["1.6".to_string(), "1.5".into()], vec!["Mod".to_string()])
        );
        assert_eq!(item.preview_url, None);
        assert!(item.is_collection);
        assert_eq!(item.children, ["3", "1"]);
    }

    /// Through the real Steam client, read-only (Steam shows "playing RimWorld" for a few
    /// seconds): `cargo test live_workshop_via_steam_client -- --ignored --nocapture`.
    /// The same items from the Web API check the layout of Steam's structures.
    #[test]
    #[ignore]
    fn live_workshop_via_steam_client() {
        let dll = steam::detect_steam_paths().steam_dll_path.expect("steam_api64.dll");
        let q = BrowseQuery {
            page: 2,
            ..Default::default()
        };
        let items = fetch_page_via_steam(&dll, &q).unwrap();
        println!("{} items on page 2", items.len());
        assert_eq!(items.len(), PER_PAGE);
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let web = fetch_items(&ids).unwrap();
        assert_eq!(items.len(), web.len());
        for (client, web) in items.iter().zip(&web).take(5) {
            println!(
                "{} | {} | {} subs (web {}) | {} | {:?} | {}",
                client.id,
                client.title,
                client.subscriptions,
                web.subscriptions,
                human_size(client.file_size),
                client.versions,
                client
                    .description
                    .chars()
                    .take(60)
                    .collect::<String>()
                    .replace('\n', " ")
            );
        }
        for (client, web) in items.iter().zip(&web) {
            assert_eq!(client.id, web.id);
            // The client gives the title in the Steam language of the user, the Web API the
            // author's own: only that it's there.
            assert!(!client.title.is_empty(), "{}", client.id);
            assert_eq!(client.time_updated, web.time_updated, "{}", client.id);
            assert_eq!(client.file_size, web.file_size, "{}", client.id);
            assert_eq!(client.versions, web.versions, "{}", client.id);
            assert!(client.preview_url.is_some(), "{}", client.id);
        }

        let found = fetch_page_via_steam(
            &dll,
            &BrowseQuery {
                text: "HugsLib".into(),
                page: 1,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(found.iter().any(|i| i.id == "818773962"));

        let cols = fetch_page_via_steam(
            &dll,
            &BrowseQuery {
                section: Section::Collections,
                page: 1,
                ..Default::default()
            },
        )
        .unwrap();
        println!("{} collections", cols.len());
        let first = cols
            .iter()
            .find(|c| !c.children.is_empty())
            .expect("a collection with mods");
        println!("{} | {} | {} mods", first.id, first.title, first.children.len());
        let mods = fetch_items_via_steam(&dll, &first.children).unwrap();
        println!("its mods through the client: {}", mods.len());
        assert!(!mods.is_empty());
    }

    #[test]
    fn collections_page_and_items() {
        let q = BrowseQuery {
            section: Section::Collections,
            page: 1,
            ..Default::default()
        };
        assert!(browse_url(&q).contains("&section=collections&"));
        // A collection's items sit inside it with `sortorder`, not `creator`.
        let html = r#"\"results\":[{\"publishedfileid\":\"10\",\"creator\":\"7\",\"children\":[{\"publishedfileid\":\"2009463077\",\"sortorder\":1}]},{\"publishedfileid\":\"11\",\"creator\":\"8\"}]"#;
        assert_eq!(parse_collection_ids(html), ["10", "11"]);
        let json = r#"{"response":{"collectiondetails":[
            {"publishedfileid":"10","result":1,"children":[
                {"publishedfileid":"3","sortorder":2},{"publishedfileid":"1","sortorder":0},
                {"publishedfileid":"2","sortorder":1},{"publishedfileid":"1","sortorder":3},
                {"publishedfileid":"4","sortorder":4,"filetype":2}]},
            {"publishedfileid":"11","result":9}
        ]}}"#;
        let cols = parse_collections(json).unwrap();
        assert_eq!(cols["10"].mods, ["1", "2", "3"]);
        assert_eq!(cols["10"].linked, ["4"]);
        assert!(!cols.contains_key("11"));
    }

    #[test]
    fn details_in_page_order() {
        let json = r#"{"response":{"publishedfiledetails":[
            {"publishedfileid":"2","result":1,"title":"Two","description":"[h1]Hi[/h1]\r\n[url=https://x]link[/url]","preview_url":"https://img/2.png","subscriptions":1500,"file_size":"2048","time_updated":100,"tags":[{"tag":"Mod"},{"tag":"1.6"}]},
            {"publishedfileid":"1","result":1,"title":" One ","subscriptions":3,"creator_app_id":766},
            {"publishedfileid":"3","result":9}
        ]}}"#;
        let ids = ["1".to_string(), "2".to_string(), "3".to_string()];
        let items = parse_items(json, &ids).unwrap();
        assert_eq!(items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert_eq!(items[0].title, "One");
        assert!(items[0].is_collection && !items[1].is_collection);
        assert_eq!(items[1].description, "Hi\nlink");
        assert_eq!((items[1].file_size, items[1].subscriptions), (2048, 1500));
        assert_eq!(items[1].versions, ["1.6"]);
        assert_eq!(items[1].tags, ["Mod"]);
    }

    #[test]
    fn bbcode_is_removed() {
        assert_eq!(
            bbcode_to_text("[b]Bold[/b] [img]https://i/x.png[/img]text\n\n\n\n[list][*]one[/list]"),
            "Bold text\n\none"
        );
    }

    #[test]
    fn numbers_for_people() {
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(5 * 1024 * 1024 + 300_000), "5.3 MB");
        assert_eq!(short_count(45_300), "45.3K");
        assert_eq!(short_count(1_234_567), "1.2M");
        assert_eq!(short_count(999), "999");
        assert_eq!(
            sized_preview("https://img/a.png", 320),
            "https://img/a.png?imw=320&ima=fit&impolicy=Letterbox&letterbox=false"
        );
    }

    /// The real catalog (run by hand: `cargo test --release live_workshop_browse -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_workshop_browse() {
        let (items, pages) = fetch_page(&BrowseQuery {
            version: Some("1.6".into()),
            page: 1,
            ..Default::default()
        })
        .unwrap();
        println!("{} items, {pages:?}", items.len());
        assert!(pages.is_some_and(|p| p.current == 1 && p.total > 100));
        for i in items.iter().take(5) {
            println!(
                "{} | {} | {} subs | {} | {:?} | {:?}",
                i.id,
                i.title,
                i.subscriptions,
                human_size(i.file_size),
                i.versions,
                i.preview_url
            );
        }
        assert!(items.len() >= 20);
        let url = items.iter().find_map(|i| i.preview_url.clone()).unwrap();
        let img = load_preview(&sized_preview(&url, 320), 320).expect("preview");
        println!("preview {}x{}", img.width(), img.height());
        let (found, _) = fetch_page(&BrowseQuery {
            text: "HugsLib".into(),
            page: 1,
            ..Default::default()
        })
        .unwrap();
        assert!(found.iter().any(|i| i.id == "818773962"));
        let (cols, _) = fetch_page(&BrowseQuery {
            section: Section::Collections,
            page: 1,
            ..Default::default()
        })
        .unwrap();
        println!("{} collections", cols.len());
        for c in cols.iter().take(3) {
            println!(
                "{} | {} | {} mods | {} favorites",
                c.id,
                c.title,
                c.children.len(),
                c.favorited
            );
        }
        assert!(cols.len() >= 20 && cols.iter().all(|c| c.is_collection));
        let first = cols.iter().find(|c| !c.children.is_empty()).unwrap();
        let mods = fetch_collection_mods(&first.children).unwrap();
        println!("first collection: {} of {} mods", mods.len(), first.children.len());
        assert!(!mods.is_empty());
        // Past the end.
        let (items, pages) = fetch_page(&BrowseQuery {
            text: "harmony".into(),
            page: 99_999,
            ..Default::default()
        })
        .unwrap();
        println!("{pages:?}");
        assert!(items.is_empty() && pages.is_some_and(|p| p.total > 1 && p.current > p.total));
    }
}
