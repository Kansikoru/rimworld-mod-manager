//! "Workshop" tab: RimWorld's Steam Workshop inside the manager — search, sort, game
//! version, cards with previews, the picked mod's description, and "Download" (a Steam
//! subscription or SteamCMD, as set in Settings).

use eframe::egui::{self, Color32, CornerRadius, Sense, Stroke, Ui, Vec2};
use std::collections::{HashMap, HashSet};

use super::components::*;
use super::icons::*;
use super::theme::THEME;
use crate::app::{workshop_id_of, App};
use crate::i18n::{fmt, I18n, TranslationKey};
use crate::workshop_browse::{human_size, short_count, BrowseSort, Section, WorkshopItem, PER_PAGE};

const CARD_W: f32 = 210.0;
const GAP: f32 = 10.0;
const THUMB_W: u32 = 320;
const BIG_W: u32 = 640;
/// A type tag as shown: translated, the Workshop's own word otherwise.
fn tag_name(tag: &str) -> &'static str {
    match tag {
        "Mod" => crate::i18n::tr!("Мод", "Mod", "模组"),
        "Translation" => crate::i18n::tr!("Перевод", "Translation", "翻译"),
        "Scenario" => crate::i18n::tr!("Сценарий", "Scenario", "剧本"),
        _ => "?",
    }
}

enum WsAction {
    Section(Section),
    /// A type tag on / off.
    ToggleTag(String),
    ClearTags,
    ImportCollection(String),
    Search,
    Sort(BrowseSort),
    Version(Option<String>),
    Page(u32),
    Select(Option<String>),
    Download(String),
    DownloadMany(Vec<String>),
    /// A collection and what is missing of it.
    DownloadCollection(String, Vec<String>),
    RememberCollection(String),
    ForgetCollection(String),
    AcceptChanges(String),
    DeleteCollection(String),
    Console,
}

/// What a card or the details show about an item being on disk.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Have {
    No,
    Installed,
    Requested,
}

fn sort_label(t: I18n, sort: BrowseSort) -> &'static str {
    t.get(match sort {
        BrowseSort::TrendWeek => TranslationKey::WsSortTrendWeek,
        BrowseSort::TrendMonth => TranslationKey::WsSortTrendMonth,
        BrowseSort::MostSubscribed => TranslationKey::WsSortMostSubscribed,
        BrowseSort::Recent => TranslationKey::WsSortRecent,
        BrowseSort::Updated => TranslationKey::WsSortUpdated,
    })
}

/// Versions oldest first: "1.5, 1.6, 1.7".
fn sorted_versions(versions: &[String]) -> Vec<String> {
    let mut v = versions.to_vec();
    v.sort_by_key(|s| s.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>());
    v
}

pub fn render_workshop_view(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let content_width = ui.available_width();
    app.ensure_workshop_loaded();
    app.ensure_collection_mods();
    page_title(ui, t.get(TranslationKey::WsTitle));
    hint(ui, t.get(TranslationKey::WsHint));
    ui.add_space(8.0);

    let mut actions = Vec::new();
    render_toolbar(app, ui, &mut actions);
    ui.add_space(8.0);

    // Previews first (they need `app` mutably), then everything is drawn from `&App`.
    let mut thumbs: HashMap<String, egui::TextureHandle> = HashMap::new();
    let urls: Vec<(String, String)> = app
        .workshop
        .items
        .iter()
        .filter_map(|i| i.preview_url.clone().map(|u| (i.id.clone(), u)))
        .collect();
    for (id, url) in urls {
        if let Some(tex) = app.workshop_preview(&url, THUMB_W) {
            thumbs.insert(id, tex);
        }
    }
    let big = app
        .workshop
        .selected
        .as_ref()
        .and_then(|id| app.workshop.items.iter().find(|i| &i.id == id))
        .and_then(|i| i.preview_url.clone())
        .and_then(|url| app.workshop_preview(&url, BIG_W));
    let installed = app.installed_workshop_ids();

    let narrow = content_width < NARROW_TWO_COLUMNS;
    let selected = app
        .workshop
        .selected
        .as_ref()
        .and_then(|id| app.workshop.items.iter().find(|i| &i.id == id));
    if narrow {
        // One column: the list, or the picked mod with "Back to the list".
        if let Some(item) = selected {
            if secondary_button_icon(ui, ICON_CLOSE, t.get(TranslationKey::WsBack)).clicked() {
                actions.push(WsAction::Select(None));
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("ws_details_narrow")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    render_details(app, ui, item, big.as_ref(), &installed, &mut actions)
                });
        } else {
            render_grid(app, ui, content_width, &thumbs, &installed, &mut actions);
        }
    } else {
        let height = ui.available_height();
        let right_w = (content_width * 0.38).clamp(300.0, 460.0);
        let left_w = content_width - right_w - 16.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    render_grid(app, ui, left_w, &thumbs, &installed, &mut actions);
                },
            );
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    match selected {
                        Some(item) => {
                            egui::ScrollArea::vertical()
                                .id_salt("ws_details")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    render_details(app, ui, item, big.as_ref(), &installed, &mut actions)
                                });
                        }
                        None => {
                            let hint = match app.workshop.query.section {
                                Section::Mods => TranslationKey::WsPickHint,
                                Section::Collections | Section::Downloaded => TranslationKey::WsPickCollectionHint,
                            };
                            // A seasonal scene as tall as the column, else a plain card.
                            let size = Vec2::new(ui.available_width(), ui.available_height().min(height));
                            if !crate::ui::seasons::empty_scene(ui, size, t.get(hint)) {
                                card_container(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(egui::RichText::new(t.get(hint)).color(THEME.text_muted));
                                });
                            }
                        }
                    }
                },
            );
        });
    }
    apply(app, actions);
}

fn apply(app: &mut App, actions: Vec<WsAction>) {
    for action in actions {
        match action {
            WsAction::Section(s) => app.set_workshop_section(s),
            WsAction::ImportCollection(id) => app.import_workshop_collection(&id),
            WsAction::Search => app.search_workshop_tab(),
            WsAction::Sort(sort) => {
                app.workshop.query.sort = sort;
                app.search_workshop_tab();
            }
            WsAction::Version(v) => {
                app.workshop.query.version = v;
                app.search_workshop_tab();
            }
            WsAction::ToggleTag(tag) => {
                if let Some(i) = app.workshop.query.tags.iter().position(|t| *t == tag) {
                    app.workshop.query.tags.remove(i);
                } else {
                    app.workshop.query.tags.push(tag);
                }
                app.search_workshop_tab();
            }
            WsAction::ClearTags => {
                app.workshop.query.tags.clear();
                app.workshop.query.version = None;
                app.search_workshop_tab();
            }
            WsAction::Page(p) => app.workshop_page(p),
            WsAction::Select(id) => app.workshop.selected = id,
            WsAction::Download(id) => app.download_workshop_item(&id),
            WsAction::DownloadMany(ids) => app.download_workshop_items(ids),
            WsAction::DownloadCollection(id, missing) => app.download_collection(&id, missing),
            WsAction::RememberCollection(id) => app.remember_collection(&id),
            WsAction::ForgetCollection(id) => app.forget_downloaded_collection(&id),
            WsAction::AcceptChanges(id) => app.accept_collection_changes(&id),
            WsAction::DeleteCollection(id) => {
                app.request_pack_delete(crate::app::pack_delete::Pack::Collection(id));
            }
            WsAction::Console => app.open_steamcmd_console(),
        }
    }
}

fn render_toolbar(app: &mut App, ui: &mut Ui, actions: &mut Vec<WsAction>) {
    let t = app.i18n;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        // Mods / Collections / Downloaded: chips like the filters of the Mods tab, the picked
        // one on the accent tint (the filled color stays for the one main button).
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let downloaded = crate::i18n::tr!("Скачанные", "Downloaded", "已下载");
            for (section, name) in [
                (Section::Mods, t.get(TranslationKey::WsSectionMods)),
                (Section::Collections, t.get(TranslationKey::WsSectionCollections)),
                (Section::Downloaded, downloaded),
            ] {
                let button = chip(ui, None, name, 0, app.workshop.query.section == section);
                let button = if section == Section::Downloaded {
                    button.on_hover_text(crate::i18n::tr!(
                        "Коллекции, которые вы скачивали через менеджер",
                        "The collections you downloaded with the manager",
                        "您通过管理器下载的合集"
                    ))
                } else {
                    button
                };
                if button.clicked() {
                    actions.push(WsAction::Section(section));
                }
            }
        });
        let placeholder = match app.workshop.query.section {
            Section::Mods => TranslationKey::WsSearch,
            Section::Collections | Section::Downloaded => TranslationKey::WsSearchCollections,
        };
        const SEARCH_MIN: f32 = 180.0;
        const SEARCH_FRAME: f32 = 2.0;
        if ui.available_size_before_wrap().x < SEARCH_MIN + SEARCH_FRAME {
            ui.end_row();
        }
        let field_w = (ui.available_size_before_wrap().x - SEARCH_FRAME).clamp(SEARCH_MIN, 340.0);
        if search_input_width(ui, &mut app.workshop.search, t.get(placeholder), field_w) {
            actions.push(WsAction::Search);
        }
        if secondary_button_icon(ui, ICON_SEARCH, t.get(TranslationKey::WsBtnSearch)).clicked() {
            actions.push(WsAction::Search);
        }
        // A search is sorted by relevance: the sort applies to the catalog.
        let browsing = app.workshop.query.section != Section::Downloaded;
        // As wide as its longest name; on the next line when that doesn't fit on this one (a
        // row doesn't wrap a combo box by itself).
        let font = egui::TextStyle::Button.resolve(ui.style());
        let name_w = |sort| {
            let galley = ui
                .painter()
                .layout_no_wrap(sort_label(t, sort).to_string(), font.clone(), THEME.text_primary);
            galley.size().x
        };
        let sort_w = BrowseSort::ALL.into_iter().map(name_w).fold(0.0, f32::max) + 40.0;
        let sort_w = sort_w.max(200.0);
        if ui.available_size_before_wrap().x < sort_w + 8.0 {
            ui.end_row();
        }
        ui.add_enabled_ui(browsing && app.workshop.query.text.is_empty(), |ui| {
            let combo = egui::ComboBox::from_id_salt("ws_sort")
                .selected_text(chip_text(sort_label(t, app.workshop.query.sort)))
                .width(sort_w)
                .wrap_mode(egui::TextWrapMode::Extend);
            chip_combo(ui, combo, |ui| {
                for sort in BrowseSort::ALL {
                    if ui
                        .selectable_label(app.workshop.query.sort == sort, sort_label(t, sort))
                        .clicked()
                    {
                        actions.push(WsAction::Sort(sort));
                    }
                }
            });
        });
        // Every RimWorld Workshop tag in one menu: the item types (any number), then the game
        // version (one). The button shows how many are on.
        let chosen = app.workshop.query.tags.len() + usize::from(app.workshop.query.version.is_some());
        let tags_btn = menu_chip(ui, crate::i18n::tr!("Теги", "Tags", "标签"), chosen);
        egui::Popup::from_toggle_button_response(&tags_btn)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_max_width(320.0);
                ui.label(
                    egui::RichText::new(crate::i18n::tr!("ТИП", "TYPE", "类型"))
                        .color(THEME.text_muted)
                        .size(11.0)
                        .strong(),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for tag in crate::workshop_browse::TYPE_TAGS {
                        let on = app.workshop.query.tags.iter().any(|t| t == tag);
                        if chip(ui, None, tag_name(tag), 0, on).clicked() {
                            actions.push(WsAction::ToggleTag(tag.to_string()));
                        }
                    }
                });
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(crate::i18n::tr!("Версия игры", "Game version", "游戏版本"))
                        .color(THEME.text_muted)
                        .size(12.0)
                        .strong(),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    if chip(
                        ui,
                        None,
                        t.get(TranslationKey::WsAnyVersion),
                        0,
                        app.workshop.query.version.is_none(),
                    )
                    .clicked()
                    {
                        actions.push(WsAction::Version(None));
                    }
                    for v in crate::workshop_browse::VERSION_TAGS {
                        let on = app.workshop.query.version.as_deref() == Some(v);
                        if chip(ui, None, v, 0, on).clicked() {
                            actions.push(WsAction::Version(Some(v.to_string())));
                        }
                    }
                });
                if chosen > 0 {
                    ui.add_space(8.0);
                    if small_button(
                        ui,
                        crate::i18n::tr!("Сбросить теги", "Clear tags", "清除标签"),
                        ButtonStyle::Secondary,
                    )
                    .clicked()
                    {
                        actions.push(WsAction::ClearTags);
                    }
                }
            });
        if app.steamcmd_active()
            && secondary_button_icon(ui, ICON_STEAM, t.get(TranslationKey::SteamCmdConsole)).clicked()
        {
            actions.push(WsAction::Console);
        }
        if app.workshop_loading() {
            ui.spinner();
        }
    });
}

/// The Workshop item is on disk: by its ID, or by its package ID from the Workshop database
/// (a copy in a folder with another name).
fn on_disk(app: &App, installed: &HashSet<String>, id: &str) -> bool {
    installed.contains(id)
        || app
            .workshop_index
            .as_ref()
            .and_then(|idx| idx.package_for_id(id))
            .is_some_and(|pkg| app.find_mod(pkg).is_some())
}

/// A collection's items on disk and the ones neither on disk nor being downloaded now.
fn collection_state(app: &App, installed: &HashSet<String>, item: &WorkshopItem) -> (usize, Vec<String>) {
    let mut have = 0;
    let mut missing = Vec::new();
    for id in &item.children {
        if on_disk(app, installed, id) {
            have += 1;
        } else if !(app.steam_busy() && app.workshop.requested.contains(id)) {
            missing.push(id.clone());
        }
    }
    (have, missing)
}

fn have(item: &WorkshopItem, installed: &HashSet<String>, app: &App) -> Have {
    if installed.contains(&item.id) {
        Have::Installed
    } else if app.workshop.requested.contains(&item.id) {
        Have::Requested
    } else {
        Have::No
    }
}

fn render_grid(
    app: &App,
    ui: &mut Ui,
    max_width: f32,
    thumbs: &HashMap<String, egui::TextureHandle>,
    installed: &HashSet<String>,
    actions: &mut Vec<WsAction>,
) {
    let t = app.i18n;
    if let Some(e) = &app.workshop.error {
        card_container(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(fmt(t.get(TranslationKey::WsError), &[e])).color(THEME.accent_rose),
                )
                .wrap(),
            );
            if crate::workshop_browse::is_server_error(e) {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(t.get(TranslationKey::WsSteamServerError))
                            .color(THEME.text_secondary)
                            .size(13.0),
                    )
                    .wrap(),
                );
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if button_if(
                    ui,
                    !app.workshop_loading(),
                    Some(ICON_REFRESH),
                    t.get(TranslationKey::WsRetry),
                    ButtonStyle::Secondary,
                )
                .clicked()
                {
                    actions.push(WsAction::Page(app.workshop.query.page));
                }
                if secondary_button(ui, t.get(TranslationKey::WsOpenInBrowser)).clicked() {
                    open_external(crate::workshop_browse::browse_url(&app.workshop.query));
                }
                if app.workshop_loading() {
                    ui.spinner();
                }
            });
        });
        // Another page may open.
        if app.workshop.query.page > 1 {
            render_pager(app, ui, actions);
        }
        return;
    }
    if app.workshop.items.is_empty() {
        if !app.workshop_loading() {
            let text = if app.workshop.query.section == Section::Downloaded && app.workshop.query.text.is_empty() {
                crate::i18n::tr!(
                    "Здесь появятся коллекции, которые вы скачаете: их можно докачать, сохранить как сборку или открыть снова.",
                    "The collections you download appear here: to download the rest, save as a modpack or open again.",
                    "您下载的合集会显示在这里：可以继续下载、保存为模组列表或再次打开。"
                )
            } else {
                t.get(TranslationKey::WsEmpty)
            };
            ui.add(egui::Label::new(egui::RichText::new(text).color(THEME.text_muted)).wrap());
        }
        // A page past the end of the list: the way back.
        if app.workshop.query.page > 1 {
            render_pager(app, ui, actions);
        }
        return;
    }

    let pager_h = 44.0;
    egui::ScrollArea::vertical()
        .id_salt((
            "ws_grid",
            app.workshop.query.section as u8,
            app.workshop.query.page,
            &app.workshop.query.text,
        ))
        .auto_shrink([false, false])
        .max_height((ui.available_height() - pager_h).max(120.0))
        .show(ui, |ui| {
            let width = ui.available_width().min(max_width);
            let cols = (((width + GAP) / (CARD_W + GAP)).floor() as usize).max(1);
            let card_w = ((width - GAP * (cols as f32 - 1.0)) / cols as f32).floor();
            for row in app.workshop.items.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    for item in row {
                        let selected = app.workshop.selected.as_deref() == Some(item.id.as_str());
                        let state = if item.is_collection {
                            CardState::Collection(collection_state(app, installed, item).0)
                        } else {
                            CardState::Mod(have(item, installed, app))
                        };
                        if card(ui, t, item, thumbs.get(&item.id), card_w, selected, state).clicked() {
                            actions.push(WsAction::Select(Some(item.id.clone())));
                        }
                    }
                });
                ui.add_space(GAP);
            }
        });

    render_pager(app, ui, actions);
}

/// Under the list: the previous page, the number of this one (another can be typed), the next.
fn render_pager(app: &App, ui: &mut Ui, actions: &mut Vec<WsAction>) {
    if app.workshop.query.section == Section::Downloaded {
        return;
    }
    let t = app.i18n;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let page = app.workshop.query.page.max(1);
        let busy = app.workshop_loading();
        if ui
            .add_enabled_ui(page > 1 && !busy, |ui| {
                secondary_button(ui, t.get(TranslationKey::WsPrev))
            })
            .inner
            .clicked()
        {
            actions.push(WsAction::Page(page - 1));
        }
        let label = |ui: &mut Ui, text: &str| {
            if !text.trim().is_empty() {
                ui.label(egui::RichText::new(text.trim()).color(THEME.text_secondary));
            }
        };
        let (before, after) = t.get(TranslationKey::WsPage).split_once("{}").unwrap_or_default();
        label(ui, before);
        if let Some(typed) = ui.add_enabled_ui(!busy, |ui| page_field(ui, page)).inner {
            if typed != page {
                actions.push(WsAction::Page(typed));
            }
        }
        label(ui, after);
        if let Some(total) = app.workshop.pages {
            let of = crate::i18n::tr!("из {}", "of {}", "共 {} 页");
            label(ui, &fmt(of, &[&total.to_string()]));
        }
        // Steam didn't say how many there are: a full page means there's a next one.
        let more = app
            .workshop
            .pages
            .map_or(app.workshop.items.len() >= PER_PAGE, |total| page < total);
        if ui
            .add_enabled_ui(more && !busy, |ui| secondary_button(ui, t.get(TranslationKey::WsNext)))
            .inner
            .clicked()
        {
            actions.push(WsAction::Page(page + 1));
        }
        if app.workshop.source == crate::workshop_browse::Source::SteamClient {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(t.get(TranslationKey::WsViaSteamClient))
                    .color(THEME.text_muted)
                    .size(13.0),
            )
            .on_hover_text(t.get(TranslationKey::WsViaSteamClientHint));
        }
    });
}

/// The page's number in a field: empty once it is clicked, so the new one is just typed.
/// Returns what was typed, on Enter.
fn page_field(ui: &mut Ui, page: u32) -> Option<u32> {
    let id = egui::Id::unique("ws_page_field");
    let mut text = if ui.memory(|m| m.has_focus(id)) {
        ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default()
    } else {
        page.to_string()
    };
    let field = egui::Frame {
        inner_margin: egui::Margin::symmetric(8, 0),
        corner_radius: CornerRadius::same(6),
        fill: THEME.bg_dark,
        stroke: Stroke::new(1.0_f32, THEME.border_subtle),
        ..Default::default()
    }
    .show(ui, |ui| {
        ui.set_height(30.0);
        ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(id)
                .hint_text(egui::RichText::new(page.to_string()).color(THEME.text_muted))
                .frame(egui::Frame::NONE)
                .char_limit(4)
                .align(egui::Align2::CENTER_CENTER)
                .desired_width(40.0),
        )
    })
    .inner
    .on_hover_text(crate::i18n::tr!(
        "Напишите номер страницы и нажмите Enter",
        "Type a page number and press Enter",
        "输入页码并按回车键"
    ));
    if field.gained_focus() {
        text.clear();
    }
    text.retain(|c| c.is_ascii_digit());
    let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let typed = text.parse().ok().filter(|_| entered);
    ui.data_mut(|d| d.insert_temp(id, text));
    typed
}

/// A preview drawn into `rect` without stretching (letterboxed on the dark color).
fn paint_preview(ui: &Ui, rect: egui::Rect, tex: Option<&egui::TextureHandle>, rounding: CornerRadius) {
    ui.painter().rect_filled(rect, rounding, THEME.bg_dark);
    let Some(tex) = tex else { return };
    let size = tex.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let img_rect = egui::Rect::from_center_size(rect.center(), size * scale);
    ui.painter().image(
        tex.id(),
        img_rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// What a card says under the title: a mod's state, or how many of a collection's mods are on disk.
#[derive(Clone, Copy)]
enum CardState {
    Mod(Have),
    Collection(usize),
}

fn card(
    ui: &mut Ui,
    t: I18n,
    item: &WorkshopItem,
    thumb: Option<&egui::TextureHandle>,
    width: f32,
    selected: bool,
    state: CardState,
) -> egui::Response {
    let pad = 8.0;
    let preview_h = ((width - pad * 2.0) * 9.0 / 16.0).round();
    // Both lines under the picture as tall as the text of the settings makes them.
    let title_h = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(13.0)));
    let tags_h = badge_height(ui);
    let height = pad + preview_h + 8.0 + title_h + 4.0 + tags_h + pad;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let (fill, stroke) = if selected {
        (THEME.bg_surface_hover, Stroke::new(1.5_f32, THEME.accent_purple))
    } else if response.hovered() {
        (THEME.bg_surface_hover, Stroke::new(1.0_f32, THEME.border_strong))
    } else {
        (THEME.bg_card, Stroke::new(1.0_f32, THEME.border_subtle))
    };
    ui.painter()
        .rect(rect, CornerRadius::same(8), fill, stroke, egui::StrokeKind::Middle);

    let inner = rect.shrink(pad);
    let preview = egui::Rect::from_min_size(inner.min, Vec2::new(inner.width(), preview_h));
    paint_preview(ui, preview, thumb, CornerRadius::same(6));

    // Title, then subscribers and versions, then the state.
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(inner.min.x, preview.max.y + 8.0),
                inner.max,
            ))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.spacing_mut().item_spacing.y = 0.0;
    child.spacing_mut().interact_size.y = tags_h;
    child.add(
        egui::Label::new(
            egui::RichText::new(&item.title)
                .color(THEME.text_primary)
                .strong()
                .size(13.0),
        )
        .truncate()
        .selectable(false),
    );
    child.add_space(4.0);
    child.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let count = match state {
            CardState::Collection(_) => fmt(
                t.get(TranslationKey::WsCollectionMods),
                &[&item.children.len().to_string()],
            ),
            CardState::Mod(_) => short_count(item.subscriptions),
        };
        ui.add(egui::Label::new(egui::RichText::new(count).color(THEME.text_muted).size(11.0)).selectable(false));
        match state {
            CardState::Mod(Have::Installed) => {
                tag(ui, t.get(TranslationKey::WsInstalled), THEME.accent_emerald);
            }
            CardState::Mod(Have::Requested) => {
                tag(ui, t.get(TranslationKey::WsRequested), THEME.accent_cyan);
            }
            CardState::Collection(have) if have > 0 => {
                let total = item.children.len();
                let color = if have >= total {
                    THEME.accent_emerald
                } else {
                    THEME.accent_cyan
                };
                tag(ui, &format!("{have}/{total}"), color);
            }
            _ => {}
        }
        let (added, gone) = item.changes();
        if !added.is_empty() || !gone.is_empty() {
            let counts = [('+', added.len()), ('-', gone.len())];
            let shown = counts
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(sign, n)| format!("{sign}{n}"));
            tag(ui, &shown.collect::<Vec<_>>().join(" "), THEME.accent_amber);
        }
        for v in sorted_versions(&item.versions).iter().rev().take(2) {
            tag_if_fits(ui, v, THEME.accent_purple);
        }
    });
    response.on_hover_text(&item.title)
}

fn render_details(
    app: &App,
    ui: &mut Ui,
    item: &WorkshopItem,
    preview: Option<&egui::TextureHandle>,
    installed: &HashSet<String>,
    actions: &mut Vec<WsAction>,
) {
    if item.is_collection {
        render_collection_details(app, ui, item, preview, installed, actions);
        return;
    }
    let t = app.i18n;
    card_container(ui, |ui| {
        ui.set_width(ui.available_width());
        details_head(ui, item, preview);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let hint = if app.steamcmd_active() {
                t.get(TranslationKey::WsViaSteamCmd)
            } else {
                t.get(TranslationKey::WsViaSteam)
            };
            let all_dep_ids = app
                .workshop_index
                .as_ref()
                .map(|idx| idx.all_dependencies_of(&item.id))
                .unwrap_or_default();
            let is_dep_installed = |dep_id: &str| {
                installed.contains(dep_id)
                    || app.workshop.requested.contains(dep_id)
                    || app
                        .workshop_index
                        .as_ref()
                        .and_then(|idx| idx.package_for_id(dep_id))
                        .is_some_and(|pkg| app.find_mod(pkg).is_some())
            };
            let missing_deps: Vec<String> = all_dep_ids.into_iter().filter(|id| !is_dep_installed(id)).collect();

            match have(item, installed, app) {
                Have::Installed => {
                    tag(ui, t.get(TranslationKey::WsInstalled), THEME.accent_emerald);
                }
                Have::Requested => {
                    tag(ui, t.get(TranslationKey::WsRequested), THEME.accent_cyan);
                }
                Have::No => {
                    if button_if(
                        ui,
                        !app.steam_busy() && !app.checking_needs(),
                        Some(ICON_STEAM),
                        t.get(TranslationKey::WsDownload),
                        ButtonStyle::Primary,
                    )
                    .on_hover_text(hint)
                    .clicked()
                    {
                        actions.push(WsAction::Download(item.id.clone()));
                    }
                }
            }
            // "Download" asks about them by itself.
            if !missing_deps.is_empty() && have(item, installed, app) != Have::No {
                let label = fmt(
                    t.get(TranslationKey::WsDownloadWithDeps),
                    &[&missing_deps.len().to_string()],
                );
                if button_if(ui, !app.steam_busy(), Some(ICON_STEAM), &label, ButtonStyle::Secondary)
                    .on_hover_text(hint)
                    .clicked()
                {
                    actions.push(WsAction::DownloadMany(missing_deps));
                }
            }
            if secondary_button(ui, t.get(TranslationKey::NameSearchOpenSteam)).clicked() {
                open_external(crate::steam::workshop_url(&item.id));
            }
            if secondary_button(ui, t.get(TranslationKey::ModsCtxChangelog))
                .on_hover_text(t.get(TranslationKey::ChangelogBtnHint))
                .clicked()
            {
                open_changelog_window(ui.ctx(), &item.id);
            }
            if app.steam_busy() || app.checking_needs() {
                ui.spinner();
            }
        });
        ui.add_space(6.0);

        if let Some(idx) = app.workshop_index.as_ref().filter(|i| !i.dependencies.is_empty()) {
            let direct_deps = idx.dependencies_of(&item.id);
            if !direct_deps.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    ui.label(
                        egui::RichText::new(t.get(TranslationKey::ModsDependencies))
                            .color(THEME.text_muted)
                            .size(12.0),
                    );
                    for (dep_id, dep_name) in &direct_deps {
                        let have_dep = installed.contains(dep_id)
                            || app.workshop.requested.contains(dep_id)
                            || idx
                                .package_for_id(dep_id)
                                .is_some_and(|pkg| app.find_mod(pkg).is_some());
                        let color = if have_dep {
                            THEME.accent_emerald
                        } else {
                            THEME.accent_amber
                        };
                        if tag(ui, dep_name, color)
                            .interact(Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("#{dep_id}"))
                            .clicked()
                        {
                            open_in_workshop_tab(ui.ctx(), dep_id);
                        }
                    }
                });
                ui.add_space(4.0);
            }
        }

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            muted(
                ui,
                fmt(t.get(TranslationKey::WsSubscribers), &[&item.subscriptions.to_string()]),
            );
            if item.file_size > 0 {
                muted(ui, human_size(item.file_size));
            }
            if item.time_updated > 0 {
                muted(
                    ui,
                    fmt(t.get(TranslationKey::WsUpdated), &[&local_date_time(item.time_updated)]),
                );
            }
        });
        details_tail(ui, item);
    });
}

/// The big preview and the title.
fn details_head(ui: &mut Ui, item: &WorkshopItem, preview: Option<&egui::TextureHandle>) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, (w * 9.0 / 16.0).round()), Sense::hover());
    paint_preview(ui, rect, preview, CornerRadius::same(6));
    ui.add_space(8.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(&item.title)
                .color(THEME.text_primary)
                .size(18.0)
                .strong(),
        )
        .wrap(),
    );
    ui.add_space(6.0);
}

fn muted(ui: &mut Ui, text: String) {
    ui.label(egui::RichText::new(text).color(THEME.text_secondary).size(12.0));
}

/// Version and other tags, then the description.
fn details_tail(ui: &mut Ui, item: &WorkshopItem) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for v in sorted_versions(&item.versions).iter().rev() {
            tag(ui, v, THEME.accent_purple);
        }
        for tg in &item.tags {
            tag(ui, tg, THEME.text_muted);
        }
    });
    if !item.description.is_empty() {
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(&item.description)
                    .color(THEME.text_secondary)
                    .size(13.0),
            )
            .wrap(),
        );
    }
}

/// A collection: "Download missing", "Save as a modpack", the counts, and its mods (each
/// opens in the tab).
fn render_collection_details(
    app: &App,
    ui: &mut Ui,
    item: &WorkshopItem,
    preview: Option<&egui::TextureHandle>,
    installed: &HashSet<String>,
    actions: &mut Vec<WsAction>,
) {
    let t = app.i18n;
    let (have_count, missing) = collection_state(app, installed, item);
    let total = item.children.len();
    card_container(ui, |ui| {
        ui.set_width(ui.available_width());
        details_head(ui, item, preview);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if !missing.is_empty() {
                let label = fmt(t.get(TranslationKey::DepDownloadMissing), &[&missing.len().to_string()]);
                let via = if app.steamcmd_active() {
                    t.get(TranslationKey::WsViaSteamCmd)
                } else {
                    t.get(TranslationKey::WsViaSteam)
                };
                if button_if(ui, !app.steam_busy(), Some(ICON_STEAM), &label, ButtonStyle::Primary)
                    .on_hover_text(format!("{}\n{via}", t.get(TranslationKey::WsCollectionMissingHint)))
                    .clicked()
                {
                    actions.push(WsAction::DownloadCollection(item.id.clone(), missing.clone()));
                }
            } else if total > 0 && have_count >= total {
                tag(ui, t.get(TranslationKey::WsInstalled), THEME.accent_emerald);
            }
            if button_if(
                ui,
                total > 0 && !app.collection_busy(),
                None,
                t.get(TranslationKey::WsSaveAsModpack),
                ButtonStyle::Secondary,
            )
            .on_hover_text(t.get(TranslationKey::WsSaveAsModpackHint))
            .clicked()
            {
                actions.push(WsAction::ImportCollection(item.id.clone()));
            }
            if secondary_button(ui, t.get(TranslationKey::NameSearchOpenSteam)).clicked() {
                open_external(crate::steam::workshop_url(&item.id));
            }
            if app.workshop.query.section != Section::Downloaded {
                if app.collection_remembered(&item.id) {
                    tag(
                        ui,
                        crate::i18n::tr!("в скачанных", "in Downloaded", "在「已下载」中"),
                        THEME.accent_cyan,
                    );
                } else {
                    let text = crate::i18n::tr!("Добавить в скачанные", "Add to Downloaded", "添加到「已下载」");
                    let hint = crate::i18n::tr!(
                        "Коллекция появится в «Скачанных». Ничего не скачивается.",
                        "The collection appears in \"Downloaded\". Nothing is downloaded.",
                        "合集会出现在「已下载」中。不会下载任何内容。"
                    );
                    if secondary_button(ui, text).on_hover_text(hint).clicked() {
                        actions.push(WsAction::RememberCollection(item.id.clone()));
                    }
                }
            }
            if app.workshop.query.section == Section::Downloaded {
                let text = crate::i18n::tr!("Убрать из списка", "Remove from the list", "从列表中移除");
                let hint = crate::i18n::tr!(
                    "Убрать коллекцию из «Скачанных». Моды останутся.",
                    "Takes the collection out of \"Downloaded\". Its mods stay.",
                    "将合集从「已下载」中移除。模组会保留。"
                );
                if secondary_button(ui, text).on_hover_text(hint).clicked() {
                    actions.push(WsAction::ForgetCollection(item.id.clone()));
                }
                let text = crate::i18n::tr!("Удалить вместе с модами…", "Delete with its mods…", "连同模组一起删除…");
                let hint = crate::i18n::tr!(
                    "Моды, которые есть в других сборках и коллекциях, останутся",
                    "Mods that are in other modpacks and collections stay",
                    "其他模组列表和合集中也有的模组会保留"
                );
                if button_if(ui, app.delete_rx.is_none(), None, text, ButtonStyle::Danger)
                    .on_hover_text(hint)
                    .clicked()
                {
                    actions.push(WsAction::DeleteCollection(item.id.clone()));
                }
            }
            if app.steam_busy() || app.collection_busy() {
                ui.spinner();
            }
        });
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            muted(ui, fmt(t.get(TranslationKey::WsCollectionMods), &[&total.to_string()]));
            muted(
                ui,
                fmt(
                    t.get(TranslationKey::WsCollectionHave),
                    &[&have_count.to_string(), &total.to_string()],
                ),
            );
            if !item.linked.is_empty() {
                let text = crate::i18n::tr!(
                    "ссылок на другие коллекции: {}",
                    "links to other collections: {}",
                    "指向其他合集的链接：{}",
                    item.linked.len()
                );
                muted(ui, text);
            }
            if item.favorited > 0 {
                muted(
                    ui,
                    fmt(t.get(TranslationKey::WsFavorited), &[&item.favorited.to_string()]),
                );
            }
            if item.time_updated > 0 {
                muted(
                    ui,
                    fmt(t.get(TranslationKey::WsUpdated), &[&local_date_time(item.time_updated)]),
                );
            }
        });
        details_tail(ui, item);

        collection_changes(app, ui, item, actions);
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(t.get(TranslationKey::WsCollectionModsTitle))
                .color(THEME.text_primary)
                .strong(),
        );
        ui.add_space(4.0);
        match app.workshop.collection.as_ref().filter(|(id, _)| id == &item.id) {
            Some((_, Ok(mods))) => {
                for m in mods {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if on_disk(app, installed, &m.id) {
                            tag(ui, t.get(TranslationKey::WsInstalled), THEME.accent_emerald);
                        } else if app.workshop.requested.contains(&m.id) {
                            tag(ui, t.get(TranslationKey::WsRequested), THEME.accent_cyan);
                        }
                        if ui
                            .add(
                                egui::Label::new(egui::RichText::new(&m.title).color(THEME.text_secondary).size(13.0))
                                    .truncate()
                                    .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("{} (#{})", m.title, m.id))
                            .clicked()
                        {
                            open_in_workshop_tab(ui.ctx(), &m.id);
                        }
                    });
                }
            }
            Some((_, Err(e))) => {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(fmt(t.get(TranslationKey::WsCollectionError), &[e]))
                            .color(THEME.accent_rose),
                    )
                    .wrap(),
                );
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(t.get(TranslationKey::WsCollectionLoading)).color(THEME.text_muted));
                });
            }
        }
    });
}

/// What the author has added to a downloaded collection and taken out of it since last time.
fn collection_changes(app: &App, ui: &mut Ui, item: &WorkshopItem, actions: &mut Vec<WsAction>) {
    let (added, gone) = item.changes();
    if added.is_empty() && gone.is_empty() {
        return;
    }
    let loaded = app.workshop.collection.as_ref().filter(|(id, _)| id == &item.id);
    let title = |id: &str| {
        let listed = loaded.and_then(|(_, mods)| mods.as_ref().ok()?.iter().find(|m| m.id == id));
        let on_disk = || app.all_mods.iter().find(|m| workshop_id_of(m).as_deref() == Some(id));
        let index = || app.workshop_index.as_ref()?.name_for_id(id);
        (listed.map(|m| m.title.as_str()))
            .or_else(|| on_disk().map(|m| m.name.as_str()))
            .or_else(index)
            .map_or_else(|| format!("#{id}"), str::to_string)
    };
    let new = (crate::i18n::tr!("добавлен", "added", "已添加"), THEME.accent_emerald);
    let out = (crate::i18n::tr!("убран", "removed", "已移除"), THEME.accent_rose);
    let rows: Vec<_> = (added.iter().map(|id| (*id, new)))
        .chain(gone.iter().map(|id| (*id, out)))
        .collect();
    ui.add_space(8.0);
    sunken(ui, |ui| {
        let text = crate::i18n::tr!(
            "Автор изменил коллекцию",
            "The author has changed the collection",
            "作者修改了该合集"
        );
        ui.label(egui::RichText::new(text).color(THEME.text_primary).strong());
        few_rows(ui, &format!("changes_{}", item.id), 8, rows.len(), |ui, i| {
            let (id, (word, color)) = rows[i];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                tag(ui, word, color);
                let name = title(id);
                let label = egui::RichText::new(&name).color(THEME.text_secondary).size(13.0);
                if ui
                    .add(egui::Label::new(label).truncate().sense(Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{name} (#{id})"))
                    .clicked()
                {
                    open_in_workshop_tab(ui.ctx(), id);
                }
            });
        });
        if !gone.is_empty() {
            hint(
                ui,
                crate::i18n::tr!(
                    "Убранные автором моды остаются на диске и в ваших сборках.",
                    "Mods taken out by the author stay on disk and in your modpacks.",
                    "被作者移除的模组仍保留在磁盘和您的模组列表中。"
                ),
            );
        }
        ui.add_space(4.0);
        if small_button(
            ui,
            crate::i18n::tr!("Понятно", "Got it", "知道了"),
            ButtonStyle::Secondary,
        )
        .clicked()
        {
            actions.push(WsAction::AcceptChanges(item.id.clone()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    #[test]
    fn a_download_asks_about_the_mods_it_needs() {
        let item = |id: &str, title: &str| WorkshopItem {
            id: id.into(),
            title: title.into(),
            ..Default::default()
        };
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.workshop.items = vec![item("5", "Big Mod")];
        let answer = |app: &mut App, answer: Result<Vec<WorkshopItem>, String>| {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(answer).unwrap();
            app.workshop.needs_rx = Some((item("5", "Big Mod"), rx));
            app.poll_needs();
            assert!(!app.checking_needs());
        };
        answer(&mut app, Ok(vec![item("1", "Harmony"), item("2", "Some Library")]));
        assert!(app.workshop.requested.is_empty(), "nothing before the answer");
        let Some(crate::app::PendingQuestion::DownloadNeeds { id, needs, .. }) = &app.pending_question else {
            panic!("no question");
        };
        assert_eq!((id.as_str(), needs.len()), ("5", 2));
        for width in [560.0, 1300.0] {
            let mut screen = Screen::new(width, 600.0, 1.0);
            screen.draw(|ui| app.render_question(ui.ctx()));
            screen.draw(|ui| app.render_question(ui.ctx()));
            assert_eq!(screen.unreadable(), Vec::<String>::new(), "{width}");
            screen.text("Harmony");
            screen.text("Some Library");
        }
        let mut screen = Screen::new(1300.0, 600.0, 1.0);
        screen.draw(|ui| app.render_question(ui.ctx()));
        screen.draw(|ui| app.render_question(ui.ctx()));
        let all = screen
            .text(crate::i18n::tr!("Скачать всё", "Download all", "全部下载"))
            .center();
        screen.click(all, |ui| app.render_question(ui.ctx()));
        assert!(app.pending_question.is_none());
        assert_eq!(app.workshop.requested, ["1", "2", "5"].map(str::to_string).into());
    }

    #[test]
    fn what_changed_in_a_downloaded_collection_is_shown_until_seen() {
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let of = |children: &[&str]| WorkshopItem {
            id: "5".into(),
            title: "Pack".into(),
            is_collection: true,
            children: ids(children),
            ..Default::default()
        };
        // Kept by 2.2.9, with a linked collection (9) among the mods.
        let mut item = of(&["1", "2", "9"]);
        let now = WorkshopItem {
            linked: ids(&["9"]),
            ..of(&["1", "3", "4"])
        };
        item.renew(now.clone());
        let changes = |item: &WorkshopItem| {
            let (added, gone) = item.changes();
            (
                added.into_iter().cloned().collect::<Vec<_>>(),
                gone.into_iter().cloned().collect::<Vec<_>>(),
            )
        };
        assert_eq!(changes(&item), (ids(&["3", "4"]), ids(&["2"])));
        item.renew(now);
        assert_eq!(changes(&item).0.len(), 2, "still not seen");
        item.renew(of(&[]));
        assert_eq!(item.children.len(), 3, "a private collection loses nothing");
        let mut fresh = of(&[]);
        fresh.renew(of(&["1"]));
        assert_eq!(changes(&fresh), Default::default(), "only the link was known");

        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.workshop.query.section = Section::Downloaded;
        app.workshop.downloaded = vec![item.clone()];
        app.workshop.items = vec![item];
        app.workshop.selected = Some("5".into());
        app.workshop.collection = Some(("5".into(), Ok(Vec::new())));
        for width in [700.0, 1300.0] {
            let mut screen = Screen::new(width, 900.0, 1.0);
            screen.draw(|ui| render_workshop_view(&mut app, ui));
            assert_eq!(screen.unreadable(), Vec::<String>::new(), "{width}");
            screen.text("#3");
            screen.text("#2");
        }
        let mut screen = Screen::new(1300.0, 900.0, 1.0);
        screen.draw(|ui| render_workshop_view(&mut app, ui));
        assert!(screen.shows("+2 -1"), "on its card");
        let seen = screen.text(crate::i18n::tr!("Понятно", "Got it", "知道了")).center();
        screen.click(seen, |ui| render_workshop_view(&mut app, ui));
        assert_eq!(changes(&app.workshop.downloaded[0]), Default::default());
        assert!(!screen.shows("+2 -1"));
    }

    #[test]
    fn a_page_is_opened_by_its_number() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.workshop.loaded = true;
        app.workshop.items = vec![WorkshopItem {
            id: "5".into(),
            title: "A mod".into(),
            ..Default::default()
        }];
        app.workshop.query.page = 7;
        app.workshop.pages = Some(279);
        let typed = |app: &App, screen: &mut Screen, number: &str| {
            let mut actions = Vec::new();
            let mut page = |ui: &mut Ui| render_pager(app, ui, &mut actions);
            screen.draw(&mut page);
            let field = screen.text("7").center();
            screen.click(field, &mut page);
            screen.write(number, &mut page);
            screen.key(egui::Key::Enter, &mut page);
            let pages = actions.iter().map(|a| match a {
                WsAction::Page(p) => *p,
                _ => 0,
            });
            pages.collect::<Vec<_>>()
        };
        let mut screen = Screen::new(700.0, 200.0, 1.0);
        assert_eq!(typed(&app, &mut screen, "42"), [42]);
        assert_eq!(typed(&app, &mut screen, "x"), [0; 0], "not a number");
        assert_eq!(typed(&app, &mut screen, "7"), [0; 0], "this page");

        for (width, scale) in [(560.0, 1.0), (560.0, 1.5), (1300.0, 1.5)] {
            let mut screen = Screen::new(width, 700.0, scale);
            screen.draw(|ui| render_workshop_view(&mut app, ui));
            assert_eq!(screen.unreadable(), [""; 0], "{width} {scale}");
            screen.text(&fmt(crate::i18n::tr!("из {}", "of {}", "共 {} 页"), &["279"]));
        }
        // Nothing there, or an error: the way to another page stays.
        app.workshop.items.clear();
        for error in [None, Some("HTTP 500".to_string())] {
            app.workshop.error = error;
            let mut screen = Screen::new(1300.0, 700.0, 1.0);
            screen.draw(|ui| render_workshop_view(&mut app, ui));
            screen.text("7");
        }
    }

    #[test]
    fn a_card_is_as_tall_as_its_text() {
        for scale in [0.9, 1.1, 1.5] {
            let item = WorkshopItem {
                title: "A mod".into(),
                subscriptions: 928,
                versions: vec!["1.6".into(), "1.7".into()],
                ..Default::default()
            };
            let mut screen = Screen::new(300.0, 400.0, scale);
            let mut bottom = 0.0;
            screen.draw(|ui| {
                let state = CardState::Mod(Have::Installed);
                bottom = card(ui, App::default().i18n, &item, None, 260.0, false, state)
                    .rect
                    .bottom();
            });
            for text in ["A mod", "928", "1.7"] {
                assert!(screen.text(text).bottom() <= bottom - 8.0, "{text} at {scale}");
            }
            assert_eq!(screen.unreadable(), [""; 0]);
        }
    }
}
