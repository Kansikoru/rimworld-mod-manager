//! What the Modpacks and Saves tabs share: the rows of the list on the left, the page next to
//! it, the mods of the open modpack or save, and the card with the ones that are not on disk.

use eframe::egui::{self, Color32, CornerRadius, ImageSource, Rect, Response, Sense, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::theme::{tint, THEME};
use crate::app::{App, MissingMods};
use crate::i18n::{fmt, tr, TranslationKey};
use crate::models::ModInfo;
use crate::modlists::ListedMod;
use crate::name_search::Wanted;

/// Mod previews the rows want: lowercase package ID, picture file.
pub(super) type Icons = Vec<(String, Option<std::path::PathBuf>)>;

/// The narrowest list on the left.
const LIST_MIN_W: f32 = 280.0;
/// The details on the right stop growing here, so lines stay readable on a wide screen.
const DETAILS_MAX_W: f32 = 820.0;
/// From this width (right of the list) the mods get a column of their own.
const WIDE_WITH_MODS: f32 = 1000.0;
/// That column's narrowest width.
const MODS_COLUMN_MIN_W: f32 = 360.0;

/// What the user clicked among the mods, or what drawing them needs. Runs after drawing, when
/// `app` is free to change.
pub(super) enum ModsAction {
    /// Subscribe to these Workshop items (or download them with SteamCMD).
    Subscribe(Vec<String>),
    /// Look for these mods on the Workshop by name; the name of their modpack or save.
    FindByName(String, Vec<Wanted>),
    DownloadWorkshopDb,
    Rescan,
    /// Ask Steam whether these Workshop items still exist.
    CheckWorkshop(Vec<String>),
    LoadIcons(Icons),
}

impl ModsAction {
    pub(super) fn run(self, app: &mut App) {
        match self {
            ModsAction::Subscribe(items) => app.subscribe_workshop_ids(items),
            ModsAction::FindByName(source, wanted) => app.start_name_search(source, wanted),
            ModsAction::DownloadWorkshopDb => app.download_workshop_index(),
            ModsAction::Rescan => app.rescan_mods(),
            ModsAction::CheckWorkshop(items) => app.check_workshop_items(&items),
            ModsAction::LoadIcons(icons) => {
                for (key, preview) in icons {
                    app.mod_textures.insert(key.clone(), None);
                    if let Some(path) = preview {
                        let _ = app.icon_tx.send((key, path));
                    }
                }
            }
        }
    }
}

// ----- The list on the left -----

/// Width of the list: room for its title and so many buttons in the current font and text
/// size, but less than half of the window.
pub(super) fn list_width(ui: &Ui, title: &str, buttons: usize) -> f32 {
    let title = text_size(ui, title, 18.0).x + 8.0 + 30.0 * buttons as f32;
    // The frame around them: margins 12 + 12 inside, 12 outside right, a border.
    let wanted = title + 40.0;
    wanted.min(ui.available_width() * 0.45).max(LIST_MIN_W).ceil()
}

fn text_size(ui: &Ui, text: &str, size: f32) -> Vec2 {
    let font = egui::FontId::proportional(size);
    ui.painter()
        .layout_no_wrap(text.to_string(), font, THEME.text_primary)
        .size()
}

/// The title of the list, with small buttons at the right end.
pub(super) fn list_title(ui: &mut Ui, title: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            buttons(ui);
            // Cut short where the list can't be wide enough, instead of running under them.
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let title = egui::RichText::new(title).color(THEME.text_primary).size(18.0);
                ui.add(egui::Label::new(title.strong()).truncate());
            });
        });
    });
    ui.add_space(10.0);
}

/// The rows of the list, scrolling; only the visible ones are drawn.
pub(super) fn list_rows<T>(ui: &mut Ui, id: &'static str, items: &[T], mut row: impl FnMut(&mut Ui, &T)) {
    ui.spacing_mut().item_spacing.y = 2.0;
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, row_height(ui), items.len(), |ui, range| {
            for item in &items[range] {
                row(ui, item);
            }
        });
}

/// Sizes of the two lines of a row: the name and the small one under it.
const NAME_SIZE: f32 = 14.0;
const LINE_SIZE: f32 = 11.0;

/// A row holds its two lines of text; a larger text makes it taller.
fn row_height(ui: &Ui) -> f32 {
    let lines = text_size(ui, "A", NAME_SIZE).y + text_size(ui, "A", LINE_SIZE).y;
    (lines + 16.0).max(52.0)
}

/// The mark at the right end of a list row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    None,
    /// A green dot: its mods are the current ones.
    Current,
    /// A red "−N": mods that are not on disk.
    Missing(usize),
}

/// Draws the picture of a list row in this square.
type Picture<'a> = &'a dyn Fn(&Ui, Rect);

/// How far the rows of a folder are moved to the right, its icon being that wide.
pub(super) const INDENT: f32 = 26.0;

/// One modpack or save in the list: a picture (modpacks have one), the name, a small line
/// under it (its parts with a dot between them) and the mark.
pub(super) fn list_row(
    ui: &mut Ui,
    selected: bool,
    picture: Option<Picture>,
    indent: f32,
    name: &str,
    line: &[(String, Color32)],
    mark: Mark,
) -> Response {
    let size = Vec2::new(ui.available_width(), row_height(ui));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(8), tint(THEME.accent_cyan));
        let bar = Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - 12.0), Vec2::new(3.0, 24.0));
        painter.rect_filled(bar, CornerRadius::same(2), THEME.accent_cyan);
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(8), THEME.bg_surface_hover);
    }
    let mut left = rect.left() + 12.0 + indent;
    if let Some(picture) = picture {
        let at = egui::pos2(rect.left() + 10.0, rect.center().y - 18.0);
        let square = Rect::from_min_size(at, Vec2::splat(36.0));
        picture(ui, square);
        left = square.right() + 10.0;
    }

    // The mark on the right; the name and the line under it take what is left.
    let mut right = rect.right() - 10.0;
    match mark {
        Mark::None => {}
        Mark::Current => {
            painter.circle_filled(egui::pos2(right - 4.0, rect.center().y), 4.0, THEME.accent_emerald);
            right -= 16.0;
        }
        Mark::Missing(n) => {
            let at = egui::pos2(right, rect.center().y);
            let font = egui::FontId::proportional(LINE_SIZE);
            let align = egui::Align2::RIGHT_CENTER;
            let drawn = painter.text(at, align, format!("−{n}"), font, THEME.accent_rose);
            right = drawn.left() - 10.0;
        }
    }
    let wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(20.0));
    let color = if selected {
        THEME.text_primary
    } else {
        THEME.text_secondary
    };
    let font = egui::FontId::proportional(NAME_SIZE);
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), font, color);
    job.wrap = wrap.clone();
    let name = painter.layout_job(job);

    let small = |color| egui::TextFormat::simple(egui::FontId::proportional(LINE_SIZE), color);
    let mut job = egui::text::LayoutJob {
        wrap,
        ..Default::default()
    };
    for (i, (part, color)) in line.iter().enumerate() {
        if i > 0 {
            job.append("  ·  ", 0.0, small(THEME.text_muted));
        }
        job.append(part, 0.0, small(*color));
    }
    let line = painter.layout_job(job);

    let top = rect.center().y - (name.size().y + line.size().y) / 2.0;
    let line_top = top + name.size().y;
    painter.galley(egui::pos2(left, top), name, color);
    painter.galley(egui::pos2(left, line_top), line, THEME.text_muted);
    response
}

// ----- The page -----

/// The page right of the list: the details, scrolling, and in a wide window the mods in a
/// full-height column of their own. `details` is told whether it has to show them itself.
pub(super) fn page(
    app: &App,
    ui: &mut Ui,
    id: &'static str,
    mods: Option<&PackMods>,
    actions: &mut Vec<ModsAction>,
    details: impl FnOnce(&mut Ui, &mut Vec<ModsAction>, bool),
) {
    page_panel().show(ui, |ui| {
        let avail = ui.available_width();
        let column = mods.filter(|_| avail >= WIDE_WITH_MODS);
        if let Some(mods) = column {
            // The column takes what the details leave, so no empty strip between them.
            let width = (avail - 12.0 - DETAILS_MAX_W)
                .max(avail * 0.45)
                .clamp(MODS_COLUMN_MIN_W, 1000.0);
            egui::Panel::right(egui::Id::unique((id, "mods_column")))
                .resizable(false)
                .default_size(width)
                .size_range(width..=width)
                .show_separator_line(false)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    left: 12,
                    right: 0,
                    top: 0,
                    bottom: 12,
                }))
                .show(ui, |ui| mods.column(app, ui, actions));
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt((id, "details"))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    cap_width(ui, DETAILS_MAX_W);
                    details(ui, actions, column.is_none());
                });
        });
    });
}

/// The file of the open modpack or save, under its name.
pub(super) fn file_path(ui: &mut Ui, path: &std::path::Path) {
    let text = egui::RichText::new(shown_path(path)).color(THEME.text_muted).size(11.0);
    ui.add(egui::Label::new(text).truncate());
}

/// "More": the rarer actions in a menu.
pub(super) fn more_menu(ui: &mut Ui, items: impl FnOnce(&mut Ui)) {
    let button = menu_chip(ui, tr!("Ещё", "More", "更多"), 0);
    egui::Popup::from_toggle_button_response(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(220.0);
            ui.spacing_mut().button_padding = Vec2::new(8.0, 5.0);
            items(ui);
        });
}

/// One action of a menu: an icon (or an empty space as wide) and its name. A click closes the
/// menu.
pub(super) fn menu_item(ui: &mut Ui, icon: Option<ImageSource<'static>>, label: &str) -> Response {
    let color = if icon.is_some() {
        THEME.text_secondary
    } else {
        Color32::TRANSPARENT
    };
    menu_button(ui, icon.unwrap_or(ICON_DOT), color, label.into())
}

/// The same for an action that deletes.
pub(super) fn menu_delete_item(ui: &mut Ui, label: &str) -> Response {
    let text = egui::RichText::new(label).color(THEME.accent_rose);
    menu_button(ui, ICON_TRASH, THEME.accent_rose, text)
}

fn menu_button(ui: &mut Ui, icon: ImageSource<'static>, icon_color: Color32, text: egui::RichText) -> Response {
    let image = egui::Image::new(icon)
        .tint(icon_color)
        .fit_to_exact_size(Vec2::splat(14.0));
    // The empty text at the right end keeps the icon and the name at the left one.
    let button = egui::Button::image_and_text(image, text).right_text("").frame(false);
    let response = ui.add_sized([ui.available_width(), 26.0], button);
    if response.clicked() {
        ui.close();
    }
    response
}

/// Rows "name, value" of a card. A value too long for a narrow column is cut with "…" instead
/// of widening the card past the column.
pub(super) fn details_grid(ui: &mut Ui, id: &str, rows: &[(&str, String, Color32)]) {
    egui::Grid::new(id).num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
        for (label, value, color) in rows {
            ui.label(egui::RichText::new(*label).color(THEME.text_muted));
            ui.add(egui::Label::new(egui::RichText::new(value).color(*color)).truncate());
            ui.end_row();
        }
    });
}

/// The page while there is nothing in the list: what would be here, and a way to begin.
pub(super) fn empty_page(
    ui: &mut Ui,
    icon: ImageSource<'static>,
    title: &str,
    text: &str,
    button: impl FnOnce(&mut Ui),
) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(14), tint(THEME.accent_cyan));
        egui::Image::new(icon)
            .tint(THEME.accent_cyan)
            .paint_at(ui, rect.shrink(14.0));
        ui.add_space(14.0);
        ui.label(egui::RichText::new(title).color(THEME.text_primary).size(18.0).strong());
        ui.add_space(4.0);
        cap_width(ui, 420.0);
        let text = egui::RichText::new(text).color(THEME.text_muted).size(13.0);
        ui.add(egui::Label::new(text).halign(egui::Align::Center).wrap());
        ui.add_space(14.0);
        button(ui);
    });
}

// ----- The mods -----

/// A mod of the open modpack or save.
pub(super) struct ModLine<'a> {
    pub listed: ListedMod<'a>,
    /// Its place in the load order; an enabled mod that the save doesn't have gets none.
    pub number: Option<usize>,
    /// A word next to the name ("disabled").
    pub note: Option<(&'static str, Color32)>,
}

/// The mods of the open modpack or save.
pub(super) struct PackMods<'a> {
    /// The name of the modpack or save.
    pub of: &'a str,
    /// What the list is called.
    pub title: &'static str,
    pub lines: Vec<ModLine<'a>>,
    pub missing: MissingMods,
}

/// A mod of the list as found on disk, or what is known about one that isn't there.
struct Found<'a> {
    on_disk: Option<&'a ModInfo>,
    name: String,
    /// Its Workshop page.
    item: Option<String>,
    /// That page is removed or hidden.
    gone: bool,
}

fn find<'a>(app: &'a App, listed: &ListedMod) -> Found<'a> {
    if let Some(m) = app.find_mod(listed.id) {
        return Found {
            on_disk: Some(m),
            name: m.name.clone(),
            item: None,
            gone: false,
        };
    }
    let item = app.workshop_id_for(listed.id, listed.steam_id, listed.name);
    let name = listed.name.unwrap_or(listed.id);
    // Kept as "workshop.<ID>": the title Steam (or the Workshop database) has.
    let title = item
        .as_deref()
        .filter(|_| name.starts_with("workshop."))
        .and_then(|ws| {
            app.ws_item_titles.get(ws).cloned().or_else(|| {
                let index = app.workshop_index.as_ref()?;
                index.name_for_id(ws).map(str::to_string)
            })
        });
    Found {
        on_disk: None,
        name: title.unwrap_or_else(|| name.to_string()),
        gone: item.as_deref().is_some_and(|ws| app.workshop_item_gone(ws)),
        item,
    }
}

impl PackMods<'_> {
    /// Asks Steam once about the missing ones: the ones removed from the Workshop aren't
    /// offered for download.
    fn check_missing(&self, app: &App, actions: &mut Vec<ModsAction>) {
        let new = |item: &&String| !app.ws_item_checked.contains(*item);
        let items: Vec<String> = self.missing.items.iter().filter(new).cloned().collect();
        if !items.is_empty() {
            actions.push(ModsAction::CheckWorkshop(items));
        }
    }

    /// The card with the mods that are not on disk: how many, and ways to get them. `removed`:
    /// what to do about the ones that are no longer on the Workshop.
    pub(super) fn missing_card(&self, app: &App, ui: &mut Ui, removed: &str, actions: &mut Vec<ModsAction>) {
        let missing = &self.missing;
        if missing.total == 0 {
            return;
        }
        let t = app.i18n;
        self.check_missing(app, actions);
        full_card(ui, |ui| {
            ui.label(
                egui::RichText::new(fmt(
                    t.get(TranslationKey::SetsMissingTitle),
                    &[&missing.total.to_string()],
                ))
                .color(THEME.accent_rose)
                .strong(),
            );
            if missing.gone > 0 {
                let text = tr!(
                    "Удалены из Workshop: {} — их уже не скачать. {}",
                    "Removed from the Workshop: {}, they can't be downloaded any more. {}",
                    "已从创意工坊移除：{} 个，无法再下载。{}",
                    missing.gone,
                    removed
                );
                ui.add(egui::Label::new(egui::RichText::new(text).color(THEME.accent_amber).size(12.0)).wrap());
            }
            hint(ui, t.get(TranslationKey::SetsMissingHint));
            // Mods without a Workshop link: the database finds most of them (D1).
            let no_link = missing.total.saturating_sub(missing.items.len() + missing.gone);
            if workshop_links_hint(ui, t, no_link, app.workshop_index.is_some(), app.workshop_index_busy()) {
                actions.push(ModsAction::DownloadWorkshopDb);
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                let busy = app.steam_busy();
                let key = if app.steamcmd_active() {
                    TranslationKey::SetsBtnDownloadMissing
                } else {
                    TranslationKey::SetsBtnSubscribeMissing
                };
                let label = fmt(t.get(key), &[&missing.items.len().to_string()]);
                let can = !missing.items.is_empty() && !busy;
                if button_if(ui, can, Some(ICON_STEAM), &label, ButtonStyle::Secondary).clicked() {
                    actions.push(ModsAction::Subscribe(missing.items.clone()));
                }
                let by_name = missing.wanted.len();
                let label = fmt(t.get(TranslationKey::NameSearchBtn), &[&by_name.to_string()]);
                if by_name > 0
                    && secondary_button_icon(ui, ICON_SEARCH, &label)
                        .on_hover_text(t.get(TranslationKey::NameSearchBtnHint))
                        .clicked()
                {
                    actions.push(ModsAction::FindByName(self.of.to_string(), missing.wanted.clone()));
                }
                if secondary_button_icon(ui, ICON_REFRESH, t.get(TranslationKey::BtnRescanMods)).clicked() {
                    actions.push(ModsAction::Rescan);
                }
                if busy {
                    ui.spinner();
                }
            });
        });
    }

    /// Where to get a mod that is not on disk: its Workshop page, or a search by its name.
    fn get_button(&self, app: &App, ui: &mut Ui, listed: &ListedMod, found: &Found, actions: &mut Vec<ModsAction>) {
        let t = app.i18n;
        let size = Vec2::splat(14.0);
        if let Some(item) = &found.item {
            if icon_button(ui, ICON_STEAM, size, THEME.text_muted)
                .on_hover_text(t.get(TranslationKey::SetsOpenWorkshop))
                .clicked()
            {
                open_in_workshop_tab(ui.ctx(), item);
            }
        } else if !listed.id.to_lowercase().starts_with("ludeon.rimworld")
            && icon_button(ui, ICON_SEARCH, size, THEME.text_muted)
                .on_hover_text(t.get(TranslationKey::NameSearchRowHint))
                .clicked()
        {
            let wanted = app.missing_mods(std::iter::once(*listed)).wanted;
            actions.push(ModsAction::FindByName(self.of.to_string(), wanted));
        }
    }

    /// The mods as a card under the details, for a window with no room for the column.
    pub(super) fn card(&self, app: &App, ui: &mut Ui, actions: &mut Vec<ModsAction>) {
        // Inside a scrolling column the height is unlimited: keep the list to the window.
        let max_h = ui
            .available_height()
            .min(ui.ctx().content_rect().height() * 0.7)
            .max(240.0);
        full_card(ui, |ui| {
            group_title(ui, &format!("{} ({})", self.title, self.numbered()));
            let row_h = badge_height(ui).ceil();
            ui.spacing_mut().item_spacing.y = 0.0;
            // Every modpack and save starts at the top of its list.
            egui::ScrollArea::vertical()
                .id_salt(("pack_mods_scroll", self.of))
                .auto_shrink([false, false])
                .max_height(max_h)
                .show_rows(ui, row_h, self.lines.len(), |ui, range| {
                    for line in &self.lines[range] {
                        fixed_row(ui, row_h, |ui| self.card_row(app, ui, line, actions));
                    }
                });
        });
    }

    fn card_row(&self, app: &App, ui: &mut Ui, line: &ModLine, actions: &mut Vec<ModsAction>) {
        let found = find(app, &line.listed);
        // Numbers in a fixed right-aligned column, so names line up past row 9.
        number(ui, line.number, Vec2::new(30.0, 20.0));
        let color = if line.number.is_some() {
            THEME.text_primary
        } else {
            THEME.text_muted
        };
        let missing = found.on_disk.is_none();
        let tag = if missing {
            Some(missing_tag(app, &found))
        } else {
            line.note
        };
        // Room for the Workshop or search button too.
        let buttons = if missing { 28.0 } else { 0.0 };
        name_with_tag(ui, &found.name, 12.0, color, tag, buttons);
        if missing {
            self.get_button(app, ui, &line.listed, &found, actions);
        }
    }

    /// The mods as a full-height column: numbered rows like the active list on the Mods tab
    /// (icon, name, categories, "up to 1.6"); a mod that isn't on disk is marked, with its
    /// Workshop page or a search by its name.
    fn column(&self, app: &App, ui: &mut Ui, actions: &mut Vec<ModsAction>) {
        let t = app.i18n;
        let game_mm = app.steam_paths.game_major_minor();
        let mut icons = Vec::new();
        self.check_missing(app, actions);
        egui::Frame {
            inner_margin: egui::Margin::same(0),
            ..raised_frame(8)
        }
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(ui.available_height());
            // Header like the Mods tab's panels: title, count, what's missing.
            ui.horizontal(|ui| {
                ui.set_height(44.0);
                ui.add_space(14.0);
                let title = egui::RichText::new(self.title).color(THEME.text_secondary);
                ui.label(title.size(12.0).strong());
                let count = egui::RichText::new(self.numbered().to_string()).color(THEME.text_muted);
                ui.label(count.size(12.0));
                if self.missing.total > 0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        let text = fmt(
                            t.get(TranslationKey::SetsMissingShort),
                            &[&self.missing.total.to_string()],
                        );
                        tag(ui, &text, THEME.accent_rose);
                    });
                }
            });
            let rows_h = (ui.available_height() - 8.0).max(120.0);
            let row = super::view_mods::mod_row_frame(false, false, false);
            let content_h = super::view_mods::row_content_height(ui);
            let row_h = content_h + row.total_margin().sum().y;
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(8, 0))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("pack_mods_column_scroll", self.of))
                        .auto_shrink([false, false])
                        .max_height(rows_h)
                        .show_rows(ui, row_h, self.lines.len(), |ui, range| {
                            for line in &self.lines[range] {
                                row.show(ui, |ui| {
                                    fixed_row(ui, content_h, |ui| {
                                        self.column_row(app, ui, line, game_mm.as_deref(), &mut icons, actions);
                                    });
                                });
                            }
                        });
                });
        });
        if !icons.is_empty() {
            actions.push(ModsAction::LoadIcons(icons));
        }
    }

    fn column_row(
        &self,
        app: &App,
        ui: &mut Ui,
        line: &ModLine,
        game_mm: Option<&str>,
        icons: &mut Icons,
        actions: &mut Vec<ModsAction>,
    ) {
        let t = app.i18n;
        let found = find(app, &line.listed);
        number(ui, line.number, Vec2::new(28.0, 22.0));
        let Some(m) = found.on_disk else {
            // The name its file kept, a red mark, and where to get it.
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            ui.painter()
                .rect_filled(icon, CornerRadius::same(4), tint(THEME.accent_rose));
            egui::Image::new(ICON_STATUS_NOT_ON_DISK)
                .tint(THEME.accent_rose)
                .paint_at(ui, icon.shrink(3.0));
            let tag = Some(missing_tag(app, &found));
            let (name, tag) = name_with_tag(ui, &found.name, 14.0, THEME.text_secondary, tag, 28.0);
            name.on_hover_text(line.listed.id);
            if let Some(tag) = tag.filter(|_| found.gone) {
                tag.on_hover_text(tr!(
                    "Автор удалил мод или скрыл его — скачать его нельзя. Поищите замену: другую версию этого мода.",
                    "The author removed or hid it: it can't be downloaded. Look for a replacement: another version of this mod.",
                    "作者已删除或隐藏该模组，无法下载。请换用该模组的替代版本。"
                ));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.get_button(app, ui, &line.listed, &found, actions);
            });
            return;
        };
        mod_icon(app, ui, m, icons);
        let color = if line.number.is_some() {
            THEME.text_primary
        } else {
            THEME.text_muted
        };
        let (name, _) = name_with_tag(ui, &found.name, 14.0, color, line.note, 0.0);
        name.on_hover_text(&m.package_id);
        super::view_mods::category_badges(ui, &m.categories, t, 2);
        super::view_mods::version_badge(ui, m, game_mm, app.mod_updates.as_ref(), t);
    }

    /// Mods of the modpack or save itself, without the ones a save doesn't have.
    fn numbered(&self) -> usize {
        self.lines.iter().filter(|line| line.number.is_some()).count()
    }
}

/// The icon of a mod in a row.
pub(super) fn mod_icon(app: &App, ui: &mut Ui, m: &ModInfo, icons: &mut Icons) {
    let key = m.package_id.to_lowercase();
    let texture = app.mod_textures.get(&key);
    if texture.is_none() {
        icons.push((key, m.preview_path.clone()));
    }
    super::view_mods::render_mod_icon_pill(
        ui,
        m.categories.first().copied(),
        crate::models::is_protected_package_id(&m.package_id),
        texture.and_then(|t| t.as_ref()),
    );
}

/// Height of a `wide_row`.
pub(super) fn wide_row_height(ui: &Ui) -> f32 {
    super::view_mods::row_content_height(ui) + 10.0
}

/// A row of a list: `end` is drawn first, from the right, then `start` in what it leaves. One
/// that takes clicks lights up under the mouse.
pub(super) fn wide_row(
    ui: &mut Ui,
    lit: bool,
    sense: Sense,
    end: impl FnOnce(&mut Ui),
    start: impl FnOnce(&mut Ui),
) -> Response {
    let size = Vec2::new(ui.available_width(), wide_row_height(ui));
    let (rect, mut response) = ui.allocate_exact_size(size, sense);
    if sense.senses_click() {
        response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let fill = if lit || (sense.senses_click() && response.hovered()) {
        THEME.bg_surface_hover
    } else {
        THEME.bg_card
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    let inside = egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(10.0, 0.0)));
    let mut row = ui.new_child(inside.layout(egui::Layout::right_to_left(egui::Align::Center)));
    row.spacing_mut().item_spacing.x = 8.0;
    // A click on the text is a click on the row.
    row.style_mut().interaction.selectable_labels = false;
    end(&mut row);
    row.with_layout(egui::Layout::left_to_right(egui::Align::Center), start);
    response
}

/// Shows at the end of a row whether what belongs to it is shown under it.
pub(super) fn fold_mark(ui: &mut Ui, open: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    chevron(ui, rect.center(), open, THEME.text_muted);
}

/// A row that shows on a click what belongs to it.
pub(super) fn fold_row(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    end: impl FnOnce(&mut Ui),
    start: impl FnOnce(&mut Ui),
    contents: impl FnOnce(&mut Ui),
) {
    let id = ui.make_persistent_id(id);
    let open = ui.data(|d| d.get_temp(id).unwrap_or(false));
    let end = |ui: &mut Ui| {
        fold_mark(ui, open);
        end(ui);
    };
    if wide_row(ui, open, Sense::click(), end, start).clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
    if open {
        under_row(ui, 10, contents);
    }
}

/// What belongs to an open row, `left` points from its edge.
pub(super) fn under_row(ui: &mut Ui, left: i8, contents: impl FnOnce(&mut Ui)) {
    let inside = egui::Margin {
        left,
        right: 10,
        top: 4,
        bottom: 10,
    };
    egui::Frame::NONE.inner_margin(inside).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        contents(ui);
    });
}

/// Small text at the end of a row.
pub(super) fn row_end(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(egui::RichText::new(text).color(color).size(12.0));
}

/// The name in a row, cut with "…" where the row ends.
pub(super) fn row_name(ui: &mut Ui, name: &str, color: Color32) {
    ui.add(egui::Label::new(egui::RichText::new(name).color(color).size(13.0)).truncate());
}

/// One row of a mods list, always this tall. A tag would make its row taller than the others,
/// and a long list shakes then: `show_rows` works from one height for all rows.
fn fixed_row(ui: &mut Ui, height: f32, contents: impl FnOnce(&mut Ui)) {
    let size = Vec2::new(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    contents(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout)));
}

/// "12." in a fixed right-aligned place, so the names line up.
fn number(ui: &mut Ui, number: Option<usize>, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if let Some(n) = number {
        let font = egui::FontId::proportional(12.0);
        let align = egui::Align2::RIGHT_CENTER;
        ui.painter()
            .text(rect.right_center(), align, format!("{n}."), font, THEME.text_muted);
    }
}

fn missing_tag(app: &App, found: &Found) -> (&'static str, Color32) {
    let text = if found.gone {
        tr!("удалён из Workshop", "removed from the Workshop", "已从创意工坊移除")
    } else {
        app.i18n.get(TranslationKey::ModsNotOnDisk)
    };
    (text, THEME.accent_rose)
}

/// A mod's name and a word next to it. A long name is cut with "…", so that the word and
/// `room` more points after it always fit.
pub(super) fn name_with_tag(
    ui: &mut Ui,
    name: &str,
    size: f32,
    color: Color32,
    word: Option<(&str, Color32)>,
    room: f32,
) -> (Response, Option<Response>) {
    let gap = ui.spacing().item_spacing.x;
    let word_w = word.map_or(0.0, |(text, _)| badge_width(ui, text) + gap);
    let max = (ui.available_width() - word_w - room).max(40.0);
    let name = ui
        .scope(|ui| {
            ui.set_max_width(max);
            ui.add(egui::Label::new(egui::RichText::new(name).color(color).size(size)).truncate())
        })
        .inner;
    (name, word.map(|(text, color)| tag(ui, text, color)))
}
