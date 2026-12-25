//! "Optimization" tab: what to compress and how, the progress, and the game's own cache on 1.7.

use eframe::egui::{self, ProgressBar, Ui, Vec2};

use super::components::*;
use super::icons::*;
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

/// Optimizer DDS stored the wrong way up for this game version (1.6 and 1.7 read DDS
/// differently): flip them or roll them back.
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
        let size = segmented_size(ui, &scopes);
        control_row(ui, t.get(TranslationKey::OptScope), None, size, |ui| {
            segmented(ui, &mut app.optimizer.scope, &scopes);
        });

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
        let start = t.get(TranslationKey::OptBtnStart);
        if button_if(ui, idle, Some(ICON_ROCKET), start, ButtonStyle::Primary).clicked() {
            app.start_texture_optimization();
        }
        let style = ButtonStyle::Secondary;
        let scan = t.get(TranslationKey::OptBtnScan);
        if button_if(ui, idle, Some(ICON_SEARCH), scan, style).clicked() {
            app.scan_texture_counts();
        }
        // With "Selected mod" chosen, rollback undoes only that mod (O1).
        if app.optimizer.scope == OptimizeScope::SelectedOnly {
            let rollback = t.get(TranslationKey::OptBtnRollbackSelected);
            if button_if(ui, idle, Some(ICON_UNDO), rollback, style)
                .on_hover_text(t.get(TranslationKey::OptBtnRollbackSelectedHint))
                .clicked()
            {
                app.rollback_selected_mod_textures();
            }
        } else {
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
            for text in [TranslationKey::OptScope, TranslationKey::OptMaxSizeHint] {
                let size = screen.text(app.i18n.get(text)).size();
                assert!(size.x > size.y * 3.0, "{width} {text_scale} {size:?}");
            }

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
}
