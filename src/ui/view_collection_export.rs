//! The window that puts a modpack into a Steam collection of the player's.

use eframe::egui::{self, Color32, Sense, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{name_with_tag, wide_row};
use super::theme::THEME;
use crate::app::collection_export::{CollectionPlan, COLLECTION_LIMIT};
use crate::app::App;
use crate::i18n::tr;
use crate::steam::{workshop_url, CollectionOutcome, UgcItem};

/// Steam's own page where an empty collection is made.
const NEW_COLLECTION: &str = "https://steamcommunity.com/workshop/editcollection/?appid=294100";

pub fn render_collection_export(app: &mut App, ctx: &egui::Context) {
    let Some(modpack) = app.collection_export.modpack.clone() else {
        return;
    };
    let title = tr!("В коллекцию Steam", "To a Steam collection", "导出到 Steam 合集");
    let open = super::windows::dialog(ctx, "collection_export", title, 560.0, |ui, _| {
        hint(
            ui,
            &tr!(
                "Моды сборки «{}» попадут в вашу коллекцию в Steam, и сборкой можно будет поделиться одной ссылкой.",
                "The mods of \"{}\" go into your collection on Steam, and one link shares the modpack.",
                "模组列表「{}」的模组将加入您的 Steam 合集，之后用一个链接即可分享。",
                modpack
            ),
        );
        ui.add_space(6.0);
        page(app, ui);
    });
    if !open {
        app.close_collection_export();
    }
}

fn page(app: &mut App, ui: &mut Ui) {
    match app.collection_export.mine.clone() {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                hint(
                    ui,
                    tr!(
                        "Спрашиваю Steam о ваших коллекциях…",
                        "Asking Steam about your collections…",
                        "正在向 Steam 查询您的合集…"
                    ),
                );
            });
        }
        Some(Err(e)) => {
            wrapped(ui, &e, THEME.accent_rose);
            ui.add_space(6.0);
            ask_again(app, ui);
        }
        Some(Ok(mine)) if mine.is_empty() => {
            hint(
                ui,
                tr!(
                    "У вас пока нет коллекций RimWorld. Создайте пустую на странице Steam и вернитесь сюда.",
                    "You have no RimWorld collections yet. Make an empty one on Steam's page and come back.",
                    "您还没有 RimWorld 合集。请先在 Steam 页面创建一个空合集，然后返回此处。"
                ),
            );
            ui.add_space(6.0);
            ask_again(app, ui);
        }
        Some(Ok(mine)) => {
            choose(app, ui, &mine);
            ui.add_space(8.0);
            if let Some(chosen) = mine.iter().find(|c| Some(c.id) == app.collection_export.chosen) {
                chosen_collection(app, ui, chosen);
            } else {
                ask_again(app, ui);
            }
        }
    }
}

/// A new collection, and the list read again.
fn ask_again(app: &mut App, ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let label = tr!("Создать на Steam", "Make one on Steam", "在 Steam 上创建");
        if secondary_button_icon(ui, ICON_PLUS, label)
            .on_hover_text(NEW_COLLECTION)
            .clicked()
        {
            open_external(NEW_COLLECTION);
        }
        if secondary_button_icon(
            ui,
            ICON_REFRESH,
            tr!("Обновить список", "Read the list again", "刷新列表"),
        )
        .clicked()
        {
            app.ask_my_collections();
        }
    });
}

fn choose(app: &mut App, ui: &mut Ui, mine: &[UgcItem]) {
    let busy = app.exporting_collection();
    ui.spacing_mut().item_spacing.y = 2.0;
    for collection in mine {
        let on = app.collection_export.chosen == Some(collection.id);
        let end = |ui: &mut Ui| {
            let count = tr!("модов: {}", "mods: {}", "模组：{}", collection.children.len());
            ui.label(egui::RichText::new(count).color(THEME.text_muted).size(12.0));
        };
        let row = wide_row(ui, on, Sense::click(), end, |ui| {
            let color = if on { THEME.accent_cyan } else { THEME.text_primary };
            let mark = collection
                .private
                .then_some((tr!("скрыта", "hidden", "已隐藏"), THEME.accent_amber));
            name_with_tag(ui, &collection.title, 14.0, color, mark, 0.0);
        });
        if row.clicked() && !busy && !on {
            app.collection_export.chosen = Some(collection.id);
            app.collection_export.outcome = None;
        }
    }
}

/// What will change in the chosen collection, and the button that does it.
fn chosen_collection(app: &mut App, ui: &mut Ui, collection: &UgcItem) {
    ui.spacing_mut().item_spacing.y = 4.0;
    let plan = app.collection_plan(collection);
    if let Some(progress) = &app.collection_export.progress {
        let share = progress.installed as f32 / progress.total.max(1) as f32;
        let text = format!("{} / {}", progress.installed, progress.total);
        let bar = egui::ProgressBar::new(share).fill(THEME.accent_cyan).text(text);
        ui.add(bar.desired_width(ui.available_width()));
        ui.add_space(4.0);
        if secondary_button(ui, tr!("Остановить", "Stop", "停止")).clicked() {
            app.stop_collection_export();
        }
        return;
    }
    if let Some(outcome) = &app.collection_export.outcome {
        told(ui, outcome);
        ui.add_space(4.0);
    }
    what_changes(app, ui, collection, &plan);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let others = if app.collection_export.remove_others {
            plan.others.len()
        } else {
            0
        };
        let fits = plan.add.len() + collection.children.len() <= COLLECTION_LIMIT;
        let work = plan.add.len() + others;
        let label = match (plan.add.len(), others) {
            (add, 0) => tr!("Добавить моды: {}", "Add mods: {}", "添加模组：{}", add),
            (0, others) => tr!("Убрать лишние: {}", "Take out the others: {}", "移除多余：{}", others),
            (add, others) => tr!(
                "Добавить: {}, убрать: {}",
                "Add: {}, take out: {}",
                "添加：{}，移除：{}",
                add,
                others
            ),
        };
        let can = work > 0 && fits && !app.steam_busy();
        if work > 0 {
            let button = button_if(ui, can, Some(ICON_STEAM), &label, ButtonStyle::Primary);
            if button
                .on_hover_text(tr!(
                    "Изменит вашу коллекцию «{}» в Steam",
                    "Changes your collection \"{}\" on Steam",
                    "将修改您的 Steam 合集「{}」",
                    collection.title
                ))
                .clicked()
            {
                app.start_collection_export();
            }
        }
        let url = workshop_url(&collection.id.to_string());
        if secondary_button(ui, tr!("Открыть в браузере", "Open in the browser", "在浏览器中打开")).clicked()
        {
            open_external(&url);
        }
        if secondary_button_icon(ui, ICON_COPY, tr!("Скопировать ссылку", "Copy the link", "复制链接")).clicked()
        {
            ui.ctx().copy_text(url);
            app.status_message = tr!("Ссылка скопирована", "The link is copied", "链接已复制").to_string();
        }
    });
}

fn what_changes(app: &mut App, ui: &mut Ui, collection: &UgcItem, plan: &CollectionPlan) {
    let line = |ui: &mut Ui, text: &str, color: Color32| wrapped(ui, text, color);
    if plan.add.is_empty() {
        let text = tr!(
            "Все моды сборки из Workshop уже в коллекции: {}.",
            "All the modpack's Workshop mods are in the collection already: {}.",
            "模组列表中的创意工坊模组均已在合集中：{}。",
            plan.there
        );
        line(ui, &text, THEME.accent_emerald);
    } else if plan.there > 0 {
        let text = tr!(
            "Уже в коллекции: {}.",
            "In the collection already: {}.",
            "已在合集中：{}。",
            plan.there
        );
        line(ui, &text, THEME.text_muted);
    }
    if plan.add.len() + collection.children.len() > COLLECTION_LIMIT {
        let text = tr!(
            "В коллекцию Steam помещается до {} модов.",
            "A Steam collection takes up to {} mods.",
            "Steam 合集最多可容纳 {} 个模组。",
            COLLECTION_LIMIT
        );
        line(ui, &text, THEME.accent_rose);
    }
    if !plan.local.is_empty() {
        let names = plan.local.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        let more = if plan.local.len() > 5 { "…" } else { "" };
        let text = tr!(
            "Не попадут, их нет в Workshop: {} ({}{}).",
            "Left out, not on the Workshop: {} ({}{}).",
            "不在创意工坊中，无法加入：{}（{}{}）。",
            plan.local.len(),
            names,
            more
        );
        line(ui, &text, THEME.accent_amber);
    }
    if collection.private {
        let text = tr!(
            "Коллекция скрыта: чтобы ссылка открылась у других, сделайте её видимой на странице Steam.",
            "The collection is hidden: make it visible on its Steam page for the link to open for others.",
            "合集处于隐藏状态：请在 Steam 页面将其设为可见，其他人才能打开链接。"
        );
        line(ui, text, THEME.accent_amber);
    }
    if !plan.others.is_empty() {
        let label = tr!(
            "Убрать то, чего нет в сборке: {}",
            "Take out what the modpack doesn't have: {}",
            "移除模组列表中没有的项目：{}",
            plan.others.len()
        );
        ui.checkbox(&mut app.collection_export.remove_others, label);
    }
}

/// How the change ended.
fn told(ui: &mut Ui, outcome: &Result<CollectionOutcome, String>) {
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(e) => return wrapped(ui, e, THEME.accent_rose),
    };
    let text = tr!(
        "Готово. Добавлено: {}, убрано: {}.",
        "Done. Added: {}, taken out: {}.",
        "完成。已添加：{}，已移除：{}。",
        outcome.added.len(),
        outcome.removed.len()
    );
    let color = if outcome.left.is_empty() && outcome.refused.is_empty() {
        THEME.accent_emerald
    } else {
        THEME.accent_amber
    };
    wrapped(ui, &text, color);
    if !outcome.refused.is_empty() {
        let text = tr!(
            "Steam не принял: {}. Обычно это удалённые или скрытые моды.",
            "Steam refused: {}. Mostly these are deleted or hidden mods.",
            "Steam 拒绝：{}。通常是已删除或隐藏的模组。",
            outcome.refused.len()
        );
        wrapped(ui, &text, THEME.accent_amber);
    }
    if !outcome.left.is_empty() {
        let text = tr!(
            "Осталось: {}. Нажмите ещё раз, чтобы продолжить.",
            "Left: {}. Press again to go on.",
            "剩余：{}。再次点击以继续。",
            outcome.left.len()
        );
        wrapped(ui, &text, THEME.accent_amber);
    }
}
