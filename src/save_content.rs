//! What a colony would lose without some mods: the things, pawns and the rest in a save that
//! are made by defs or by classes of those mods.
//!
//! The game drops what it has no def for when it loads a save, and says so only in the log.
//! Here the save is read once from start to end (they are tens of megabytes, so as a stream)
//! and each def and class it names is looked up among those of the mods in question.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::reader::Reader;

/// What of one mod is in a save.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Used {
    /// Creatures of the mod's races or kinds.
    pub pawns: u64,
    /// Items, buildings and plants, also those made of the mod's material.
    pub things: u64,
    /// The rest the save names: genes, illnesses, traits, abilities, research, factions…
    pub other: u64,
}

impl Used {
    pub fn is_empty(&self) -> bool {
        *self == Used::default()
    }
}

/// The names only these mods have: name -> which of them. `theirs[i]`: the defs (or classes) of
/// mod `i`; `staying`: those of all mods that stay on (what they have too isn't lost). Types of
/// defs aren't told apart, as a save doesn't name them.
pub fn owners<'a>(theirs: impl IntoIterator<Item = Vec<&'a str>>, staying: &HashSet<&str>) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for (i, names) in theirs.into_iter().enumerate() {
        for name in names.into_iter().filter(|n| !staying.contains(n)) {
            out.insert(name.to_string(), i);
        }
    }
    out
}

/// Whose the defs and the classes a save names are: see `owners`.
#[derive(Debug, Clone, Default)]
pub struct Owners {
    pub defs: HashMap<String, usize>,
    /// The classes as a save writes them: without the namespace for those of the game's own.
    pub classes: HashMap<String, usize>,
}

/// A class as a save names it (`GenTypes.GetTypeNameWithoutIgnoredNamespaces`).
pub fn saved_class(full: &str) -> &str {
    match full.rsplit_once('.') {
        Some((space, name)) if matches!(space.split('.').next(), Some("Verse" | "RimWorld")) => name,
        _ => full,
    }
}

/// An element of the save that is still open.
#[derive(Default)]
struct Open {
    is_pawn: bool,
    /// The text of its `def`, and the mods its class, `def`, `stuff` and `kindDef` belong to.
    def: String,
    mods: Vec<usize>,
    /// It has an `id` that starts with its def's name: a thing on a map or in somebody's hands.
    is_thing: bool,
}

/// Counts what of `mods` mods is in a save.
pub fn count(save: impl BufRead, owners: &Owners, mods: usize) -> Result<Vec<Used>, String> {
    let mut reader = Reader::from_reader(save);
    reader.config_mut().trim_text(true);
    let mut out = vec![Used::default(); mods];
    let mut open: Vec<Open> = Vec::new();
    let mut text = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).map_err(|e| e.to_string())? {
            Event::Start(e) => {
                let class = e.try_get_attribute("Class").ok().flatten();
                let class = class.as_ref().and_then(|c| std::str::from_utf8(&c.value).ok());
                open.push(Open {
                    is_pawn: class.is_some_and(|c| c.rsplit('.').next() == Some("Pawn")),
                    mods: class.and_then(|c| owners.classes.get(c)).copied().into_iter().collect(),
                    ..Default::default()
                });
                text.clear();
            }
            Event::Text(t) => {
                text.clear();
                if let Ok(t) = t.unescape() {
                    text.push_str(t.trim());
                }
            }
            Event::End(e) => {
                let closed = open.pop().unwrap_or_default();
                for &m in &closed.mods {
                    let used = &mut out[m];
                    let count = match (closed.is_pawn, closed.is_thing) {
                        (true, _) => &mut used.pawns,
                        (_, true) => &mut used.things,
                        _ => &mut used.other,
                    };
                    *count += 1;
                }
                if let Some(parent) = open.last_mut().filter(|_| !text.is_empty()) {
                    let name = e.name();
                    match name.as_ref() {
                        tag @ (b"def" | b"stuff" | b"kindDef") => {
                            if let Some(&m) = owners.defs.get(&text) {
                                if !parent.mods.contains(&m) {
                                    parent.mods.push(m);
                                }
                            }
                            if tag == b"def" {
                                parent.def.clone_from(&text);
                            }
                        }
                        b"id" => parent.is_thing = !parent.def.is_empty() && text.starts_with(&parent.def),
                        _ => {}
                    }
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    // A save cut short would look like a colony with little in it.
    if !open.is_empty() || reader.buffer_position() == 0 {
        return Err("the save is not complete".into());
    }
    Ok(out)
}

/// `count` of a file; a save may be packed with gzip.
pub fn count_in(path: &Path, owners: &Owners, mods: usize) -> Result<Vec<Used>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut file = std::io::BufReader::with_capacity(1 << 20, file);
    let packed = file.fill_buf().is_ok_and(|b| b.starts_with(&[0x1F, 0x8B]));
    if packed {
        let unpacked = flate2::bufread::MultiGzDecoder::new(file);
        count(std::io::BufReader::with_capacity(1 << 20, unpacked), owners, mods)
    } else {
        count(file, owners, mods)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVE: &str = r#"<?xml version="1.0"?><savegame><game>
        <things>
          <thing Class="Building"><def>Lamp</def><id>Lamp12</id><stuff>Jade</stuff></thing>
          <thing Class="Building"><def>Wall</def><id>Wall13</id><stuff>Jade</stuff></thing>
          <thing Class="Building"><def>Wall</def><id>Wall14</id><stuff>Steel</stuff></thing>
          <thing Class="Pawn"><def>Human</def><id>Human1</id><kindDef>Pirate_X</kindDef>
            <inner><li Class="ThingWithComps"><def>Lamp</def><id>Lamp15</id></li></inner>
            <genes><li><def>Tail</def><pawn>Thing_Human1</pawn><loadID>3</loadID></li></genes></thing>
          <thing Class="Mod.Pawn"><def>Cat</def><id>Cat2</id><kindDef>Cat</kindDef></thing>
        </things></game></savegame>"#;

    fn mods() -> Owners {
        let staying = HashSet::from(["Wall", "Human", "Both"]);
        let theirs = [vec!["Lamp", "Cat", "Both"], vec!["Jade", "Pirate_X", "Tail"]];
        Owners {
            defs: owners(theirs, &staying),
            classes: HashMap::new(),
        }
    }

    #[test]
    fn counts_what_is_made_by_the_mods() {
        let used = count(SAVE.as_bytes(), &mods(), 2).unwrap();
        // Lamps on the map and in an inventory; a cat, counted once though both its names are
        // the mod's.
        assert_eq!((used[0].pawns, used[0].things, used[0].other), (1, 2, 0));
        // A lamp and a wall of jade; a person of the mod's kind with the mod's gene.
        assert_eq!((used[1].pawns, used[1].things, used[1].other), (1, 2, 1));
        assert!(!mods().defs.contains_key("Both"), "another mod has it too");
        assert!(count(SAVE.as_bytes(), &Owners::default(), 1).unwrap()[0].is_empty());
    }

    /// A framework may have no def of its own in the save and yet be what many things are made
    /// by: the game can't load them without the class.
    #[test]
    fn what_a_mods_class_makes_is_its_own_too() {
        let save = r#"<savegame>
            <thing Class="Frame.Building_Smart"><def>Wall</def><id>Wall1</id></thing>
            <thing Class="Building_Mine"><def>Lamp</def><id>Lamp2</id></thing>
            <thing Class="Building"><def>Wall</def><id>Wall3</id></thing>
            <comps><li Class="Frame.MapComponent"><x>1</x></li><li Class="Other.MapComponent"/></comps></savegame>"#;
        let classes = ["Frame.Building_Smart", "RimWorld.Building_Mine", "Frame.MapComponent"].map(saved_class);
        let owners = Owners {
            defs: owners([vec!["Lamp"]], &HashSet::new()),
            classes: owners([classes.to_vec()], &HashSet::new()),
        };
        let used = count(save.as_bytes(), &owners, 1).unwrap()[0];
        assert_eq!(
            (used.pawns, used.things, used.other),
            (0, 2, 1),
            "a lamp of its class is one lamp"
        );
        assert_eq!(saved_class("Verse.AI.Job"), "Job");
        assert_eq!(saved_class("VerseLike.Thing"), "VerseLike.Thing");
    }

    #[test]
    fn a_save_cut_short_is_an_error() {
        let half = &SAVE[..SAVE.len() / 2];
        assert!(count(half.as_bytes(), &mods(), 2).is_err());
        assert!(count(&b""[..], &mods(), 2).is_err());
    }

    #[test]
    fn a_packed_save_is_read_too() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("rwmm_used_{}.rws", std::process::id()));
        std::fs::write(&path, SAVE).unwrap();
        let plain = count_in(&path, &mods(), 2).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(SAVE.as_bytes()).unwrap();
        std::fs::write(&path, gz.finish().unwrap()).unwrap();
        assert_eq!(count_in(&path, &mods(), 2).unwrap(), plain);
        let _ = std::fs::remove_file(&path);
        assert!(count_in(&path, &mods(), 2).is_err());
    }

    /// Every save of this computer, each mod as if turned off alone (run by hand:
    /// `RWMM_REAL_DATA=1 cargo test --release live_save_content -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_save_content() {
        let paths = crate::steam::detect_steam_paths();
        let mods = crate::scanner::scan_mods(
            paths.workshop_path.as_deref(),
            paths.local_mods_path.as_deref(),
            paths.game_data_path.as_deref(),
        );
        let (mods, _) = crate::scanner::dedupe_mods(mods);
        let ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        let active = crate::mod_content::plain_ids(&ids);
        let mut cache = crate::mod_content::ContentCache::default();
        let version = paths.game_version.as_deref();
        let (contents, _) = crate::mod_content::read_mods(&mods, &active, version, &mut cache);
        let names = |i: usize| contents[i].defs.iter().map(|d| d.id.name.as_str());
        let classes: Vec<Vec<String>> = mods
            .iter()
            .map(|m| crate::mod_content::classes_of(m, &active, version))
            .collect();
        let classes = classes.iter().map(|c| c.iter().map(|c| saved_class(c)).collect());
        let all = Owners {
            defs: owners((0..mods.len()).map(|i| names(i).collect::<Vec<_>>()), &HashSet::new()),
            classes: owners(classes, &HashSet::new()),
        };
        let dir = crate::saves::saves_dir(&crate::mods_config::get_default_mods_config_path().unwrap()).unwrap();
        for save in crate::saves::list_saves(&dir).iter().take(3) {
            let started = std::time::Instant::now();
            let used = count_in(&crate::saves::path_for(&dir, &save.name), &all, mods.len()).unwrap();
            let mut rows: Vec<_> = used.iter().zip(&mods).filter(|(u, _)| !u.is_empty()).collect();
            rows.sort_by_key(|(u, _)| std::cmp::Reverse(u.pawns + u.things + u.other));
            println!("{} in {:?}", save.name, started.elapsed());
            for (u, m) in rows.iter().take(25) {
                println!(
                    "  {}: {} pawns, {} things, {} other",
                    m.name, u.pawns, u.things, u.other
                );
            }
        }
    }
}
