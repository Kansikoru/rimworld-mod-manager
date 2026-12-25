//! What the player writes about mods: a note on a mod, which the search of the lists finds too,
//! and names of their own for the colour marks (`mod_colors`). Kept in `mod_notes.json` in the
//! program's data folder.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::mod_colors::ModColor;
use crate::mod_content::plain_id;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// By package ID (`plain_id`): both copies of a mod have the same note.
    mods: BTreeMap<String, String>,
    colors: BTreeMap<ModColor, String>,
}

pub fn path() -> PathBuf {
    crate::game_install::manager_data_dir().join("mod_notes.json")
}

/// Keeps `text`, or nothing when there is nothing to read in it.
fn put<K: Ord>(texts: &mut BTreeMap<K, String>, key: K, text: &str) {
    if text.trim().is_empty() {
        texts.remove(&key);
    } else {
        texts.insert(key, text.to_string());
    }
}

impl Notes {
    /// Nothing when the file is missing or unreadable.
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn of(&self, id: &str) -> Option<&str> {
        self.mods.get(&plain_id(id)).map(String::as_str)
    }

    pub fn set(&mut self, id: &str, note: &str) {
        put(&mut self.mods, plain_id(id), note);
    }

    /// The note has these words (in lower case).
    pub fn mention(&self, id: &str, words: &str) -> bool {
        self.of(id).is_some_and(|note| note.to_lowercase().contains(words))
    }

    pub fn color_name(&self, color: ModColor) -> Option<&str> {
        self.colors.get(&color).map(String::as_str)
    }

    pub fn name_color(&mut self, color: ModColor, name: &str) {
        put(&mut self.colors, color, name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_and_names_are_kept_until_they_are_emptied() {
        let dir = std::env::temp_dir().join(format!("rmm_mod_notes_{}", std::process::id()));
        let file = dir.join("mod_notes.json");
        let mut notes = Notes::load(&file);
        assert_eq!(notes, Notes::default());
        notes.set("A.Mod_steam", "Для расы Кирин\nпроверить ");
        notes.set("b.mod", "  \n");
        notes.name_color(ModColor::Red, "Расы");
        assert_eq!(notes.of("a.mod"), Some("Для расы Кирин\nпроверить "), "as it was typed");
        assert!(notes.mention("a.mod", "кирин") && !notes.mention("b.mod", ""));

        crate::fs_util::save_json(&file, &notes).unwrap();
        assert_eq!(Notes::load(&file), notes);
        notes.set("a.mod", "");
        notes.name_color(ModColor::Red, "");
        assert_eq!(notes, Notes::default());

        std::fs::write(&file, "{ broken").unwrap();
        assert_eq!(Notes::load(&file), Notes::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
