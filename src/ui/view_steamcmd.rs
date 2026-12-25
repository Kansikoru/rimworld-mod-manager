//! SteamCMD window: what SteamCMD is doing (it runs hidden), in the manager's own look —
//! the step, a progress bar, each mod with its state, and SteamCMD's own output folded away.

use eframe::egui::{self, CornerRadius, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{row_name, wide_row};
use super::theme::THEME;
use crate::app::App;
use crate::i18n::{fmt, I18n, TranslationKey};
use crate::steamcmd::{ItemState, JobItem, Phase};

/// A mod of the download: its name, and how far it is.
fn item_row(ui: &mut Ui, t: I18n, item: &JobItem) {
    let (state, color) = match &item.state {
        ItemState::Waiting => (TranslationKey::SteamCmdStateWaiting, THEME.text_muted),
        ItemState::Downloading => (TranslationKey::SteamCmdStateDownloading, THEME.accent_cyan),
        ItemState::Downloaded => (TranslationKey::SteamCmdStateDownloaded, THEME.accent_cyan),
        ItemState::Failed(_) => (TranslationKey::SteamCmdStateFailed, THEME.accent_rose),
        ItemState::Linked => (TranslationKey::SteamCmdStateLinked, THEME.accent_emerald),
        ItemState::OwnCopy => (TranslationKey::SteamCmdStateOwnCopy, THEME.accent_amber),
    };
    let mut state = t.get(state).to_string();
    if let ItemState::Failed(reason) = &item.state {
        if !reason.is_empty() {
            state = format!("{state}: {reason}");
        }
    }
    let name = if item.title.is_empty() {
        format!("Workshop {}", item.id)
    } else {
        item.title.clone()
    };
    let end = |ui: &mut Ui| {
        if icon_button(ui, ICON_STEAM, Vec2::splat(14.0), THEME.text_muted)
            .on_hover_text(t.get(TranslationKey::SetsOpenWorkshop))
            .clicked()
        {
            open_in_workshop_tab(ui.ctx(), &item.id);
        }
        tag(ui, &state, color);
        if item.state == ItemState::Downloading {
            ui.spinner();
        }
    };
    let start = |ui: &mut Ui| row_name(ui, &name, THEME.text_primary);
    wide_row(ui, false, egui::Sense::hover(), end, start).on_hover_text(&item.id);
}

pub fn render_steamcmd_window(app: &mut App, ctx: &egui::Context) {
    if !app.steamcmd.window {
        return;
    }
    let console = app.steamcmd.console;
    if app.steamcmd.job.is_none() && !console {
        app.steamcmd.window = false;
        return;
    }
    let t = app.i18n;
    let running = app.steamcmd_busy();
    // The console's text is edited apart from `app` (the job is borrowed while drawing).
    let mut input = std::mem::take(&mut app.steamcmd.console_input);
    let empty = crate::steamcmd::Job::new(&[]);
    let has_job = app.steamcmd.job.is_some();
    let job = app.steamcmd.job.as_ref().unwrap_or(&empty);
    let (mut stop, mut retry, mut run_console) = (false, Vec::new(), false);

    let title = t.get(TranslationKey::SteamCmdTitle);
    let open = super::windows::dialog(ctx, "steamcmd", title, 600.0, |ui, room| {
        // The console: own commands, run after an anonymous login.
        if console {
            ui.label(
                egui::RichText::new(t.get(TranslationKey::SteamCmdConsole))
                    .color(THEME.accent_cyan)
                    .strong(),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(t.get(TranslationKey::SteamCmdConsoleHint))
                        .color(THEME.text_muted)
                        .size(12.0),
                )
                .wrap(),
            );
            ui.add_space(6.0);
            egui::Frame {
                inner_margin: egui::Margin::same(6),
                corner_radius: CornerRadius::same(6),
                fill: THEME.bg_dark,
                stroke: egui::Stroke::new(1.0_f32, THEME.border_subtle),
                ..Default::default()
            }
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut input)
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text("workshop_download_item 294100 818773962"),
                );
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(!running && !input.trim().is_empty(), |ui| {
                        primary_button_icon(ui, ICON_PLAY, t.get(TranslationKey::SteamCmdConsoleRun))
                    })
                    .inner
                    .clicked()
                {
                    run_console = true;
                }
            });
            ui.add_space(8.0);
        }

        // The step and the progress bar
        if has_job {
            let (phase_text, phase_color) = match &job.phase {
                Phase::Starting => (
                    t.get(TranslationKey::SteamCmdPhaseStarting).to_string(),
                    THEME.accent_cyan,
                ),
                Phase::Installing => (
                    t.get(TranslationKey::SteamCmdPhaseInstalling).to_string(),
                    THEME.accent_cyan,
                ),
                Phase::Updating => (
                    t.get(TranslationKey::SteamCmdPhaseUpdating).to_string(),
                    THEME.accent_cyan,
                ),
                Phase::Downloading => (
                    t.get(TranslationKey::SteamCmdPhaseDownloading).to_string(),
                    THEME.accent_cyan,
                ),
                Phase::Linking => (
                    t.get(TranslationKey::SteamCmdPhaseLinking).to_string(),
                    THEME.accent_cyan,
                ),
                Phase::Console => (
                    t.get(TranslationKey::SteamCmdPhaseConsole).to_string(),
                    THEME.accent_cyan,
                ),
                Phase::Done => (
                    t.get(TranslationKey::SteamCmdPhaseDone).to_string(),
                    THEME.accent_emerald,
                ),
                Phase::Stopped => (t.get(TranslationKey::SteamCmdStopped).to_string(), THEME.accent_amber),
                Phase::Failed(e) => (fmt(t.get(TranslationKey::SteamCmdFailed), &[e]), THEME.accent_rose),
            };
            ui.horizontal(|ui| {
                if running {
                    ui.spinner();
                }
                ui.add(egui::Label::new(egui::RichText::new(phase_text).color(phase_color).strong()).wrap());
            });
            ui.add_space(6.0);
            let done = job
                .items
                .iter()
                .filter(|i| !matches!(i.state, ItemState::Waiting | ItemState::Downloading))
                .count();
            let mut bar = egui::ProgressBar::new(job.progress())
                .fill(if job.failed_items() > 0 && !running {
                    THEME.accent_amber
                } else {
                    THEME.accent_purple
                })
                .desired_height(8.0)
                .corner_radius(CornerRadius::same(4));
            if !job.items.is_empty() {
                bar = bar.text(
                    egui::RichText::new(fmt(
                        t.get(TranslationKey::SteamCmdCount),
                        &[&done.to_string(), &job.items.len().to_string()],
                    ))
                    .size(11.0),
                );
            } else if running {
                bar = bar.animate(true);
            }
            ui.add(bar);
            ui.add_space(8.0);
        }

        // Each mod
        if !job.items.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("steamcmd_items")
                .max_height((room * 0.45).max(120.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for item in &job.items {
                        item_row(ui, t, item);
                    }
                });
        }

        // Another try would bring the newest version in place of the older one asked for.
        let older = job.done_text.is_some();
        let failed: Vec<String> = job
            .items
            .iter()
            .filter(|i| matches!(i.state, ItemState::Failed(_)) && !older)
            .map(|i| i.id.clone())
            .collect();
        if !running && !failed.is_empty() {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(t.get(TranslationKey::SteamCmdFailedHint))
                        .color(THEME.text_muted)
                        .size(12.0),
                )
                .wrap(),
            );
        }

        // SteamCMD's own output, folded away
        if !job.log.is_empty() {
            ui.add_space(6.0);
            let log = |ui: &mut Ui| {
                egui::ScrollArea::vertical()
                    .id_salt("steamcmd_log_scroll")
                    .max_height((room * 0.3).max(120.0))
                    .auto_shrink([false, true])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &job.log {
                            let line = egui::RichText::new(line).color(THEME.text_muted).size(11.0);
                            ui.add(egui::Label::new(line.monospace()).wrap());
                        }
                    });
            };
            let title = t.get(TranslationKey::SteamCmdLog);
            fold(ui, ("steamcmd_log", console), title, console, |ui| sunken(ui, log));
        }

        let again = fmt(t.get(TranslationKey::SteamCmdRetry), &[&failed.len().to_string()]);
        if running || !failed.is_empty() {
            ui.add_space(8.0);
        }
        if running {
            stop |= secondary_button_icon(ui, ICON_STOP, t.get(TranslationKey::SteamCmdStop)).clicked();
        } else if !failed.is_empty() && primary_button_icon(ui, ICON_REFRESH, &again).clicked() {
            retry = failed;
        }
    });

    app.steamcmd.console_input = input;
    if run_console {
        app.run_steamcmd_console();
    }
    if stop {
        app.stop_steamcmd();
    }
    if !retry.is_empty() {
        app.start_steamcmd_job(retry);
    }
    // Closing only hides the window: a download keeps going (Settings can show it again).
    if !open {
        app.steamcmd.window = false;
    }
}
