use crate::models::{ModInfo, ModOrigin};
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use rayon::prelude::*;
use std::collections::HashSet;
use std::path::Path;

/// A folder's identity for comparing paths: the resolved path if it exists, else the
/// path itself; in lower case where paths ignore case (Windows).
fn dir_key(dir: &Path) -> String {
    crate::platform::path_key(&std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()))
}

/// The folders to read mods from, each once. The same folder can be set both as the
/// Workshop folder and as the game's Mods folder (a game without Steam, where Workshop
/// mods are copied into Mods): it is then read once, as the game's own Mods folder.
fn source_dirs<'a>(
    workshop_dir: Option<&'a Path>,
    local_dir: Option<&'a Path>,
    game_data_dir: Option<&'a Path>,
) -> Vec<(&'a Path, ModOrigin)> {
    let sources = [
        (workshop_dir, ModOrigin::Workshop),
        (local_dir, ModOrigin::Local),
        (game_data_dir, ModOrigin::Local),
    ];
    let mut out: Vec<(&Path, ModOrigin, String)> = Vec::new();
    for (dir, origin) in sources.into_iter().filter_map(|(d, o)| d.map(|d| (d, o))) {
        let key = dir_key(dir);
        match out.iter_mut().find(|(_, _, k)| *k == key) {
            // Seen already: the game's Mods folder wins over "Workshop".
            Some(existing) => {
                if origin == ModOrigin::Local {
                    existing.1 = ModOrigin::Local;
                }
            }
            None => out.push((dir, origin, key)),
        }
    }
    out.into_iter().map(|(d, o, _)| (d, o)).collect()
}

pub fn scan_mods(workshop_dir: Option<&Path>, local_dir: Option<&Path>, game_data_dir: Option<&Path>) -> Vec<ModInfo> {
    let mut targets = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for (dir, origin) in source_dirs(workshop_dir, local_dir, game_data_dir) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                // A mod folder reached twice (a link to another folder) is read once.
                if path.is_dir() && seen.insert(dir_key(&path)) {
                    targets.push((path, origin));
                }
            }
        }
    }

    // Def counts are cached by a fingerprint of each mod's Defs files: a rescan only
    // re-reads XML of mods that changed.
    let cache_path = crate::categories::cache_path();
    let cache = crate::categories::load_cache(&cache_path);

    let results: Vec<(ModInfo, crate::categories::DefStatsCacheEntry)> = targets
        .into_par_iter()
        .filter_map(|(dir, origin)| parse_mod_folder(&dir, origin, &cache))
        .collect();

    let new_cache: crate::categories::DefStatsCache = results
        .iter()
        .map(|(m, entry)| (m.dir_path.to_string_lossy().to_string(), entry.clone()))
        .collect();
    crate::categories::save_cache(&cache_path, &new_cache);

    results.into_iter().map(|(m, _)| m).collect()
}

/// `About/About.xml`, its name in any letter case, as the game finds it
/// (`GenFile.ResolveCaseInsensitiveFilePath`): on Linux a mod may well have `about.xml`.
pub fn about_xml(mod_dir: &Path) -> Option<std::path::PathBuf> {
    let about = mod_dir.join("About");
    let exact = about.join("About.xml");
    if exact.is_file() {
        return Some(exact);
    }
    let entries = std::fs::read_dir(&about).ok()?.flatten();
    entries
        .map(|e| e.path())
        .find(|p| p.is_file() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("about.xml")))
}

pub fn parse_mod_folder(
    dir: &Path,
    origin: ModOrigin,
    cache: &crate::categories::DefStatsCache,
) -> Option<(ModInfo, crate::categories::DefStatsCacheEntry)> {
    let about_file = about_xml(dir)?;

    // Lossy: a stray non-UTF-8 byte must not make the whole mod disappear.
    let xml_bytes = std::fs::read(&about_file).ok()?;
    let text = String::from_utf8_lossy(&xml_bytes);
    let mut meta = parse_about_meta(&text)?;
    if meta.package_id.is_empty() {
        // The game lists such a mod all the same, under an ID it makes up.
        let folder = dir.file_name()?.to_string_lossy();
        meta.package_id = made_up_package_id(&text, &folder, origin == ModOrigin::Workshop)?;
        if meta.name.is_empty() {
            meta.name = game_name_for_folder(&folder, origin == ModOrigin::Workshop);
        }
    }

    let languages = scan_languages(dir);

    let preview_path = [
        dir.join("About").join("Preview.png"),
        dir.join("About").join("Preview.jpg"),
        dir.join("About").join("preview.png"),
        dir.join("About").join("preview.jpg"),
        dir.join("Preview.png"),
        dir.join("preview.png"),
        dir.join("Preview.jpg"),
        dir.join("preview.jpg"),
    ]
    .into_iter()
    .find(|p| p.is_file());

    let steam_item_id = match origin {
        ModOrigin::Workshop => dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
            .map(|s| s.to_string()),
        ModOrigin::Local => None,
    };

    let content = scan_content(dir);
    let (def_stats, cache_entry) = crate::categories::def_stats_for(dir, &content.def_dirs, cache);

    let name_lower = meta.name.to_lowercase();
    let info = ModInfo {
        package_id: meta.package_id,
        name: meta.name,
        name_lower,
        author: meta.author,
        description: clean_description(&meta.description),
        dir_path: dir.to_path_buf(),
        preview_path,
        supported_versions: meta.supported_versions,
        load_after: meta.load_after,
        force_load_after: meta.force_load_after,
        load_before: meta.load_before,
        force_load_before: meta.force_load_before,
        dependencies: meta.dependencies,
        origin,
        languages,
        is_translation_mod: false,
        translation_of: None,
        parent_package_id: None,
        steam_item_id,
        has_defs: content.has_defs,
        has_assemblies: content.has_assemblies,
        has_other_content: content.has_other,
        has_patches: content.has_patches,
        has_textures: content.has_textures,
        def_stats,
        categories: Vec::new(),
        incompatible_with: meta.incompatible_with,
        dependency_alternatives: meta.dependency_alternatives,
        dependency_info: meta.dependency_info,
        unchecked_dependencies: meta.unchecked_dependencies,
        by_version: meta.by_version,
        frozen: crate::freeze::is_frozen(dir),
    };
    Some((info, cache_entry))
}

/// Folder names that mean "this mod has real content" (besides Defs and DLLs).
const CONTENT_DIR_NAMES: &[&str] = &[
    "patches",
    "textures",
    "sounds",
    "assetbundles",
    "shaders",
    "meshes",
    "materials",
];

/// What kinds of content a mod folder has. About/ and Languages/ are not looked into.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ContentKinds {
    pub has_defs: bool,
    pub has_assemblies: bool,
    /// Patches, Textures, Sounds, AssetBundles, Shaders...
    pub has_other: bool,
    pub has_patches: bool,
    pub has_textures: bool,
    /// Every Defs folder (root and version folders like 1.6/Defs).
    pub def_dirs: Vec<std::path::PathBuf>,
}

pub fn scan_content(dir: &Path) -> ContentKinds {
    let mut kinds = ContentKinds::default();
    let mut dll_found = false;

    {
        let walker = walkdir::WalkDir::new(dir).max_depth(4).into_iter().filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            match name.as_str() {
                "languages" | "about" | ".git" | "source" => false,
                "defs" => {
                    kinds.has_defs = true;
                    kinds.def_dirs.push(e.path().to_path_buf());
                    false // read later, file by file, by the category scanner
                }
                "assemblies" => {
                    // Counts even if the DLL sits deeper than the walk depth.
                    kinds.has_assemblies = true;
                    true
                }
                other if CONTENT_DIR_NAMES.contains(&other) => {
                    kinds.has_other = true;
                    match other {
                        "patches" => kinds.has_patches = true,
                        "textures" => kinds.has_textures = true,
                        _ => {}
                    }
                    false // thousands of files inside; the folder itself is enough
                }
                _ => true,
            }
        });

        for entry in walker.flatten() {
            if entry.file_type().is_file() && entry.file_name().to_string_lossy().to_lowercase().ends_with(".dll") {
                dll_found = true;
            }
        }
    }

    kinds.has_assemblies |= dll_found;
    kinds
}

/// Returns (has_defs, has_assemblies, has_other_content).
pub fn scan_content_kinds(dir: &Path) -> (bool, bool, bool) {
    let k = scan_content(dir);
    (k.has_defs, k.has_assemblies, k.has_other)
}

/// A dependency from `modDependencies`: the required packageId and the IDs that can
/// stand in for it (`alternativePackageIds`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AboutDependency {
    pub package_id: String,
    pub alternatives: Vec<String>,
    /// `displayName`.
    pub name: String,
    /// The item ID from `steamWorkshopUrl`.
    pub workshop_id: Option<String>,
    /// The game takes it into account (`ModMetaDataInternal.ValidateDependencies`): a packageId
    /// in its format, a `displayName`, and a `downloadUrl` or `steamWorkshopUrl` (official
    /// content needs none). Otherwise it leaves the dependency out without a word.
    pub game_checks: bool,
}

/// A packageId the game takes (`ModMetaDataInternal.PackageIdFormatRegex`): up to 60 letters,
/// digits and dots, a dot inside, never two in a row, starting with no dot and ending with no dot.
pub fn is_valid_package_id(id: &str) -> bool {
    let chars_ok = id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    let ends_ok = !id.starts_with('.') && id.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
    chars_ok && ends_ok && (2..=60).contains(&id.len()) && id.contains('.') && !id.contains("..")
}

/// The Workshop item ID in a `steamWorkshopUrl`: `steam://url/CommunityFilePage/123`,
/// `https://steamcommunity.com/(sharedfiles|workshop)/filedetails/?id=123`.
pub fn workshop_id_from_url(url: &str) -> Option<String> {
    let url = url.trim();
    let tail = match url.find("CommunityFilePage/") {
        Some(i) => &url[i + "CommunityFilePage/".len()..],
        None => &url[url.find("id=")? + 3..],
    };
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!digits.is_empty()).then_some(digits)
}

#[derive(Default, Debug)]
pub struct ParsedAboutMeta {
    pub package_id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub supported_versions: Vec<String>,
    pub load_after: Vec<String>,
    pub force_load_after: Vec<String>,
    pub load_before: Vec<String>,
    pub force_load_before: Vec<String>,
    pub dependencies: Vec<String>,
    /// Alternatives per dependency (lowercase dependency id -> alternative ids).
    pub dependency_alternatives: std::collections::HashMap<String, Vec<String>>,
    /// Name and Workshop ID per dependency (lowercase dependency id).
    pub dependency_info: std::collections::HashMap<String, crate::models::DependencyInfo>,
    /// Dependencies (lowercase) the game leaves out wherever they are named (`game_checks`).
    pub unchecked_dependencies: Vec<String>,
    pub incompatible_with: Vec<String>,
    /// `*ByVersion` blocks, keyed by game version ("1.6").
    pub by_version: crate::models::VersionedLists,
}

/// Minimal XML tree: About.xml files are small, and reading fields from a tree is far
/// more reliable than tracking a tag stack.
#[derive(Debug, Default)]
struct XmlNode {
    /// Lowercase tag name.
    name: String,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.name == name)
    }
    fn text_of(&self, name: &str) -> String {
        self.child(name).map(|c| c.text.trim().to_string()).unwrap_or_default()
    }
    /// Texts of `<li>` children of `<name>`.
    fn list(&self, name: &str) -> Vec<String> {
        self.child(name).map(li_texts).unwrap_or_default()
    }
}

fn li_texts(node: &XmlNode) -> Vec<String> {
    node.children
        .iter()
        .filter(|c| c.name == "li")
        .map(|c| c.text.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Builds the tree. A syntax error stops reading but keeps everything parsed so far,
/// so a mod with a slightly broken About.xml still shows up instead of vanishing.
fn parse_xml_tree(xml: &str) -> Option<XmlNode> {
    let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut stack: Vec<XmlNode> = vec![XmlNode::default()]; // synthetic document node

    let push_text = |stack: &mut Vec<XmlNode>, text: &str| {
        if let Some(top) = stack.last_mut() {
            if !top.text.is_empty() {
                top.text.push(' ');
            }
            top.text.push_str(text.trim());
        }
    };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => stack.push(XmlNode {
                name: String::from_utf8_lossy(e.local_name().as_ref()).to_lowercase(),
                ..Default::default()
            }),
            Ok(Event::Empty(ref e)) => {
                let node = XmlNode {
                    name: String::from_utf8_lossy(e.local_name().as_ref()).to_lowercase(),
                    ..Default::default()
                };
                if let Some(top) = stack.last_mut() {
                    top.children.push(node);
                }
            }
            Ok(Event::End(_)) => {
                if stack.len() > 1 {
                    let node = stack.pop().unwrap();
                    stack.last_mut().unwrap().children.push(node);
                }
            }
            Ok(Event::Text(ref e)) => {
                let text = e
                    .unescape()
                    .map(|t| t.to_string())
                    .unwrap_or_else(|_| String::from_utf8_lossy(e.as_ref()).to_string());
                push_text(&mut stack, &text);
            }
            Ok(Event::CData(ref e)) => push_text(&mut stack, &String::from_utf8_lossy(e.as_ref())),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    // Close nodes left open by a syntax error.
    while stack.len() > 1 {
        let node = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(node);
    }
    let doc = stack.pop()?;
    doc.children.into_iter().find(|c| c.name == "modmetadata")
}

fn parse_dependencies(node: &XmlNode) -> Vec<AboutDependency> {
    node.children
        .iter()
        .filter(|c| c.name == "li")
        .filter_map(|li| {
            let package_id = li.text_of("packageid");
            let name = li.text_of("displayname");
            let steam_url = li.text_of("steamworkshopurl");
            let has_url = !steam_url.is_empty() || !li.text_of("downloadurl").is_empty();
            let game_checks = is_valid_package_id(&package_id)
                && !name.is_empty()
                && (has_url || package_id.to_lowercase().contains("ludeon"));
            (!package_id.is_empty()).then(|| AboutDependency {
                alternatives: li.list("alternativepackageids"),
                name: strip_rich_text(&name),
                workshop_id: workshop_id_from_url(&steam_url),
                game_checks,
                package_id,
            })
        })
        .collect()
}

/// `<xByVersion><v1.6><li>..</li></v1.6></xByVersion>` -> {"1.6": [..]}
fn by_version<T>(
    root: &XmlNode,
    name: &str,
    read: impl Fn(&XmlNode) -> Vec<T>,
) -> std::collections::HashMap<String, Vec<T>> {
    root.child(name)
        .map(|block| {
            block
                .children
                .iter()
                .map(|v| (v.name.trim_start_matches('v').to_string(), read(v)))
                .collect()
        })
        .unwrap_or_default()
}

/// Unity's rich text: `<color=#ff0000>`, `<size=20>`, `<b>`, `<i>`, `<material=1>` and their ends.
static RICH_TEXT_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)<(?:color|size|material)\s*=[^<>]*>|</(?:color|size|material)\s*>|</?[bi]\s*>").unwrap()
});

/// What the game shows of a text with rich text tags.
fn strip_rich_text(text: &str) -> String {
    RICH_TEXT_RE.replace_all(text, "").trim().to_string()
}

/// What About.xml says, of a mod with a packageId (`parse_about_meta` takes one without, too).
pub fn parse_about_xml(xml: &str) -> Option<ParsedAboutMeta> {
    parse_about_meta(xml).filter(|meta| !meta.package_id.is_empty())
}

/// The ID and the name of the mod an About.xml is of; `None` when it is no mod's. `folder`: the
/// name of the mod's folder.
pub fn about_identity(xml: &str, folder: &str) -> Option<(String, String)> {
    let meta = parse_about_meta(xml)?;
    let id = Some(meta.package_id).filter(|id| !id.is_empty());
    let name = Some(meta.name).filter(|name| !name.is_empty());
    Some((
        id.or_else(|| made_up_package_id(xml, folder, false))?,
        name.unwrap_or_else(|| folder.to_string()),
    ))
}

/// The name the game gives a mod whose About.xml has none.
fn game_name_for_folder(folder: &str, workshop: bool) -> String {
    if workshop {
        format!("Workshop mod {folder}")
    } else {
        folder.to_string()
    }
}

/// The text of a field of `<ModMetaData>` the way the game reads it (`DirectXmlToObject`):
/// `None` when there is no such field; "" when it is empty; a CDATA section as it is; text
/// with its entities read and `\n` made a line break. Line ends stay as they are: the game's
/// `XmlDocument.LoadXml` leaves `\r\n` alone.
fn game_field_text(xml: &str, field: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));
    let mut depth = 0usize;
    let mut inside = false;
    let mut parts: Vec<(bool, String)> = Vec::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                depth += 1;
                if inside {
                    return Some(String::new());
                }
                inside = depth == 2 && e.name().as_ref() == field.as_bytes();
            }
            Event::Empty(e) if depth == 1 && e.name().as_ref() == field.as_bytes() => return Some(String::new()),
            Event::End(_) => {
                if inside && depth == 2 {
                    break;
                }
                depth = depth.saturating_sub(1);
            }
            Event::Text(t) if inside => {
                let text = t.unescape().map(|c| c.into_owned()).unwrap_or_default();
                parts.push((false, text));
            }
            Event::CData(c) if inside => parts.push((true, String::from_utf8_lossy(&c).into_owned())),
            Event::Eof => return None,
            _ => {}
        }
    }
    Some(match parts.as_slice() {
        [] => String::new(),
        [(true, cdata)] => cdata.clone(),
        [(false, text)] => text.replace("\\n", "\n"),
        more => more.iter().map(|(_, s)| s.as_str()).collect(),
    })
}

/// The packageId the game makes up for a mod without one (`ModMetaDataInternal.TryParsePackageId`):
/// its author and three digits of a hash of its description, a dot, its name; every character
/// that isn't an ASCII letter or digit turned into a capital letter. The game's active list
/// holds it in lower case.
pub fn made_up_package_id(xml: &str, folder: &str, workshop: bool) -> Option<String> {
    let author = game_field_text(xml, "author").unwrap_or_else(|| "Anonymous".to_string());
    let description = game_field_text(xml, "description").unwrap_or_else(|| "No description provided.".to_string());
    let name = game_field_text(xml, "name")
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| game_name_for_folder(folder, workshop));
    let digits = if description.is_empty() {
        "none".to_string()
    } else {
        // `GenText.StableStringHash`: over UTF-16 code units, wrapping like a C# int.
        let hash = description
            .encode_utf16()
            .fold(23i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)));
        hash.to_string().replace('-', "").chars().take(3).collect()
    };
    let ascii = |text: &str| -> String {
        text.encode_utf16()
            .map(
                |c| match char::from_u32(u32::from(c)).filter(|ch| ch.is_ascii_alphanumeric()) {
                    Some(ch) => ch,
                    None => char::from((c % 25 + 65) as u8),
                },
            )
            .collect()
    };
    Some(format!("{}.{}", ascii(&format!("{author}{digits}")), ascii(&name)))
}

/// What About.xml says; the packageId may be missing.
fn parse_about_meta(xml: &str) -> Option<ParsedAboutMeta> {
    // Written as they are, not escaped, the tags are no XML (`<color=red>`) or nodes of their
    // own (`<b>`): reading would stop there, or lose the text inside.
    let root = parse_xml_tree(&RICH_TEXT_RE.replace_all(xml, ""))?;
    let shown = |name: &str| strip_rich_text(&root.text_of(name));
    let mut meta = ParsedAboutMeta {
        package_id: root.text_of("packageid"),
        name: shown("name"),
        author: shown("author"),
        description: shown("description"),
        supported_versions: root.list("supportedversions"),
        load_after: root.list("loadafter"),
        force_load_after: root.list("forceloadafter"),
        load_before: root.list("loadbefore"),
        force_load_before: root.list("forceloadbefore"),
        incompatible_with: root.list("incompatiblewith"),
        ..Default::default()
    };
    if meta.author.is_empty() {
        meta.author = strip_rich_text(&root.list("authors").join(", "));
    }

    // Lowercase IDs of dependencies written in full somewhere, and of those that are not.
    let mut checked: HashSet<String> = HashSet::new();
    let mut unchecked: Vec<String> = Vec::new();
    let mut add_deps = |deps: Vec<AboutDependency>, into_versioned: Option<&str>| {
        if let Some(v) = into_versioned {
            // An empty block too: on its version the mod needs nothing.
            meta.by_version.dependencies.entry(v.to_string()).or_default();
        }
        for d in deps {
            let lower = d.package_id.to_lowercase();
            if d.game_checks {
                checked.insert(lower);
            } else if !unchecked.contains(&lower) {
                unchecked.push(lower);
            }
            if !d.alternatives.is_empty() {
                meta.dependency_alternatives
                    .insert(d.package_id.to_lowercase(), d.alternatives.clone());
            }
            if !d.name.is_empty() || d.workshop_id.is_some() {
                meta.dependency_info.insert(
                    d.package_id.to_lowercase(),
                    crate::models::DependencyInfo {
                        name: d.name.clone(),
                        workshop_id: d.workshop_id.clone(),
                    },
                );
            }
            match into_versioned {
                Some(v) => meta
                    .by_version
                    .dependencies
                    .entry(v.to_string())
                    .or_default()
                    .push(d.package_id),
                None => meta.dependencies.push(d.package_id),
            }
        }
    };
    if let Some(deps) = root.child("moddependencies") {
        add_deps(parse_dependencies(deps), None);
    }
    for (version, deps) in by_version(&root, "moddependenciesbyversion", parse_dependencies) {
        add_deps(deps, Some(&version));
    }
    unchecked.retain(|id| !checked.contains(id));
    meta.unchecked_dependencies = unchecked;
    meta.by_version.load_after = by_version(&root, "loadafterbyversion", li_texts);
    meta.by_version.load_before = by_version(&root, "loadbeforebyversion", li_texts);
    meta.by_version.incompatible_with = by_version(&root, "incompatiblewithbyversion", li_texts);

    if meta.package_id.is_empty() {
        return Some(meta);
    }
    if meta.name.is_empty() {
        meta.name = match meta.package_id.to_lowercase().as_str() {
            "ludeon.rimworld" => "Core".to_string(),
            "ludeon.rimworld.royalty" => "Royalty".to_string(),
            "ludeon.rimworld.ideology" => "Ideology".to_string(),
            "ludeon.rimworld.biotech" => "Biotech".to_string(),
            "ludeon.rimworld.anomaly" => "Anomaly".to_string(),
            "ludeon.rimworld.odyssey" => "Odyssey".to_string(),
            _ => meta.package_id.clone(),
        };
    }

    Some(meta)
}

/// "1.6", "v1.6" or "1.6.4633" -> (1, 6): versions are compared as numbers (1.10 is after 1.9).
fn version_number(text: &str) -> Option<(u32, u32)> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let mm = crate::game_install::major_minor(text)?;
    let (major, minor) = mm.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The block of `*ByVersion` lists that holds for the mod in this game, by its name ("1.7"), as
/// the game picks it (`ModMetaDataInternal.InitVersionedData`, `VersionedData.GetItemForVersion`):
/// the game's own version; on 1.7 and later, for a mod that doesn't support the game, also
/// the newest version before it that the mod supports. 1.6 knows no such second choice.
fn versioned_keys(m: &ModInfo, game: (u32, u32)) -> [Option<String>; 2] {
    let name = |v: (u32, u32)| format!("{}.{}", v.0, v.1);
    let supported: Vec<(u32, u32)> = m.supported_versions.iter().filter_map(|v| version_number(v)).collect();
    let fallback = (game >= (1, 7) && !supported.contains(&game))
        .then(|| supported.iter().copied().filter(|v| *v < game).max())
        .flatten();
    [Some(name(game)), fallback.map(name)]
}

/// Puts the `*ByVersion` lists for the installed game version in place of the plain lists, the
/// way the game does it: the block it picks (see `versioned_keys`) replaces the plain list, even
/// an empty one; without such a block the plain list holds. With the game version unknown, all
/// of them are added to the plain lists. Call once after scanning.
pub fn resolve_versioned_fields(mods: &mut [ModInfo], game_mm: Option<&str>) {
    fn resolve(
        into: &mut Vec<String>,
        map: &std::collections::HashMap<String, Vec<String>>,
        keys: Option<&[Option<String>; 2]>,
    ) {
        let Some(keys) = keys else {
            let mut lists: Vec<(&String, &Vec<String>)> = map.iter().collect();
            lists.sort();
            for id in lists.into_iter().flat_map(|(_, ids)| ids) {
                if !into.iter().any(|x| x.eq_ignore_ascii_case(id)) {
                    into.push(id.clone());
                }
            }
            return;
        };
        // By name, as the game looks them up: `<v1.06>` is no block of 1.6.
        let block = keys
            .iter()
            .flatten()
            .find_map(|key| map.iter().find(|(v, _)| v.trim() == key));
        if let Some((_, ids)) = block {
            into.clone_from(ids);
        }
    }
    let game = game_mm.and_then(version_number);
    for m in mods.iter_mut() {
        let keys = game.map(|game| versioned_keys(m, game));
        let v = m.by_version.clone();
        resolve(&mut m.dependencies, &v.dependencies, keys.as_ref());
        resolve(&mut m.load_after, &v.load_after, keys.as_ref());
        resolve(&mut m.load_before, &v.load_before, keys.as_ref());
        resolve(&mut m.incompatible_with, &v.incompatible_with, keys.as_ref());
    }
}
static BBCODE_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\[/?(b|i|u|list|\*|h1|h2|h3|code|strike|spoiler|url.*?|table|tr|th|td)\]").unwrap()
});

fn clean_description(desc: &str) -> String {
    if desc.is_empty() {
        return String::new();
    }
    // The game reads a "\\n" in About.xml as a new line.
    let desc = desc.replace("\\n", "\n");
    let cleaned = BBCODE_RE.replace_all(&desc, "");
    cleaned.trim().to_string()
}

pub fn scan_languages(mod_dir: &Path) -> Vec<String> {
    let mut langs = HashSet::new();

    let root_langs = mod_dir.join("Languages");
    if root_langs.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&root_langs) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    if let Some(name) = entry.file_name().to_str() {
                        langs.insert(name.to_string());
                    }
                }
            }
        }
    }

    if let Ok(entries) = std::fs::read_dir(mod_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let ver_langs = path.join("Languages");
                if ver_langs.is_dir() {
                    if let Ok(l_entries) = std::fs::read_dir(&ver_langs) {
                        for l_entry in l_entries.flatten() {
                            if l_entry.path().is_dir() {
                                if let Some(name) = l_entry.file_name().to_str() {
                                    langs.insert(name.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut result: Vec<String> = langs.into_iter().collect();
    result.sort();
    result
}

/// Lists the mods as the game does (`ModLister.TryAddMod`). A mod that is both in the Mods folder
/// and in the Workshop is listed twice, the Workshop copy as `<id>_steam`. Of two copies from the
/// same place the game takes one and never looks at the other: `turned_away` has the ones it didn't
/// take (`copies_turned_away`); without them the first copy found is listed. The other one goes to
/// `DuplicateModEntry::spare`.
/// Returns the listed mods and the mods with several copies and where they are.
pub fn dedupe_mods(mods: Vec<ModInfo>, turned_away: &[std::path::PathBuf]) -> (Vec<ModInfo>, Vec<DuplicateModEntry>) {
    let turned_away: HashSet<String> = turned_away.iter().map(|dir| dir_key(dir)).collect();
    let mut listed: Vec<ModInfo> = Vec::with_capacity(mods.len());
    let mut index: std::collections::HashMap<(String, bool), usize> = std::collections::HashMap::new();
    let mut dups: Vec<DuplicateModEntry> = Vec::new();
    let mut dup_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();

    for m in mods {
        let id = m.package_id.to_lowercase();
        let workshop = m.origin == ModOrigin::Workshop;
        let same_place = index.get(&(id.clone(), workshop)).copied();
        let twin = index.get(&(id.clone(), !workshop)).copied();
        if let Some(first) = same_place.or(twin) {
            // The same folder reached twice is not a second copy.
            let here = dir_key(&m.dir_path);
            if [same_place, twin]
                .into_iter()
                .flatten()
                .any(|at| dir_key(&listed[at].dir_path) == here)
            {
                continue;
            }
            let at = *dup_index.entry(id.clone()).or_insert_with(|| {
                dups.push(DuplicateModEntry {
                    package_id: listed[first].package_id.clone(),
                    name: listed[first].name.clone(),
                    origins: vec![(listed[first].origin, listed[first].dir_path.clone())],
                    spare: Vec::new(),
                });
                dups.len() - 1
            });
            dups[at].origins.push((m.origin, m.dir_path.clone()));
        }
        match same_place {
            None => {
                index.insert((id, workshop), listed.len());
                listed.push(m);
            }
            Some(at) => {
                let mut spare = if turned_away.contains(&dir_key(&listed[at].dir_path))
                    && !turned_away.contains(&dir_key(&m.dir_path))
                {
                    std::mem::replace(&mut listed[at], m)
                } else {
                    m
                };
                let folder = spare.dir_path.file_name().unwrap_or_default().to_string_lossy();
                spare.package_id = format!("{}{SPARE}{folder}", spare.package_id);
                if let Some(&dup) = dup_index.get(&id) {
                    dups[dup].spare.push(spare);
                }
            }
        }
    }

    // A frozen copy next to its subscription is what the user asked for, not a mistake: it
    // stands for both.
    let mut frozen: HashSet<String> = HashSet::new();
    let mut hidden: HashSet<usize> = HashSet::new();
    for ((id, workshop), &at) in &index {
        let Some(&local) = index.get(&(id.clone(), false)).filter(|_| *workshop) else {
            continue;
        };
        if listed[local].frozen {
            frozen.insert(id.clone());
            hidden.insert(at);
        } else {
            listed[at].package_id.push_str("_steam");
        }
    }
    dups.retain(|d| !frozen.contains(&d.package_id.to_lowercase()));
    let listed = listed.into_iter().enumerate().filter(|(at, _)| !hidden.contains(at));
    (listed.map(|(_, m)| m).collect(), dups)
}

/// The mods without the second copy of any (`<id>` and `<id>_steam`): the one that is on stays,
/// the one from the Mods folder when both or none are. For checks that know mods by plain IDs.
pub fn one_copy_each(mods: &[ModInfo], active: &[String]) -> Vec<ModInfo> {
    let on: HashSet<String> = active.iter().map(|id| id.to_lowercase()).collect();
    let ids: HashSet<String> = mods.iter().map(|m| m.package_id.to_lowercase()).collect();
    let steam_wins = |plain: &str| !on.contains(plain) && on.contains(&format!("{plain}_steam"));
    let stays = |m: &&ModInfo| {
        let id = m.package_id.to_lowercase();
        match id.strip_suffix("_steam") {
            Some(plain) if ids.contains(plain) => steam_wins(plain),
            _ => !(ids.contains(&format!("{id}_steam")) && steam_wins(&id)),
        }
    };
    mods.iter().filter(stays).cloned().collect()
}

/// The copies the game didn't take at its last start: it names them in its log, each followed by
/// the one it took. Which of two Workshop copies that is depends on the order Steam gives them in.
pub fn copies_turned_away(log: &str) -> Vec<std::path::PathBuf> {
    let mut lines = log.lines();
    let mut found: Vec<std::path::PathBuf> = Vec::new();
    while let Some(line) = lines.next() {
        if !line.contains("Tried loading mod with the same packageId multiple times") {
            continue;
        }
        let (Some(away), Some(taken)) = (lines.next(), lines.next()) else {
            break;
        };
        // The list is made anew now and then: the last word counts.
        let (away, taken) = (Path::new(away.trim()), Path::new(taken.trim()));
        found.retain(|dir| dir != taken && dir != away);
        found.push(away.to_path_buf());
    }
    found
}

/// `copies_turned_away` of the newest log on this computer.
pub fn last_copies_turned_away() -> Vec<std::path::PathBuf> {
    use std::io::Read;
    // The game says it while it starts; a log of a long play may be huge.
    const START: u64 = 16 * 1024 * 1024;
    let logs = crate::analyzer::detect_rimworld_log_paths();
    let mut text = Vec::new();
    if let Some(file) = logs.first().and_then(|(_, path)| std::fs::File::open(path).ok()) {
        // A read that breaks off leaves what was read.
        let _ = file.take(START).read_to_end(&mut text);
    }
    copies_turned_away(&String::from_utf8_lossy(&text))
}

#[derive(Debug, Clone)]
pub struct DuplicateModEntry {
    pub package_id: String,
    pub name: String,
    pub origins: Vec<(ModOrigin, std::path::PathBuf)>,
    /// The copies the game doesn't list: rows of their own to be seen and deleted, with the ID `<id>#<folder>`; they can't be turned on.
    pub spare: Vec<ModInfo>,
}

/// Stands between the ID and the folder of a copy the game doesn't list. No real ID has it.
const SPARE: char = '#';

/// The ID is of a copy the game doesn't list (`DuplicateModEntry::spare`).
pub fn is_spare(id: &str) -> bool {
    id.contains(SPARE)
}

/// The ID without the folder of a copy the game doesn't list.
pub fn without_folder(id: &str) -> &str {
    id.split(SPARE).next().unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, origin: ModOrigin, dir: &str) -> ModInfo {
        ModInfo {
            package_id: id.to_string(),
            name: id.to_string(),
            name_lower: id.to_lowercase(),
            author: String::new(),
            description: String::new(),
            dir_path: std::path::PathBuf::from(dir),
            preview_path: None,
            supported_versions: vec![],
            load_after: vec![],
            force_load_after: vec![],
            load_before: vec![],
            force_load_before: vec![],
            dependencies: vec![],
            origin,
            languages: vec![],
            is_translation_mod: false,
            translation_of: None,
            parent_package_id: None,
            steam_item_id: None,
            has_defs: true,
            has_assemblies: false,
            has_other_content: false,
            ..Default::default()
        }
    }

    #[test]
    fn one_folder_set_as_workshop_and_mods_is_read_once() {
        let dir = std::env::temp_dir().join(format!("rwmm_scan_same_{}", std::process::id()));
        let data = dir.join("Data");
        std::fs::create_dir_all(&data).unwrap();
        let mods = dir.join("Mods");
        std::fs::create_dir_all(&mods).unwrap();
        // Same folder, written differently, as on a game without Steam: a trailing separator
        // of the system (`\` on Windows, `/` elsewhere), and other case where case doesn't
        // make another folder (Windows, macOS).
        let mut spelled = mods.display().to_string();
        if crate::platform::CASE_INSENSITIVE_PATHS {
            spelled = spelled.to_uppercase();
        }
        spelled.push(std::path::MAIN_SEPARATOR);
        let mods_other_spelling = std::path::PathBuf::from(spelled);

        let sources = source_dirs(Some(&mods_other_spelling), Some(&mods), Some(&data));
        assert_eq!(sources.len(), 2, "Mods once, Data once");
        assert_eq!(
            sources[0].1,
            ModOrigin::Local,
            "the game's Mods folder wins over Workshop"
        );
        assert_eq!(sources[1].0, data.as_path());

        // A real Steam setup keeps both folders.
        let workshop = dir.join("workshop");
        std::fs::create_dir_all(&workshop).unwrap();
        let sources = source_dirs(Some(&workshop), Some(&mods), None);
        assert_eq!(
            sources.iter().map(|s| s.1).collect::<Vec<_>>(),
            [ModOrigin::Workshop, ModOrigin::Local]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_folder_is_not_reported_as_a_copy() {
        let dir = std::env::temp_dir().join(format!("rwmm_scan_dup_{}", std::process::id()));
        let folder = dir.join("Mods").join("1195427067");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.display().to_string();
        let (unique, dups) = dedupe_mods(
            vec![
                m("com.bymarcin.ArchitectIcons", ModOrigin::Workshop, &path),
                m(
                    "com.bymarcin.ArchitectIcons",
                    ModOrigin::Local,
                    &if crate::platform::CASE_INSENSITIVE_PATHS {
                        path.to_uppercase()
                    } else {
                        format!("{path}/")
                    },
                ),
            ],
            &[],
        );
        assert_eq!(unique.len(), 1);
        assert!(dups.is_empty(), "one folder seen twice is not two copies");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn workshop_id_comes_out_of_every_url_form() {
        for url in [
            "steam://url/CommunityFilePage/2009463077",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077",
            "https://steamcommunity.com/workshop/filedetails/?id=2009463077&searchtext=",
            "  https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077  ",
        ] {
            assert_eq!(workshop_id_from_url(url).as_deref(), Some("2009463077"), "{url}");
        }
        assert_eq!(workshop_id_from_url(""), None);
        assert_eq!(workshop_id_from_url("https://github.com/pardeike/Harmony"), None);
    }

    const ABOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<ModMetaData>
  <name>Test &amp; Mod</name>
  <author>Someone</author>
  <packageId>Someone.TestMod</packageId>
  <supportedVersions><li>1.5</li><li>1.6</li></supportedVersions>
  <description><![CDATA[Line one]]></description>
  <modDependencies>
    <li>
      <alternativePackageIds><li>zetrith.prepatcher</li></alternativePackageIds>
      <packageId>brrainz.harmony</packageId>
      <displayName>Harmony</displayName>
      <steamWorkshopUrl>steam://url/CommunityFilePage/2009463077</steamWorkshopUrl>
    </li>
  </modDependencies>
  <modDependenciesByVersion>
    <v1.6><li><packageId>OskarPotocki.VanillaFactionsExpanded.Core</packageId></li></v1.6>
    <v1.5><li><packageId>old.framework</packageId></li></v1.5>
  </modDependenciesByVersion>
  <loadAfter><li>ludeon.rimworld</li></loadAfter>
  <loadAfterByVersion><v1.6><li>a.after16</li></v1.6></loadAfterByVersion>
  <loadBeforeByVersion><v1.5><li>b.before15</li></v1.5></loadBeforeByVersion>
  <incompatibleWith><li>bad.mod</li></incompatibleWith>
</ModMetaData>"#;

    #[test]
    fn parses_about_with_versions_alternatives_incompatible() {
        let meta = parse_about_xml(ABOUT).unwrap();
        assert_eq!(meta.package_id, "Someone.TestMod");
        assert_eq!(meta.name, "Test & Mod");
        assert_eq!(meta.description, "Line one");
        assert_eq!(meta.supported_versions, vec!["1.5", "1.6"]);
        assert_eq!(meta.dependencies, vec!["brrainz.harmony"]);
        assert_eq!(
            meta.dependency_alternatives["brrainz.harmony"],
            vec!["zetrith.prepatcher"]
        );
        assert_eq!(meta.incompatible_with, vec!["bad.mod"]);
        // The name and Workshop item the player can find a missing dependency by.
        assert_eq!(meta.dependency_info["brrainz.harmony"].name, "Harmony");
        assert_eq!(
            meta.dependency_info["brrainz.harmony"].workshop_id.as_deref(),
            Some("2009463077")
        );
        assert_eq!(meta.load_after, vec!["ludeon.rimworld"]);
        assert_eq!(
            meta.by_version.dependencies["1.6"],
            vec!["OskarPotocki.VanillaFactionsExpanded.Core"]
        );
        assert_eq!(meta.by_version.load_after["1.6"], vec!["a.after16"]);
        assert_eq!(meta.by_version.load_before["1.5"], vec!["b.before15"]);

        // Resolve for 1.6: the 1.6 blocks take the place of the plain lists, as in the game.
        let mut mods = vec![ModInfo {
            package_id: meta.package_id.clone(),
            dependencies: meta.dependencies.clone(),
            load_after: meta.load_after.clone(),
            by_version: meta.by_version.clone(),
            ..Default::default()
        }];
        resolve_versioned_fields(&mut mods, Some("1.6"));
        assert_eq!(mods[0].dependencies, vec!["OskarPotocki.VanillaFactionsExpanded.Core"]);
        assert_eq!(mods[0].load_after, vec!["a.after16"]);
        assert!(mods[0].load_before.is_empty(), "1.5-only loadBefore is not used on 1.6");
    }

    /// What the game itself does (decompiled: 1.6.4871 and 1.7.5031, `InitVersionedData` and
    /// `VersionedData.GetItemForVersion`).
    #[test]
    fn the_block_the_game_picks() {
        let after = |versions: &[&str], supported: &[&str], plain: &[&str], game: Option<&str>| {
            let mut mods = vec![ModInfo {
                load_after: plain.iter().map(|v| v.to_string()).collect(),
                supported_versions: supported.iter().map(|v| v.to_string()).collect(),
                by_version: crate::models::VersionedLists {
                    load_after: versions
                        .iter()
                        .map(|v| (v.to_string(), vec![format!("after.{v}")]))
                        .collect(),
                    ..Default::default()
                },
                ..Default::default()
            }];
            resolve_versioned_fields(&mut mods, game);
            mods.remove(0).load_after
        };
        const ALL: &[&str] = &["1.5", "1.6", "1.7"];
        // The game's own block, whatever the mod supports.
        assert_eq!(
            after(&["1.5", "1.6", "1.7"], ALL, &["plain"], Some("1.7")),
            ["after.1.7"]
        );
        assert_eq!(after(&["1.7"], &[], &[], Some("1.7.4984")), ["after.1.7"]);
        assert_eq!(after(&["1.6"], ALL, &["plain"], Some("1.6")), ["after.1.6"]);
        // 1.7, a mod made for 1.6 at most: its 1.6 block.
        assert_eq!(
            after(&["1.5", "1.6"], &["1.5", "1.6"], &["plain"], Some("1.7")),
            ["after.1.6"]
        );
        // ...the newest it supports, not the newest block.
        assert_eq!(after(&["1.5", "1.6"], &["1.5"], &["plain"], Some("1.7")), ["after.1.5"]);
        // ...yet its own block first, should it have one without saying it supports 1.7.
        assert_eq!(after(&["1.6", "1.7"], &["1.6"], &["plain"], Some("1.7")), ["after.1.7"]);
        // ...and only when it supports none of 1.7.
        assert_eq!(after(&["1.6"], ALL, &["plain"], Some("1.7")), ["plain"]);
        // No block for that version: the plain list. Newer ones never hold.
        assert_eq!(after(&["1.5"], &["1.6"], &["plain"], Some("1.7")), ["plain"]);
        assert_eq!(after(&["1.8"], &["1.8"], &["plain"], Some("1.7")), ["plain"]);
        // 1.6 knows no second choice.
        assert_eq!(after(&["1.5"], &["1.5"], &["plain"], Some("1.6")), ["plain"]);
        // A block is found by its name: `<v1.07>` is none of 1.7's.
        assert_eq!(after(&["1.07"], ALL, &["plain"], Some("1.7")), ["plain"]);
        // Versions are numbers, and a version is "1.7" however it is written in supportedVersions.
        assert_eq!(after(&["1.9"], &["1.9"], &["plain"], Some("1.10")), ["after.1.9"]);
        assert_eq!(
            after(&["1.6"], &["1.6", "1.7.5031"], &["plain"], Some("1.7")),
            ["plain"]
        );
        // Unknown game version: all of them, always in the same order.
        assert_eq!(
            after(&["1.6", "1.5"], ALL, &["plain"], None),
            ["plain", "after.1.5", "after.1.6"]
        );
    }

    /// Found while looking into issue 4: what only the 1.5 block names isn't needed on 1.7; the
    /// game, for a mod made for 1.6 at most, takes the 1.6 block. (The About.xml of
    /// the issue itself was never seen: this one is made up.)
    #[test]
    fn an_older_versions_dependency_is_none_on_a_newer_game() {
        let about = "<ModMetaData><packageId>Telefonmast.GraphicsSettings</packageId>\
             <supportedVersions><li>1.5</li><li>1.6</li></supportedVersions>\
             <modDependencies><li><packageId>brrainz.harmony</packageId></li></modDependencies>\
             <modDependenciesByVersion>\
               <v1.5><li><packageId>Telefonmast.TeleCore</packageId></li></v1.5>\
               <v1.6/>\
             </modDependenciesByVersion>\
             <incompatibleWithByVersion><v1.5><li>old.mod</li></v1.5></incompatibleWithByVersion>\
             </ModMetaData>";
        let meta = parse_about_xml(about).unwrap();
        let resolved = |game: &str| {
            let mut mods = vec![ModInfo {
                dependencies: meta.dependencies.clone(),
                supported_versions: meta.supported_versions.clone(),
                by_version: meta.by_version.clone(),
                ..Default::default()
            }];
            resolve_versioned_fields(&mut mods, Some(game));
            let m = mods.remove(0);
            (m.dependencies, m.incompatible_with)
        };
        // An empty block is one: on 1.6 and (by it) on 1.7 the mod needs nothing.
        assert_eq!(resolved("1.7"), (vec![], vec![]));
        assert_eq!(resolved("1.6"), (vec![], vec![]));
        assert_eq!(
            resolved("1.5"),
            (vec!["Telefonmast.TeleCore".to_string()], vec!["old.mod".to_string()])
        );
    }

    /// The game leaves a dependency out when About.xml doesn't name it in full (decompiled
    /// `ValidateDependencies`): the manager says so instead of calling it a must.
    #[test]
    fn dependencies_the_game_leaves_out() {
        let dep = |inner: &str| {
            let about = format!(
                "<ModMetaData><packageId>a.b</packageId><modDependencies><li>{inner}</li></modDependencies></ModMetaData>"
            );
            parse_about_xml(&about).unwrap().unchecked_dependencies
        };
        const URL: &str = "<steamWorkshopUrl>steam://url/CommunityFilePage/1</steamWorkshopUrl>";
        let none: Vec<String> = Vec::new();
        assert_eq!(
            dep(&format!(
                "<packageId>Some.Mod</packageId><displayName>M</displayName>{URL}"
            )),
            none
        );
        assert_eq!(
            dep("<packageId>Some.Mod</packageId><displayName>M</displayName><downloadUrl>x</downloadUrl>"),
            none
        );
        // Official content needs no address.
        assert_eq!(
            dep("<packageId>Ludeon.RimWorld.Biotech</packageId><displayName>B</displayName>"),
            none
        );
        assert_eq!(
            dep("<packageId>Some.Mod</packageId><displayName>M</displayName>"),
            ["some.mod"]
        );
        assert_eq!(dep(&format!("<packageId>Some.Mod</packageId>{URL}")), ["some.mod"]);
        assert_eq!(
            dep(&format!(
                "<packageId>Some..Mod</packageId><displayName>M</displayName>{URL}"
            )),
            ["some..mod"]
        );
        // Written in full elsewhere (another version's block): the game may well check it.
        let about = format!(
            "<ModMetaData><packageId>a.b</packageId><modDependencies><li><packageId>x.y</packageId></li></modDependencies>\
             <modDependenciesByVersion><v1.7><li><packageId>X.Y</packageId><displayName>X</displayName>{URL}</li></v1.7>\
             </modDependenciesByVersion></ModMetaData>"
        );
        assert!(parse_about_xml(&about).unwrap().unchecked_dependencies.is_empty());

        for (id, ok) in [
            ("brrainz.harmony", true),
            ("A.b1", true),
            ("a.b.c", true),
            ("ab", false),
            (".a.b", false),
            ("a.b.", false),
            ("a..b", false),
            ("a.b_c", false),
            ("a.ü", false),
            ("", false),
        ] {
            assert_eq!(is_valid_package_id(id), ok, "{id}");
        }
        assert!(is_valid_package_id(&format!("a.{}", "b".repeat(58))));
        assert!(!is_valid_package_id(&format!("a.{}", "b".repeat(59))));
    }

    /// A mod without a packageId is listed by the game under one it makes up. The expected IDs
    /// are what .NET's `XmlDocument` and the game's own code (StableStringHash, ConvertToASCII)
    /// give for these files.
    #[test]
    fn the_id_the_game_makes_up() {
        let id = |xml: &str, folder: &str, workshop: bool| made_up_package_id(xml, folder, workshop).unwrap();
        // A real mod (Workshop 1806078459): line ends as in the file.
        let real = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ModMetaData>\r\n  <name>Vanilla Animals Expanded (Russian Translation)</name>\r\n  <author>IxDell, Paladin</author>\r\n  <supportedVersions>\r\n\t<li>1.0</li>\r\n  </supportedVersions>\r\n  <description>Перевод мода. В списке модов, данный мод (перевод) должен быть выше оригинального мода.\r\n  </description>\r\n</ModMetaData>";
        assert_eq!(
            id(real, "1806078459", true),
            "IxDellTHPaladin321.VanillaHAnimalsHExpandedHPRussianHTranslationQ"
        );
        let entities = "<ModMetaData>\r\n  <name>Vanilla Animals Expanded (Russian Translation)</name>\r\n  <author>IxDell, Paladin</author>\r\n  <description>Перевод мода. В списке\r\n  модов &amp; всё\\nтакое.\r\n  </description>\r\n</ModMetaData>";
        assert_eq!(
            id(entities, "folderA", false),
            "IxDellTHPaladin186.VanillaHAnimalsHExpandedHPRussianHTranslationQ"
        );
        // CDATA as it is; letters outside ASCII and emoji (two UTF-16 units) become capitals.
        let cdata = "<ModMetaData><author>作者 😀</author><description><![CDATA[Line\r\n<b>one</b>\n]]></description></ModMetaData>";
        assert_eq!(id(cdata, "123", true), "QXHHH173.WorkshopHmodH123");
        assert_eq!(
            id(
                "<ModMetaData><name></name><description/></ModMetaData>",
                "Folder Name",
                false
            ),
            "Anonymousnone.FolderHName"
        );
        assert_eq!(
            id(
                "<ModMetaData><name>  Spaced  </name><author></author><description>a</description></ModMetaData>",
                "f",
                true
            ),
            "810.HHSpacedHH"
        );
        let authors = "\u{feff}<ModMetaData><name>N&#233;e</name><description>zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz</description><authors><li>x</li></authors></ModMetaData>";
        assert_eq!(id(authors, "f", false), "Anonymous672.NIe");
        // A hash below zero (its minus goes), and no description at all.
        let negative =
            "<ModMetaData><name>Neg</name><author>Me</author><description>Hello mod</description></ModMetaData>";
        assert_eq!(id(negative, "f", false), "Me132.Neg");
        let no_description = "<ModMetaData><name>No Desc</name><author>Me</author></ModMetaData>";
        assert_eq!(id(no_description, "f", false), "Me189.NoHDesc");

        // Listed under it, with the name the game gives it.
        let dir = std::env::temp_dir()
            .join(format!("rwmm_no_id_{}", std::process::id()))
            .join("777");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::write(
            dir.join("About").join("About.xml"),
            "<ModMetaData><description>a</description></ModMetaData>",
        )
        .unwrap();
        let cache = Default::default();
        let (m, _) = parse_mod_folder(&dir, ModOrigin::Workshop, &cache).expect("the game lists it");
        assert_eq!(
            (m.package_id.as_str(), m.name.as_str()),
            ("Anonymous810.WorkshopHmodH777", "Workshop mod 777")
        );
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// The game finds `about.xml` in any letter case; on Linux the name matters.
    #[test]
    fn about_xml_in_another_letter_case() {
        let dir = std::env::temp_dir().join(format!("rwmm_about_case_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("About")).unwrap();
        assert_eq!(about_xml(&dir), None);
        std::fs::write(
            dir.join("About").join("about.xml"),
            "<ModMetaData><packageId>a.b</packageId></ModMetaData>",
        )
        .unwrap();
        let found = about_xml(&dir).unwrap();
        assert!(found.file_name().unwrap().eq_ignore_ascii_case("about.xml"));
        let cache = Default::default();
        let (m, _) = parse_mod_folder(&dir, ModOrigin::Local, &cache).expect("the mod is there");
        assert_eq!(m.package_id, "a.b");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rich_text_tags_are_not_part_of_names() {
        // Not escaped (no XML at all), escaped, and in CDATA.
        let about = "<ModMetaData><name><color=#ff0000>Red</color> <b>Mod</b></name>\
             <author>&lt;color=red&gt;Some&lt;/color&gt;one</author>\
             <description><![CDATA[<size=20>Big</size> <i>text</i>, 1 < 2 > 0]]></description>\
             <modDependencies><li><packageId>c.d</packageId>\
             <displayName>&lt;B&gt;Lib&lt;/B&gt;</displayName></li></modDependencies>\
             <packageId>a.b</packageId></ModMetaData>";
        let meta = parse_about_xml(about).expect("the mod must not vanish");
        assert_eq!((meta.package_id.as_str(), meta.name.as_str()), ("a.b", "Red Mod"));
        assert_eq!(meta.author, "Someone");
        assert_eq!(meta.description, "Big text, 1 < 2 > 0");
        assert_eq!(meta.dependency_info["c.d"].name, "Lib");

        let authors = "<ModMetaData><packageId>a.b</packageId><name>&lt;color=red&gt;&lt;/color&gt;</name>\
             <authors><li><color=blue>One</color></li><li>Two</li></authors></ModMetaData>";
        let meta = parse_about_xml(authors).unwrap();
        assert_eq!((meta.author.as_str(), meta.name.as_str()), ("One, Two", "a.b"));
    }

    #[test]
    fn broken_about_xml_still_gives_the_mod() {
        // Unescaped '&' and an unclosed tag: the mod must not vanish from the list.
        let broken = "<ModMetaData><packageId>a.b</packageId><name>Rock & Roll</name><description>oops";
        let meta = parse_about_xml(broken).expect("partial parse");
        assert_eq!(meta.package_id, "a.b");
    }

    #[test]
    fn dedupe_keeps_order_prefers_local_and_reports() {
        let mods = vec![
            m("a.first", ModOrigin::Workshop, "ws/1"),
            m("brrainz.harmony", ModOrigin::Workshop, "ws/2009463077"),
            m("b.second", ModOrigin::Workshop, "ws/3"),
            m("Brrainz.Harmony", ModOrigin::Local, "Mods/Harmony"),
        ];
        let (unique, dups) = dedupe_mods(mods, &[]);
        let ids: Vec<&str> = unique.iter().map(|m| m.package_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["a.first", "brrainz.harmony_steam", "b.second", "Brrainz.Harmony"]
        );
        assert_eq!(unique[3].origin, ModOrigin::Local);
        assert_eq!(dups.len(), 1);
        assert_eq!(dups[0].origins.len(), 2);

        // A frozen copy wins the same way and is not reported: the user made it.
        let frozen = ModInfo {
            frozen: true,
            ..m("Brrainz.Harmony", ModOrigin::Local, "Mods/Harmony (frozen)")
        };
        let (unique, dups) = dedupe_mods(
            vec![m("brrainz.harmony", ModOrigin::Workshop, "ws/2009463077"), frozen],
            &[],
        );
        assert!(unique.len() == 1 && unique[0].frozen);
        assert!(dups.is_empty());
    }

    /// Two Workshop copies: the row is the copy the game takes, as its log tells.
    #[test]
    fn of_two_workshop_copies_the_one_the_game_takes_is_listed() {
        let log = "ERROR [Verse] Tried loading mod with the same packageId multiple times: A.Leg. Ignoring the duplicates.\r\n\
                   ws/1\r\nws/2\r\n    at Verse.Log.Error";
        let away = copies_turned_away(log);
        assert_eq!(away, [std::path::PathBuf::from("ws/1")]);
        let mods = || {
            vec![
                m("a.leg", ModOrigin::Workshop, "ws/1"),
                m("A.Leg", ModOrigin::Workshop, "ws/2"),
            ]
        };
        let (listed, dups) = dedupe_mods(mods(), &away);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].dir_path, Path::new("ws/2"));
        assert_eq!(dups[0].spare.len(), 1);
        assert_eq!(dups[0].spare[0].package_id, "a.leg#1");
        assert_eq!(dups[0].spare[0].dir_path, Path::new("ws/1"));
        // Nothing in the log: the first one.
        let (listed, dups) = dedupe_mods(mods(), &[]);
        assert_eq!(listed[0].dir_path, Path::new("ws/1"));
        assert_eq!(dups[0].spare[0].package_id, "A.Leg#2");
        // Another start took the other one: the last word counts.
        let later = format!("{log}\nTried loading mod with the same packageId multiple times: A.Leg.\nws/2\nws/1\n");
        assert_eq!(copies_turned_away(&later), [std::path::PathBuf::from("ws/2")]);
    }

    /// For the checks one of the two copies stays: the one that is on.
    #[test]
    fn one_copy_stays_for_the_checks() {
        let (mods, _) = dedupe_mods(
            vec![
                m("a.mod", ModOrigin::Workshop, "ws/1"),
                m("A.Mod", ModOrigin::Local, "Mods/A"),
                m("b.real_steam", ModOrigin::Workshop, "ws/2"),
            ],
            &[],
        );
        let of = |active: &[&str]| -> Vec<String> {
            let active: Vec<String> = active.iter().map(|id| id.to_string()).collect();
            one_copy_each(&mods, &active)
                .into_iter()
                .map(|m| m.package_id)
                .collect()
        };
        assert_eq!(of(&[]), ["A.Mod", "b.real_steam"]);
        assert_eq!(of(&["a.mod_steam"]), ["a.mod_steam", "b.real_steam"]);
        assert_eq!(of(&["a.mod_steam", "a.mod"]), ["A.Mod", "b.real_steam"]);
    }

    #[test]
    fn content_kinds_ignore_languages_folder() {
        let dir = std::env::temp_dir().join(format!("rwmm_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::create_dir_all(dir.join("Languages").join("Russian").join("Textures")).unwrap();
        assert_eq!(
            scan_content_kinds(&dir),
            (false, false, false),
            "translated textures inside Languages don't count"
        );
        std::fs::create_dir_all(dir.join("1.6").join("Patches")).unwrap();
        assert_eq!(scan_content_kinds(&dir), (false, false, true));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
