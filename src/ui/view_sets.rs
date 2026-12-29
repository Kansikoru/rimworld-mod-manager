//! "Modpacks" tab: mod sets as a list on the left, the selected one's details, actions and
//! mods on the right. The sets are the game's own ModLists files.

use eframe::egui::{self, Color32, CornerRadius, Sense, Stroke, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::*;
use super::theme::{tint, THEME};
use crate::app::{App, AppTab, CompareWith, ModListDialog};
use crate::i18n::{fmt, tr, TranslationKey};
use crate::modlists::ModList;

/// What the user clicked; applied after drawing.
enum SetAction {
    Select(String),
    Apply {
        name: String,
        launch: bool,
    },
    OpenInMods(String),
    SaveHere(String),
    Duplicate(String),
    Dialog(ModListDialog),
    DeleteWithMods(String),
    OpenFolder,
    Import(std::path::PathBuf),
    Export {
        name: String,
        target: std::path::PathBuf,
    },
    /// The window that puts the modpack into a Steam collection.
    ToCollection(String),
    Copied(String),
    SetPicture(String, std::path::PathBuf),
    RemovePicture(String),
    ToggleTag(String, String),
    /// Mod settings kept with the modpack: take a copy, put it back, forget it.
    SaveSettings(String),
    RestoreSettings(String),
    ForgetSettings(String),
    /// Open the "Compare" window.
    Compare(String, CompareWith),
    /// A new set with the mods of both, in load order.
    Merge(String, String),
}

/// A tag as shown: built-in ones translated, own ones as typed.
fn tag_label(t: crate::i18n::I18n, tag: &str) -> String {
    let key = match tag.to_lowercase().as_str() {
        "stable" => TranslationKey::SetsTagStable,
        "test" => TranslationKey::SetsTagTest,
        "performance" => TranslationKey::SetsTagPerformance,
        "roleplay" => TranslationKey::SetsTagRoleplay,
        _ => return tag.to_string(),
    };
    t.get(key).to_string()
}

pub fn render_sets_view(app: &mut App, ui: &mut Ui) {
    app.load_modlist_pictures(ui.ctx());

    // Something is always open on the right: the loaded set, else the first one.
    if app.modpacks.selected.is_none() {
        app.modpacks.selected = app
            .modpacks
            .current
            .clone()
            .or_else(|| app.modpacks.lists.first().map(|l| l.name.clone()));
    }

    let mut actions: Vec<SetAction> = Vec::new();

    let mut mods_actions: Vec<ModsAction> = Vec::new();

    // Like Settings: the modpacks as a list on the left, the chosen one on the right.
    let list_w = list_width(ui, app.i18n.get(TranslationKey::SetsTitle), 2);
    side_panel("sets_list", list_w, 12).show(ui, |ui| render_list_panel(app, ui, &mut actions));
    {
        let app: &App = app;
        let mods = selected_list(app).map(|list| PackMods {
            of: &list.name,
            title: tr!("Моды сборки", "Modpack mods", "列表中的模组"),
            lines: list
                .mods()
                .enumerate()
                .map(|(i, listed)| ModLine {
                    listed,
                    number: Some(i + 1),
                    note: None,
                })
                .collect(),
            missing: app.missing_mods(list.mods()),
        });
        page(
            app,
            ui,
            "sets",
            mods.as_ref(),
            &mut mods_actions,
            |ui, mods_actions, with_mods| {
                if app.modpacks.lists.is_empty() {
                    render_empty(app, ui, &mut actions);
                } else {
                    render_details(app, ui, &mut actions, mods.as_ref(), mods_actions, with_mods);
                }
            },
        );
    }
    apply_actions(app, actions);
    for action in mods_actions {
        action.run(app);
    }
}

/// Runs what the user clicked (after drawing, when `app` is free to change).
fn apply_actions(app: &mut App, actions: Vec<SetAction>) {
    let t = app.i18n;
    for action in actions {
        match action {
            SetAction::Select(name) => app.modpacks.selected = Some(name),
            SetAction::Apply { name, launch } => app.apply_modlist(&name, launch),
            SetAction::OpenInMods(name) => {
                app.load_modlist(&name);
                app.current_tab = AppTab::Mods;
            }
            SetAction::SaveHere(name) => app.overwrite_modlist(&name),
            SetAction::Duplicate(name) => app.duplicate_modlist(&name),
            SetAction::Dialog(dialog) => app.modpacks.dialog = Some(dialog),
            SetAction::DeleteWithMods(name) => app.request_pack_delete(crate::app::pack_delete::Pack::Modpack(name)),
            SetAction::Import(file) => app.import_modlist(&file),
            SetAction::Export { name, target } => app.export_modlist(&name, &target),
            SetAction::Copied(name) => app.status_message = fmt(t.get(TranslationKey::SetsCopied), &[&name]),
            SetAction::SetPicture(name, file) => app.set_modlist_picture(&name, &file),
            SetAction::RemovePicture(name) => app.remove_modlist_picture(&name),
            SetAction::ToggleTag(name, tag) => app.toggle_modlist_tag(&name, &tag),
            SetAction::SaveSettings(name) => app.save_modlist_settings(&name),
            SetAction::RestoreSettings(name) => app.restore_modlist_settings(&name),
            SetAction::ForgetSettings(name) => app.forget_modlist_settings(&name),
            SetAction::Compare(name, with) => app.open_set_compare(&name, with),
            SetAction::Merge(first, second) => app.merge_modlists(&first, &second),
            SetAction::ToCollection(name) => app.open_collection_export(&name),
            SetAction::OpenFolder => {
                if let Some(dir) = app.modlists_folder() {
                    let _ = std::fs::create_dir_all(&dir);
                    open_external(dir);
                }
            }
        }
    }
}

/// The picture of a set in `rect`: the user's own, or the generated placeholder with the
/// modpack icon on top. Before the textures are made, a plain tinted square.
fn paint_set_picture(app: &App, ui: &Ui, name: &str, rect: egui::Rect, radius: u8) {
    let Some((tex, custom)) = app.modpacks.pictures.get(name) else {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius), tint(THEME.accent_cyan));
        return;
    };
    egui::Image::from_texture(tex)
        .corner_radius(CornerRadius::same(radius))
        .paint_at(ui, rect);
    if !custom {
        let ([r, g, b], _) = crate::modlist_images::placeholder_colors(name);
        let icon = egui::Rect::from_center_size(rect.center(), rect.size() * 0.46);
        egui::Image::new(ICON_MODS)
            .tint(Color32::from_rgb(r, g, b))
            .paint_at(ui, icon);
    }
}

/// The left list: title with Import / Collection icons, "New from current", search, tag
/// filter, then one row per modpack.
fn render_list_panel(app: &mut App, ui: &mut Ui, actions: &mut Vec<SetAction>) {
    let t = app.i18n;
    list_title(ui, t.get(TranslationKey::SetsTitle), |ui| {
        let busy = app.collection_busy();
        if ui
            .add_enabled_ui(!busy, |ui| boxed_icon_button(ui, ICON_STEAM))
            .inner
            .on_hover_text(format!(
                "{}\n{}",
                t.get(TranslationKey::SetsBtnCollection),
                t.get(TranslationKey::SetsCollectionHint)
            ))
            .clicked()
        {
            actions.push(SetAction::Dialog(ModListDialog::Collection {
                url: String::new(),
                error: None,
            }));
        }
        if boxed_icon_button(ui, ICON_FOLDER)
            .on_hover_text(format!(
                "{}\n{}",
                t.get(TranslationKey::SetsBtnImport),
                t.get(TranslationKey::SetsImportHint)
            ))
            .clicked()
        {
            if let Some(file) = rfd::FileDialog::new()
                .add_filter(t.get(TranslationKey::SetsImportFilter), &["rml", "xml", "zip"])
                .pick_file()
            {
                actions.push(SetAction::Import(file));
            }
        }
        if busy {
            ui.spinner();
        }
    });
    if secondary_button_icon(ui, ICON_PLUS, t.get(TranslationKey::SetsNewFromCurrent)).clicked() {
        actions.push(new_set_dialog(app));
    }
    ui.add_space(10.0);
    let width = ui.available_width();
    search_input_width(ui, &mut app.modpacks.search, t.get(TranslationKey::SetsSearch), width);
    ui.add_space(8.0);

    // Tags in use: clicking one shows only the sets with it (several: any of them).
    let used = crate::modlist_tags::in_use(&app.modpacks.tags, app.modpacks.lists.iter().map(|l| l.name.as_str()));
    app.modpacks
        .tag_filter
        .retain(|f| used.iter().any(|(tag, _)| tag.to_lowercase() == *f));
    if !used.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            if chip(
                ui,
                None,
                t.get(TranslationKey::CategoriesAll),
                app.modpacks.lists.len(),
                app.modpacks.tag_filter.is_empty(),
            )
            .clicked()
            {
                app.modpacks.tag_filter.clear();
            }
            for (tag, n) in &used {
                let key = tag.to_lowercase();
                let on = app.modpacks.tag_filter.contains(&key);
                if chip(ui, None, &tag_label(t, tag), *n, on).clicked() {
                    if on {
                        app.modpacks.tag_filter.remove(&key);
                    } else {
                        app.modpacks.tag_filter.insert(key);
                    }
                }
            }
        });
        ui.add_space(8.0);
    }

    let app: &App = app;
    if app.modpacks.lists.is_empty() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(t.get(TranslationKey::SetsNoneYet))
                    .color(THEME.text_muted)
                    .size(12.0),
            )
            .wrap(),
        );
        return;
    }
    let query = app.modpacks.search.trim().to_lowercase();
    let shown: Vec<&ModList> = app
        .modpacks
        .lists
        .iter()
        .filter(|l| query.is_empty() || l.name.to_lowercase().contains(&query))
        .filter(|l| {
            let filter = &app.modpacks.tag_filter;
            let has = |tag: &String| crate::modlist_tags::has(&app.modpacks.tags, &l.name, tag);
            filter.is_empty() || filter.iter().any(has)
        })
        .collect();
    if shown.is_empty() {
        hint(ui, tr!("Таких сборок нет.", "No such modpacks.", "没有这样的模组包。"));
    }
    list_rows(ui, "sets_list_scroll", &shown, |ui, list| {
        if set_row(app, ui, list).clicked() {
            actions.push(SetAction::Select(list.name.clone()));
        }
    });
}

/// "New from current" opens the name dialog with a numbered default name.
fn new_set_dialog(app: &App) -> SetAction {
    let default = fmt(
        app.i18n.get(TranslationKey::SetsDefaultName),
        &[&(app.modpacks.lists.len() + 1).to_string()],
    );
    SetAction::Dialog(ModListDialog::SaveAs {
        name: default,
        error: None,
    })
}

/// One modpack in the list: picture, name, "N mods · 1.7", and its state on the right (green
/// dot: the game loads it now; red count: mods missing on disk).
fn set_row(app: &App, ui: &mut Ui, list: &ModList) -> egui::Response {
    let mark = if app.modlist_diff(list).is_same() {
        Mark::Current
    } else {
        match app.modlist_missing(list) {
            0 => Mark::None,
            n => Mark::Missing(n),
        }
    };
    let count = fmt(
        app.i18n.get(TranslationKey::SetsModsCount),
        &[&list.ids.len().to_string()],
    );
    let mut line = vec![(count, THEME.text_muted)];
    let version = list.game_version.as_deref().and_then(crate::game_install::major_minor);
    line.extend(version.map(|v| (v, THEME.text_muted)));
    let picture = |ui: &Ui, rect: egui::Rect| paint_set_picture(app, ui, &list.name, rect, 8);
    let selected = app.modpacks.selected.as_deref() == Some(list.name.as_str());
    list_row(ui, selected, Some(&picture), 0.0, &list.name, &line, mark)
}

/// No modpacks yet: what they are and how to make the first one.
fn render_empty(app: &App, ui: &mut Ui, actions: &mut Vec<SetAction>) {
    let t = app.i18n;
    let (title, text) = (t.get(TranslationKey::SetsNoneYet), t.get(TranslationKey::SetsHint));
    empty_page(ui, ICON_COPY, title, text, |ui| {
        if primary_button_icon(ui, ICON_PLUS, t.get(TranslationKey::SetsNewFromCurrent)).clicked() {
            actions.push(new_set_dialog(app));
        }
    });
}

/// A tag of the open modpack: a small pill, lit when the modpack has it.
fn tag_pill(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.0),
        THEME.text_secondary,
    );
    let size = Vec2::new(galley.size().x + 20.0, 26.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let (fill, stroke, color) = if on {
            (tint(THEME.accent_cyan), THEME.accent_cyan, THEME.accent_cyan)
        } else if hovered {
            (THEME.bg_surface_hover, THEME.border_strong, THEME.text_primary)
        } else {
            (THEME.bg_surface, THEME.border_subtle, THEME.text_secondary)
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(13),
            fill,
            Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(
            egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The set open on the right: the loaded one, else the first.
fn selected_list(app: &App) -> Option<&ModList> {
    app.modpacks
        .selected
        .as_deref()
        .and_then(|name| app.modpacks.lists.iter().find(|l| l.name == name))
}

/// The selected set: picture, tags, actions, details, missing mods; its mod list too when
/// `with_mods` (the wide layout puts that in a column of its own).
fn render_details(
    app: &App,
    ui: &mut Ui,
    actions: &mut Vec<SetAction>,
    mods: Option<&PackMods>,
    mods_actions: &mut Vec<ModsAction>,
    with_mods: bool,
) {
    let t = app.i18n;
    let (Some(list), Some(mods)) = (selected_list(app), mods) else {
        card_container(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(egui::RichText::new(t.get(TranslationKey::SetsSelectHint)).color(THEME.text_muted))
                    .wrap(),
            );
            ui.add_space(6.0);
            if secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::SetsOpenFolder)).clicked() {
                actions.push(SetAction::OpenFolder);
            }
        });
        return;
    };
    let name = list.name.clone();

    // Picture (click to choose another), name, file, picture buttons
    let custom_picture = app.modpacks.pictures.get(&name).is_some_and(|(_, custom)| *custom);
    let pick_picture = || {
        rfd::FileDialog::new()
            .add_filter(t.get(TranslationKey::SetsPictureFilter), &["png", "jpg", "jpeg", "gif"])
            .pick_file()
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (pic_rect, pic_resp) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::click());
        paint_set_picture(app, ui, &name, pic_rect, 10);
        if pic_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(t.get(TranslationKey::SetsPictureHint))
            .clicked()
        {
            if let Some(file) = pick_picture() {
                actions.push(SetAction::SetPicture(name.clone(), file));
            }
        }
        ui.vertical(|ui| {
            // A long name wraps instead of widening the column past the window.
            ui.set_max_width(ui.available_width());
            page_title(ui, &list.name);
            file_path(ui, &list.path);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if secondary_button(ui, t.get(TranslationKey::SetsPictureChoose))
                    .on_hover_text(t.get(TranslationKey::SetsPictureHint))
                    .clicked()
                {
                    if let Some(file) = pick_picture() {
                        actions.push(SetAction::SetPicture(name.clone(), file));
                    }
                }
                if custom_picture && secondary_button(ui, t.get(TranslationKey::SetsPictureRemove)).clicked() {
                    actions.push(SetAction::RemovePicture(name.clone()));
                }
            });
        });
    });
    ui.add_space(8.0);

    // Tags: the built-in ones and own ones used by any set, lit when this set has them;
    // the field adds a new own tag (Enter or "+").
    // As tall as a tag from the first word on, so the row stands level.
    let small = std::mem::replace(&mut ui.spacing_mut().interact_size.y, 26.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        ui.label(egui::RichText::new(t.get(TranslationKey::SetsTagsLabel)).color(THEME.text_muted));
        let mut offered: Vec<String> = crate::modlist_tags::BUILT_IN.iter().map(|s| s.to_string()).collect();
        let used = crate::modlist_tags::in_use(&app.modpacks.tags, app.modpacks.lists.iter().map(|l| l.name.as_str()));
        for (tag, _) in used {
            if !offered.iter().any(|o| crate::modlist_tags::same(o, &tag)) {
                offered.push(tag);
            }
        }
        for tag in &offered {
            let on = crate::modlist_tags::has(&app.modpacks.tags, &name, tag);
            if tag_pill(ui, &tag_label(t, tag), on).clicked() {
                actions.push(SetAction::ToggleTag(name.clone(), tag.clone()));
            }
        }
        let id = ui.make_persistent_id(("sets_new_tag", &name));
        let mut text = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        let edit = ui.add(
            egui::TextEdit::singleline(&mut text)
                .hint_text(egui::RichText::new(t.get(TranslationKey::SetsTagNewHint)).size(12.0))
                .font(egui::FontId::proportional(12.0))
                .margin(egui::Margin::symmetric(8, 5))
                .char_limit(crate::modlist_tags::MAX_LEN)
                .desired_width(120.0),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let plus = !text.trim().is_empty()
            && boxed_icon_button(ui, ICON_PLUS)
                .on_hover_text(t.get(TranslationKey::SetsTagAdd))
                .clicked();
        if enter || plus {
            if let Some(tag) = crate::modlist_tags::clean(&text) {
                if !crate::modlist_tags::has(&app.modpacks.tags, &name, &tag) {
                    actions.push(SetAction::ToggleTag(name.clone(), tag));
                }
                text.clear();
            }
        }
        ui.data_mut(|d| d.insert_temp(id, text));
    });
    ui.spacing_mut().interact_size.y = small;
    ui.add_space(8.0);

    // The three main actions as buttons (only "Enable and play" filled); the rest in the
    // "More" menu.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        if secondary_button_icon(ui, ICON_CHECK_ALL, t.get(TranslationKey::SetsBtnApply))
            .on_hover_text(t.get(TranslationKey::SetsApplyHint))
            .clicked()
        {
            actions.push(SetAction::Apply {
                name: name.clone(),
                launch: false,
            });
        }
        if primary_button_icon(ui, ICON_PLAY, t.get(TranslationKey::SetsBtnApplyPlay)).clicked() {
            actions.push(SetAction::Apply {
                name: name.clone(),
                launch: true,
            });
        }
        if secondary_button_icon(ui, ICON_MODS, t.get(TranslationKey::SetsBtnOpenInMods)).clicked() {
            actions.push(SetAction::OpenInMods(name.clone()));
        }
        more_menu(ui, |ui| {
            if menu_item(ui, Some(ICON_SAVE), t.get(TranslationKey::SetsBtnSaveHere)).clicked() {
                actions.push(SetAction::SaveHere(name.clone()));
            }
            if menu_item(ui, Some(ICON_COPY), t.get(TranslationKey::SetsBtnDuplicate)).clicked() {
                actions.push(SetAction::Duplicate(name.clone()));
            }
            if menu_item(ui, None, t.get(TranslationKey::SetsBtnRename)).clicked() {
                actions.push(SetAction::Dialog(ModListDialog::Rename {
                    from: name.clone(),
                    name: name.clone(),
                    error: None,
                }));
            }
            ui.separator();
            if menu_item(ui, None, t.get(TranslationKey::SetsBtnCompare)).clicked() {
                actions.push(SetAction::Compare(name.clone(), CompareWith::Current));
            }
            // "Merge with…": the other sets in a submenu.
            if app.modpacks.lists.len() > 1 {
                ui.menu_button(t.get(TranslationKey::SetsBtnMerge), |ui| {
                    ui.label(
                        egui::RichText::new(t.get(TranslationKey::SetsMergeHint))
                            .color(THEME.text_muted)
                            .size(12.0),
                    );
                    ui.separator();
                    for other in app.modpacks.lists.iter().filter(|l| l.name != *name) {
                        if ui
                            .button(fmt(
                                t.get(TranslationKey::SetsMergeItem),
                                &[&other.name, &other.ids.len().to_string()],
                            ))
                            .clicked()
                        {
                            actions.push(SetAction::Merge(name.clone(), other.name.clone()));
                            ui.close();
                        }
                    }
                });
            }
            ui.separator();
            if menu_item(ui, Some(ICON_SAVE), t.get(TranslationKey::SetsBtnExport)).clicked() {
                if let Some(target) = rfd::FileDialog::new()
                    .set_file_name(format!("{name}.rml"))
                    .add_filter(t.get(TranslationKey::SetsImportFilter), &["rml"])
                    .add_filter(t.get(TranslationKey::SetsExportFilterZip), &["zip"])
                    .save_file()
                {
                    actions.push(SetAction::Export {
                        name: name.clone(),
                        target,
                    });
                }
            }
            let label = tr!("В коллекцию Steam…", "To a Steam collection…", "导出到 Steam 合集…");
            // Only the Steam client can change it.
            if app.steam_paths.steam_dll_path.is_some() && menu_item(ui, Some(ICON_STEAM), label).clicked() {
                actions.push(SetAction::ToCollection(name.clone()));
            }
            if menu_item(ui, Some(ICON_COPY), t.get(TranslationKey::SetsBtnCopyText)).clicked() {
                let text = app.modlist_share_text(list);
                ui.ctx().copy_text(text);
                actions.push(SetAction::Copied(name.clone()));
            }
            if menu_item(ui, Some(ICON_FOLDER), t.get(TranslationKey::ModsBtnFolder)).clicked() {
                actions.push(SetAction::OpenFolder);
            }
            ui.separator();
            if menu_delete_item(ui, t.get(TranslationKey::SetsBtnDelete)).clicked() {
                actions.push(SetAction::Dialog(ModListDialog::Delete { name: name.clone() }));
            }
            let with_mods = tr!("Удалить вместе с модами…", "Delete with its mods…", "连同模组一起删除…");
            if menu_delete_item(ui, with_mods)
                .on_hover_text(tr!(
                    "Моды, которые есть в других сборках, останутся",
                    "Mods that are in other modpacks stay",
                    "其他模组列表中也有的模组会保留"
                ))
                .clicked()
            {
                actions.push(SetAction::DeleteWithMods(name.clone()));
            }
        });
    });
    ui.add_space(12.0);

    // Details
    let diff = app.modlist_diff(list);
    let missing = mods.missing.total;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SetsDetails));
        let (diff_text, diff_color) = if diff.is_same() {
            (t.get(TranslationKey::SetsDiffSame).to_string(), THEME.accent_emerald)
        } else {
            let mut parts = Vec::new();
            if diff.added > 0 {
                parts.push(format!("+{}", diff.added));
            }
            if diff.removed > 0 {
                parts.push(format!("−{}", diff.removed));
            }
            if diff.reordered {
                parts.push(t.get(TranslationKey::SetsDiffOrder).to_string());
            }
            (parts.join(" · "), THEME.accent_amber)
        };
        let missing_color = if missing > 0 {
            THEME.accent_rose
        } else {
            THEME.text_primary
        };
        let version = list.game_version.clone().unwrap_or_else(|| "—".into());
        let modified = list.modified.map(local_date_time).unwrap_or_else(|| "—".into());
        let rows = [
            (TranslationKey::SetsGameVersion, version, THEME.text_primary),
            (
                TranslationKey::SetsModCount,
                list.ids.len().to_string(),
                THEME.text_primary,
            ),
            (TranslationKey::SetsMissing, missing.to_string(), missing_color),
            (TranslationKey::SetsModified, modified, THEME.text_primary),
            (TranslationKey::SetsDiff, diff_text, diff_color),
        ];
        details_grid(
            ui,
            "set_details_grid",
            &rows.map(|(key, value, color)| (t.get(key), value, color)),
        );
    });

    render_settings_card(app, ui, &name, actions);

    // F6: mods of the set that are not installed
    let removed = tr!(
        "Уберите их из сборки или поставьте замену (другую версию этого мода).",
        "Take them out of the modpack or use a replacement (another version of the mod).",
        "请将其移出模组列表或换用替代版本。"
    );
    mods.missing_card(app, ui, removed, mods_actions);

    if with_mods {
        mods.card(app, ui, mods_actions);
    }
}

/// Mod settings kept with the modpack: whether a copy exists, and its buttons.
fn render_settings_card(app: &App, ui: &mut Ui, name: &str, actions: &mut Vec<SetAction>) {
    let t = app.i18n;
    let saved = app.modpacks.settings.get(name);
    card_container(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            egui::RichText::new(t.get(TranslationKey::SetsSettingsTitle))
                .color(THEME.text_primary)
                .size(16.0)
                .strong(),
        );
        ui.add_space(4.0);
        let (status, hint) = match saved {
            Some(s) => (
                fmt(
                    t.get(TranslationKey::SetsSettingsSaved),
                    &[
                        &s.saved_at.map(local_date_time).unwrap_or_else(|| "—".into()),
                        &s.files.to_string(),
                    ],
                ),
                TranslationKey::SetsSettingsKeptHint,
            ),
            None => (
                t.get(TranslationKey::SetsSettingsNone).to_string(),
                TranslationKey::SetsSettingsHint,
            ),
        };
        ui.add(egui::Label::new(egui::RichText::new(status).color(THEME.text_primary)).wrap());
        ui.add(egui::Label::new(egui::RichText::new(t.get(hint)).color(THEME.text_muted).size(12.0)).wrap());
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let save = if saved.is_some() {
                TranslationKey::SetsSettingsBtnUpdate
            } else {
                TranslationKey::SetsSettingsBtnSave
            };
            if secondary_button_icon(ui, ICON_SAVE, t.get(save))
                .on_hover_text(t.get(TranslationKey::SetsSettingsSaveHint))
                .clicked()
            {
                actions.push(SetAction::SaveSettings(name.to_string()));
            }
            if saved.is_some() {
                if secondary_button(ui, t.get(TranslationKey::SetsSettingsBtnRestore))
                    .on_hover_text(t.get(TranslationKey::SetsSettingsRestoreHint))
                    .clicked()
                {
                    actions.push(SetAction::RestoreSettings(name.to_string()));
                }
                if secondary_button(ui, t.get(TranslationKey::SetsSettingsBtnForget)).clicked() {
                    actions.push(SetAction::ForgetSettings(name.to_string()));
                }
            }
        });
    });
}

/// "Compare" window: a modpack against the current list, another modpack or a save: what only one
/// of them has, and which shared mods sit elsewhere.
pub fn render_compare_window(app: &mut App, ctx: &egui::Context) {
    let Some(compare) = app.modpacks.compare.as_ref() else {
        return;
    };
    let t = app.i18n;
    let with_label = |with: &CompareWith| match with {
        CompareWith::Current => t.get(TranslationKey::SetsCompareCurrent).to_string(),
        CompareWith::Modpack(name) => name.clone(),
        CompareWith::Save(name) => {
            let name = crate::saves::shown_name(name);
            fmt(t.get(TranslationKey::SetsCompareSave), &[&name])
        }
    };
    let second = with_label(&compare.with);
    let mut chosen = None;
    let mut icons = Icons::new();
    let title = t.get(TranslationKey::SetsCompareTitle);
    let open = super::windows::dialog(ctx, "set_compare", title, 640.0, |ui, _| {
        // As tall as the drop-down from the first word on, so the row stands level.
        let small = std::mem::replace(&mut ui.spacing_mut().interact_size.y, 28.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(egui::RichText::new(&compare.first).color(THEME.accent_cyan).strong());
            ui.label(egui::RichText::new(t.get(TranslationKey::SetsCompareWith)).color(THEME.text_muted));
            let combo = egui::ComboBox::from_id_salt("set_compare_with")
                .selected_text(chip_text(second.as_str()))
                .width(260.0);
            chip_combo(ui, combo, |ui| {
                let mut choices = vec![CompareWith::Current];
                let packs = app.modpacks.lists.iter().map(|l| &l.name);
                let packs = packs.filter(|name| **name != compare.first);
                choices.extend(packs.cloned().map(CompareWith::Modpack));
                choices.extend(app.saves.list.iter().map(|s| CompareWith::Save(s.name.clone())));
                for choice in choices {
                    if ui
                        .selectable_label(choice == compare.with, with_label(&choice))
                        .clicked()
                    {
                        chosen = Some(choice);
                    }
                }
            });
        });
        ui.spacing_mut().interact_size.y = small;
        ui.add_space(6.0);

        let diff = &compare.result;
        if diff.is_same() {
            wrapped(ui, t.get(TranslationKey::SetsCompareSame), THEME.accent_emerald);
            return;
        }
        hint(
            ui,
            &fmt(t.get(TranslationKey::SetsCompareShared), &[&diff.shared.to_string()]),
        );
        let only =
            |name: &str, ids: &[String]| fmt(t.get(TranslationKey::SetsCompareOnly), &[name, &ids.len().to_string()]);
        let moved = fmt(
            t.get(TranslationKey::SetsCompareMoved),
            &[&diff.moved.len().to_string()],
        );
        for (title, ids, color) in [
            (
                only(&compare.first, &diff.only_first),
                &diff.only_first,
                THEME.accent_amber,
            ),
            (only(&second, &diff.only_second), &diff.only_second, THEME.accent_info),
            (moved, &diff.moved, THEME.text_primary),
        ] {
            if ids.is_empty() {
                continue;
            }
            ui.add_space(10.0);
            ui.label(egui::RichText::new(title.as_str()).color(color).strong());
            ui.add_space(2.0);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                few_rows(ui, &title, 15, ids.len(), |ui, i| {
                    let id = &ids[i];
                    let start = |ui: &mut Ui| {
                        if let Some(m) = app.find_mod(id) {
                            mod_icon(app, ui, m, &mut icons);
                        }
                        let name = compare.names.get(&id.to_lowercase()).unwrap_or(id);
                        row_name(ui, name, THEME.text_primary);
                    };
                    wide_row(ui, false, Sense::hover(), |_| {}, start).on_hover_text(id);
                });
            });
        }
    });
    ModsAction::LoadIcons(icons).run(app);
    if !open {
        app.modpacks.compare = None;
    } else if let (Some(with), Some(compare)) = (chosen, &app.modpacks.compare) {
        let first = compare.first.clone();
        app.open_set_compare(&first, with);
    }
}
