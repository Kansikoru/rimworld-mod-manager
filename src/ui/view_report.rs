//! The window of a bug report: what goes into the file, saving it, and the form on GitHub.

use eframe::egui::{self, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::theme::THEME;
use crate::app::App;
use crate::bug_report::{Part, GITHUB_LIMIT};
use crate::i18n::tr;
use crate::workshop_browse::human_size;

pub fn render_report(app: &mut App, ctx: &egui::Context) {
    if !app.report.window {
        return;
    }
    let title = tr!("Сообщить об ошибке", "Report a bug", "报告错误");
    let open = super::windows::dialog(ctx, "bug_report", title, 520.0, |ui, _| {
        hint(
                ui,
                tr!(
                    "Сохраните отчёт и перетащите файл в форму на GitHub: по нему причину найти проще. Имя пользователя и Steam ID из файлов убраны, программа сама никуда их не отправляет.",
                    "Save the report and drag the file into the form on GitHub: it makes the cause easier to find. Your account name and Steam ID are taken out of the files; the app sends them nowhere by itself.",
                    "保存报告并将文件拖到 GitHub 表单中，便于查找原因。文件中已去除用户名和 Steam ID，程序不会自行发送它们。"
                ),
            );
        ui.add_space(8.0);
        parts(app, ui);
        ui.add_space(8.0);
        saved(app, ui);
        buttons(app, ui);
    });
    app.report.window = open;
}

/// What is in the report, each part with a tick.
fn parts(app: &mut App, ui: &mut Ui) {
    if app.report_loading() {
        ui.horizontal(|ui| {
            ui.spinner();
            hint(ui, tr!("Собираю файлы…", "Collecting the files…", "正在收集文件…"));
        });
        return;
    }
    for part in Part::ALL {
        let files = app.report.entries.iter().filter(|e| e.part == part);
        let (count, size) = files.fold((0, 0), |(n, size), e| (n + 1, size + e.text.len() as u64));
        if count == 0 {
            continue;
        }
        let mut on = !app.report.left_out.contains(&part);
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut on, part.title()).changed() {
                app.report.saved = None;
                if on {
                    app.report.left_out.remove(&part);
                } else {
                    app.report.left_out.insert(part);
                }
            }
            let about = tr!(
                "файлов: {}, {}",
                "files: {}, {}",
                "文件：{}，{}",
                count,
                human_size(size)
            );
            ui.label(egui::RichText::new(about).color(THEME.text_muted).size(12.0));
        });
    }
}

fn saved(app: &App, ui: &mut Ui) {
    let Some((path, size)) = &app.report.saved else {
        return;
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let text = tr!(
        "Сохранено: {} ({})",
        "Saved: {} ({})",
        "已保存：{}（{}）",
        name,
        human_size(*size)
    );
    wrapped(ui, &text, THEME.accent_emerald);
    if *size > GITHUB_LIMIT {
        let text = tr!(
            "GitHub принимает файлы до 25 MB: снимите галочку с журналов игры.",
            "GitHub takes files up to 25 MB: untick the game's logs.",
            "GitHub 仅接受 25 MB 以内的文件：请取消勾选游戏日志。"
        );
        wrapped(ui, text, THEME.accent_amber);
    }
    ui.add_space(6.0);
}

fn buttons(app: &mut App, ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let ready = !app.report_loading();
        let saved = app.report.saved.clone();
        // What comes next is the main button.
        let (save, form) = if saved.is_some() {
            (ButtonStyle::Secondary, ButtonStyle::Primary)
        } else {
            (ButtonStyle::Primary, ButtonStyle::Secondary)
        };
        let label = tr!("Сохранить отчёт…", "Save the report…", "保存报告…");
        if button_if(ui, ready, Some(ICON_SAVE), label, save).clicked() {
            let name = format!(
                "RimWorldModManager-report-{}.zip",
                chrono::Local::now().format("%Y-%m-%d")
            );
            let dialog = rfd::FileDialog::new().set_file_name(name).add_filter("zip", &["zip"]);
            if let Some(target) = dialog.save_file() {
                app.save_report(&target);
            }
        }
        if let Some(folder) = saved.as_ref().and_then(|(path, _)| path.parent()) {
            if secondary_button_icon(
                ui,
                ICON_FOLDER,
                tr!("Папка с файлом", "The file's folder", "文件所在文件夹"),
            )
            .clicked()
            {
                open_external(folder);
            }
        }
        let label = tr!("Открыть форму на GitHub", "Open the form on GitHub", "打开 GitHub 表单");
        if button_if(ui, true, None, label, form).clicked() {
            open_external(super::view_settings::feedback_url(
                "bug_report.yml",
                app.steam_paths.game_version.as_deref(),
            ));
        }
    });
}
