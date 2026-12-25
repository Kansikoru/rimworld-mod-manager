//! Settings → App → "Report a bug": the window with the report in one file.

use super::*;
use crate::bug_report::{Entry, Part, Source};

#[derive(Default)]
pub struct ReportState {
    pub window: bool,
    /// What there is to send, once it is read.
    pub entries: Vec<Entry>,
    rx: Option<Receiver<Vec<Entry>>>,
    /// The parts the player unticked.
    pub left_out: HashSet<Part>,
    /// Where the zip is, and its size.
    pub saved: Option<(PathBuf, u64)>,
}

impl App {
    pub fn open_report(&mut self) {
        self.report.window = true;
        self.report.saved = None;
        self.report.entries.clear();
        let source = self.report_source();
        self.report.rx = Some(self.spawn_task(move || crate::bug_report::collect(source)));
    }

    pub fn report_loading(&self) -> bool {
        self.report.rx.is_some()
    }

    pub(super) fn poll_report(&mut self) {
        if let Some(entries) = take_finished(&mut self.report.rx) {
            self.report.entries = entries.unwrap_or_default();
        }
    }

    pub fn save_report(&mut self, target: &Path) {
        let left_out = &self.report.left_out;
        match crate::bug_report::write(&self.report.entries, |part| !left_out.contains(&part), target) {
            Ok(size) => self.report.saved = Some((target.to_path_buf(), size)),
            Err(e) => {
                self.status_message = tr!(
                    "Не удалось сохранить отчёт: {}",
                    "Couldn't save the report: {}",
                    "无法保存报告：{}",
                    e
                )
            }
        }
    }

    fn report_source(&self) -> Source {
        let game = &self.steam_paths;
        let shown = |path: &Option<PathBuf>| path.as_ref().map_or("-".into(), |p| p.display().to_string());
        let versions = format!(
            "RimWorld Mod Manager {}\nSystem: {}\nGame: {} ({})\nGame folder: {}\nWorkshop folder: {}\nModsConfig.xml: {}\n\
             Mods come by: {}\nMods: {} installed, {} enabled\nProblems: {}\nDuplicates: {}\n",
            crate::update_check::current_version(),
            crate::platform::os_version(),
            game.game_version.as_deref().unwrap_or("-"),
            game.engine.label(),
            shown(&game.game_path),
            shown(&game.workshop_path),
            shown(&self.mods_config_path),
            if self.steamcmd_active() { "SteamCMD" } else { "the Steam client" },
            self.all_mods.len(),
            self.active_mods.len(),
            self.dependency_report.problems.len(),
            self.duplicate_mods.len(),
        );
        // Every mod on a line: its place in the order, package ID, Workshop ID, versions, name.
        let place = |m: &ModInfo| {
            let place = self
                .active_mods
                .iter()
                .position(|id| crate::mod_content::plain_id(id) == crate::mod_content::plain_id(&m.package_id));
            place.map_or(usize::MAX, |n| n + 1)
        };
        let mut mods: Vec<(usize, &ModInfo)> = self.all_mods.iter().map(|m| (place(m), m)).collect();
        mods.sort_by_key(|(place, _)| *place);
        let list: String = mods
            .iter()
            .map(|(place, m)| {
                let place = if *place == usize::MAX {
                    "off".into()
                } else {
                    place.to_string()
                };
                let item = workshop_id_of(m).unwrap_or_else(|| "local".into());
                let versions = m.supported_versions.join(",");
                format!("{place}\t{}\t{item}\t{versions}\t{}\n", m.package_id, m.name)
            })
            .collect();
        let order = crate::modlists::rml_text(&self.game_version_for_sets(), &self.modlist_entries());

        let mut files = Vec::new();
        let data = crate::game_install::manager_data_dir();
        for name in ["settings.json", "user_order_rules.json", "ignored_order_warnings.json"] {
            files.push((Part::Program, name.to_string(), data.join(name)));
        }
        if let Some(config) = &self.mods_config_path {
            files.push((Part::Mods, "ModsConfig.xml".into(), config.clone()));
        }
        for (_, m) in mods
            .iter()
            .filter(|(place, m)| *place != usize::MAX && !self.is_official_mod(m))
        {
            if let Some(about) = crate::scanner::about_xml(&m.dir_path) {
                files.push((Part::About, format!("about/{}.xml", m.package_id), about));
            }
        }
        // The last run and the one before it.
        for (n, (_, path)) in crate::analyzer::detect_rimworld_log_paths()
            .into_iter()
            .take(2)
            .enumerate()
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            files.push((Part::GameLogs, format!("{}-{name}", n + 1), path));
        }
        files.push((Part::CrashLog, "crash_log.txt".into(), data.join("crash_log.txt")));
        Source {
            texts: vec![
                (Part::Program, "versions.txt".into(), versions),
                (Part::Mods, "mods.txt".into(), list),
                (Part::Mods, "mods.rml".into(), order),
            ],
            files,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;
    use crate::ui::view_report::render_report;

    #[test]
    fn a_report_has_the_mods_in_their_order_and_what_is_unticked_stays_home() {
        let root = std::env::temp_dir().join(format!("rwmm_app_report_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let on_disk = |id: &str| {
            let dir = root.join(id);
            std::fs::create_dir_all(dir.join("About")).unwrap();
            std::fs::write(dir.join("About/About.xml"), format!("<packageId>{id}</packageId>")).unwrap();
            ModInfo {
                package_id: id.into(),
                name: format!("Mod {id}"),
                dir_path: dir,
                ..Default::default()
            }
        };
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.mods_config_path = None;
        app.all_mods = ["r.off", "r.first", "r.second"].map(on_disk).to_vec();
        app.rebuild_mod_index();
        app.active_mods = vec!["r.first".into(), "r.second_steam".into()];
        app.report.entries = crate::bug_report::collect(app.report_source());
        app.report.window = true;
        let text = |app: &App, name: &str| {
            app.report
                .entries
                .iter()
                .find(|e| e.name == name)
                .map(|e| e.text.clone())
        };
        let list = text(&app, "mods.txt").unwrap();
        let starts: Vec<&str> = list.lines().map(|l| l.split("\tlocal").next().unwrap()).collect();
        assert_eq!(starts, ["1\tr.first", "2\tr.second", "off\tr.off"]);
        assert!(text(&app, "versions.txt").unwrap().contains("3 installed, 2 enabled"));
        assert!(text(&app, "about/r.second.xml").is_some() && text(&app, "about/r.off.xml").is_none());

        let mut screen = Screen::new(900.0, 700.0, 1.0);
        screen.draw(|ui| render_report(&mut app, ui.ctx()));
        let at = screen.text(Part::About.title()).center();
        screen.click(at, |ui| render_report(&mut app, ui.ctx()));
        assert!(app.report.left_out.contains(&Part::About));
        let zip = root.join("report.zip");
        app.save_report(&zip);
        assert!(app.report.saved.as_ref().is_some_and(|(_, size)| *size > 0));
        let packed = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
        assert!(packed.file_names().any(|n| n == "mods.rml") && !packed.file_names().any(|n| n.starts_with("about/")));

        for (width, text_scale) in [(640.0, 1.0), (640.0, 1.5)] {
            let mut screen = Screen::new(width, 480.0, text_scale);
            screen.draw(|ui| render_report(&mut app, ui.ctx()));
            assert_eq!(screen.unreadable(), Vec::<String>::new(), "{width} {text_scale}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
