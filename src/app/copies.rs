//! Several copies of one mod on disk: each is a row of its own.

use super::App;
use crate::i18n::tr;
use crate::models::{ModInfo, ModOrigin};
use crate::scanner::{is_spare, DuplicateModEntry};
use std::path::PathBuf;

/// The copies the game doesn't list, in the order of the duplicates.
pub fn spares(copies: &[DuplicateModEntry]) -> impl Iterator<Item = &ModInfo> {
    copies.iter().flat_map(|dup| &dup.spare)
}

pub fn find_spare<'a>(copies: &'a [DuplicateModEntry], id: &str) -> Option<&'a ModInfo> {
    let mut found = spares(copies).filter(|_| is_spare(id));
    found.find(|m| m.package_id.eq_ignore_ascii_case(id))
}

/// The mod of a row of `App::visible_available_rows`: after the listed mods come the spare copies.
pub fn row_mod<'a>(all: &'a [ModInfo], copies: &'a [DuplicateModEntry], row: usize) -> Option<&'a ModInfo> {
    all.get(row).or_else(|| spares(copies).nth(row - all.len()))
}

impl App {
    /// The spare copies look like the mod they are of: its categories, a translation or not.
    pub(super) fn dress_spare_copies(&mut self) {
        for dup in &mut self.duplicate_mods {
            let Some(&at) = self.mod_index.get(&dup.package_id.to_lowercase()) else {
                continue;
            };
            let like = &self.all_mods[at];
            for m in &mut dup.spare {
                m.categories.clone_from(&like.categories);
                m.is_translation_mod = like.is_translation_mod;
                m.parent_package_id.clone_from(&like.parent_package_id);
                m.translation_of.clone_from(&like.translation_of);
            }
        }
    }

    /// Says why a copy the game doesn't list isn't turned on.
    pub(super) fn tell_of_spare(&mut self, id: &str) {
        let Some(name) = find_spare(&self.duplicate_mods, id).map(|m| m.name.clone()) else {
            return;
        };
        self.status_message = tr!(
            "Игра берёт другую копию «{}». Чтобы работала эта, удалите ту",
            "The game takes the other copy of \"{}\". To use this one, delete the other",
            "游戏使用「{}」的另一个副本。要使用此副本，请删除另一个",
            name
        );
    }

    /// What a question about deleting calls the mod: one of several copies with its place.
    pub(super) fn name_to_delete(&self, m: &ModInfo) -> String {
        let is_it = |dup: &DuplicateModEntry| dup.origins.iter().any(|(_, dir)| *dir == m.dir_path);
        if !self.duplicate_mods.iter().any(is_it) {
            return m.name.clone();
        }
        let folder = m.dir_path.file_name().unwrap_or_default().to_string_lossy();
        let from = match m.origin {
            ModOrigin::Workshop => "Steam",
            ModOrigin::Local => tr!("Локальная", "Local", "本地"),
        };
        match m.supported_versions.join(", ") {
            versions if versions.is_empty() => format!("{} - {from}: {folder}", m.name),
            versions => format!("{} - {from}: {folder} ({versions})", m.name),
        }
    }

    /// The mods that leave the load order when `gone` (ID, folder) leave the disk: not one that
    /// has another copy in the same place, which the game takes instead under the same ID.
    pub(super) fn without_other_copies(&self, gone: &[(String, PathBuf)]) -> Vec<String> {
        let leaves = |dir: &PathBuf| gone.iter().any(|(_, g)| g == dir);
        let stays = |dir: &PathBuf| {
            let dup = self
                .duplicate_mods
                .iter()
                .find(|d| d.origins.iter().any(|(_, at)| at == dir));
            dup.is_some_and(|dup| {
                let origin = dup.origins.iter().find(|(_, at)| at == dir).map(|(origin, _)| *origin);
                let mut same = dup.origins.iter().filter(|(o, _)| Some(*o) == origin);
                same.any(|(_, at)| !leaves(at))
            })
        };
        gone.iter()
            .filter(|(_, dir)| !stays(dir))
            .map(|(id, _)| id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::DeleteKind;

    /// Two Workshop copies: both are rows, the one the game doesn't take can only be deleted.
    #[test]
    fn the_second_workshop_copy_is_a_row_to_delete() {
        let mut app = App {
            rescan_rx: None,
            ..App::default()
        };
        let copy = |dir: &str| ModInfo {
            package_id: "My.Mod".into(),
            name: "Mine".into(),
            name_lower: "mine".into(),
            origin: ModOrigin::Workshop,
            dir_path: dir.into(),
            supported_versions: vec!["1.7".into()],
            steam_item_id: Some(dir[3..].to_string()),
            ..Default::default()
        };
        let mods = vec![copy("ws/1111111"), copy("ws/2222222")];
        (app.all_mods, app.duplicate_mods) = crate::scanner::dedupe_mods(mods, &["ws/1111111".into()]);
        app.rebuild_mod_index();
        let rows = |app: &App| -> Vec<String> {
            let rows = app.visible_available_rows().1.into_iter();
            rows.map(|row| {
                row_mod(&app.all_mods, &app.duplicate_mods, row)
                    .unwrap()
                    .package_id
                    .clone()
            })
            .collect()
        };
        app.active_mods.clear();
        assert_eq!(rows(&app), ["My.Mod", "My.Mod#1111111"]);
        app.active_mods = ["first", "my.mod", "last"].map(String::from).to_vec();
        assert_eq!(rows(&app), ["My.Mod#1111111"]);

        // No way to turn it on.
        let before = app.active_mods.clone();
        assert!(!app.activate_mod("My.Mod#1111111"));
        assert!(app.status_message.contains("Mine"));
        crate::app::move_mods(&mut app.active_mods, &["my.mod#1111111".into()], 0);
        app.activate_all_mods();
        assert_eq!(app.active_mods, before);

        // Unsubscribing is about this copy.
        app.request_mod_action(DeleteKind::Unsubscribe, &["My.Mod#1111111".into()]);
        let asked = app.pending_delete.take().unwrap();
        assert_eq!(asked.names, ["Mine - Steam: 1111111 (1.7)"]);
        let m = app.find_mod(&asked.ids[0]).unwrap();
        assert_eq!(crate::app::workshop_id_of(m).as_deref(), Some("1111111"));

        // The mod stays on while a copy is left.
        let gone = |dirs: &[&str]| -> Vec<(String, PathBuf)> {
            dirs.iter().map(|dir| ("my.mod".into(), dir.into())).collect()
        };
        assert!(app.without_other_copies(&gone(&["ws/2222222"])).is_empty());
        assert_eq!(app.without_other_copies(&gone(&["ws/1111111", "ws/2222222"])).len(), 2);
        assert_eq!(app.without_other_copies(&gone(&["ws/3333333"])).len(), 1);
    }
}
