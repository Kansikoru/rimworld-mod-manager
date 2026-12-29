//! "Optimization" tab: what to compress and how, the progress, and the game's own cache on 1.7.

use eframe::egui::{self, ProgressBar, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{mod_icon, row_name, wide_row, wide_row_height, Icons, ModsAction};
use super::theme::{tint, THEME};
use crate::app::App;
use crate::game_install::GameEngine;
use crate::i18n::{fmt, tr, TranslationKey};
use crate::optimizer::{MaxTextureSize, OptimizeScope};

/// The page stops growing here, so a control isn't far from its name on a wide screen.
const PAGE_MAX_W: f32 = 820.0;

pub fn render_optimizer_view(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    page_panel().show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("optimizer_page_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                cap_width(ui, PAGE_MAX_W);
                page_title(ui, t.get(TranslationKey::OptTitle));
                hint(ui, t.get(TranslationKey::OptSubtitle));
                ui.add_space(8.0);
                if app.optimizer.wrong_orientation > 0 {
                    orientation_card(app, ui);
                }
                // RimWorld 1.7 compresses and caches mod textures itself: conversion is optional
                // there, and resetting the game's own cache is often the useful action.
                if app.steam_paths.engine == GameEngine::Waylith {
                    game_cache_card(app, ui);
                }
                options_card(app, ui);
                if app.optimizer.is_running || app.optimizer.total > 0 {
                    progress_card(app, ui);
                }
                about_card(app, ui);
            });
    });
}

/// Optimizer DDS stored the wrong way up for the game: flip them or roll them back.
fn orientation_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let version = app.steam_paths.game_major_minor().unwrap_or_else(|| "?".into());
    let count = app.optimizer.wrong_orientation.to_string();
    full_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add(svg_icon(ICON_STATUS_ERROR, Vec2::splat(18.0), THEME.accent_rose));
            let text = fmt(t.get(TranslationKey::OptLeftoverDds), &[&version, &count]);
            let text = egui::RichText::new(text).color(THEME.accent_rose).strong();
            ui.add(egui::Label::new(text).wrap());
        });
        hint(ui, t.get(TranslationKey::OptLeftoverHint));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let idle = !app.optimizer_busy();
            let style = ButtonStyle::Secondary;
            let flip = t.get(TranslationKey::OptBtnFixOrientation);
            if button_if(ui, idle, Some(ICON_REFRESH), flip, style).clicked() {
                app.fix_texture_orientation();
            }
            let rollback = t.get(TranslationKey::OptBtnRollback);
            if button_if(ui, idle, Some(ICON_UNDO), rollback, style).clicked() {
                app.rollback_textures();
            }
        });
    });
}

/// RimWorld 1.7: why the conversion is optional, and a reset of the game's own cache.
fn game_cache_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(
            ui,
            tr!(
                "RimWorld 1.7 сжимает текстуры сам",
                "RimWorld 1.7 compresses textures itself",
                "RimWorld 1.7 会自行压缩纹理"
            ),
        );
        hint(ui, t.get(TranslationKey::OptWaylithWarning));
        ui.add_space(8.0);
        let label = t.get(TranslationKey::OptClearGameCache);
        if secondary_button_icon(ui, ICON_TRASH, label).clicked() {
            app.clear_game_caches();
        }
        ui.add_space(2.0);
        hint(ui, t.get(TranslationKey::OptClearGameCacheHint));
    });
}

/// What to compress and how, and the buttons that do it.
fn options_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        let scopes = [
            (OptimizeScope::AllInstalled, t.get(TranslationKey::OptScopeAll)),
            (OptimizeScope::ActiveOnly, t.get(TranslationKey::OptScopeActive)),
            (OptimizeScope::SelectedOnly, t.get(TranslationKey::OptScopeSelected)),
        ];
        segmented(ui, &mut app.optimizer.scope, &scopes);
        ui.add_space(8.0);
        if app.optimizer.scope == OptimizeScope::SelectedOnly {
            mods_to_pick(app, ui);
            ui.add_space(12.0);
        }

        let sizes = [
            (MaxTextureSize::NoLimit, t.get(TranslationKey::OptMaxSizeNoLimit)),
            (MaxTextureSize::S2048, "2048"),
            (MaxTextureSize::S1024, "1024"),
            (MaxTextureSize::S512, "512"),
        ];
        let size = segmented_size(ui, &sizes);
        let text = t.get(TranslationKey::OptMaxSizeHint);
        control_row(ui, t.get(TranslationKey::OptMaxSize), Some(text), size, |ui| {
            segmented(ui, &mut app.optimizer.max_size, &sizes);
        });

        let cores = app.optimizer.max_system_threads;
        let threads = tr!(
            "Потоков: {} из {}",
            "Threads: {} of {}",
            "线程：{} / {}",
            app.optimizer.threads,
            cores
        );
        let size = Vec2::new(200.0, 20.0);
        control_row(ui, t.get(TranslationKey::OptThreads), Some(&threads), size, |ui| {
            ui.spacing_mut().slider_width = size.x;
            ui.add(egui::Slider::new(&mut app.optimizer.threads, 1..=cores).show_value(false));
        });

        setting_row(
            ui,
            t.get(TranslationKey::OptForceReencode),
            Some(t.get(TranslationKey::OptForceReencodeHint)),
            &mut app.optimizer.force,
        );
        let backup = shown_path(&crate::optimizer::texture_backup_root());
        let text = fmt(t.get(TranslationKey::OptDeleteSourceHint), &[&backup]);
        setting_row(
            ui,
            t.get(TranslationKey::OptDeleteSource),
            Some(&text),
            &mut app.optimizer.delete_source,
        );
        ui.add_space(4.0);
        buttons(app, ui);
    });
}

/// The mods with textures to compress, or the ones compressed already, to tick some of them.
fn mods_to_pick(app: &mut App, ui: &mut Ui) {
    app.refresh_texture_picker();
    let of_list = |ready: bool| {
        let mods = app.optimizer.picker.mods.iter().flatten();
        mods.filter(|m| if ready { m.ready } else { m.to_convert } > 0).count()
    };
    let plain = tr!("Не сжаты: {}", "Not compressed: {}", "未压缩：{}", of_list(false));
    let ready = tr!("Сжаты: {}", "Compressed: {}", "已压缩：{}", of_list(true));
    let lists = [(false, plain.as_str()), (true, ready.as_str())];
    let search_hint = tr!("Поиск модов", "Search mods", "搜索模组");
    let beside = ui.available_width() - segmented_size(ui, &lists).x - 8.0;
    let mut head = |ui: &mut Ui| {
        let picker = &mut app.optimizer.picker;
        if segmented(ui, &mut picker.show_ready, &lists) {
            picker.picked.clear();
        }
        let width = if beside >= 160.0 { beside } else { ui.available_width() };
        search_input_width(ui, &mut picker.query, search_hint, width.min(260.0));
    };
    if beside >= 160.0 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            head(ui);
        });
    } else {
        ui.scope(head);
    }
    ui.add_space(4.0);

    let picker = &app.optimizer.picker;
    let query = picker.query.trim().to_lowercase();
    let name = |id: &str| app.mod_display_name(id);
    // The heaviest first: compressing them does the most.
    let mut listed: Vec<(String, usize)> = (picker.mods.iter().flatten())
        .map(|m| (m.id.clone(), picker.count(m)))
        .filter(|(id, count)| *count > 0 && (id.contains(&query) || name(id).to_lowercase().contains(&query)))
        .collect();
    listed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut clicked = None;
    let mut icons = Icons::new();
    // The list scrolls inside the page: never so tall that it fills a low window.
    let height = (ui.ctx().content_rect().height() * 0.45).clamp(120.0, 420.0);
    sunken(ui, |ui| {
        if listed.is_empty() {
            let text = match &picker.mods {
                None => tr!("Считаю текстуры...", "Counting textures...", "正在统计纹理..."),
                Some(_) if !query.is_empty() => tr!("Ничего не найдено", "Nothing found", "未找到"),
                Some(_) if picker.show_ready => tr!(
                    "Сжатых модов пока нет",
                    "No mods are compressed yet",
                    "还没有已压缩的模组"
                ),
                Some(_) => tr!(
                    "Сжимать больше нечего",
                    "Nothing left to compress",
                    "没有需要压缩的模组"
                ),
            };
            return hint(ui, text);
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical()
            .id_salt("optimizer_pick_scroll")
            .max_height(height)
            .auto_shrink([false, true])
            .show_rows(ui, wide_row_height(ui), listed.len(), |ui, rows| {
                for (id, count) in &listed[rows] {
                    let mut on = picker.picked.contains(id);
                    let mut ticked = false;
                    let row = wide_row(
                        ui,
                        on,
                        egui::Sense::click(),
                        |ui| {
                            let text = tr!("{} шт.", "{} files", "{} 个", count);
                            ui.label(egui::RichText::new(text).color(THEME.text_muted).size(12.0))
                                .on_hover_text(tr!("Текстур", "Textures", "纹理"));
                        },
                        |ui| {
                            ticked = ui.checkbox(&mut on, "").changed();
                            if let Some(m) = app.find_mod(id) {
                                mod_icon(app, ui, m, &mut icons);
                            }
                            row_name(ui, &name(id), THEME.text_primary);
                        },
                    );
                    if row.clicked() || ticked {
                        clicked = Some(id.clone());
                    }
                }
            });
    });
    ModsAction::LoadIcons(icons).run(app);

    let picker = &mut app.optimizer.picker;
    if let Some(id) = clicked {
        if !picker.picked.remove(&id) {
            picker.picked.insert(id);
        }
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        let (mods, textures) = picker.picked_count();
        let text = tr!(
            "Выбрано модов: {}, текстур: {}",
            "Mods picked: {}, textures: {}",
            "已选模组：{}，纹理：{}",
            mods,
            textures
        );
        // Only what is in the list now: a search picks a whole series of mods at once.
        let all_on = listed.iter().all(|(id, _)| picker.picked.contains(id));
        let all = tr!("Выбрать все", "Pick all", "全选");
        if small_button_if(ui, !all_on, all, ButtonStyle::Secondary).clicked() {
            picker.picked.extend(listed.into_iter().map(|(id, _)| id));
        }
        let none = tr!("Снять выбор", "Clear", "清除选择");
        if small_button_if(ui, mods > 0, none, ButtonStyle::Secondary).clicked() {
            picker.picked.clear();
        }
        // After the buttons: a line of text drawn first would stand above their middle.
        let text = egui::RichText::new(text).color(THEME.text_secondary).size(12.0);
        ui.add(egui::Label::new(text).extend());
        if picker.counting() {
            ui.spinner();
        }
    });
}

fn buttons(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        if app.optimizer.is_running {
            if danger_button_icon(ui, ICON_STOP, t.get(TranslationKey::OptBtnCancel)).clicked() {
                app.cancel_texture_optimization();
            }
            return;
        }
        // Buttons are disabled while a scan/rollback runs in the background.
        let idle = !app.optimizer_busy();
        let picking = app.optimizer.scope == OptimizeScope::SelectedOnly;
        let any = !picking || !app.optimizer.picker.picked.is_empty();
        let ready_shown = picking && app.optimizer.picker.show_ready;
        // Mods compressed already are only made again when that is asked for.
        if !ready_shown || app.optimizer.force {
            let start = t.get(TranslationKey::OptBtnStart);
            if button_if(ui, idle && any, Some(ICON_ROCKET), start, ButtonStyle::Primary).clicked() {
                app.start_texture_optimization();
            }
        }
        let style = ButtonStyle::Secondary;
        if picking {
            // The list has the numbers of a scan; its other half is what can be rolled back.
            let rollback = t.get(TranslationKey::OptBtnRollbackSelected);
            if ready_shown && button_if(ui, idle && any, Some(ICON_UNDO), rollback, style).clicked() {
                app.rollback_picked_textures();
            }
        } else {
            let scan = t.get(TranslationKey::OptBtnScan);
            if button_if(ui, idle, Some(ICON_SEARCH), scan, style).clicked() {
                app.scan_texture_counts();
            }
            let rollback = t.get(TranslationKey::OptBtnRollback);
            if button_if(ui, idle, Some(ICON_UNDO), rollback, style).clicked() {
                app.rollback_textures();
            }
        }
        if !idle {
            ui.spinner();
        }
    });
}

/// How far the run is (or how the last one ended).
fn progress_card(app: &App, ui: &mut Ui) {
    let run = &app.optimizer;
    let progress = if run.total > 0 {
        run.done as f32 / run.total as f32
    } else {
        0.0
    };
    full_card(ui, |ui| {
        ui.horizontal(|ui| {
            let text = tr!(
                "Обработано: {} / {} ({}%)",
                "Processed: {} / {} ({}%)",
                "已处理：{} / {}（{}%）",
                run.done,
                run.total,
                (progress * 100.0) as usize
            );
            ui.label(egui::RichText::new(text).color(THEME.text_primary).strong());
            if run.errors > 0 {
                let text = tr!("Ошибок: {}", "Errors: {}", "错误：{}", run.errors);
                badge(ui, &text, tint(THEME.accent_rose), THEME.accent_rose);
            }
        });
        ui.add_space(4.0);
        ui.add(
            ProgressBar::new(progress)
                .desired_height(8.0)
                .fill(THEME.accent_cyan)
                .animate(run.is_running),
        );
        if !run.current_file.is_empty() {
            ui.add_space(4.0);
            let text = tr!("Файл: {}", "File: {}", "文件：{}", run.current_file);
            let text = egui::RichText::new(text).color(THEME.text_muted).size(12.0);
            ui.add(egui::Label::new(text).truncate());
        }
    });
}

fn about_card(app: &App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::OptDdsTitle));
        wrapped(ui, t.get(TranslationKey::OptDdsDesc), THEME.text_secondary);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    #[test]
    fn the_page_fits_small_windows_and_its_controls_answer() {
        let mut app = App::default();
        app.steam_paths.engine = GameEngine::Waylith;
        let run = &mut app.optimizer;
        (run.is_running, run.done, run.total, run.errors) = (true, 4, 10, 1);
        run.current_file = "Textures/Things/Long/Path/".repeat(8);
        run.wrong_orientation = 3;
        run.threads = 1;
        for (width, text_scale) in [(576.0, 1.0), (576.0, 1.5), (800.0, 1.5), (1600.0, 1.0)] {
            let mut screen = Screen::new(width, 1700.0, text_scale);
            screen.draw(|ui| render_optimizer_view(&mut app, ui));
            assert_eq!(screen.unreadable(), Vec::<String>::new(), "{width} {text_scale}");
            screen.text(app.i18n.get(TranslationKey::OptBtnCancel));
            // Next to a wide control the text would be a thin column: it stands under it then.
            let size = screen.text(app.i18n.get(TranslationKey::OptMaxSizeHint)).size();
            assert!(size.x > size.y * 3.0, "{width} {text_scale} {size:?}");

            let scope = screen.text(app.i18n.get(TranslationKey::OptScopeActive)).center();
            screen.click(scope, |ui| render_optimizer_view(&mut app, ui));
            assert_eq!(app.optimizer.scope, OptimizeScope::ActiveOnly);
            let size = screen.text("1024").center();
            screen.click(size, |ui| render_optimizer_view(&mut app, ui));
            assert_eq!(app.optimizer.max_size, MaxTextureSize::S1024);
            app.optimizer.scope = OptimizeScope::AllInstalled;
            app.optimizer.max_size = MaxTextureSize::NoLimit;
        }
        assert!(app.optimizer.is_running && app.optimizer.wrong_orientation == 3);
    }

    #[test]
    fn mods_are_picked_on_the_tab_itself() {
        let dir = std::env::temp_dir().join(format!("rwmm_picker_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        // Two textures, one, and only one too small to be compressed.
        for (id, sides) in [
            ("pick.two", vec![64, 128]),
            ("Pick.One", vec![64]),
            ("pick.small", vec![16]),
        ] {
            let textures = dir.join(id).join("Textures").join("Things");
            std::fs::create_dir_all(&textures).unwrap();
            for side in sides {
                let file = textures.join(format!("{side}.png"));
                image::RgbaImage::new(side, side).save(file).unwrap();
            }
            app.all_mods.push(crate::models::ModInfo {
                package_id: id.into(),
                name: format!("Name of {id}, {}", "a long one ".repeat(8)),
                dir_path: dir.join(id),
                ..Default::default()
            });
        }
        app.rebuild_mod_index();
        app.selected_mod_id = Some("pick.two".into());
        app.optimizer.scope = OptimizeScope::SelectedOnly;
        let page = render_optimizer_view;
        Screen::new(800.0, 900.0, 1.0).draw(|ui| page(&mut app, ui));
        while app.optimizer.picker.mods.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.poll_texture_picker();
        }
        for (width, height, text_scale) in [
            (576.0, 500.0, 1.0),
            (576.0, 900.0, 1.5),
            (800.0, 600.0, 1.0),
            (2560.0, 1440.0, 1.0),
        ] {
            app.optimizer.picker.picked.clear();
            let mut screen = Screen::new(width, height, text_scale);
            screen.draw(|ui| page(&mut app, ui));
            assert_eq!(screen.unreadable(), Vec::<String>::new(), "{width} {text_scale}");
            assert!(!screen.shows("Name of pick.small"));
            let (two, one) = (screen.text("Name of pick.two"), screen.text("Name of Pick.One"));
            assert!(two.top() < one.top(), "the heavier one first");
            // By the name, then by the box itself.
            screen.click(one.left_center() + Vec2::new(8.0, 0.0), |ui| page(&mut app, ui));
            assert_eq!(app.optimizer.picker.picked_count(), (1, 1), "{width}");
            screen.click(two.left_center() - Vec2::new(48.0, 0.0), |ui| page(&mut app, ui));
            assert_eq!(app.optimizer.picker.picked_count(), (2, 3), "{width}");
        }
        // Not the mod selected on the Mods tab.
        app.optimizer.picker.picked = ["pick.one".to_string()].into();
        assert_eq!(app.optimizer_target_dirs(), [dir.join("Pick.One")]);
        // A search keeps what is picked and "Pick all" adds what it finds.
        app.optimizer.picker.query = "PICK.TWO".into();
        let mut screen = Screen::new(1000.0, 900.0, 1.0);
        screen.draw(|ui| page(&mut app, ui));
        assert!(!screen.shows("Name of Pick.One"));
        let all = screen.text(tr!("Выбрать все", "Pick all", "全选")).center();
        screen.click(all, |ui| page(&mut app, ui));
        assert_eq!(app.optimizer.picker.picked_count(), (2, 3));
        // Nothing is compressed yet, so there is nothing to roll back.
        let ready = screen
            .text(&tr!("Сжаты: {}", "Compressed: {}", "已压缩：{}", 0))
            .center();
        screen.click(ready, |ui| page(&mut app, ui));
        assert!(app.optimizer.picker.picked.is_empty());
        assert!(screen.shows(app.i18n.get(TranslationKey::OptBtnRollbackSelected)));
        assert!(!screen.shows(app.i18n.get(TranslationKey::OptBtnStart)));

        // One of the two is compressed: it goes over to the other list, and back with a rollback.
        let picker = &mut app.optimizer.picker;
        (picker.show_ready, picker.picked) = (false, ["pick.one".to_string()].into());
        picker.query.clear();
        let counts = |app: &mut App, screen: &mut Screen| {
            screen.draw(|ui| render_optimizer_view(app, ui));
            while app.optimizer.picker.counting() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                app.poll_texture_picker();
            }
            let mods = app.optimizer.picker.mods.iter().flatten();
            let mut counts: Vec<_> = mods.map(|m| (m.id.clone(), m.to_convert, m.ready)).collect();
            counts.sort();
            counts
        };
        app.start_texture_optimization();
        while app.optimizer.is_running {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.poll_optimizer_run();
        }
        let two = ("pick.two".to_string(), 2, 0);
        assert_eq!(counts(&mut app, &mut screen), [("pick.one".into(), 0, 1), two.clone()]);
        assert!(app.optimizer.picker.picked.is_empty(), "nothing left to compress in it");
        app.optimizer.picker.show_ready = true;
        app.optimizer.picker.picked = ["pick.one".to_string()].into();
        app.rollback_picked_textures();
        let rx = app.optimizer.rollback_rx.take().unwrap();
        assert_eq!(rx.recv().unwrap().removed, 1);
        app.toggle_optimizer_ignore("pick.two");
        assert_eq!(counts(&mut app, &mut screen), [("pick.one".into(), 1, 0)]);
        app.toggle_optimizer_ignore("pick.two");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
