//! The card of the chosen mod: what it is, the player's note, what the program knows about it and
//! the author's description. Under the active list, in a strip on the right of the Mods tab, or in
//! a window of its own with the mod's picture.

use eframe::egui::{self, CornerRadius, Stroke, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::theme::{tint, THEME};
use super::view_mods::{category_badges, mod_fallback_icon, origin_badge};
use super::windows;
use crate::app::{workshop_id_of, App};
use crate::i18n::{tr, TranslationKey};
use crate::models::{is_protected_package_id, ModInfo};

const WINDOW: &str = "mod_card";

fn chosen(app: &App) -> Option<ModInfo> {
    let id = app.selected_mod_id.as_ref()?;
    let mut mods = app.all_mods.iter();
    mods.find(|m| m.package_id.eq_ignore_ascii_case(id))
        .or_else(|| crate::app::copies::find_spare(&app.duplicate_mods, id))
        .cloned()
}

/// Where the card was drawn this frame (kept in egui's memory, not in the app).
pub(super) fn card_rect_id() -> egui::Id {
    egui::Id::unique("mod_details_card_rect")
}

/// The card in a window of its own, while the player has it there.
pub fn render_card_window(app: &mut App, ctx: &egui::Context) {
    if !app.ui_prefs.card_window {
        return;
    }
    let m = chosen(app);
    app.load_mod_picture(ctx, m.as_ref().and_then(|m| m.preview_path.clone()));
    if app.focus_note {
        windows::show_pane(ctx, WINDOW);
    }
    let summary_title = app.i18n.get(TranslationKey::ModsSummaryHeader);
    let title = m.as_ref().map_or(summary_title, |m| &m.name);
    let mut place = app.ui_prefs.card_place;
    let mut put_back = false;
    let open = windows::pane(ctx, WINDOW, title, true, Vec2::new(420.0, 640.0), &mut place, |ui| {
        let inside = egui::Frame::NONE.inner_margin(egui::Margin::same(16));
        egui::CentralPanel::default().frame(inside).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let back = tr!("Вернуть в программу", "Put back into the app", "放回程序");
                if small_button(ui, back, ButtonStyle::Secondary).clicked() {
                    put_back = true;
                }
                let Some(m) = &m else {
                    return summary(app, ui);
                };
                if app.card_picture.expected() {
                    // The same place for every mod, so what is under it doesn't jump.
                    let width = ui.available_width();
                    let (place, _) = ui.allocate_exact_size(Vec2::new(width, width * 9.0 / 16.0), egui::Sense::hover());
                    ui.painter().rect_filled(place, CornerRadius::same(8), THEME.bg_dark);
                    app.card_picture.paint(ui, place);
                }
                about(app, ui, m, 18.0);
                note_field(app, ui, &m.package_id);
                super::view_content::mod_notes(app, ui, m);
                if !m.description.is_empty() {
                    ui.separator();
                    description(ui, m, 13.0);
                }
            });
        });
    });
    app.ui_prefs.card_place = place;
    if !open || put_back {
        put_card(app, false);
    }
}

/// Moves the card into a window of its own, or back.
fn put_card(app: &mut App, in_window: bool) {
    app.ui_prefs.card_window = in_window;
    let _ = app.ui_prefs.save();
}

/// Where on the Mods tab the card is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// In the strip on the right, the full height of the tab.
    Side,
    /// Under the active list.
    Below,
    /// The same, in a window too narrow for the strip: no button that moves the card there.
    OnlyBelow,
}

/// The card on the Mods tab.
pub(super) fn render_card(app: &mut App, ui: &mut Ui, place: Place) {
    let side = place == Place::Side;
    let m = chosen(app);
    let frame = egui::Frame {
        inner_margin: egui::Margin::same(12),
        corner_radius: CornerRadius::same(6),
        fill: THEME.bg_dark,
        stroke: Stroke::new(1.0_f32, THEME.border_subtle),
        ..Default::default()
    };
    let card = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        // Unlike the lists', this text can be marked and copied.
        ui.style_mut().interaction.selectable_labels = true;
        if side {
            // The strip on the right: the card reaches the bottom of the tab.
            ui.set_min_height(ui.available_height());
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        header(app, ui, place, m.is_some());
        ui.add_space(4.0);
        let Some(m) = &m else {
            return summary(app, ui);
        };
        ui.horizontal_top(|ui| {
            small_picture(app, ui, m);
            // Exactly the width left of the card, so every line wraps inside it instead of
            // running past the edge in a narrow window.
            let width = ui.available_width().max(120.0);
            let column = egui::Layout::top_down(egui::Align::Min);
            ui.allocate_ui_with_layout(Vec2::new(width, 0.0), column, |ui| {
                ui.set_max_width(width);
                about(app, ui, m, 14.0);
                if !side && !m.description.is_empty() {
                    egui::ScrollArea::vertical()
                        .id_salt("mod_desc_scroll")
                        .max_height(60.0)
                        .show(ui, |ui| description(ui, m, 12.0));
                }
            });
        });
        note_field(app, ui, &m.package_id);
        if !side {
            super::view_content::mod_notes(app, ui, m);
            return;
        }
        // The notes take their own height, up to a half: the description gets the rest.
        egui::ScrollArea::vertical()
            .id_salt("mod_notes_scroll")
            .auto_shrink([false, true])
            .max_height((ui.available_height() * 0.5).max(80.0))
            .show(ui, |ui| super::view_content::mod_notes(app, ui, m));
        if !m.description.is_empty() {
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("mod_desc_side_scroll")
                .auto_shrink([false, false])
                .max_height(ui.available_height().max(80.0))
                .show(ui, |ui| description(ui, m, 13.0));
        }
    });
    let rect = card.response.rect;
    ui.ctx().data_mut(|d| d.insert_temp(card_rect_id(), rect));
}

/// The card's title, and the buttons that move it.
fn header(app: &mut App, ui: &mut Ui, place: Place, chosen: bool) {
    let t = app.i18n;
    let (icon, title) = if chosen {
        (ICON_INFO, TranslationKey::ModsDetailsTitle)
    } else {
        (ICON_CHECK_ALL, TranslationKey::ModsSummaryHeader)
    };
    let title = egui::RichText::new(t.get(title)).color(THEME.text_primary);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            header_buttons(app, ui, place);
            // What the buttons leave: a longer title is cut, never under them.
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(svg_icon(icon, Vec2::splat(16.0), THEME.accent_cyan));
                ui.add(egui::Label::new(title.size(13.0).strong()).truncate());
            });
        });
    });
}

/// From the right edge on: close, a window of its own, the other place on the tab.
fn header_buttons(app: &mut App, ui: &mut Ui, place: Place) {
    let t = app.i18n;
    if icon_button(ui, ICON_CLOSE, Vec2::splat(14.0), THEME.text_muted)
        .on_hover_text(t.get(TranslationKey::ModsHideInfoPanel))
        .clicked()
    {
        app.is_details_panel_visible = false;
    }
    if icon_button(ui, ICON_EXTERNAL, Vec2::splat(14.0), THEME.text_muted)
        .on_hover_text(tr!(
            "Открепить: карточка с картинкой мода в отдельном окне. Закройте его, и она вернётся сюда",
            "Detach: the card with the mod's picture in a window of its own. Close it, and the card comes back here",
            "分离：在独立窗口中显示带图片的模组卡片。关闭该窗口后卡片会回到这里"
        ))
        .clicked()
    {
        put_card(app, true);
    }
    let (icon, hint) = match place {
        Place::Side => (ICON_PANEL_BOTTOM, TranslationKey::ModsDetailsToBottom),
        Place::Below => (ICON_PANEL_RIGHT, TranslationKey::ModsDetailsToSideHint),
        Place::OnlyBelow => return,
    };
    if icon_button(ui, icon, Vec2::splat(14.0), THEME.text_muted)
        .on_hover_text(t.get(hint))
        .clicked()
    {
        app.ui_prefs.details_side = place == Place::Below;
        let _ = app.ui_prefs.save();
    }
}

/// The mod's icon, or what its category looks like.
fn small_picture(app: &mut App, ui: &mut Ui, m: &ModInfo) {
    let size = Vec2::splat(64.0);
    let key = m.package_id.to_lowercase();
    if !app.mod_textures.contains_key(&key) {
        if let Some(path) = &m.preview_path {
            let _ = app.icon_tx.send((key.clone(), path.clone()));
            app.mod_textures.insert(key.clone(), None);
        }
    }
    if let Some(Some(texture)) = app.mod_textures.get(&key) {
        ui.add(egui::Image::new(texture).fit_to_exact_size(size));
        return;
    }
    let (icon, fill, color) = mod_fallback_icon(is_protected_package_id(&m.package_id), m.categories.first().copied());
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let edge = Stroke::new(1.0_f32, color.linear_multiply(0.4));
    ui.painter()
        .rect(rect, CornerRadius::same(6), fill, edge, egui::StrokeKind::Inside);
    svg_icon(icon, size / 2.0, color).paint_at(ui, egui::Rect::from_center_size(rect.center(), size / 2.0));
}

/// Its name, marks, ID, author and dependencies.
fn about(app: &mut App, ui: &mut Ui, m: &ModInfo, name_size: f32) {
    let t = app.i18n;
    let line = |ui: &mut Ui, text: egui::RichText| ui.add(egui::Label::new(text).wrap());
    let name = egui::RichText::new(&m.name).color(THEME.text_primary);
    line(ui, name.size(name_size).strong());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        if is_protected_package_id(&m.package_id) {
            icon_badge(
                ui,
                ICON_SHIELD,
                t.get(TranslationKey::ModsBadgeProtected),
                tint(THEME.accent_amber),
                THEME.accent_amber,
            );
        }
        origin_badge(ui, m.origin);
        if !m.package_id.to_lowercase().starts_with("ludeon.rimworld") {
            let small = |text: String| egui::RichText::new(text).color(THEME.text_muted).size(12.0);
            if m.categories.is_empty() {
                ui.label(small(t.get(TranslationKey::CategoriesNone).into()));
            } else {
                category_badges(ui, &m.categories, t, usize::MAX);
            }
            if app.category_overrides.contains_key(&m.package_id.to_lowercase()) {
                ui.label(small(format!("({})", t.get(TranslationKey::CategoriesManual))));
            }
        }
        if small_button(ui, t.get(TranslationKey::ModsBtnFolder), ButtonStyle::Secondary).clicked() {
            open_external(&m.dir_path);
        }
        if let Some(steam_id) = workshop_id_of(m) {
            if small_button(ui, "Workshop", ButtonStyle::Secondary).clicked() {
                open_in_workshop_tab(ui.ctx(), &steam_id);
            }
        }
    });
    let id = egui::RichText::new(crate::scanner::without_folder(&m.package_id)).color(THEME.text_secondary);
    line(ui, id.monospace().size(12.0)).on_hover_text("Package ID");
    if !m.author.is_empty() {
        hint(ui, &t.get(TranslationKey::ModsAuthor).replace("{}", &m.author));
    }
    dependencies(app, ui, m);
}

fn dependencies(app: &mut App, ui: &mut Ui, m: &ModInfo) {
    if m.dependencies.is_empty() {
        return;
    }
    let t = app.i18n;
    let mut download = None;
    // As tall as a badge from its first word on, so everything in the row stands level.
    let before = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = badge_height(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        hint(ui, t.get(TranslationKey::ModsDependencies));
        for dep in &m.dependencies {
            if let Some(installed) = app.find_mod(dep) {
                badge(ui, &installed.name, THEME.bg_dark, THEME.text_secondary).on_hover_text(dep);
                continue;
            }
            let index = app.workshop_index.as_ref();
            let label = index.and_then(|index| index.name_for_package(dep)).unwrap_or(dep);
            tag(ui, label, THEME.accent_rose).on_hover_text(dep);
            let Some(item) = app.workshop_id_for(dep, None, None) else {
                continue;
            };
            let button = t.get(TranslationKey::ModsDepDownload);
            if small_button_if(ui, !app.steam_busy(), button, ButtonStyle::Secondary)
                .on_hover_text(format!("{label} (#{item})"))
                .clicked()
            {
                download = Some(item);
            }
        }
    });
    ui.spacing_mut().interact_size.y = before;
    if let Some(item) = download {
        app.subscribe_steam_mod(&item);
    }
}

fn description(ui: &mut Ui, m: &ModInfo, size: f32) {
    let text = egui::RichText::new(&m.description).color(THEME.text_secondary);
    ui.add(egui::Label::new(text.size(size)).wrap());
}

/// No mod is chosen: how many there are, and a reminder.
fn summary(app: &App, ui: &mut Ui) {
    let available = app.all_mods.len().saturating_sub(app.active_mods.len());
    let incompatible = app.dependency_report.incompatible_count();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let count = |ui: &mut Ui, text: String, color| ui.label(egui::RichText::new(text).color(color).size(12.0));
        count(
            ui,
            tr!("Активно: {}", "{} active", "已启用 {}", app.active_mods.len()),
            THEME.text_secondary,
        );
        count(
            ui,
            tr!("Доступно: {}", "{} available", "可用 {}", available),
            THEME.text_secondary,
        );
        if incompatible > 0 {
            count(
                ui,
                tr!("Несовместимых: {}", "{} incompatible", "不兼容 {}", incompatible),
                THEME.accent_rose,
            );
        }
    });
    hint(
        ui,
        tr!(
            "Проверьте совместимость и сохраните порядок перед игрой. Нажмите на мод, чтобы увидеть подробности.",
            "Review compatibility and save your order before playing. Click a mod for details.",
            "运行游戏前请检查兼容性并保存排序。点击模组查看详情。"
        ),
    );
}

/// The player's note on a mod, written right in its card.
fn note_field(app: &mut App, ui: &mut Ui, id: &str) {
    let mut note = app.notes.of(id).unwrap_or_default().to_string();
    let hint = tr!("Заметка к моду", "Note on the mod", "模组备注");
    let field = egui::TextEdit::multiline(&mut note)
        .id_salt(("mod_note", id))
        .hint_text(egui::RichText::new(hint).size(12.0))
        .font(egui::FontId::proportional(12.0))
        .margin(egui::Margin::symmetric(8, 5))
        .char_limit(1000)
        .desired_rows(1)
        .desired_width(f32::INFINITY);
    let field = ui.add(field);
    if std::mem::take(&mut app.focus_note) {
        field.request_focus();
        field.scroll_to_me(None);
    }
    if field.changed() {
        app.set_note(id, &note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;
    use crate::ui::view_mods::render_mods_view;

    #[test]
    fn the_card_leaves_the_tab_for_a_window_and_comes_back() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.all_mods = vec![ModInfo {
            package_id: "a.mod".into(),
            name: "A mod with a card".into(),
            name_lower: "a mod with a card".into(),
            author: "Somebody".into(),
            description: "What it is good for".into(),
            dependencies: vec!["not.here".into()],
            ..Default::default()
        }];
        app.rebuild_mod_index();
        app.active_mods = vec!["a.mod".into()];
        app.selected_mod_id = Some("a.mod".into());
        app.ui_prefs.details_side = false;
        let title = app.i18n.get(TranslationKey::ModsDetailsTitle);
        // Narrow, and the largest text: there the card shows least on the tab.
        let mut screen = Screen::new(640.0, 900.0, 1.5);
        let mut page = |ui: &mut Ui| {
            render_mods_view(&mut app, ui);
            render_card_window(&mut app, ui.ctx());
        };
        screen.draw(&mut page);
        assert!(screen.shows(title) && screen.shows("What it is good for"));

        // The second button from the right.
        let row = screen.text(title).center().y;
        let mut right = 0.0;
        screen.draw(|ui| {
            page(ui);
            let card: egui::Rect = ui.ctx().data(|d| d.get_temp(card_rect_id())).unwrap();
            right = card.right() - 12.0;
        });
        screen.click(egui::pos2(right - 14.0 - 8.0 - 7.0, row), &mut page);
        screen.draw(&mut page);
        assert!(!screen.shows(title) && screen.shows("What it is good for"));
        screen.draw(|ui| render_card_window(&mut app, ui.ctx()));
        assert_eq!(screen.unreadable(), [""; 0]);
        assert!(app.ui_prefs.card_window && crate::ui_prefs::UiPrefs::load().card_window);

        // Nor is it in the strip on the right, where the tab is wide enough for that.
        app.ui_prefs.details_side = true;
        let mut wide = Screen::new(1600.0, 900.0, 1.0);
        for (in_window, on_tab) in [(true, false), (false, true)] {
            app.ui_prefs.card_window = in_window;
            wide.draw(|ui| render_mods_view(&mut app, ui));
            assert_eq!(wide.shows(title), on_tab);
        }

        put_card(&mut app, false);
        screen.draw(|ui| {
            render_mods_view(&mut app, ui);
            render_card_window(&mut app, ui.ctx());
        });
        assert!(screen.shows(title));

        // About the window of a small laptop: both lists and the card on the right. The third
        // button from the right moves it under the list and back, the first one closes it.
        let lists = [TranslationKey::AvailableModsTitle, TranslationKey::ActiveModsTitle].map(|k| app.i18n.get(k));
        let mut small = Screen::new(964.0, 800.0, 1.0);
        let button = |app: &mut App, screen: &mut Screen, nth: f32| {
            let mut card = egui::Rect::NOTHING;
            screen.draw(|ui| {
                render_mods_view(app, ui);
                card = ui.ctx().data(|d| d.get_temp(card_rect_id())).unwrap();
            });
            let at = egui::pos2(card.right() - 12.0 - 10.0 - nth * 28.0, screen.text(title).center().y);
            screen.click(at, |ui| render_mods_view(app, ui));
            screen.draw(|ui| render_mods_view(app, ui));
            assert!(lists.iter().all(|list| screen.shows(list)));
        };
        button(&mut app, &mut small, 2.0);
        assert!(!app.ui_prefs.details_side);
        assert!(small.shows(title));
        button(&mut app, &mut small, 2.0);
        assert!(app.ui_prefs.details_side && small.shows(title));
        // The title ends before the buttons, the largest text and the longer title included.
        for scale in [1.0, 1.5] {
            let mut narrow = Screen::new(964.0, 800.0, scale);
            for mod_id in [Some("a.mod".to_string()), None] {
                let key = if mod_id.is_some() {
                    TranslationKey::ModsDetailsTitle
                } else {
                    TranslationKey::ModsSummaryHeader
                };
                app.selected_mod_id = mod_id;
                let mut card = egui::Rect::NOTHING;
                narrow.draw(|ui| {
                    render_mods_view(&mut app, ui);
                    card = ui.ctx().data(|d| d.get_temp(card_rect_id())).unwrap();
                });
                let start: String = app.i18n.get(key).chars().take(5).collect();
                assert!(narrow.text(&start).right() <= card.right() - 12.0 - 3.0 * 20.0 - 2.0 * 8.0);
            }
        }
        app.selected_mod_id = Some("a.mod".into());

        // A dependency with a very long name leaves the strip as wide as it was.
        let strip = |app: &mut App, screen: &mut Screen| {
            let mut card = egui::Rect::NOTHING;
            screen.draw(|ui| {
                render_mods_view(app, ui);
                card = ui.ctx().data(|d| d.get_temp(card_rect_id())).unwrap();
            });
            card
        };
        let before = strip(&mut app, &mut small);
        app.all_mods[0].dependencies = vec!["a.very.long.package.id.of.a.mod".repeat(4)];
        assert_eq!(strip(&mut app, &mut small), before);

        // The gap between the lists is dragged, but not past the narrowest list.
        let active = lists[1];
        let left = small.text(active).left();
        let gap = egui::pos2(left - 16.0 - 8.0, 600.0);
        let mut page = |ui: &mut Ui| render_mods_view(&mut app, ui);
        small.mouse(gap, Some(true), &mut page);
        small.mouse(gap - Vec2::new(20.0, 0.0), None, &mut page);
        small.draw(&mut page);
        assert!((left - small.text(active).left() - 20.0).abs() <= 1.0);
        small.mouse(egui::pos2(5.0, 600.0), None, &mut page);
        small.mouse(egui::pos2(5.0, 600.0), Some(false), &mut page);
        small.draw(&mut page);
        assert!(small.text(active).left() >= 300.0);
        assert!(crate::ui_prefs::UiPrefs::load().list_split < 0.5);
        app.ui_prefs.list_split = 0.5;

        button(&mut app, &mut small, 0.0);
        assert!(app.ui_prefs.details_side && !app.is_details_panel_visible && !small.shows(title));
    }
}
