//! The program's own update: the window behind "2.2.8 is out", the download, the restart, and
//! going back to the version before.

use super::*;
use crate::self_update as update;

/// How far the update is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UpdateStep {
    #[default]
    None,
    Downloading,
    /// The new file is there; the program restarts as soon as nothing is in the way.
    Ready,
    Restarting,
    Failed(String),
}

#[derive(Default)]
pub struct ProgramUpdate {
    pub window: bool,
    pub step: UpdateStep,
    /// The file to replace; none: this copy is updated by hand.
    pub file: Option<PathBuf>,
    /// What to say once the mods are read, about the update this start came after.
    pub(super) news: Option<String>,
    /// The version kept from the last update, and its file.
    pub previous: Option<(String, PathBuf)>,
    pub progress: Arc<update::Progress>,
    /// What is new: of which release, and the text or why there is none.
    notes: Option<(String, Result<String, String>)>,
    notes_rx: Option<Receiver<(String, Result<String, String>)>>,
    rx: Option<Receiver<Result<(), String>>>,
    stop: Arc<AtomicBool>,
}

impl App {
    /// After the start: tells about the update that has just been made and clears up after it.
    pub(super) fn look_at_program_update(&mut self) {
        self.program_update.previous = update::previous(&update::previous_dir());
        if let Some(file) = update::own_file() {
            std::thread::spawn(move || update::clean_up(&file));
        }
        let Some(from) = update::updated_from() else {
            return;
        };
        let now = crate::update_check::current_version();
        let news = if crate::update_check::is_newer(now, &from) {
            tr!(
                "Программа обновлена: v{} → v{}",
                "The app is updated: v{} → v{}",
                "程序已更新：v{} → v{}",
                from,
                now
            )
        } else {
            tr!("Вернулась версия v{}", "Version v{} is back", "已恢复到版本 v{}", now)
        };
        self.program_update.news = Some(news);
    }

    /// The window with what is new and "Update".
    pub fn open_program_update(&mut self) {
        let Some(latest) = self.update_available.clone() else {
            return;
        };
        self.program_update.window = true;
        self.program_update.file = update::own_file().filter(|file| update::can_replace(file));
        let known = self.program_update.notes.as_ref();
        if self.program_update.notes_rx.is_none()
            && !known.is_some_and(|(tag, text)| *tag == latest.tag && text.is_ok())
        {
            let russian = self.is_russian;
            self.program_update.notes_rx = Some(self.spawn_task(move || {
                let notes = update::notes(&latest.tag, russian);
                (latest.tag, notes)
            }));
        }
    }

    pub fn close_program_update(&mut self) {
        self.program_update.window = false;
    }

    /// What is new in the release `tag`; none while GitHub is asked.
    pub fn program_notes(&self, tag: &str) -> Option<&Result<String, String>> {
        let (of, text) = self.program_update.notes.as_ref()?;
        (of == tag && self.program_update.notes_rx.is_none()).then_some(text)
    }

    /// Why the program can't restart now.
    pub fn restart_obstacle(&self) -> Option<&'static str> {
        if self.has_unsaved_changes() {
            return Some(tr!(
                "Сначала сохраните порядок модов: программа перезапустится.",
                "Save the load order first: the app will restart.",
                "请先保存加载顺序：程序将重新启动。"
            ));
        }
        let busy = self.optimizer.is_running
            || self.optimizer.rollback_rx.is_some()
            || self.steam_busy()
            || self.exporting_collection();
        busy.then_some(tr!(
            "Программа перезапустится, когда закончится загрузка или обработка текстур.",
            "The app restarts once the download or the work on textures is done.",
            "下载或纹理处理完成后，程序将重新启动。"
        ))
    }

    pub fn start_program_update(&mut self) {
        let (Some(latest), Some(file)) = (self.update_available.clone(), self.program_update.file.clone()) else {
            return;
        };
        if self.program_update.rx.is_some() {
            return;
        }
        let (progress, stop) = (Arc::new(update::Progress::default()), Arc::new(AtomicBool::new(false)));
        self.program_update.progress = progress.clone();
        self.program_update.stop = stop.clone();
        self.program_update.step = UpdateStep::Downloading;
        self.program_update.rx = Some(self.spawn_task(move || update::download(&latest.tag, &file, &progress, &stop)));
    }

    pub fn stop_program_update(&mut self) {
        self.program_update.stop.store(true, Ordering::Relaxed);
    }

    /// Back to the version before the last update.
    pub fn restore_previous_program(&mut self) {
        let kept = self.program_update.previous.clone();
        let (Some((version, kept)), Some(file)) = (kept, update::own_file()) else {
            return;
        };
        if self.program_update.rx.is_none() && self.restart_obstacle().is_none() {
            self.status_message = tr!(
                "Возвращаю v{}, программа перезапустится…",
                "Bringing v{} back, the app will restart…",
                "正在恢复 v{}，程序将重新启动…",
                version
            );
            self.program_update.step = UpdateStep::Downloading;
            self.program_update.file = Some(file.clone());
            self.program_update.rx = Some(self.spawn_task(move || update::bring_back(&kept, &file)));
        }
    }

    pub(super) fn poll_program_update(&mut self, ctx: &egui::Context) {
        if let Some(notes) = take_finished(&mut self.program_update.notes_rx) {
            self.program_update.notes = notes.ok();
        }
        if let Some(result) = take_finished(&mut self.program_update.rx) {
            let result = result.unwrap_or_else(|TaskLost| Err(task_lost()));
            self.program_update.step = match (result, &self.program_update.step) {
                (Ok(()), UpdateStep::Restarting) => {
                    // The new one runs: this one makes way.
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                (Ok(()), _) => UpdateStep::Ready,
                (Err(e), _) => {
                    self.status_message = tr!(
                        "Не удалось обновить программу: {}",
                        "Couldn't update the app: {}",
                        "无法更新程序：{}",
                        e
                    );
                    UpdateStep::Failed(e)
                }
            };
        }
        if self.program_update.step == UpdateStep::Ready && self.restart_obstacle().is_none() {
            let Some(file) = self.program_update.file.clone() else {
                return;
            };
            self.program_update.step = UpdateStep::Restarting;
            let kept_in = update::previous_dir();
            self.program_update.rx = Some(self.spawn_task(move || update::install(&file, &kept_in)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;
    use crate::ui::view_program_update::render_program_update;
    use crate::update_check::LatestRelease;

    fn app_with_release() -> App {
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.active_mods.clear();
        app.saved_active_mods.clear();
        app.update_available = Some(LatestRelease {
            tag: "v99.1.0".into(),
            url: "https://example.org".into(),
        });
        app.program_update.window = true;
        app.program_update.notes = Some(("v99.1.0".into(), Ok("What is new".into())));
        app.program_update.file = Some("app.exe".into());
        app
    }

    #[test]
    fn the_window_tells_what_is_new_and_what_is_in_the_way() {
        let mut app = app_with_release();
        let mut screen = Screen::new(900.0, 700.0, 1.0);
        let update = tr!("Обновить", "Update", "更新");
        screen.draw(|ui| render_program_update(&mut app, ui.ctx()));
        assert!(screen.shows("What is new") && screen.shows(update));

        // Nothing is downloaded while an order isn't saved: the restart would lose it.
        app.active_mods.push("a.mod".into());
        screen.draw(|ui| render_program_update(&mut app, ui.ctx()));
        screen.text(app.restart_obstacle().unwrap());
        let at = screen.text(update).center();
        screen.click(at, |ui| render_program_update(&mut app, ui.ctx()));
        assert_eq!(app.program_update.step, UpdateStep::None);
        app.active_mods.clear();
        assert_eq!(app.restart_obstacle(), None);

        // A copy that can't be replaced only has the way to the page.
        app.program_update.file = None;
        screen.draw(|ui| render_program_update(&mut app, ui.ctx()));
        assert!(!screen.shows(update));
        screen.key(egui::Key::Escape, |ui| render_program_update(&mut app, ui.ctx()));
        assert!(!app.program_update.window);
    }

    #[test]
    fn a_download_waits_for_the_order_to_be_saved_and_an_error_is_told() {
        let mut app = app_with_release();
        let ctx = egui::Context::default();
        let finish = |app: &mut App, result: Result<(), String>| {
            let (tx, rx) = channel();
            tx.send(result).unwrap();
            app.program_update.rx = Some(rx);
            app.poll_program_update(&ctx);
        };
        app.active_mods.push("a.mod".into());
        app.program_update.step = UpdateStep::Downloading;
        finish(&mut app, Ok(()));
        assert_eq!(app.program_update.step, UpdateStep::Ready, "the order isn't saved");
        assert!(!app.allow_close);

        app.program_update.step = UpdateStep::Downloading;
        finish(&mut app, Err("no net".into()));
        assert_eq!(app.program_update.step, UpdateStep::Failed("no net".into()));
        assert!(app.status_message.contains("no net"));

        app.program_update.step = UpdateStep::Restarting;
        finish(&mut app, Ok(()));
        assert!(app.allow_close, "the new one runs");
    }

    #[test]
    fn the_update_window_fits_small_windows() {
        let mut app = app_with_release();
        app.program_update.notes = Some(("v99.1.0".into(), Ok("What is new in this version. ".repeat(40))));
        let steps = [
            UpdateStep::None,
            UpdateStep::Downloading,
            UpdateStep::Restarting,
            UpdateStep::Failed("GitHub: HTTP 404 (rimworld-mod-manager.exe)".into()),
        ];
        for (width, height, text_scale) in [(640.0, 480.0, 1.0), (640.0, 480.0, 1.5), (1280.0, 800.0, 1.5)] {
            for step in &steps {
                app.program_update.step = step.clone();
                let mut screen = Screen::new(width, height, text_scale);
                screen.draw(|ui| render_program_update(&mut app, ui.ctx()));
                assert_eq!(
                    screen.unreadable(),
                    Vec::<String>::new(),
                    "{width} {text_scale} {step:?}"
                );
            }
        }
    }
}
