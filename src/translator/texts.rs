//! The texts of a mod a translation can replace, the way the game finds them
//! (`DefInjectionUtility`, `XmlInheritance`): each with the path a language file names it by.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::mod_content::plain_id;
use crate::models::ModInfo;

/// Fields the game marks `[MustTranslate]` and `[NoTranslate]`, from its own code.
static MUST: LazyLock<HashSet<&str>> = LazyLock::new(|| include_str!("must_translate.txt").lines().collect());
static NEVER: LazyLock<HashSet<&str>> = LazyLock::new(|| include_str!("no_translate.txt").lines().collect());
/// The names of body parts in the game's own code language (`BodyDef`, `customLabel`).
static BODY_PARTS: LazyLock<HashSet<&str>> = LazyLock::new(|| include_str!("body_parts.txt").lines().collect());

/// Quests put their texts together from parts by rules of their own.
const OTHER_RULES: [&str; 1] = ["QuestScriptDef"];

/// The folder of the texts that aren't in defs.
pub const KEYED: &str = "Keyed";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Text {
    /// The kind of its def, or `KEYED`: the folder of the language file.
    pub kind: String,
    /// `Bed.label`, `Flu.stages.0.label`.
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Node {
    name: String,
    attributes: Vec<(String, String)>,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn attribute(&self, name: &str) -> Option<&str> {
        let found = self.attributes.iter().find(|(key, _)| key == name)?;
        Some(&found.1)
    }

    fn is(&self, attribute: &str, value: &str) -> bool {
        self.attribute(attribute).is_some_and(|v| v.eq_ignore_ascii_case(value))
    }

    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    fn def_name(&self) -> Option<&str> {
        self.child("defName").map(|n| n.text.trim()).filter(|n| !n.is_empty())
    }

    /// It is loaded with the mods that are on.
    fn loaded(&self, active: &HashSet<String>) -> bool {
        let list = |name: &str| -> Vec<String> {
            let ids = self.attribute(name).unwrap_or_default().split(',');
            ids.map(plain_id)
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty())
                .collect()
        };
        let any = list("MayRequireAnyOf");
        list("MayRequire").iter().all(|id| active.contains(id))
            && (any.is_empty() || any.iter().any(|id| active.contains(id)))
    }

    /// `XmlInheritance.RecursiveNodeCopyOverwriteElements`: `self` is the parent's copy.
    fn take_over(&mut self, child: &Node) {
        if child.is("Inherit", "false") {
            self.text.clone_from(&child.text);
            self.children.clone_from(&child.children);
            return;
        }
        if child.children.is_empty() {
            if !child.text.trim().is_empty() {
                self.children.clear();
                self.text.clone_from(&child.text);
            }
            return;
        }
        for one in &child.children {
            let same = self
                .children
                .iter_mut()
                .find(|c| one.name != "li" && c.name == one.name);
            match same {
                Some(same) => same.take_over(one),
                None => self.children.push(one.clone()),
            }
        }
    }
}

/// The first element of an XML file with everything in it.
fn read_xml(xml: &str) -> Option<Node> {
    let open = |e: &BytesStart| Node {
        name: String::from_utf8_lossy(e.name().as_ref()).to_string(),
        attributes: e
            .attributes()
            .flatten()
            .map(|a| {
                let value = a.unescape_value().unwrap_or_default().to_string();
                (String::from_utf8_lossy(a.key.as_ref()).to_string(), value)
            })
            .collect(),
        ..Default::default()
    };
    let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));
    let mut stack = vec![Node::default()];
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => stack.push(open(&e)),
            Event::Empty(e) => stack.last_mut()?.children.push(open(&e)),
            Event::Text(t) => stack.last_mut()?.text.push_str(&t.unescape().ok()?),
            Event::CData(t) => stack.last_mut()?.text.push_str(&String::from_utf8_lossy(&t)),
            Event::End(_) => {
                let done = stack.pop()?;
                stack.last_mut()?.children.push(done);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    stack.into_iter().next()?.children.into_iter().next()
}

fn read_file(path: &Path) -> Option<Node> {
    read_xml(&String::from_utf8_lossy(&std::fs::read(path).ok()?))
}

/// The defs of the game and of the mods a mod builds on: their texts come to it by inheritance.
pub struct Parents(HashMap<String, Node>);

impl Parents {
    pub fn read(mods: &[&ModInfo], active: &HashSet<String>, version: Option<&str>) -> Self {
        let mut found = HashMap::new();
        for m in mods {
            for def in defs_of(m, active, version) {
                if let Some(name) = def.attribute("Name") {
                    found.insert(name.to_string(), def);
                }
            }
        }
        Self(found)
    }
}

fn defs_of(m: &ModInfo, active: &HashSet<String>, version: Option<&str>) -> Vec<Node> {
    let files = crate::mod_content::def_files(m, active, version);
    let files = files.iter().filter_map(|path| read_file(path));
    files
        .flat_map(|root| root.children)
        .filter(|def| def.loaded(active))
        .collect()
}

/// The def with what it has from its parents.
fn whole(def: &Node, own: &HashMap<String, Node>, others: &Parents, deep: usize) -> Node {
    let parent = def.attribute("ParentName").filter(|_| deep < 30);
    let parent = parent.and_then(|name| own.get(name).or_else(|| others.0.get(name)));
    match parent {
        Some(parent) => {
            let mut out = whole(parent, own, others, deep + 1);
            out.name.clone_from(&def.name);
            out.attributes.clone_from(&def.attributes);
            out.take_over(def);
            out
        }
        None => def.clone(),
    }
}

/// Every text of the mod, in its own language.
pub fn collect(m: &ModInfo, others: &Parents, active: &HashSet<String>, version: Option<&str>) -> Vec<Text> {
    let defs = defs_of(m, active, version);
    let named = defs
        .iter()
        .filter_map(|d| Some((d.attribute("Name")?.to_string(), d.clone())));
    let own: HashMap<String, Node> = named.collect();
    let mut out = Vec::new();
    for def in &defs {
        if def.is("Abstract", "true") || OTHER_RULES.contains(&def.name.as_str()) {
            continue;
        }
        let def = whole(def, &own, others, 0);
        if let Some(name) = def.def_name() {
            walk(&def, name, &def.name, active, &mut out);
        }
    }
    let mut seen = HashSet::new();
    out.retain(|t| seen.insert((t.kind.clone(), t.path.clone())));
    // An author who writes in Chinese often has the English texts along: they translate better.
    let english: HashMap<String, String> = language_files(m, "English", active, version)
        .iter()
        .filter_map(|file| read_language_file(file))
        .flatten()
        .collect();
    for t in &mut out {
        if let Some(text) = english.get(&t.path).filter(|text| !text.is_empty()) {
            t.text.clone_from(text);
        }
    }
    let keyed = ["English", "ChineseSimplified", "Russian", "Japanese", "Korean"]
        .into_iter()
        .map(|language| keyed(m, language, active, version))
        .find(|texts| !texts.is_empty());
    out.extend(keyed.into_iter().flatten().map(|(path, text)| Text {
        kind: KEYED.to_string(),
        path,
        text,
    }));
    out.retain(|t| is_xml_name(&t.path));
    out
}

fn walk(node: &Node, path: &str, kind: &str, active: &HashSet<String>, out: &mut Vec<Text>) {
    for field in &node.children {
        if NEVER.contains(field.name.as_str()) || field.name == "li" {
            continue;
        }
        let path = format!("{path}.{}", field.name);
        let put = |out: &mut Vec<Text>, path: String, text: &str| {
            if is_text(&field.name, text) {
                out.push(Text {
                    kind: kind.to_string(),
                    path,
                    text: text.trim().to_string(),
                });
            }
        };
        if field.children.is_empty() {
            put(out, path, &field.text);
            continue;
        }
        let items: Vec<&Node> = field
            .children
            .iter()
            .filter(|c| c.name == "li" && c.loaded(active))
            .collect();
        if items.is_empty() {
            walk(field, &path, kind, active, out);
            continue;
        }
        for (i, item) in items.into_iter().enumerate() {
            let path = format!("{path}.{i}");
            if item.children.is_empty() {
                put(out, path, &item.text);
            } else {
                walk(item, &path, kind, active, out);
            }
        }
    }
}

/// A field that must be translated, or one of a mod's own that is surely for people. The game
/// itself takes any text of more than a word for one (`ShouldCheckMissingInjection`), but there a mod
/// may keep the links of a skill tree (`ripen rewind`) or the steps of an effect, and breaks without
/// them. A text left in its language breaks nothing.
fn is_text(field: &str, text: &str) -> bool {
    let text = text.trim();
    if MUST.contains(field) {
        return text.chars().any(char::is_alphabetic);
    }
    // Facial Animation finds the eyes of a pawn by `RightEyeLabel`: translated, it draws no head.
    if BODY_PARTS.contains(text.to_lowercase().as_str()) {
        return false;
    }
    // `Child, Adult`: names of the game's own values. A path, a formula: not for people, either.
    let name = |part: &str| part.starts_with(char::is_uppercase) && part.chars().all(char::is_alphanumeric);
    let names = text.contains(',') && text.split(',').all(|part| name(part.trim()));
    let words = text.contains(' ') && text.chars().any(char::is_alphabetic) && !text.contains(['/', '=']) && !names;
    words && (names_a_text(field) || is_sentence(text))
}

/// `gizmoDescription`, `bodyPartLabel`, but not `labelColor`.
fn names_a_text(field: &str) -> bool {
    const TEXTS: [&str; 15] = [
        "label",
        "labels",
        "desc",
        "description",
        "descriptions",
        "text",
        "texts",
        "message",
        "messages",
        "title",
        "tooltip",
        "tip",
        "tips",
        "letter",
        "shown",
    ];
    const NOT_TEXTS: [&str; 12] = [
        "color", "colour", "key", "def", "path", "tag", "size", "offset", "scale", "position", "anchor", "font",
    ];
    let mut words: Vec<String> = Vec::new();
    let mut small = false;
    for c in field.chars() {
        if words.is_empty() || c == '_' || (c.is_uppercase() && small) {
            words.push(String::new());
        }
        small = c.is_lowercase();
        if let Some(word) = words.last_mut().filter(|_| c != '_') {
            word.extend(c.to_lowercase());
        }
    }
    words.iter().any(|word| TEXTS.contains(&word.as_str()))
        && !words.last().is_some_and(|word| NOT_TEXTS.contains(&word.as_str()))
}

fn is_sentence(text: &str) -> bool {
    text.starts_with(char::is_uppercase)
        && text.ends_with(['.', '!', '?'])
        && text.split_whitespace().count() > 3
        && !text.contains(['_', ':', ';'])
}

/// Whether a text translated by an older version is still one to translate.
pub fn is_still_text(kind: &str, path: &str, text: &str) -> bool {
    let field = path.rsplit('.').find(|part| part.parse::<usize>().is_err());
    kind == KEYED || field.is_some_and(|field| is_text(field, text))
}

/// `Keyed` texts of the mod's language folder `language` ("English", "Russian").
fn keyed(m: &ModInfo, language: &str, active: &HashSet<String>, version: Option<&str>) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for file in language_files(m, language, active, version) {
        let of_keys = file.components().any(|c| c.as_os_str().eq_ignore_ascii_case(KEYED));
        let Some(root) = read_file(&file).filter(|_| of_keys) else {
            continue;
        };
        for key in root.children {
            if key.children.is_empty() && key.text.chars().any(char::is_alphabetic) && seen.insert(key.name.clone()) {
                out.push((key.name, key.text.trim().to_string()));
            }
        }
    }
    out
}

/// The XML files of a mod's language folder: "Russian" and "Russian (Русский)" are the same.
fn language_files(m: &ModInfo, language: &str, active: &HashSet<String>, version: Option<&str>) -> Vec<PathBuf> {
    let short = |name: &str| name.split(" (").next().unwrap_or(name).trim().to_lowercase();
    let mut out = Vec::new();
    for folder in crate::optimizer::mod_load_folders(&m.dir_path, version, Some(active)) {
        for entry in std::fs::read_dir(folder.join("Languages"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if short(&entry.file_name().to_string_lossy()) != short(language) {
                continue;
            }
            let files = walkdir::WalkDir::new(entry.path())
                .sort_by_file_name()
                .into_iter()
                .flatten();
            let files = files.map(|e| e.into_path());
            out.extend(files.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml"))));
        }
    }
    out
}

/// The texts of a language file, by their paths. `None`: it can't be read, or has tags in a text.
pub fn read_language_file(path: &Path) -> Option<Vec<(String, String)>> {
    let keys = read_file(path)?.children;
    let whole = keys.iter().all(|key| key.children.is_empty());
    whole.then(|| {
        keys.into_iter()
            .map(|key| (key.name, key.text.trim().to_string()))
            .collect()
    })
}

/// The game reads a language file whole or not at all, and a path is the name of an element there.
fn is_xml_name(path: &str) -> bool {
    path.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && path
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// What is translated already. Another translation may name the places of a list in words
/// (`tools.fist.label` for `tools.0.label`), or give a list as a whole.
#[derive(Default)]
pub struct Translated {
    keyed: HashSet<String>,
    /// By the kind and the name of the def: the rest of the paths.
    defs: HashMap<(String, String), Vec<Vec<String>>>,
}

/// `AlienRace.ThingDef_AlienRace` may be shortened in the name of a folder.
fn short_kind(kind: &str) -> String {
    kind.rsplit('.').next().unwrap_or(kind).to_lowercase()
}

impl Translated {
    /// The texts `mods` bring in the language folder `language`.
    pub fn read(mods: &[&ModInfo], language: &str, active: &HashSet<String>, version: Option<&str>) -> Self {
        let mut found = Self::default();
        for m in mods {
            for file in language_files(m, language, active, version) {
                let mut parts = file.components().map(|c| c.as_os_str().to_string_lossy());
                let kind = parts
                    .find(|part| part.eq_ignore_ascii_case("DefInjected"))
                    .and(parts.next());
                for key in read_file(&file).map(|root| root.children).unwrap_or_default() {
                    if key.text.trim() == "TODO" {
                        continue;
                    }
                    let Some(kind) = &kind else {
                        found.keyed.insert(key.name);
                        continue;
                    };
                    if let Some((def, path)) = key.name.split_once('.') {
                        let path = path.split('.').map(str::to_string).collect();
                        found
                            .defs
                            .entry((short_kind(kind), def.to_string()))
                            .or_default()
                            .push(path);
                    }
                }
            }
        }
        found
    }

    pub fn has(&self, text: &Text) -> bool {
        if text.kind == KEYED {
            return self.keyed.contains(&text.path);
        }
        let Some((def, path)) = text.path.split_once('.') else {
            return false;
        };
        let ours: Vec<&str> = path.split('.').collect();
        let place = |part: &str| part.parse::<usize>().is_ok();
        let same = |theirs: &Vec<String>| {
            let whole_list = theirs.len() + 1 == ours.len() && ours.last().is_some_and(|last| place(last));
            (theirs.len() == ours.len() || whole_list) && theirs.iter().zip(&ours).all(|(a, b)| a == b || place(b))
        };
        let theirs = self.defs.get(&(short_kind(&text.kind), def.to_string()));
        theirs.is_some_and(|theirs| theirs.iter().any(same))
    }
}

/// The game's own words for its things: English to the language folder `language`, from the names
/// in its defs, its interface and its translations (each a `.tar` that isn't compressed).
pub fn glossary(game: &[&ModInfo], language: &str) -> HashMap<String, String> {
    const NAMES: [&str; 4] = ["label", "labelNoun", "labelPlural", "gerund"];
    let mut theirs: HashMap<String, String> = HashMap::new();
    for m in game {
        for entry in std::fs::read_dir(m.dir_path.join("Languages"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().to_string();
            let of_language = name
                .strip_prefix(language)
                .is_some_and(|rest| rest.starts_with([' ', '.']));
            if !of_language || !name.ends_with(".tar") {
                continue;
            }
            let bytes = std::fs::read(entry.path()).unwrap_or_default();
            // Between the headers of the archive the files are as they are.
            let text = String::from_utf8_lossy(&bytes);
            for file in text.split("<LanguageData>").skip(1) {
                let file = file.split("</LanguageData>").next().unwrap_or_default();
                let root = read_xml(&format!("<LanguageData>{file}</LanguageData>"));
                for key in root.map(|root| root.children).unwrap_or_default() {
                    theirs.insert(key.name, key.text.trim().to_string());
                }
            }
        }
    }
    let mut counts: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for m in game {
        for def in defs_of(m, &HashSet::new(), None) {
            let Some(name) = def.def_name() else { continue };
            for field in NAMES.iter().filter_map(|field| def.child(field)) {
                if let Some(their) = theirs.get(&format!("{name}.{}", field.name)).filter(|t| !t.is_empty()) {
                    let words = counts.entry(field.text.trim().to_lowercase()).or_default();
                    *words.entry(their.clone()).or_default() += 1;
                }
            }
        }
    }
    // The game's buttons and messages: `Paste`, `Off`.
    for (key, text) in game.iter().flat_map(|m| keyed(m, "English", &HashSet::new(), None)) {
        if let Some(their) = theirs
            .get(&key)
            .filter(|t| !t.is_empty() && !text.contains(['{', '[', '\\']))
        {
            let words = counts.entry(text.to_lowercase()).or_default();
            *words.entry(their.clone()).or_default() += 1;
        }
    }
    let most = |words: HashMap<String, usize>| {
        words
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
    };
    counts
        .into_iter()
        .filter_map(|(word, theirs)| Some((word, most(theirs)?.0)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(m: &ModInfo, others: &Parents) -> Vec<String> {
        let texts = collect(m, others, &HashSet::from(["on.mod".to_string()]), Some("1.6"));
        texts
            .iter()
            .map(|t| format!("{}/{}={}", t.kind, t.path, t.text))
            .collect()
    }

    fn a_mod(dir: &Path, id: &str, files: &[(&str, &str)]) -> ModInfo {
        for (name, text) in files {
            let path = dir.join(id).join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        ModInfo {
            package_id: id.into(),
            dir_path: dir.join(id),
            ..Default::default()
        }
    }

    #[test]
    fn texts_are_found_where_the_game_looks_for_them() {
        let dir = std::env::temp_dir().join(format!("rwmm_texts_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let base = "<Defs><ThingDef Name=\"Base\" Abstract=\"True\"><description>from the base</description>\
            <tools><li><label>stock</label><capacities><li>Blunt</li></capacities></li></tools></ThingDef></Defs>";
        let guns = "<Defs>\
            <ThingDef ParentName=\"Base\"><defName>Gun</defName><label>charge &amp; gun</label><texPath>Things/My Gun</texPath>\
              <tools><li MayRequire=\"off.mod\"><label>gone</label></li><li><label>barrel</label></li></tools>\
              <comps><li Class=\"X\"><someText>two words</someText><key>word</key><parent>wisp east path</parent><stages>Child, Adult</stages></li></comps></ThingDef>\
            <ThingDef ParentName=\"Base\"><defName>Bare</defName><label>bare</label><tools Inherit=\"False\"/></ThingDef>\
            <RulePackDef><defName>Names</defName><rulePack><rulesStrings><li>r-&gt;a big [thing]</li></rulesStrings></rulePack></RulePackDef>\
            <ThingDef><defName>1911</defName><label>no such element</label></ThingDef>\
            <ThingDef MayRequire=\"off.mod\"><defName>Off</defName><label>off</label></ThingDef>\
            <QuestScriptDef><defName>Q</defName><label>quest</label></QuestScriptDef></Defs>";
        let keys = "<LanguageData><Hello>Hello, {0}</Hello><Number>5</Number></LanguageData>";
        let core = a_mod(&dir, "core", &[("Defs/Base.xml", base)]);
        let gun = a_mod(
            &dir,
            "gun",
            &[("Defs/Guns.xml", guns), ("Languages/English/Keyed/K.xml", keys)],
        );
        let active = HashSet::from(["on.mod".to_string()]);
        let others = Parents::read(&[&core], &active, Some("1.6"));
        assert_eq!(
            paths(&gun, &others),
            [
                "ThingDef/Gun.description=from the base",
                "ThingDef/Gun.tools.0.label=stock",
                "ThingDef/Gun.tools.1.label=barrel",
                "ThingDef/Gun.label=charge & gun",
                "ThingDef/Gun.comps.0.someText=two words",
                "ThingDef/Bare.description=from the base",
                "ThingDef/Bare.label=bare",
                "RulePackDef/Names.rulePack.rulesStrings.0=r->a big [thing]",
                "Keyed/Hello=Hello, {0}",
            ]
        );

        // A translation that names the places of a list in words, in either name of the folder.
        let theirs = "<LanguageData><Gun.tools.barrel.label>x</Gun.tools.barrel.label><Bare.label>TODO</Bare.label></LanguageData>";
        let words = a_mod(
            &dir,
            "words",
            &[("Languages/Russian (Русский)/DefInjected/ThingDef/a.xml", theirs)],
        );
        let done = Translated::read(&[&words], "Russian", &active, Some("1.6"));
        let texts = collect(&gun, &others, &active, Some("1.6"));
        let left: Vec<&str> = texts.iter().filter(|t| !done.has(t)).map(|t| t.path.as_str()).collect();
        assert!(left.contains(&"Gun.comps.0.someText"), "another list of the same def");
        assert!(!left.contains(&"Gun.tools.1.label") && left.contains(&"Bare.label") && left.contains(&"Gun.label"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_mod_keeps_for_itself_is_not_a_text() {
        // Mana Odyssey: the links of a skill tree, the sounds and the steps of an effect.
        for (field, text) in [
            ("links", "ripen rewind"),
            ("links", "p_charge_capacitor_1 capacitor"),
            ("cues", "1.2:MO_Sfx_Light_Zonestart_M, loop:MO_Sfx_Light_Zone_M"),
            ("name", "little stars, smeared"),
            ("parent", "wisp east path"),
            ("opacity", "0:1, 0.15:0.9 outQuad, 0.9:0"),
            ("vehicleJobLimitations", "(RepairVehicle, 5)"),
            ("terrains", "Gravel 0.18"),
            ("labelColor", "RGB(1, 0, 0)"),
            ("texture", "my gun"),
            ("RightEyeLabel", "right eye"),
            ("bodyPartLabel", "Left ear"),
        ] {
            assert!(!is_text(field, text), "{field}: {text}");
        }
        for (field, text) in [
            ("label", "bed"),
            ("gizmoDescription", "Fire for effect"),
            ("customLabel", "left ear"),
            ("bodyPartLabel", "glass eye"),
            ("tips", "Wash your clothes"),
            ("shownMaterialName", "Word Bearers"),
            ("unknown", "Pull the pin and throw it."),
        ] {
            assert!(is_text(field, text), "{field}: {text}");
        }
        assert!(!is_still_text("X.TreeDef", "Tree.links.12", "ripen rewind"));
        assert!(is_still_text("ThingDef", "Gun.tools.0.label", "stock") && is_still_text(KEYED, "links", "a b"));
    }

    #[test]
    fn the_games_own_words_are_taken_from_its_translation() {
        let dir = std::env::temp_dir().join(format!("rwmm_glossary_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let defs = "<Defs><ThingDef><defName>Bed</defName><label>bed</label></ThingDef>\
            <ThingDef><defName>Bed2</defName><label>bed</label></ThingDef></Defs>";
        let tar = "head\0<?xml?>\n<LanguageData>\n<Bed.label>кровать</Bed.label><OffKey>Выкл</OffKey></LanguageData>\0\0<LanguageData><Bed2.label>кровать</Bed2.label></LanguageData>";
        let core = a_mod(
            &dir,
            "core",
            &[
                ("Defs/a.xml", defs),
                (
                    "Languages/English/Keyed/a.xml",
                    "<LanguageData><OffKey>Off</OffKey></LanguageData>",
                ),
                ("Languages/Russian (Русский).tar", tar),
                ("Languages/RussianX.tar", ""),
            ],
        );
        let words = glossary(&[&core], "Russian");
        assert_eq!(words.get("bed").map(String::as_str), Some("кровать"));
        assert_eq!(words.get("off").map(String::as_str), Some("Выкл"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
