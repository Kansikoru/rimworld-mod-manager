//! "What changed" window: a Workshop mod's change notes, the ones newer than the
//! installed copy marked as new.

use eframe::egui::{self, Ui};

use super::components::*;
use super::theme::THEME;
use super::view_updated::{version_of_note, which_come_back};
use crate::app::{App, ChangelogWindow};
use crate::changelog::ChangeNote;
use crate::i18n::{fmt, tr, I18n, TranslationKey};

pub fn render_changelog_window(app: &mut App, ctx: &egui::Context) {
    let Some(window) = app.changelog.as_ref().filter(|window| !window.in_list) else {
        return;
    };
    let t = app.i18n;
    let title = t.get(TranslationKey::ChangelogTitle);
    // The versions that were on this computer: each can be brought back.
    let m = app
        .all_mods
        .iter()
        .find(|m| crate::app::changelog_id_of(m).as_deref() == Some(&window.workshop_id));
    let older = m.map(|m| app.updated.older_versions(m)).unwrap_or_default();
    let can = !app.steamcmd_busy();
    let restore =
        |ui: &mut Ui| small_button_if(ui, can, tr!("Вернуть", "Restore", "恢复"), ButtonStyle::Secondary).clicked();
    let mut picked = None;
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
        if m.is_some() {
            which_come_back(ui, &older);
        }
        ui.add_space(6.0);
        let notes = loaded_notes(ui, t, window);
        let mut left = older.clone();
        if let Some(notes) = notes {
            let mut newer = None;
            for note in notes {
                let version = version_of_note(&older, note.time, newer);
                newer = Some(note.time);
                card_container(ui, |ui| {
                    ui.set_width(ui.available_width());
                    note_text(ui, t, window, note);
                    if let Some(version) = version {
                        left.retain(|v| *v != version);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if restore(ui) {
                                picked = Some(version.clone());
                            }
                            // The question before the restore names it by this date.
                            text(ui, &yours_since(version), THEME.text_muted);
                        });
                    }
                });
                ui.add_space(4.0);
            }
        }
        // Older than the notes on the page, or the page didn't load.
        for version in left {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                text(ui, &yours_since(version), THEME.text_secondary);
                if restore(ui) {
                    picked = Some(version.clone());
                }
            });
        }
        if notes.is_some() {
            hint(ui, t.get(TranslationKey::ChangelogLatestOnly));
        }
        ui.add_space(6.0);
        if secondary_button(ui, t.get(TranslationKey::WsOpenInBrowser)).clicked() {
            open_external(crate::changelog::page_url(&window.workshop_id));
        }
    });
    let picked = picked.zip(m.map(|m| m.package_id.clone()));
    if !open || picked.is_some() {
        app.changelog = None;
    }
    if let Some((version, id)) = picked {
        app.ask_restore_version(&id, version);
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

fn yours_since(version: &crate::mod_versions::Version) -> String {
    let date = local_date_time(version.since);
    tr!("Стояла у вас с {}", "Yours since {}", "自 {} 起使用", date)
}

fn text(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(color).size(13.0)).wrap());
}
