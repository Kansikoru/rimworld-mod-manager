//! Settings → Backups: every copy the program keeps, with its date, time and a way back.

use eframe::egui::{self, CornerRadius, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::theme::THEME;
use crate::app::App;
use crate::i18n::tr;
use crate::workshop_browse::human_size;

/// Rows shown before "Show all".
const FEW: usize = 5;

enum Action {
    Order(usize),
    Save(usize),
    ModSettings(usize),
    AppSettings,
}

pub fn render_backups_section(app: &mut App, ui: &mut Ui) {
    app.ensure_backups_listed(ui.ctx().cumulative_frame_nr());
    let mut action = None;
    orders_card(app, ui, &mut action);
    ui.add_space(8.0);
    saves_card(app, ui, &mut action);
    ui.add_space(8.0);
    mod_settings_card(app, ui, &mut action);
    if let Some(at) = app.backups.list.app_settings {
        ui.add_space(8.0);
        app_settings_card(ui, at, &mut action);
    }
    if app.backups.list.textures {
        ui.add_space(8.0);
        textures_card(ui);
    }
    run(app, action);
}

/// The load orders again, from the button over the active list.
pub fn render_history_window(app: &mut App, ctx: &egui::Context) {
    if !app.history {
        return;
    }
    app.ensure_backups_listed(ctx.cumulative_frame_nr());
    let mut action = None;
    let title = tr!("История порядка модов", "Load order history", "加载顺序历史");
    let open = super::windows::dialog(ctx, "history", title, 560.0, |ui, _| orders(app, ui, true, &mut action));
    app.history = open && action.is_none();
    run(app, action);
}

fn run(app: &mut App, action: Option<Action>) {
    match action {
        Some(Action::Order(i)) => {
            let backup = app.backups.list.orders[i].clone();
            app.restore_backup(&backup);
            // The list is shown there, and so is the button that saves it.
            app.current_tab = crate::app::AppTab::Mods;
        }
        Some(Action::Save(i)) => {
            let backup = app.backups.list.saves[i].clone();
            app.restore_save_copy(&backup);
        }
        Some(Action::ModSettings(i)) => {
            let name = app.backups.list.mod_settings[i].name.clone();
            app.restore_mod_settings(&name);
        }
        Some(Action::AppSettings) => app.restore_app_settings(),
        None => {}
    }
}

/// A card's title with the button that opens the copies' folder.
fn title_row(ui: &mut Ui, title: &str, dir: Option<std::path::PathBuf>) {
    ui.horizontal(|ui| {
        group_title(ui, title);
        let Some(dir) = dir else { return };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(
                ui,
                tr!("Открыть папку", "Open folder", "打开文件夹"),
                ButtonStyle::Secondary,
            )
            .on_hover_text(dir.display().to_string())
            .clicked()
            {
                let _ = std::fs::create_dir_all(&dir);
                open_external(dir);
            }
        });
    });
}

/// One copy: what it is and when it was made, "Restore" on the right. True when pressed.
fn backup_row(ui: &mut Ui, title: &str, enabled: bool, hover: &str, details: impl FnOnce(&mut Ui)) -> bool {
    let mut pressed = false;
    egui::Frame {
        inner_margin: egui::Margin::symmetric(10, 6),
        outer_margin: egui::Margin::symmetric(0, 2),
        corner_radius: CornerRadius::same(6),
        fill: THEME.bg_surface_hover.gamma_multiply(0.45),
        ..Default::default()
    }
    .show(ui, |ui| {
        // As high as the two lines of text, so that the button stands in the middle.
        let height = ui.fonts_mut(|f| {
            f.row_height(&egui::TextStyle::Body.resolve(ui.style())) + f.row_height(&egui::FontId::proportional(12.0))
        }) + 2.0;
        ui.horizontal(|ui| {
            ui.set_min_height(height);
            let size = Vec2::new(ui.available_width(), height);
            ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                pressed = small_button_if(
                    ui,
                    enabled,
                    tr!("Восстановить", "Restore", "恢复"),
                    ButtonStyle::Secondary,
                )
                .on_hover_text(hover)
                .clicked();
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(egui::Label::new(egui::RichText::new(title).color(THEME.text_primary).strong()).truncate());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        details(ui);
                    });
                });
            });
        });
    });
    pressed && enabled
}

fn detail(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(THEME.text_secondary).size(12.0));
}

/// The rows of a card; what to say when there are none.
fn rows(ui: &mut Ui, card: &str, few: usize, total: usize, row: impl FnMut(&mut Ui, usize)) {
    if total == 0 {
        hint(ui, tr!("Бэкапов пока нет.", "No backups yet.", "还没有备份。"));
    }
    few_rows(ui, card, few, total, row);
}

fn orders_card(app: &App, ui: &mut Ui, action: &mut Option<Action>) {
    full_card(ui, |ui| orders(app, ui, false, action));
}

/// `all`: every copy at once.
fn orders(app: &App, ui: &mut Ui, all: bool, action: &mut Option<Action>) {
    let list = &app.backups.list.orders;
    title_row(
        ui,
        tr!("Порядок модов", "Load order", "加载顺序"),
        Some(crate::mods_config::backups_dir()),
    );
    hint(
        ui,
        tr!(
            "Копия списка делается перед каждым сохранением порядка, хранятся последние 30. Восстановленный список откроется на вкладке «Моды»: игра увидит его после «Сохранить порядок».",
            "The list is copied before every save of the order; the last 30 are kept. A restored list opens on the Mods tab: the game sees it after \"Save Order\".",
            "每次保存排序前都会复制列表，保留最近 30 份。恢复的列表会在“模组”页打开：点击「保存排序」后游戏才会使用它。"
        ),
    );
    ui.add_space(4.0);
    let few = if all { list.len() } else { FEW };
    rows(ui, "orders", few, list.len(), |ui, i| {
        let b = &list[i];
        let diff = crate::mods_config::diff_lists(&app.active_mods, &b.mods);
        let hover = if diff.is_same() {
            tr!("Сейчас список такой же", "The list is the same now", "当前列表与此相同")
        } else {
            tr!(
                "Загрузить этот список на вкладку «Моды»",
                "Load this list on the Mods tab",
                "在“模组”页载入此列表"
            )
        };
        if backup_row(ui, &local_date_time(b.saved_at), !diff.is_same(), hover, |ui| {
            detail(ui, &tr!("модов: {}", "mods: {}", "模组：{}", b.mods.len()));
            crate::app::history_diff_label(ui, diff);
        }) {
            *action = Some(Action::Order(i));
        }
    });
}

fn saves_card(app: &App, ui: &mut Ui, action: &mut Option<Action>) {
    let list = &app.backups.list.saves;
    full_card(ui, |ui| {
        title_row(
            ui,
            tr!("Сохранения игры", "Saved games", "游戏存档"),
            app.saves_folder().map(|dir| crate::saves::save_backups_dir(&dir)),
        );
        hint(
            ui,
            if app.backup_save_before_launch {
                tr!(
                    "Последний сейв копируется перед запуском игры; сколько копий хранить, задаётся в «Запуск игры». Бэкап вернётся отдельным сейвом с датой в имени, нынешний не изменится.",
                    "The latest save is copied before the game starts; how many copies to keep is set in \"Game launch\". A backup comes back as a separate save with the date in its name, the current one stays.",
                    "启动游戏前会复制最新存档；保留份数可在“启动游戏”中设置。备份会恢复为名称带日期的独立存档，当前存档不变。"
                )
            } else {
                tr!(
                    "Сейчас новые копии не делаются, их можно включить в «Запуск игры». Бэкап вернётся отдельным сейвом с датой в имени, нынешний не изменится.",
                    "New copies are off now, turn them on in \"Game launch\". A backup comes back as a separate save with the date in its name, the current one stays.",
                    "目前不会创建新副本，可在“启动游戏”中开启。备份会恢复为名称带日期的独立存档，当前存档不变。"
                )
            },
        );
        ui.add_space(4.0);
        let hover = tr!(
            "Вернуть отдельным сейвом, нынешний останется",
            "Bring it back as a separate save; the current one stays",
            "恢复为独立存档，当前存档保留"
        );
        rows(ui, "saves", FEW, list.len(), |ui, i| {
            let b = &list[i];
            let name = crate::saves::shown_name(&b.save);
            if backup_row(ui, &name, !app.restoring_save(), hover, |ui| {
                detail(ui, &local_date_time(b.saved_at));
                detail(ui, &human_size(b.size));
            }) {
                *action = Some(Action::Save(i));
            }
        });
    });
}

fn mod_settings_card(app: &App, ui: &mut Ui, action: &mut Option<Action>) {
    let list = &app.backups.list.mod_settings;
    full_card(ui, |ui| {
        title_row(
            ui,
            tr!("Настройки модов", "Mods' settings", "模组设置"),
            Some(crate::modlist_settings::backup_root()),
        );
        hint(
            ui,
            tr!(
                "Прежние настройки модов, которые заменила сборка со своими настройками. Восстанавливайте при закрытой игре.",
                "The mods' settings that a modpack with settings of its own replaced. Restore them while the game is closed.",
                "被自带设置的模组列表替换掉的模组设置。请在游戏关闭时恢复。"
            ),
        );
        ui.add_space(4.0);
        let hover = tr!(
            "Вернуть эти настройки; нынешние сохранятся новым бэкапом",
            "Put these settings back; the current ones are kept as a new backup",
            "恢复这些设置；当前设置会另存为新备份"
        );
        rows(ui, "mod_settings", FEW, list.len(), |ui, i| {
            let b = &list[i];
            if backup_row(ui, &local_date_time(b.saved_at), true, hover, |ui| {
                detail(ui, &tr!("файлов: {}", "files: {}", "文件：{}", b.files));
            }) {
                *action = Some(Action::ModSettings(i));
            }
        });
    });
}

fn app_settings_card(ui: &mut Ui, at: u64, action: &mut Option<Action>) {
    full_card(ui, |ui| {
        title_row(ui, tr!("Настройки программы", "App settings", "程序设置"), None);
        hint(
            ui,
            tr!(
                "Копия, сделанная перед последней загрузкой настроек из файла. После восстановления нужен перезапуск.",
                "The copy made before settings were last loaded from a file. Restoring needs a restart.",
                "上次从文件载入设置之前的副本。恢复后需要重启程序。"
            ),
        );
        ui.add_space(4.0);
        let hover = tr!(
            "Вернуть эти настройки; нынешние займут место этой копии",
            "Put these settings back; the current ones take this copy's place",
            "恢复这些设置；当前设置将取代此副本"
        );
        if backup_row(ui, &local_date_time(at), true, hover, |ui| {
            detail(ui, crate::settings_backup::BEFORE_IMPORT);
        }) {
            *action = Some(Action::AppSettings);
        }
    });
}

fn textures_card(ui: &mut Ui) {
    full_card(ui, |ui| {
        title_row(
            ui,
            tr!("Исходные текстуры", "Original textures", "原始纹理"),
            Some(crate::optimizer::texture_backup_root()),
        );
        hint(
            ui,
            tr!(
                "Картинки, убранные при оптимизации. Вернуть их можно откатом на вкладке «Оптимизация».",
                "Pictures moved away by the optimization. The rollback on the Optimization tab puts them back.",
                "优化时移走的图片。可在“优化”页通过回滚恢复。"
            ),
        );
    });
}

/// A folder's path with its icon, cut with "…" when there is no room.
pub fn folder_line(ui: &mut Ui, dir: &std::path::Path) {
    ui.horizontal(|ui| {
        ui.add(
            egui::Image::new(ICON_FOLDER)
                .tint(THEME.text_muted)
                .fit_to_exact_size(Vec2::splat(14.0)),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(dir.display().to_string())
                    .color(THEME.text_muted)
                    .monospace()
                    .size(12.0),
            )
            .truncate(),
        );
    });
}
