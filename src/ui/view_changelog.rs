//! "What changed" window: a Workshop mod's change notes, the ones newer than the
//! installed copy marked as new.

use eframe::egui::{self, Ui};

use super::components::*;
use super::theme::THEME;
use crate::app::{App, ChangelogWindow};
use crate::changelog::ChangeNote;
use crate::i18n::{fmt, I18n, TranslationKey};

pub fn render_changelog_window(app: &mut App, ctx: &egui::Context) {
    let Some(window) = app.changelog.as_ref().filter(|window| !window.in_list) else {
        return;
    };
    let t = app.i18n;
    let title = t.get(TranslationKey::ChangelogTitle);
    let open = super::windows::dialog(ctx, "changelog", title, 560.0, |ui, _| {
        ui.add(
            egui::Label::new(
                egui::RichText::new(&window.title)
                    .color(THEME.accent_cyan)
                    .strong()
                    .size(16.0),
            )
            .wrap(),
        );
        if let Some(installed) = window.installed {
            ui.label(
                egui::RichText::new(fmt(
                    t.get(TranslationKey::ChangelogInstalled),
                    &[&local_date_time(installed)],
                ))
                .color(THEME.text_muted)
                .size(12.0),
            );
        }
        ui.add_space(6.0);
        if let Some(notes) = loaded_notes(ui, t, window) {
            for note in notes {
                card_container(ui, |ui| {
                    ui.set_width(ui.available_width());
                    note_text(ui, t, window, note);
                });
                ui.add_space(4.0);
            }
            hint(ui, t.get(TranslationKey::ChangelogLatestOnly));
        }
        ui.add_space(6.0);
        if secondary_button(ui, t.get(TranslationKey::WsOpenInBrowser)).clicked() {
            open_external(crate::changelog::page_url(&window.workshop_id));
        }
    });
    if !open {
        app.changelog = None;
    }
}

/// The notes once they are there; until then, or without any, the reason instead.
pub(super) fn loaded_notes<'a>(ui: &mut Ui, t: I18n, window: &'a ChangelogWindow) -> Option<&'a [ChangeNote]> {
    match &window.notes {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(egui::RichText::new(t.get(TranslationKey::ChangelogLoading)).color(THEME.text_muted));
            });
        }
        Some(Err(e)) => text(ui, &fmt(t.get(TranslationKey::ChangelogError), &[e]), THEME.accent_rose),
        Some(Ok(notes)) if notes.is_empty() => text(ui, t.get(TranslationKey::ChangelogEmpty), THEME.text_muted),
        Some(Ok(notes)) => return Some(notes),
    }
    None
}

/// One update: its date and what the author wrote about it.
pub(super) fn note_text(ui: &mut Ui, t: I18n, window: &ChangelogWindow, note: &ChangeNote) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let date = egui::RichText::new(local_date_time(note.time)).color(THEME.text_primary);
        ui.label(date.strong());
        if window.installed.is_some_and(|at| note.time > at) {
            tag(ui, t.get(TranslationKey::ChangelogNew), THEME.accent_info)
                .on_hover_text(t.get(TranslationKey::ChangelogNewHint));
        }
    });
    if note.text.is_empty() {
        text(ui, t.get(TranslationKey::ChangelogNoText), THEME.text_muted);
    } else {
        text(ui, &note.text, THEME.text_secondary);
    }
}

fn text(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(color).size(13.0)).wrap());
}
