//! Smart Colony QoL: one RimWorld 1.7 mod in the place of some forty small ones (Allow Tool,
//! Pick Up And Haul...). It comes from the Workshop and is updated by Steam; the program offers it
//! and turns off what it replaces, which its About.xml names as `incompatibleWith`.

use super::*;

pub const PACKAGE_ID: &str = "smartcolony.qol";
/// Its page in the Workshop.
pub const WORKSHOP_ID: &str = "3867237018";

impl App {
    /// The active mods Smart Colony QoL is in the place of.
    pub fn replaced_by_smart_colony(&self) -> Vec<String> {
        let Some(mod_) = self.find_mod(PACKAGE_ID) else {
            return Vec::new();
        };
        let replaces = crate::mod_content::plain_ids(&mod_.incompatible_with);
        let plain = |id: &String| crate::mod_content::plain_id(id);
        let active = self.active_mods.iter();
        active.filter(|id| replaces.contains(&plain(id))).cloned().collect()
    }

    /// The copy of it that is on: the Workshop's has an ID of its own beside a local one.
    pub fn smart_colony_on(&self) -> Option<&String> {
        let its = |id: &&String| crate::mod_content::plain_id(id) == PACKAGE_ID;
        self.active_mods.iter().find(its)
    }

    pub fn turn_off_smart_colony(&mut self) {
        let Some(id) = self.smart_colony_on().cloned() else {
            return;
        };
        self.deactivate_mod(&id);
        self.status_message = tr!(
            "Smart Colony QoL выключен. Моды, которые он заменял, включите сами. Нажмите «Сохранить порядок»",
            "Smart Colony QoL is off. Turn on the mods it replaced yourself. Press \"Save Order\"",
            "已关闭 Smart Colony QoL。请自行启用被它取代的模组，然后点击「保存排序」"
        )
        .to_string();
    }

    /// The button on its card: downloads the mod, or turns it on; asks first if mods are to go off.
    pub fn turn_on_smart_colony(&mut self) {
        if self.find_mod(PACKAGE_ID).is_none() {
            self.download_with_needs(crate::workshop_browse::WorkshopItem {
                id: WORKSHOP_ID.to_string(),
                title: "Smart Colony QoL".to_string(),
                ..Default::default()
            });
            return;
        }
        let off = self.replaced_by_smart_colony();
        if off.is_empty() {
            self.smart_colony_asked(&off);
        } else {
            self.pending_question = Some(PendingQuestion::SmartColony(off));
        }
    }

    pub(super) fn smart_colony_asked(&mut self, off: &[String]) {
        self.turn_off(off);
        self.activate_mod(PACKAGE_ID);
        self.validate_deps();
        self.status_message = tr!(
            "Smart Colony QoL включён, вместо него выключено модов: {}. Нажмите «Сохранить порядок»",
            "Smart Colony QoL is on, mods turned off for it: {}. Press \"Save Order\"",
            "已启用 Smart Colony QoL，并关闭了 {} 个被取代的模组。请点击「保存排序」",
            off.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_the_place_of_the_mods_it_replaces() {
        let ids = [
            "ludeon.rimworld",
            "UnlimitedHugs.AllowTool_steam",
            "some.other",
            "SmartColony.QoL",
        ];
        let mut mods = ids.map(|id| ModInfo {
            package_id: id.into(),
            name: id.into(),
            ..Default::default()
        });
        mods[3].incompatible_with = vec!["unlimitedhugs.allowtool".into(), "not.here".into()];
        let mut app = App::default();
        app.rebuild_mod_index();
        app.rescan_rx = None;
        app.all_mods = mods.to_vec();
        app.active_mods = ids[..3].iter().map(|id| id.to_string()).collect();
        app.rebuild_mod_index();
        app.turn_on_smart_colony();
        let Some(PendingQuestion::SmartColony(off)) = app.pending_question.take() else {
            panic!("no question");
        };
        assert_eq!((off.as_slice(), app.active_mods.len()), (&[ids[1].to_string()][..], 3));
        app.smart_colony_asked(&off);
        let mut on = app.active_mods.iter().map(|id| id.to_lowercase()).collect::<Vec<_>>();
        on.sort();
        assert_eq!(on, ["ludeon.rimworld", PACKAGE_ID, "some.other"]);
        app.turn_on_smart_colony();
        assert!(app.pending_question.is_none(), "nothing left to ask about");
    }
}
