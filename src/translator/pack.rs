//! The mod the translations are in: one for all of them, with a folder for each mod that the game
//! takes only when that mod is on. The mods themselves are never touched.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::texts::KEYED;

pub const PACKAGE_ID: &str = "kansikoru.rmm.translation";
const FOLDER: &str = "RimWorldModManagerTranslation";
/// A folder the game always takes. With none of the translated mods on (Steam isn't running, say,
/// and the Workshop's mods aren't seen) it would call a mod with nothing in it an error.
const ALWAYS: &str = "Always";
/// What was translated from what, for the next time.
const KEPT: &str = "Texts";
/// Beside the texts: they are chosen by the rules of 2.3.2. The versions before also translated what
/// mods keep for themselves, and broke them.
const CHOSEN: &str = "chosen_by_2.3.2.txt";

pub fn root(mods_dir: &Path) -> PathBuf {
    mods_dir.join(FOLDER)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub kind: String,
    pub path: String,
    pub text: String,
    /// `None`: it didn't come out whole and stays as it is in the mod.
    pub translated: Option<String>,
    /// The player has put it right in the language file.
    #[serde(default)]
    pub by_hand: bool,
}

/// The translation of one mod.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModTranslation {
    pub id: String,
    pub name: String,
    /// The name of the game's language folder: "Russian".
    pub language: String,
    /// The made-up names and the player's words that were left as they are.
    #[serde(default)]
    pub names: Vec<String>,
    pub lines: Vec<Line>,
}

impl ModTranslation {
    pub fn done(&self) -> usize {
        self.lines.iter().filter(|line| line.translated.is_some()).count()
    }

    fn kept_in(&self, root: &Path) -> PathBuf {
        kept_file(root, &self.id, &self.language)
    }

    fn files(&self, root: &Path) -> BTreeMap<PathBuf, Vec<&Line>> {
        let mut files: BTreeMap<PathBuf, Vec<&Line>> = BTreeMap::new();
        for line in &self.lines {
            let file = file_of(root, &self.id, &self.language, &line.kind);
            files.entry(file).or_default().push(line);
        }
        files
    }
}

fn kept_file(root: &Path, id: &str, language: &str) -> PathBuf {
    root.join(KEPT).join(format!("{}.{language}.json", id.to_lowercase()))
}

/// The game takes one file of each name from a mod's folders, so each has its mod's name.
fn file_of(root: &Path, id: &str, language: &str, kind: &str) -> PathBuf {
    let dir = language_dir(root, id, language);
    let dir = if kind == KEYED {
        dir.join(KEYED)
    } else {
        dir.join("DefInjected").join(kind)
    };
    dir.join(format!("{}.xml", id.to_lowercase()))
}

/// The translation made before, with what the player has changed in its files since; an empty one
/// if there is none. `Err`: a file the player has made unreadable, and would lose by a new one.
pub fn load(root: &Path, id: &str, language: &str) -> Result<ModTranslation, PathBuf> {
    let text = std::fs::read_to_string(kept_file(root, id, language)).ok();
    let Some(mut kept) = text.and_then(|text| serde_json::from_str::<ModTranslation>(&text).ok()) else {
        return Ok(ModTranslation::default());
    };
    let mut now: HashMap<(String, String), String> = HashMap::new();
    for (file, lines) in kept.files(root) {
        if !file.exists() {
            continue;
        }
        let found = super::texts::read_language_file(&file).ok_or_else(|| file.clone())?;
        let found: HashMap<String, String> = found.into_iter().collect();
        for line in lines {
            if let Some(text) = found.get(&line.path) {
                now.insert((line.kind.clone(), line.path.clone()), text.clone());
            }
        }
    }
    for line in &mut kept.lines {
        let changed = now.remove(&(line.kind.clone(), line.path.clone()));
        if let Some(text) =
            changed.filter(|text| Some(text) != line.translated.as_ref() && *text != line.text && !text.is_empty())
        {
            line.translated = Some(text);
            line.by_hand = true;
        }
    }
    Ok(kept)
}

/// The game takes letters, digits and dots; anything else would end up in paths and in XML.
pub fn is_id(id: &str) -> bool {
    !id.contains("..")
        && !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Every translation in the mod.
pub fn all(root: &Path) -> Vec<ModTranslation> {
    let files = std::fs::read_dir(root.join(KEPT)).into_iter().flatten().flatten();
    let read = |path: PathBuf| serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok();
    let mut out: Vec<ModTranslation> = files.filter_map(|e| read(e.path())).collect();
    out.sort_by_cached_key(|one| one.name.to_lowercase());
    out
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Writes the translation of one mod and what tells the game of it.
pub fn save(root: &Path, one: &ModTranslation) -> std::io::Result<()> {
    write(root, one)?;
    write_about(root)
}

fn write(root: &Path, one: &ModTranslation) -> std::io::Result<()> {
    let files = one.files(root);
    for (file, lines) in &files {
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<LanguageData>\n");
        for line in lines {
            // In the developer mode the game garbles a text of the interface that isn't in the file.
            let as_it_was = (line.kind == KEYED).then_some(&line.text);
            if let Some(text) = line.translated.as_ref().or(as_it_was) {
                xml.push_str(&format!("  <{0}>{1}</{0}>\n", line.path, escaped(text)));
            }
        }
        xml.push_str("</LanguageData>\n");
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::fs_util::write_atomic(file, xml)?;
    }
    // The ones of a kind that has no texts any more.
    let name = format!("{}.xml", one.id.to_lowercase());
    for old in walkdir::WalkDir::new(language_dir(root, &one.id, &one.language))
        .into_iter()
        .flatten()
    {
        if old.file_name().eq_ignore_ascii_case(&*name) && !files.contains_key(old.path()) {
            std::fs::remove_file(old.path())?;
        }
    }
    std::fs::create_dir_all(root.join(KEPT))?;
    let json = serde_json::to_string_pretty(one).map_err(std::io::Error::other)?;
    crate::fs_util::write_atomic(&one.kept_in(root), json)
}

pub fn language_dir(root: &Path, id: &str, language: &str) -> PathBuf {
    root.join("Mods")
        .join(id.to_lowercase())
        .join("Languages")
        .join(language)
}

/// Takes the translation of one mod out; `trash` gets its folder, hand-made changes and all.
pub fn remove(
    root: &Path,
    id: &str,
    language: &str,
    trash: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let dir = language_dir(root, id, language);
    if dir.exists() {
        trash(&dir)?;
    }
    let kept = std::fs::remove_file(kept_file(root, id, language));
    kept.and_then(|()| write_about(root))
        .map_err(|e| format!("{}: {e}", root.display()))
}

/// A mod written by an older version gets what the game needs of it now.
pub fn bring_up_to_date(root: &Path) {
    if !root.join(KEPT).is_dir() {
        return;
    }
    if !root.join(ALWAYS).is_dir() {
        let _ = write_about(root);
    }
    let chosen = root.join(KEPT).join(CHOSEN);
    if !chosen.exists() && take_out_what_is_not_text(root) {
        let _ = std::fs::write(chosen, "");
    }
}

/// What the player has changed by hand stays. `false`: a file can't be read or written, so it is
/// tried again the next time.
fn take_out_what_is_not_text(root: &Path) -> bool {
    let mut whole = true;
    for one in all(root) {
        let text = |line: &Line| super::texts::is_still_text(&line.kind, &line.path, &line.text);
        if one.lines.iter().all(text) {
            continue;
        }
        let done = load(root, &one.id, &one.language).is_ok_and(|mut one| {
            one.lines.retain(|line| line.by_hand || text(line));
            write(root, &one).is_ok()
        });
        whole &= done;
    }
    whole
}

fn write_about(root: &Path) -> std::io::Result<()> {
    const VERSIONS: [&str; 2] = ["1.6", "1.7"];
    let kept = all(root);
    let names: BTreeSet<&str> = kept.iter().map(|m| m.name.as_str()).collect();
    let list: String = names.iter().map(|name| format!("- {}\n", escaped(name))).collect();
    let versions: String = VERSIONS.iter().map(|v| format!("    <li>{v}</li>\n")).collect();
    let ids: BTreeSet<String> = kept.iter().map(|m| m.id.to_lowercase()).collect();
    // Of two translations of a text the game takes the lower one, and one by a person comes after
    // its mod: so it wins over this one.
    let before: String = ids.iter().map(|id| format!("    <li>{id}</li>\n")).collect();
    let about = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModMetaData>\n  <name>Machine Translation (RimWorld Mod Manager)</name>\n  \
         <author>RimWorld Mod Manager</author>\n  <packageId>{PACKAGE_ID}</packageId>\n  <supportedVersions>\n{versions}  </supportedVersions>\n  \
         <loadBefore>\n{before}  </loadBefore>\n  \
         <description>Made on this computer by a machine, for:\n{list}</description>\n</ModMetaData>\n"
    );
    let folders: String = ids
        .iter()
        .map(|id| format!("    <li IfModActive=\"{id}\">Mods/{id}</li>\n"))
        .collect();
    // A file beside the folders of languages: the game counts it and reads only the folders.
    let languages = root.join(ALWAYS).join("Languages");
    std::fs::create_dir_all(&languages)?;
    std::fs::write(
        languages.join("about.txt"),
        "The translations are in the Mods folder.\n",
    )?;
    let load = VERSIONS
        .map(|v| format!("  <v{v}>\n    <li>{ALWAYS}</li>\n{folders}  </v{v}>\n"))
        .concat();
    std::fs::create_dir_all(root.join("About"))?;
    crate::fs_util::write_atomic(&root.join("About").join("About.xml"), about)?;
    crate::fs_util::write_atomic(
        &root.join("LoadFolders.xml"),
        format!("<loadFolders>\n{load}</loadFolders>\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_translation_is_written_apart_and_what_was_put_right_by_hand_stays() {
        let dir = std::env::temp_dir().join(format!("rwmm_pack_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = root(&dir);
        let line = |kind: &str, path: &str, translated: Option<&str>| Line {
            kind: kind.into(),
            path: path.into(),
            text: "text".into(),
            translated: translated.map(str::to_string),
            by_hand: false,
        };
        let one = ModTranslation {
            id: "Some.Mod".into(),
            name: "Some & Mod".into(),
            language: "Russian".into(),
            names: vec!["Zorblax".into()],
            lines: vec![
                line("ThingDef", "Gun.label", Some("<b>пушка</b> & порох")),
                line("ThingDef", "Gun.description", None),
                line(KEYED, "Hello", Some("Привет")),
                line(KEYED, "Title", None),
            ],
        };
        save(&root, &one).unwrap();
        let file = root.join("Mods/some.mod/Languages/Russian/DefInjected/ThingDef/some.mod.xml");
        let xml = std::fs::read_to_string(&file).unwrap();
        assert!(xml.contains("&lt;b&gt;пушка&lt;/b&gt; &amp; порох") && !xml.contains("description"));
        assert!(root
            .join("Mods/some.mod/Languages/Russian/Keyed/some.mod.xml")
            .is_file());
        assert_eq!(load(&root, "some.mod", "Russian").unwrap(), one, "nothing was changed");

        // The game and this program read the mod like any other.
        let about = std::fs::read_to_string(root.join("About/About.xml")).unwrap();
        assert_eq!(crate::scanner::parse_about_xml(&about).unwrap().package_id, PACKAGE_ID);
        assert_eq!(
            crate::scanner::parse_about_xml(&about).unwrap().load_before,
            ["some.mod"]
        );
        let active = std::collections::HashSet::from(["some.mod".to_string()]);
        let none = std::collections::HashSet::new();
        let folders = |active| crate::optimizer::mod_load_folders(&root, Some("1.6"), Some(active));
        assert_eq!(folders(&active), [root.join("Mods/some.mod"), root.join(ALWAYS)]);
        assert!(!folders(&none).contains(&root.join("Mods/some.mod")), "its mod is off");

        assert_eq!(folders(&none), [root.join(ALWAYS)], "never without anything");
        assert!(root.join(ALWAYS).join("Languages/about.txt").is_file());

        std::fs::write(&file, xml.replace("порох", "дым")).unwrap();
        let kept = load(&root, "some.mod", "Russian").unwrap();
        assert_eq!(kept.lines[0].translated.as_deref(), Some("<b>пушка</b> & дым"));
        assert!(kept.lines[0].by_hand && !kept.lines[2].by_hand);

        // A mistake in it doesn't cost the player the rest.
        std::fs::write(&file, xml.replace("&amp;", "&")).unwrap();
        assert_eq!(load(&root, "some.mod", "Russian"), Err(file.clone()));
        // A kind without texts now: its file goes, the others stay.
        save(
            &root,
            &ModTranslation {
                lines: vec![one.lines[2].clone()],
                ..one.clone()
            },
        )
        .unwrap();
        assert!(
            !file.exists()
                && root
                    .join("Mods/some.mod/Languages/Russian/Keyed/some.mod.xml")
                    .is_file()
        );
        assert!(is_id("Some.Mod_steam") && !is_id("a/../b") && !is_id("a&b"));

        let bin = |dir: &Path| std::fs::remove_dir_all(dir).map_err(|e| e.to_string());
        remove(&root, "Some.Mod", "Russian", &bin).unwrap();
        assert!(all(&root).is_empty() && !file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_an_older_version_translated_by_mistake_is_taken_out() {
        let dir = std::env::temp_dir().join(format!("rwmm_pack_old_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = root(&dir);
        let line = |kind: &str, path: &str, text: &str, by_hand: bool| Line {
            kind: kind.into(),
            path: path.into(),
            text: text.into(),
            translated: Some("перевод".into()),
            by_hand,
        };
        let one = ModTranslation {
            id: "some.mod".into(),
            name: "Some Mod".into(),
            language: "Russian".into(),
            names: Vec::new(),
            lines: vec![
                line("X.TreeDef", "Tree.label", "tree", false),
                line("X.TreeDef", "Tree.links.0", "ripen rewind", false),
                line("X.TreeDef", "Tree.links.1", "core bolt", true),
                line("X.VfxDef", "Vfx.cues.0", "0:MO_Sfx, loop:MO_Sfx_M", false),
            ],
        };
        save(&root, &one).unwrap();
        bring_up_to_date(&root);
        let left = load(&root, "some.mod", "Russian").unwrap();
        let paths: Vec<&str> = left.lines.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(paths, ["Tree.label", "Tree.links.1"]);
        let of = |kind: &str| file_of(&root, "some.mod", "Russian", kind);
        let xml = std::fs::read_to_string(of("X.TreeDef")).unwrap();
        assert!(!xml.contains("links.0") && xml.contains("Tree.label") && !of("X.VfxDef").exists());
        assert!(root.join(KEPT).join(CHOSEN).is_file() && all(&root).len() == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
