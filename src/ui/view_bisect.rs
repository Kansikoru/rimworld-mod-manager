//! "Find the broken mod" window (F8): setup (which mods are never turned off), then one
//! step per game launch, then the result.

use eframe::egui::{self, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{mod_icon, row_name, wide_row, wide_row_height, Icons, ModsAction};
use super::theme::THEME;
use crate::app::App;
use crate::bisect::{Bisect, Outcome, TestKind};
use crate::i18n::{fmt, TranslationKey};

pub fn render_bisect_window(app: &mut App, ctx: &egui::Context) {
    if !app.bisect.open {
        return;
    }
    let t = app.i18n;
    let title = t.get(TranslationKey::BisectTitle);
    let open = super::windows::dialog(ctx, "bisect", title, 580.0, |ui, room| {
        if app.bisect.session.is_some() {
            render_search(app, ui);
        } else {
            render_setup(app, ui, room);
        }
        if let Some(note) = app.bisect.note.clone() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(egui::RichText::new(note).color(THEME.accent_rose)).wrap());
        }
    });
    if !open {
        // The search itself is kept: it can be continued from the header or the analyzer.
        app.close_bisect_window();
    }
}

fn render_setup(app: &mut App, ui: &mut Ui, room: f32) {
    let t = app.i18n;
    ui.add(
        egui::Label::new(egui::RichText::new(t.get(TranslationKey::BisectIntro)).color(THEME.text_secondary)).wrap(),
    );
    ui.add_space(10.0);

    let mut keep = app.bisect.keep.clone().unwrap_or_default();
    let order = app.saved_active_mods.clone();
    ui.label(
        egui::RichText::new(fmt(t.get(TranslationKey::BisectKeepTitle), &[&keep.len().to_string()]))
            .color(THEME.accent_cyan)
            .strong(),
    );
    hint(ui, t.get(TranslationKey::BisectKeepHint));
    ui.add_space(4.0);
    let field_w = ui.available_width();
    search_input_width(ui, &mut app.bisect.filter, t.get(TranslationKey::BisectFilter), field_w);
    ui.add_space(4.0);
    let query = app.bisect.filter.trim().to_lowercase();
    let found = |id: &&String| {
        let name = || app.mod_display_name(id).to_lowercase();
        query.is_empty() || id.contains(&query) || name().contains(&query)
    };
    let listed: Vec<&String> = order.iter().filter(found).collect();
    let mut icons = Icons::new();
    sunken(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical()
            .id_salt("bisect_keep_scroll")
            .max_height((room * 0.45).max(100.0))
            .auto_shrink([false, true])
            .show_rows(ui, wide_row_height(ui), listed.len(), |ui, rows| {
                for id in &listed[rows] {
                    let on = keep.contains(*id);
                    let mut ticked = false;
                    let row = wide_row(
                        ui,
                        on,
                        egui::Sense::click(),
                        |_| {},
                        |ui| {
                            ticked = ui.checkbox(&mut on.clone(), "").changed();
                            if let Some(m) = app.find_mod(id) {
                                mod_icon(app, ui, m, &mut icons);
                            }
                            row_name(ui, &app.mod_display_name(id), THEME.text_primary);
                        },
                    );
                    if (row.clicked() || ticked) && !keep.remove(*id) {
                        keep.insert(id.to_string());
                    }
                }
            });
    });
    ModsAction::LoadIcons(icons).run(app);

    // What the search will look like with these ticks.
    let keep_list: Vec<String> = keep.iter().cloned().collect();
    let preview = Bisect::new(&order, &keep_list, &app.bisect_requirements(&order));
    let suspects = preview.suspects_left();
    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(fmt(
            t.get(TranslationKey::BisectEstimate),
            &[&suspects.to_string(), &preview.launches_left().to_string()],
        ))
        .color(THEME.text_primary),
    );
    if app.has_unsaved_changes() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(t.get(TranslationKey::BisectUnsaved))
                    .color(THEME.accent_amber)
                    .size(12.0),
            )
            .wrap(),
        );
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let can_start = suspects > 0 && !app.has_unsaved_changes();
        if ui
            .add_enabled_ui(can_start, |ui| {
                primary_button_icon(ui, ICON_SEARCH, t.get(TranslationKey::BisectStart))
            })
            .inner
            .clicked()
        {
            app.bisect.keep = Some(keep.clone());
            app.start_bisect();
        }
        if secondary_button(ui, t.get(TranslationKey::BtnCancel)).clicked() {
            app.close_bisect_window();
        }
    });
    if app.bisect.session.is_none() && app.bisect.open {
        app.bisect.keep = Some(keep);
    }
}

fn render_search(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let Some(search) = app.bisect.session.clone() else {
        return;
    };
    if let Some(outcome) = search.outcome().cloned() {
        render_result(app, ui, &search, &outcome);
        return;
    }
    let Some(test) = search.stage.test.clone() else { return };

    ui.label(
        egui::RichText::new(fmt(
            t.get(TranslationKey::BisectProgress),
            &[
                &(search.stage.answers + 1).to_string(),
                &search.suspects_left().to_string(),
                &search.launches_left().to_string(),
            ],
        ))
        .color(THEME.accent_cyan)
        .strong(),
    );
    if search.searching_group() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(t.get(TranslationKey::BisectGroupNote))
                    .color(THEME.accent_amber)
                    .size(12.0),
            )
            .wrap(),
        );
    }
    ui.add_space(6.0);

    let enabled = search.enabled();
    let what = if test.kind == TestKind::BaseOnly {
        fmt(t.get(TranslationKey::BisectBaseTest), &[&enabled.len().to_string()])
    } else {
        fmt(
            t.get(TranslationKey::BisectTestOn),
            &[&test.part.len().to_string(), &enabled.len().to_string()],
        )
    };
    ui.add(egui::Label::new(egui::RichText::new(what).color(THEME.text_primary)).wrap());
    if !test.part.is_empty() {
        ui.add_space(4.0);
        let title = t.get(TranslationKey::BisectShowMods);
        fold(ui, ("bisect_tested", search.stage.answers), title, false, |ui| {
            sunken(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("bisect_tested_scroll")
                    .max_height(160.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for id in &test.part {
                            ui.label(
                                egui::RichText::new(app.mod_display_name(id))
                                    .size(12.0)
                                    .color(THEME.text_secondary),
                            );
                        }
                    });
            });
        });
    }
    ui.add_space(8.0);

    // 1. Write the list (and start the game)
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        if primary_button_icon(ui, ICON_PLAY, t.get(TranslationKey::BisectApplyLaunch)).clicked() {
            app.bisect_apply(true);
        }
        if secondary_button(ui, t.get(TranslationKey::BisectApplyOnly))
            .on_hover_text(t.get(TranslationKey::BisectApplyOnlyHint))
            .clicked()
        {
            app.bisect_apply(false);
        }
    });
    let applied = app.bisect.session.as_ref().is_some_and(|s| s.applied);
    if applied {
        ui.label(
            egui::RichText::new(t.get(TranslationKey::BisectApplied))
                .color(THEME.accent_emerald)
                .size(12.0),
        );
    }
    if app.bisect_watching_game() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.add(
                egui::Label::new(
                    egui::RichText::new(t.get(TranslationKey::BisectWaitingGame))
                        .color(THEME.accent_cyan)
                        .size(12.0),
                )
                .wrap(),
            );
        });
    }
    ui.add_space(10.0);

    // 2. The answer
    ui.label(
        egui::RichText::new(t.get(TranslationKey::BisectQuestion))
            .color(THEME.text_primary)
            .strong(),
    );
    hint(ui, t.get(TranslationKey::BisectHintCrash));
    ui.add_space(4.0);
    ui.add_enabled_ui(applied, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if danger_button(ui, t.get(TranslationKey::BisectYes)).clicked() {
                app.bisect_answer(true);
            }
            if success_button(ui, t.get(TranslationKey::BisectNo)).clicked() {
                app.bisect_answer(false);
            }
        });
    });
    if !applied {
        hint(ui, t.get(TranslationKey::BisectApplyFirst));
    }
    ui.add_space(10.0);
    ui.separator();
    footer(app, ui, &search);
}

fn footer(app: &mut App, ui: &mut Ui, search: &Bisect) {
    let t = app.i18n;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if ui
            .add_enabled_ui(!search.history.is_empty(), |ui| {
                secondary_button_icon(ui, ICON_UNDO, t.get(TranslationKey::BisectStepBack))
            })
            .inner
            .clicked()
        {
            app.bisect_step_back();
        }
        if secondary_button(ui, t.get(TranslationKey::BisectAbort))
            .on_hover_text(t.get(TranslationKey::BisectAbortHint))
            .clicked()
        {
            app.bisect_finish(false);
        }
    });
}

fn render_result(app: &mut App, ui: &mut Ui, search: &Bisect, outcome: &Outcome) {
    let t = app.i18n;
    match outcome {
        Outcome::InBase => {
            ui.label(
                egui::RichText::new(t.get(TranslationKey::BisectInBaseTitle))
                    .color(THEME.accent_amber)
                    .size(16.0)
                    .strong(),
            );
            ui.add(
                egui::Label::new(egui::RichText::new(t.get(TranslationKey::BisectInBase)).color(THEME.text_secondary))
                    .wrap(),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if primary_button(ui, t.get(TranslationKey::BisectRestoreBtn)).clicked() {
                    app.bisect_finish(false);
                }
                if ui
                    .add_enabled_ui(!search.history.is_empty(), |ui| {
                        secondary_button_icon(ui, ICON_UNDO, t.get(TranslationKey::BisectStepBack))
                    })
                    .inner
                    .clicked()
                {
                    app.bisect_step_back();
                }
            });
        }
        Outcome::Found(found) => {
            let title = match found.len() {
                1 => t.get(TranslationKey::BisectFoundOne),
                2 => t.get(TranslationKey::BisectFoundPair),
                _ => t.get(TranslationKey::BisectFoundGroup),
            };
            ui.label(egui::RichText::new(title).color(THEME.accent_rose).size(16.0).strong());
            ui.add_space(4.0);
            for id in found {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(app.mod_display_name(id))
                            .color(THEME.text_primary)
                            .size(16.0)
                            .strong(),
                    );
                    ui.label(egui::RichText::new(id).color(THEME.text_muted).size(11.0));
                    if let Some(steam_id) = app.find_mod(id).and_then(crate::app::workshop_id_of) {
                        if icon_button(ui, ICON_STEAM, Vec2::splat(14.0), THEME.text_muted)
                            .on_hover_text(t.get(TranslationKey::SetsOpenWorkshop))
                            .clicked()
                        {
                            open_in_workshop_tab(ui.ctx(), &steam_id);
                        }
                    }
                });
            }
            ui.add_space(4.0);
            hint(
                ui,
                &fmt(
                    t.get(TranslationKey::BisectLaunches),
                    &[&search.stage.answers.to_string()],
                ),
            );
            let dependents = search.dependents_of(found);
            if !dependents.is_empty() {
                ui.add_space(6.0);
                let names: Vec<String> = dependents.iter().map(|id| app.mod_display_name(id)).collect();
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(fmt(t.get(TranslationKey::BisectDependents), &[&names.join(", ")]))
                            .color(THEME.accent_amber)
                            .size(12.0),
                    )
                    .wrap(),
                );
            }
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if primary_button(ui, t.get(TranslationKey::BisectTurnOffBtn)).clicked() {
                    app.bisect_finish(true);
                }
                if secondary_button(ui, t.get(TranslationKey::BisectRestoreBtn)).clicked() {
                    app.bisect_finish(false);
                }
                if secondary_button_icon(ui, ICON_UNDO, t.get(TranslationKey::BisectStepBack)).clicked() {
                    app.bisect_step_back();
                }
            });
        }
    }
}

/// The card on the Log Analyzer tab that opens the search.
pub fn render_bisect_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::BisectCardTitle));
        hint(ui, t.get(TranslationKey::BisectCardText));
        ui.add_space(8.0);
        let label = if app.bisect.session.is_some() {
            TranslationKey::BisectCardContinue
        } else {
            TranslationKey::BisectCardBtn
        };
        if primary_button_icon(ui, ICON_SEARCH, t.get(label)).clicked() {
            app.open_bisect();
        }
    });
}
