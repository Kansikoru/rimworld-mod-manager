//! Folders and archives dropped on the program: the mods in them go to the game's Mods folder.

use super::*;
use crate::mod_install::FoundMod;

/// More than this at once is asked about: it may be a wrong folder.
const MANY: usize = 10;

#[derive(Default)]
pub struct DropInstall {
    looking: Option<Receiver<(Vec<FoundMod>, Vec<String>)>>,
    installing: Option<Receiver<(Vec<String>, Vec<String>)>>,
}

/// A mod to install, and the folder in Mods it takes the place of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    pub found: FoundMod,
    pub replace: Option<PathBuf>,
    /// It is installed: in that folder or as a Workshop subscription.
    pub known: bool,
}

impl App {
    /// Takes what is dropped on the window that is drawn now, and says what a drop would do while
    /// something is held over it.
    pub(super) fn accept_drops(&mut self, ctx: &egui::Context) {
        let (held, dropped) = ctx.input(|i| {
            let dropped: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
            (!i.raw.hovered_files.is_empty(), dropped)
        });
        if !dropped.is_empty() {
            self.look_at_dropped(dropped);
        } else if held {
            drop_hint(ctx);
        }
    }

    pub fn installing_dropped(&self) -> bool {
        self.dropped.looking.is_some() || self.dropped.installing.is_some()
    }

    fn look_at_dropped(&mut self, paths: Vec<PathBuf>) {
        if self.installing_dropped() || self.pending_question.is_some() {
            self.status_message = tr!(
                "Сначала закончите с тем, что уже начато, и перетащите ещё раз",
                "Finish what is already going on first, then drop it again",
                "请先完成当前操作，然后重新拖放"
            )
            .to_string();
            return;
        }
        self.status_message = tr!(
            "Проверка: мод или нет...",
            "Checking for mods...",
            "正在检查是否为模组..."
        )
        .to_string();
        self.dropped.looking = Some(self.spawn_task(move || {
            let (mut found, mut problems) = (Vec::new(), Vec::new());
            for path in paths {
                match crate::mod_install::look(&path) {
                    Ok(mods) => found.extend(mods),
                    Err(why) => problems.push(why),
                }
            }
            (found, problems)
        }));
    }

    pub(super) fn poll_dropped(&mut self) {
        // Until the mods are read, an installed one would seem new.
        let found = (!self.is_rescanning()).then(|| take_finished(&mut self.dropped.looking));
        match found.flatten() {
            Some(Ok((found, problems))) => self.dropped_mods_found(found, problems),
            Some(Err(TaskLost)) => self.status_message = task_lost(),
            None => {}
        }
        match take_finished(&mut self.dropped.installing) {
            Some(Ok((installed, problems))) => {
                let mut parts = Vec::new();
                if !installed.is_empty() {
                    parts.push(tr!(
                        "Установлено: {}. Новые моды ждут в «Доступных»",
                        "Installed: {}. New mods are in \"Available\"",
                        "已安装：{}。新模组在「可用模组」中",
                        installed.join(", ")
                    ));
                }
                parts.extend(problems);
                self.status_message = parts.join(" | ");
                self.rescan_mods_keep_status();
            }
            Some(Err(TaskLost)) => {
                self.status_message = task_lost();
                self.rescan_mods_keep_status();
            }
            None => {}
        }
    }

    fn dropped_mods_found(&mut self, found: Vec<FoundMod>, mut problems: Vec<String>) {
        let Some(mods_dir) = self.game_mods_dir() else {
            self.status_message = tr!(
                "Не найдена папка Mods: укажите папку игры в Настройках",
                "The Mods folder isn't found: set the game folder in Settings",
                "未找到 Mods 文件夹：请在设置中指定游戏文件夹"
            )
            .to_string();
            return;
        };
        let mut incoming: Vec<Incoming> = Vec::new();
        for found in found {
            if found.is_in(&mods_dir) {
                problems.push(tr!(
                    "{} уже лежит в папке Mods",
                    "{} is in the Mods folder already",
                    "{} 已在 Mods 文件夹中",
                    found.name
                ));
                continue;
            }
            // The same mod dropped twice: once is enough.
            if incoming
                .iter()
                .any(|i| i.found.package_id.eq_ignore_ascii_case(&found.package_id))
            {
                continue;
            }
            let installed = self.find_mod(&found.package_id);
            let here = |m: &&ModInfo| {
                m.dir_path
                    .parent()
                    .is_some_and(|p| crate::fs_util::same_path(p, &mods_dir))
            };
            incoming.push(Incoming {
                known: installed.is_some(),
                replace: installed.filter(here).map(|m| m.dir_path.clone()),
                found,
            });
        }
        self.status_message = problems.join(" | ");
        if incoming.is_empty() {
            return;
        }
        if incoming.iter().any(|i| i.known) || incoming.len() > MANY {
            self.pending_question = Some(PendingQuestion::InstallDropped(incoming));
        } else {
            self.install_dropped(incoming);
        }
    }

    pub(super) fn install_dropped(&mut self, incoming: Vec<Incoming>) {
        let Some(mods_dir) = self.game_mods_dir().filter(|_| !incoming.is_empty()) else {
            return;
        };
        self.status_message = tr!(
            "Установка модов: {}...",
            "Installing mods: {}...",
            "正在安装模组：{}...",
            incoming.len()
        );
        self.dropped.installing = Some(self.spawn_task(move || {
            let (mut installed, mut problems) = (Vec::new(), Vec::new());
            for Incoming { found, replace, .. } in incoming {
                match found.install(&mods_dir, replace.as_deref()) {
                    Ok(_) => installed.push(found.name),
                    Err(e) => problems.push(tr!(
                        "{} не установлен: {}",
                        "{} isn't installed: {}",
                        "{} 未安装：{}",
                        found.name,
                        e
                    )),
                }
            }
            (installed, problems)
        }));
    }
}

/// Over the whole window while a file is held above it.
fn drop_hint(ctx: &egui::Context) {
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drop_hint"));
    let painter = ctx.layer_painter(layer);
    let screen = ctx.content_rect();
    painter.rect_filled(screen, 0.0, THEME.bg_dark.gamma_multiply(0.85));
    let text = tr!(
        "Отпустите, чтобы установить мод\nПодойдёт папка, .zip или .7z",
        "Drop it to install the mod\nA folder, a .zip or a .7z",
        "松开即可安装模组\n支持文件夹、.zip 或 .7z"
    );
    let mut job = egui::text::LayoutJob::simple(
        text.to_string(),
        egui::FontId::proportional(18.0),
        THEME.text_primary,
        (screen.width() - 96.0).max(120.0),
    );
    job.halign = egui::Align::Center;
    let text = painter.layout_job(job);
    let card = egui::Rect::from_center_size(screen.center(), text.size() + egui::vec2(64.0, 48.0));
    painter.rect_filled(card, 10.0, THEME.bg_surface);
    let edge = egui::Stroke::new(2.0, THEME.accent_cyan);
    painter.rect_stroke(card, 10.0, edge, egui::StrokeKind::Inside);
    let top = egui::pos2(card.center().x, card.center().y - text.size().y / 2.0);
    painter.galley(top, text, THEME.text_primary);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Dropped(PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("only its path is asked for".into())
        }
    }

    fn frame(app: &mut App, ctx: &egui::Context, held: bool, dropped: &[&Path]) {
        let mut input = egui::RawInput::default();
        if held {
            input.hovered_files.push(Default::default());
        }
        input.dropped_files = dropped
            .iter()
            .map(|path| Arc::new(Dropped(path.to_path_buf())) as _)
            .collect();
        let mut out = ctx.run_ui(input, |ui| app.accept_drops(ui.ctx()));
        out.textures_delta.clear();
    }

    fn wait(app: &mut App) {
        while app.installing_dropped() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            app.poll_dropped();
        }
    }

    #[test]
    fn a_dropped_mod_is_installed_and_a_known_one_is_asked_about() {
        let dir = std::env::temp_dir().join(format!("rwmm_drop_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mods = dir.join("Mods");
        for (folder, id) in [("new", "drop.new"), ("known", "drop.known"), ("photos", "")] {
            std::fs::create_dir_all(dir.join(folder).join("About")).unwrap();
            if !id.is_empty() {
                let about = format!("<ModMetaData><packageId>{id}</packageId><name>Mod {folder}</name></ModMetaData>");
                std::fs::write(dir.join(folder).join("About/About.xml"), about).unwrap();
            }
        }
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = SteamPaths {
            local_mods_path: Some(mods.clone()),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, true, &[]);
        assert!(!app.installing_dropped(), "only held over the window");

        frame(&mut app, &ctx, false, &[&dir.join("photos")]);
        wait(&mut app);
        assert!(app.status_message.contains("photos") && !mods.exists());

        frame(&mut app, &ctx, false, &[&dir.join("new"), &dir.join("photos")]);
        wait(&mut app);
        assert!(mods.join("Mod new/About/About.xml").is_file(), "{}", app.status_message);
        assert!(app.status_message.contains("Mod new"));
        app.rescan_rx = None;

        // A subscription: it is not touched, and nothing happens without an answer.
        app.all_mods = vec![ModInfo {
            package_id: "Drop.Known".into(),
            dir_path: dir.join("294100").join("1"),
            origin: crate::models::ModOrigin::Workshop,
            ..Default::default()
        }];
        app.rebuild_mod_index();
        frame(&mut app, &ctx, false, &[&dir.join("known")]);
        wait(&mut app);
        let Some(PendingQuestion::InstallDropped(incoming)) = app.pending_question.take() else {
            panic!("no question: {}", app.status_message);
        };
        assert!(incoming[0].known && incoming[0].replace.is_none() && !mods.join("Mod known").exists());
        app.install_dropped(incoming);
        wait(&mut app);
        assert!(mods.join("Mod known").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
