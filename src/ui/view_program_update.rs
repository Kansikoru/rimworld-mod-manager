//! The window of a new version of the program: what is new, and "Update".

use std::sync::atomic::Ordering;

use eframe::egui::{self, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::theme::THEME;
use crate::app::{App, UpdateStep};
use crate::i18n::tr;
use crate::update_check::{current_version, LatestRelease};
use crate::workshop_browse::human_size;

pub fn render_program_update(app: &mut App, ctx: &egui::Context) {
    let Some(latest) = app.update_available.clone().filter(|_| app.program_update.window) else {
        return;
    };
    let title = tr!("Вышла {}", "{} is out", "{} 已发布", latest.tag);
    let open = super::windows::dialog(ctx, "program_update", &title, 520.0, |ui, room| {
        hint(ui, &tr!("Сейчас v{}", "Now v{}", "当前 v{}", current_version()));
        ui.add_space(6.0);
        notes(app, ui, &latest, room);
        ui.add_space(8.0);
        state(app, ui);
        buttons(app, ui, &latest);
    });
    if !open {
        app.close_program_update();
    }
}

fn notes(app: &App, ui: &mut Ui, latest: &LatestRelease, room: f32) {
    match app.program_notes(&latest.tag) {
        None => {
            ui.spinner();
        }
        Some(Ok(text)) if !text.is_empty() => {
            // Under them the lines about the update, and the buttons in two rows.
            super::windows::list_above(ui, room, 180.0, |ui| {
                let text = egui::RichText::new(text).color(THEME.text_secondary).size(13.0);
                ui.add(egui::Label::new(text).wrap());
            });
        }
        _ => hint(
            ui,
            tr!(
                "Что нового, написано на странице версии.",
                "What is new is written on the version's page.",
                "更新内容请查看版本页面。"
            ),
        ),
    }
}

/// How far it is, or why it can't begin.
fn state(app: &App, ui: &mut Ui) {
    let warn = |ui: &mut Ui, text: &str| {
        wrapped(ui, text, THEME.accent_amber);
        ui.add_space(6.0);
    };
    match &app.program_update.step {
        UpdateStep::Downloading => {
            let progress = &app.program_update.progress;
            let (done, total) = (
                progress.done.load(Ordering::Relaxed),
                progress.total.load(Ordering::Relaxed),
            );
            let share = if total > 0 { done as f32 / total as f32 } else { 0.0 };
            let text = format!("{} / {}", human_size(done), human_size(total));
            ui.add(
                egui::ProgressBar::new(share)
                    .desired_width(ui.available_width())
                    .fill(THEME.accent_cyan)
                    .text(if total > 0 { text } else { String::new() }),
            );
            ui.add_space(6.0);
            // It moves without the mouse.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        UpdateStep::Restarting => {
            ui.horizontal(|ui| {
                ui.spinner();
                hint(
                    ui,
                    tr!("Запускаю новую версию…", "Starting the new version…", "正在启动新版本…"),
                );
            });
        }
        UpdateStep::Failed(e) => {
            wrapped(
                ui,
                &tr!(
                    "Не получилось: {}. Прежняя версия на месте.",
                    "It didn't work: {}. The present version is in its place.",
                    "更新失败：{}。原版本保持不变。",
                    e
                ),
                THEME.accent_rose,
            );
            ui.add_space(6.0);
        }
        UpdateStep::None | UpdateStep::Ready => {}
    }
    if app.program_update.file.is_none() {
        warn(
            ui,
            tr!(
                "Эту копию программы обновляют вручную: скачайте новую со страницы версии.",
                "This copy of the app is updated by hand: download the new one from the version's page.",
                "此副本需手动更新：请从版本页面下载。"
            ),
        );
    } else if let Some(obstacle) = app.restart_obstacle() {
        warn(ui, obstacle);
    }
}

fn buttons(app: &mut App, ui: &mut Ui, latest: &LatestRelease) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let update = match app.program_update.step {
            UpdateStep::Downloading => {
                if secondary_button(ui, tr!("Отменить", "Cancel", "取消")).clicked() {
                    app.stop_program_update();
                }
                return;
            }
            UpdateStep::Ready | UpdateStep::Restarting => return,
            UpdateStep::Failed(_) => tr!("Повторить", "Try again", "重试"),
            UpdateStep::None => tr!("Обновить", "Update", "更新"),
        };
        if app.program_update.file.is_some() {
            let free = app.restart_obstacle().is_none();
            let button = button_if(ui, free, Some(ICON_REFRESH), update, ButtonStyle::Primary);
            if button
                .on_hover_text(tr!(
                    "Программа скачает новую версию, проверит её и перезапустится. Нынешняя останется для возврата: «Настройки» → «Программа»",
                    "The app downloads the new version, checks it and restarts. The present one is kept for going back: Settings → App",
                    "程序会下载并校验新版本，然后重新启动。当前版本会保留，可在“设置”→“程序”中恢复"
                ))
                .clicked()
            {
                app.start_program_update();
            }
        }
        if secondary_button(ui, tr!("Страница версии", "Version's page", "版本页面"))
            .on_hover_text(&latest.url)
            .clicked()
        {
            open_external(&latest.url);
        }
    });
}
