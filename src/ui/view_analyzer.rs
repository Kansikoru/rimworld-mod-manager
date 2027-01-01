use eframe::egui::{self, Sense, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{fold_row, mod_icon, row_end, row_name, wide_row, Icons, ModsAction};
use super::theme::THEME;
use super::view_content::lines;
use crate::analyzer::suspect::{Failed, Suspect};
use crate::analyzer::{generate_ai_diagnostic_prompt, ErrorSeverity, LogLevelFilter, LogReport, SystemCrashIssue};
use crate::app::App;
use crate::companion_report::CompanionReport;
use crate::i18n::{fmt, tr, I18n, TranslationKey};

/// The analyzer's sections, listed on the left like the Settings sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Section {
    /// What the log says: the summary, then the mods it points at.
    #[default]
    Errors,
    FullLog,
    Changes,
    Overlaps,
    Bisect,
    LoadTime,
    InGame,
}

impl Section {
    fn title(self, t: I18n) -> &'static str {
        match self {
            Section::Errors => tr!("Ошибки", "Errors", "错误"),
            Section::FullLog => t.get(TranslationKey::AnalyzerTabFullLog),
            Section::Changes => tr!("Что изменилось", "What changed", "有何变化"),
            Section::Overlaps => tr!("Что чем перекрыто", "What overrides what", "谁覆盖了谁"),
            Section::Bisect => tr!("Поиск сломанного мода", "Find the broken mod", "查找出错模组"),
            Section::LoadTime => tr!("Время загрузки", "Load time", "加载时间"),
            Section::InGame => tr!("Нагрузка в игре", "In-game load", "游戏内负载"),
        }
    }

    fn icon(self) -> egui::ImageSource<'static> {
        match self {
            Section::Errors => ICON_STATUS_ERROR,
            Section::FullLog => ICON_INFO,
            Section::Changes => ICON_HISTORY,
            Section::Overlaps => ICON_STATUS_DUPLICATE,
            Section::Bisect => ICON_SEARCH,
            Section::LoadTime => ICON_ROCKET,
            Section::InGame => ICON_OPTIMIZER,
        }
    }
}

/// The least width of the section list on the left.
const NAV_W: f32 = 244.0;

/// Where the open section is kept (egui's memory, not the app).
fn section_id() -> egui::Id {
    egui::Id::unique("analyzer_section")
}

/// Opens the page of mods that override each other (`RWMM_TAB=analyzer-overrides`).
pub fn open_overlaps(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(section_id(), Section::Overlaps));
}

pub fn render_analyzer_view(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let section_id = section_id();
    let mut section: Section = ui.data(|d| d.get_temp(section_id).unwrap_or_default());

    // Counts next to the names: the mods the log blames.
    let errors_count = app
        .analyzer
        .report
        .as_ref()
        .map(|r| r.culprits.len().max(usize::from(r.has_hard_crash)));

    let overlaps = app.content.overlaps.iter().filter(|o| !o.intended).count();
    let count_of = |item: Section| match item {
        Section::Errors => errors_count.filter(|n| *n > 0),
        Section::Overlaps if overlaps > 0 => Some(overlaps),
        _ => None,
    };
    let groups: [(&str, &[Section]); 2] = [
        (tr!("Отчёт", "Report", "报告"), &[Section::Errors, Section::FullLog]),
        (
            tr!("Диагностика", "Diagnostics", "诊断"),
            &[
                Section::Changes,
                Section::Overlaps,
                Section::Bisect,
                Section::LoadTime,
                Section::InGame,
            ],
        ),
    ];
    let items = groups.iter().flat_map(|(_, items)| items.iter());
    let nav_w = side_nav_width(ui, items.map(|&i| (i.title(t), count_of(i))), 34.0, NAV_W, 0.4);

    side_panel("analyzer_nav", nav_w, 10).show(ui, |ui| {
        ui.label(
            egui::RichText::new(t.get(TranslationKey::CrashTitle))
                .color(THEME.text_primary)
                .size(18.0)
                .strong(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let analyzing = app.analyzer.rx.is_some();
            ui.add_enabled_ui(!analyzing, |ui| {
                if primary_button_icon(ui, ICON_SEARCH, t.get(TranslationKey::CrashBtnAnalyze)).clicked() {
                    app.run_log_analysis();
                    section = Section::Errors;
                }
            });
            if analyzing {
                ui.spinner();
            }
        });
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical()
            .id_salt("analyzer_sections")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (title, items) in groups {
                    side_nav_group(ui, title, false);
                    for &item in items {
                        let count = count_of(item);
                        if side_nav_item(ui, item.icon(), item.title(t), item == section, false, count).clicked() {
                            section = item;
                        }
                    }
                }
            });
    });
    ui.data_mut(|d| d.insert_temp(section_id, section));

    let mut switch_to_optimizer = false;
    let mut measure_launch = false;
    let mut request_ticks = false;
    page_panel().show(ui, |ui| {
        page_title(ui, section.title(t));
        ui.add_space(8.0);
        // The full log scrolls inside its own view; the other sections scroll as a page.
        if section == Section::FullLog {
            if app.analyzer.report.is_some() {
                render_full_log_view(app, ui);
            } else {
                no_report_hint(ui, t);
            }
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(("analyzer_section_scroll", section as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                cap_width(ui, 920.0);
                match section {
                    Section::Errors => {
                        if render_summary(app, ui) {
                            switch_to_optimizer = true;
                        }
                        let mut turn_off = None;
                        if let Some(report) = app.analyzer.report.as_ref() {
                            ui.add_space(8.0);
                            if let Some(suspect) = &report.suspect {
                                turn_off = suspect_card(app, ui, suspect);
                                ui.add_space(8.0);
                            }
                            turn_off = render_culprits(app, ui, report).or(turn_off);
                            ui.add_space(8.0);
                            error_list(ui, t, report);
                        }
                        if let Some(id) = turn_off {
                            app.ask_to_turn_off(&id);
                        }
                    }
                    Section::FullLog => {}
                    Section::Changes => render_last_good_card(app, ui),
                    Section::Overlaps => super::view_content::overlaps_page(app, ui),
                    Section::Bisect => super::view_bisect::render_bisect_card(app, ui),
                    Section::LoadTime => {
                        render_load_time_card(app, ui);
                        if let Some(report) = app.analyzer.report.as_ref() {
                            ui.add_space(8.0);
                            if render_load_profile_card(app, ui, report) {
                                measure_launch = true;
                            }
                        }
                    }
                    Section::InGame => {
                        if let Some(report) = &app.analyzer.companion_report {
                            render_companion_report(app, ui, report);
                            ui.add_space(8.0);
                        }
                        if render_tick_profile_card(app, ui) {
                            request_ticks = true;
                        }
                    }
                }
                ui.add_space(12.0);
            });
    });

    if request_ticks {
        app.request_tick_profile();
    }
    if measure_launch {
        app.launch_with_load_measure();
    }
    if switch_to_optimizer {
        app.current_tab = crate::app::AppTab::Optimizer;
    }
}

/// No log read yet: what to press.
fn no_report_hint(ui: &mut Ui, t: I18n) {
    let text = tr!(
        "Лог ещё не разобран. Нажмите «{}» слева — программа прочитает Player.log последнего запуска.",
        "The log isn't read yet. Press \"{}\" on the left: the app reads Player.log of the last run.",
        "尚未分析日志。点击左侧的“{}”，程序会读取上次运行的 Player.log。",
        t.get(TranslationKey::CrashBtnAnalyze)
    );
    full_card(ui, |ui| hint(ui, &text));
}

/// The summary of the last analysis, what to do with the report, a system cause if any.
/// Returns whether "open the optimizer" was clicked.
fn render_summary(app: &mut App, ui: &mut Ui) -> bool {
    let t = app.i18n;
    let mut to_optimizer = false;
    let Some(report) = app.analyzer.report.as_ref() else {
        no_report_hint(ui, t);
        // A log from elsewhere can be picked before any analysis.
        ui.add_space(4.0);
        if secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::AnalyzerBrowseLog)).clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("RimWorld Log (*.log)", &["log"])
                .pick_file()
            {
                app.analyzer.custom_log_path = Some(path);
                app.run_log_analysis();
            }
        }
        return false;
    };

    let (mut save, mut browse) = (false, false);
    card_container(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (icon, color) = if report.has_hard_crash {
                (ICON_STATUS_CRASH, THEME.accent_rose)
            } else if report.only_warnings() {
                (ICON_STATUS_OK, THEME.accent_emerald)
            } else if !report.culprits.is_empty() {
                (ICON_STATUS_WARNING, THEME.accent_amber)
            } else if report.total_errors > 0 {
                (ICON_STATUS_ERROR, THEME.accent_amber)
            } else {
                (ICON_STATUS_OK, THEME.accent_emerald)
            };
            let summary_text = crate::analyzer::summary_for(report, t.language());
            let mut file_stats = fmt(
                t.get(TranslationKey::CrashFileStats),
                &[&report.log_file_name, &report.total_lines.to_string()],
            );
            file_stats.push_str(&format!(" | {}", crate::analyzer::counts_text(report)));
            if let Some(load_time) = report.load_time_secs {
                let dur_str = crate::load_time::format_duration(load_time);
                file_stats.push_str(&format!(" • {}: {}", t.get(TranslationKey::LoadTimeTitle), dur_str));
            }
            ui.add(svg_icon(icon, Vec2::splat(26.0), color));
            ui.vertical(|ui| {
                // A long summary wraps inside the card instead of running past it.
                ui.set_max_width(ui.available_width());
                ui.add(egui::Label::new(egui::RichText::new(summary_text).color(color).size(16.0).strong()).wrap());
                ui.add(egui::Label::new(egui::RichText::new(file_stats).color(THEME.text_muted).size(12.0)).wrap());
            });
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            // Also useful when there are errors but no identified culprit.
            if (!report.culprits.is_empty() || report.total_errors > 0 || report.has_hard_crash)
                && secondary_button_icon(ui, ICON_COPY, t.get(TranslationKey::CrashBtnCopyPrompt)).clicked()
            {
                if let Some(report) = app.report_to_share() {
                    ui.ctx().copy_text(generate_ai_diagnostic_prompt(&report, t.language()));
                }
            }
            save = secondary_button_icon(ui, ICON_SAVE, t.get(TranslationKey::AnalyzerSaveReport)).clicked();
            browse = secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::AnalyzerBrowseLog)).clicked();
        });
    });
    if save {
        app.save_log_report();
    }
    if browse {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("RimWorld Log (*.log)", &["log"])
            .pick_file()
        {
            app.analyzer.custom_log_path = Some(path);
            app.run_log_analysis();
        }
    }

    let Some(report) = app.analyzer.report.as_ref() else {
        return false;
    };
    if let Some(issue) = report.system_issue {
        ui.add_space(8.0);
        // On 1.7 the game compresses textures itself: no optimizer to send to.
        if render_system_issue_card(ui, t, issue, !report.is_waylith) {
            to_optimizer = true;
        }
    }
    to_optimizer
}

/// "Turn the mod off" for a mod that is on; for one that is off already, just that.
fn turn_off_button(app: &App, ui: &mut Ui, id: &str, style: ButtonStyle) -> bool {
    if !app.is_on(id) {
        tag(ui, tr!("уже выключен", "off already", "已关闭"), THEME.text_muted);
        return false;
    }
    styled_button(ui, None, tr!("Отключить мод", "Turn the mod off", "关闭该模组"), style)
        .on_hover_text(tr!(
            "Вместе с модами, которым он нужен. Сначала программа покажет, с какими",
            "Together with the mods that need it. The app shows which ones first",
            "连同依赖它的模组一起关闭。程序会先列出这些模组"
        ))
        .clicked()
}

/// The mod most likely behind the failure, first on the page. Returns it when it is to be
/// turned off.
fn suspect_card(app: &App, ui: &mut Ui, suspect: &Suspect) -> Option<String> {
    let mut turn_off = false;
    full_card(ui, |ui| {
        ui.horizontal(|ui| {
            let serious = suspect.failed != Failed::Nothing;
            let (icon, color) = if serious {
                (ICON_STATUS_CRASH, THEME.accent_rose)
            } else {
                (ICON_STATUS_WARNING, THEME.accent_amber)
            };
            ui.add(svg_icon(icon, Vec2::splat(22.0), color));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(suspect.failed.text())
                        .color(color)
                        .size(16.0)
                        .strong(),
                )
                .wrap(),
            );
        });
        ui.add_space(4.0);
        wrapped(ui, &suspect.text(), THEME.text_primary);
        for reason in &suspect.reasons {
            wrapped(ui, &format!("• {reason}"), THEME.text_secondary);
        }
        ui.add_space(8.0);
        turn_off = turn_off_button(app, ui, &suspect.package_id, ButtonStyle::Primary);
        ui.add_space(4.0);
        hint(
            ui,
            tr!(
                "Это предположение по логу, программа может ошибаться. Если не помогло, включите мод обратно и попробуйте «Поиск сломанного мода».",
                "This is a guess from the log and may be wrong. If it didn't help, turn the mod back on and try the broken mod search.",
                "这是根据日志的推测，可能有误。如果没有帮助，请重新启用该模组并尝试查找损坏的模组。"
            ),
        );
    });
    turn_off.then(|| suspect.package_id.clone())
}

/// Every different error of the log: the cards above tell only of what the app knows. Folded
/// away, unless no mod is blamed above.
fn error_list(ui: &mut Ui, t: I18n, report: &LogReport) {
    if report.errors.is_empty() {
        return;
    }
    let nobody = report.suspect.is_none() && report.culprits.is_empty();
    full_card(ui, |ui| {
        let title = format!("{}: {}", t.get(TranslationKey::ReportErrorList), report.errors.len());
        fold(ui, "analyzer_all_errors", &title, nobody, |ui| {
            few_rows(ui, "analyzer_errors", 20, report.errors.len(), |ui, i| {
                let error = &report.errors[i];
                sunken(ui, |ui| {
                    hint(ui, &error.label(t.language()));
                    let text = egui::RichText::new(&error.text).color(THEME.text_secondary);
                    ui.add(egui::Label::new(text.monospace().size(12.0)).wrap());
                });
                ui.add_space(4.0);
            });
        });
    });
}

/// The mods the log points at, then performance tips. Returns the one to be turned off.
fn render_culprits(app: &App, ui: &mut Ui, report: &LogReport) -> Option<String> {
    let t = app.i18n;
    let mut turn_off = None;
    for culprit in &report.culprits {
        full_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                group_title(ui, &culprit.mod_name);
                if let Some(id) = &culprit.package_id {
                    hint(ui, id);
                }
                let color = match culprit.severity {
                    ErrorSeverity::HardCrash => THEME.accent_rose,
                    ErrorSeverity::Warning => THEME.text_muted,
                    _ => THEME.accent_amber,
                };
                tag(ui, culprit.severity.badge_text(t.language()), color);
            });
            let headline = egui::RichText::new(quoted(&culprit.headline)).color(THEME.text_secondary);
            ui.add(egui::Label::new(headline.strong()).wrap());
            hint(ui, &quoted(&culprit.explanation));
            if !culprit.stack_trace_excerpt.is_empty() {
                ui.add_space(6.0);
                sunken(ui, |ui| {
                    let text = egui::RichText::new(&culprit.stack_trace_excerpt).color(THEME.text_secondary);
                    ui.add(egui::Label::new(text.monospace().size(12.0)).wrap());
                });
            }
            // Not for the game itself, nor for Harmony, which half of the mods stand on.
            let id = culprit.package_id.as_deref();
            let own = |id: &&str| !crate::models::is_protected_package_id(id) && *id != "brrainz.harmony";
            if culprit.harmless() {
                ui.add_space(6.0);
                hint(
                    ui,
                    tr!(
                        "Игра обошлась своей заменой. Это не мешает, мод отключать не нужно.",
                        "The game used a replacement of its own. It does no harm; the mod can stay on.",
                        "游戏已使用自带的替代项。这不影响游戏，无需关闭该模组。"
                    ),
                );
            } else if let Some(id) = id.filter(own) {
                ui.add_space(6.0);
                if turn_off_button(app, ui, id, ButtonStyle::Secondary) {
                    turn_off = Some(id.to_string());
                }
            }
        });
        ui.add_space(8.0);
    }
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::AnalyzerPerfTitle));
        wrapped(ui, t.get(TranslationKey::AnalyzerPerfBody), THEME.text_secondary);
    });
    turn_off
}

fn render_system_issue_card(ui: &mut Ui, t: I18n, issue: SystemCrashIssue, optimizer_available: bool) -> bool {
    let (icon, color, title, desc, mut advice) = match issue {
        SystemCrashIssue::GpuReset => (
            ICON_STATUS_CRASH,
            THEME.accent_rose,
            TranslationKey::CrashGpuResetTitle,
            TranslationKey::CrashGpuResetDesc,
            vec![
                TranslationKey::CrashGpuAdviceOptimizer,
                TranslationKey::CrashGpuAdviceHighQuality,
                TranslationKey::CrashGpuAdviceDriver,
                TranslationKey::CrashGpuAdviceEventLog,
            ],
        ),
        SystemCrashIssue::OutOfMemory => (
            ICON_STATUS_WARNING,
            THEME.accent_amber,
            TranslationKey::CrashOomTitle,
            TranslationKey::CrashOomDesc,
            vec![
                TranslationKey::CrashOomAdviceCloseApps,
                TranslationKey::CrashOomAdvicePagingFile,
                TranslationKey::CrashOomAdviceReduceMods,
            ],
        ),
    };
    if !optimizer_available {
        let with_optimizer = [
            TranslationKey::CrashGpuAdviceOptimizer,
            TranslationKey::CrashOomAdviceReduceMods,
        ];
        advice.retain(|a| !with_optimizer.contains(a));
        if issue == SystemCrashIssue::OutOfMemory {
            advice.push(TranslationKey::CrashOomAdviceFewerMods);
        }
    }
    full_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add(svg_icon(icon, Vec2::splat(20.0), color));
            ui.label(egui::RichText::new(t.get(title)).color(color).size(16.0).strong());
        });
        ui.add_space(4.0);
        wrapped(ui, t.get(desc), THEME.text_secondary);
        ui.add_space(6.0);
        for item in advice {
            wrapped(ui, &format!("• {}", t.get(item)), THEME.text_primary);
        }
        ui.add_space(8.0);
        optimizer_available
            && secondary_button_icon(ui, ICON_OPTIMIZER, t.get(TranslationKey::CrashBtnGoToOptimizer)).clicked()
    })
}

pub fn render_last_good_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let mut icons = Icons::new();
    let (mut remember, mut bisect) = (false, false);
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::LastGoodTitle));
        match &app.analyzer.last_good {
            Some(saved) => {
                let when = local_date_time(saved.saved_at);
                hint(ui, &fmt(t.get(TranslationKey::LastGoodSavedAt), &[&when]));
            }
            None => hint(ui, t.get(TranslationKey::LastGoodNoSnapshot)),
        }
        ui.add_space(6.0);
        if let Some(diff) = &app.analyzer.last_good_diff {
            if diff.is_empty() {
                wrapped(ui, t.get(TranslationKey::LastGoodNoChanges), THEME.accent_emerald);
            } else {
                last_good_changes(app, ui, diff, &mut icons);
            }
            ui.add_space(8.0);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            let suspects = app.analyzer.last_good_diff.as_ref();
            if suspects.is_some_and(|diff| !diff.updated.is_empty() || !diff.added.is_empty()) {
                let idle = app.bisect.session.is_none();
                let label = t.get(TranslationKey::LastGoodBtnBisect);
                let mut button = button_if(ui, idle, Some(ICON_SEARCH), label, ButtonStyle::Secondary);
                if !idle {
                    button = button.on_hover_text(tr!(
                        "Поиск сломанного мода уже идёт: сначала закончите или отмените его",
                        "A broken-mod search is already under way: finish or cancel it first",
                        "故障模组搜索正在进行：请先完成或取消它"
                    ));
                }
                bisect = idle && button.clicked();
            }
            remember = secondary_button(ui, t.get(TranslationKey::LastGoodSaveBtn)).clicked();
        });
    });
    ModsAction::LoadIcons(icons).run(app);
    if bisect {
        app.start_bisect_on_updated();
    }
    if remember {
        app.remember_last_good();
    }
}

/// What is not as it was in the last game that worked; the mods to suspect by name.
fn last_good_changes(app: &App, ui: &mut Ui, diff: &crate::last_good::LastGoodDiff, icons: &mut Icons) {
    let t = app.i18n;
    let count = |key, list: &[String]| fmt(t.get(key), &[&list.len().to_string()]);
    ui.horizontal_wrapped(|ui| {
        for (key, list, color) in [
            (TranslationKey::LastGoodUpdated, &diff.updated, THEME.accent_amber),
            (TranslationKey::LastGoodAdded, &diff.added, THEME.accent_cyan),
            (TranslationKey::LastGoodRemoved, &diff.removed, THEME.text_muted),
        ] {
            if !list.is_empty() {
                tag(ui, &count(key, list), color);
            }
        }
        if diff.order_changed {
            tag(ui, t.get(TranslationKey::LastGoodOrderChanged), THEME.text_muted);
        }
    });
    if diff.updated.is_empty() && diff.added.is_empty() {
        return;
    }
    ui.add_space(4.0);
    wrapped(ui, t.get(TranslationKey::LastGoodUpdatedAdvice), THEME.text_secondary);
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    let updated = tr!("обновлён", "updated", "已更新");
    let added = tr!("добавлен", "added", "新增");
    let of = |list: &[String], word, color| list.iter().map(|id| (id.clone(), word, color)).collect::<Vec<_>>();
    let mut suspects = of(&diff.updated, updated, THEME.accent_amber);
    suspects.extend(of(&diff.added, added, THEME.accent_cyan));
    few_rows(ui, "last_good_suspects", REPORT_ROWS, suspects.len(), |ui, i| {
        let (id, word, color) = &suspects[i];
        let name = |ui: &mut Ui| {
            if let Some(m) = app.find_mod(id) {
                mod_icon(app, ui, m, icons);
            }
            row_name(ui, &app.mod_display_name(id), THEME.text_primary);
        };
        wide_row(ui, false, Sense::hover(), |ui| row_end(ui, word, *color), name).on_hover_text(id);
    });
}

pub fn render_load_time_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let entries = &app.load_time_history.entries;
    let latest = entries.last();
    let in_log = app.analyzer.report.as_ref().and_then(|r| r.load_time_secs);
    let Some(secs) = latest.map(|entry| entry.duration_secs).or(in_log) else {
        return;
    };
    let duration = crate::load_time::format_duration;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::LoadTimeTitle));
        hint(ui, t.get(TranslationKey::LoadTimeHint));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            tag(ui, &duration(secs), THEME.accent_cyan);
            if let Some((entry, change)) = latest.and_then(|entry| Some((entry, entry.change_text()?))) {
                let color = if entry.is_slower() {
                    THEME.accent_amber
                } else {
                    THEME.accent_emerald
                };
                tag(ui, &change, color);
            }
        });
        if entries.len() > 1 {
            ui.add_space(6.0);
            fold(
                ui,
                "load_time_history",
                t.get(TranslationKey::LoadTimeHistoryTitle),
                false,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for entry in entries.iter().rev().take(10) {
                        let mods = fmt(
                            t.get(TranslationKey::LoadTimeModsCount),
                            &[&entry.active_mods.len().to_string()],
                        );
                        let mut end = vec![mods];
                        end.extend(entry.change_text());
                        let when = local_date_time(entry.recorded_at);
                        let start = format!("{}  {when}", duration(entry.duration_secs));
                        wide_row(
                            ui,
                            false,
                            Sense::hover(),
                            |ui| row_end(ui, &end.join(" · "), THEME.text_muted),
                            |ui| row_name(ui, &start, THEME.text_primary),
                        );
                    }
                },
            );
        }
    });
}

/// Which mods load the longest, from the game's own profiler (verbose logging); without it, a
/// button that runs the game once with it. Returns true when that button was pressed.
fn render_load_profile_card(app: &App, ui: &mut Ui, report: &LogReport) -> bool {
    let t = app.i18n;
    let secs = |ms: f64| crate::load_time::format_duration((ms / 1000.0) as f32);
    let pending = app.analyzer.measure_next_launch || crate::load_profile::measured_launch_pending();
    let measure = |ui: &mut Ui, label| {
        ui.add_space(6.0);
        if pending {
            wrapped(ui, t.get(TranslationKey::LoadProfilePending), THEME.accent_amber);
        }
        !pending && secondary_button_icon(ui, ICON_PLAY, t.get(label)).clicked()
    };
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::LoadProfileTitle));
        let Some(profile) = &report.load_profile else {
            hint(ui, t.get(TranslationKey::LoadProfileNone));
            return measure(ui, TranslationKey::LoadProfileMeasure);
        };
        hint(ui, t.get(TranslationKey::LoadProfileHint));
        let by_mods: f64 = profile.mods.iter().map(|m| m.total_ms()).sum();
        let total = [secs(profile.total_ms), secs(by_mods)];
        let total = fmt(t.get(TranslationKey::LoadProfileTotal), &[&total[0], &total[1]]);
        wrapped(ui, &total, THEME.text_secondary);
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        few_rows(ui, "load_profile", REPORT_ROWS, profile.mods.len(), |ui, i| {
            let m = &profile.mods[i];
            let name = app.find_mod(&m.id).filter(|_| !m.unmatched_class);
            let name = name.map_or(m.id.as_str(), |info| info.name.as_str());
            let mut parts: Vec<String> = Vec::new();
            for (ms, key) in [
                (m.content_ms, TranslationKey::LoadProfileFiles),
                (m.classes_ms, TranslationKey::LoadProfileCode),
                (m.defs_ms + m.init_ms, TranslationKey::LoadProfileDefs),
            ] {
                if ms >= 50.0 {
                    parts.push(fmt(t.get(key), &[&secs(ms)]));
                }
            }
            if m.unmatched_class {
                parts.push(t.get(TranslationKey::LoadProfileUnknownClass).to_string());
            }
            let odd = app.analyzer.odd_textures.get(&m.id.to_lowercase());
            let odd = odd.filter(|count| count.0 > 0).map(|count| count.0.to_string());
            let end = |ui: &mut Ui| {
                row_end(ui, &secs(m.total_ms()), THEME.text_primary);
                if let Some(odd) = &odd {
                    let text = fmt(t.get(TranslationKey::LoadProfileOddTextures), &[odd]);
                    if let Some(tag) = tag_if_fits(ui, &text, THEME.accent_amber) {
                        tag.on_hover_text(t.get(TranslationKey::LoadProfileOddTexturesHint));
                    }
                }
            };
            let parts = parts.join(" · ");
            let start = |ui: &mut Ui| {
                row_name(ui, name, THEME.text_primary);
                row_name(ui, &parts, THEME.text_muted);
            };
            wide_row(ui, false, Sense::hover(), end, start).on_hover_text(format!("{name}\n{parts}"));
        });
        ui.add_space(4.0);
        let shared = secs(profile.shared_ms());
        hint(ui, &fmt(t.get(TranslationKey::LoadProfileShared), &[&shared]));
        if app.odd_textures_counting() {
            hint(ui, t.get(TranslationKey::LoadProfileCounting));
        }
        measure(ui, TranslationKey::LoadProfileMeasureAgain)
    })
}

/// Rows shown before the rest is behind "Show all".
const REPORT_ROWS: usize = 10;

/// What the companion mod wrote after loading: texture memory per mod, replaced defs and
/// methods several mods patch.
fn render_companion_report(app: &App, ui: &mut Ui, report: &CompanionReport) {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::CompanionReportTitle));
        let when = local_date_time(u64::try_from(report.written_unix).unwrap_or(0));
        let game = report.game.as_deref().unwrap_or("?");
        hint(ui, &fmt(t.get(TranslationKey::CompanionReportRun), &[&when, game]));
        hint(ui, t.get(TranslationKey::CompanionReportHint));
        if report.mods_differ(&app.active_mods) {
            wrapped(
                ui,
                t.get(TranslationKey::CompanionReportModsChanged),
                THEME.accent_amber,
            );
        }
        part_errors(ui, t, &report.errors);
    });
    ui.add_space(8.0);
    full_card(ui, |ui| report_textures(ui, t, report));
    if report.def_overrides.is_some() {
        ui.add_space(8.0);
        full_card(ui, |ui| report_defs(app, ui, report));
    }
    ui.add_space(8.0);
    full_card(ui, |ui| report_patches(ui, t, report));
}

fn part_errors(ui: &mut Ui, t: I18n, errors: &[String]) {
    for error in errors {
        let text = fmt(t.get(TranslationKey::CompanionReportPartFailed), &[error]);
        wrapped(ui, &text, THEME.accent_rose);
    }
}

/// The mods' load per game tick, measured by the companion on request: the button that
/// asks for it and the last measurement. Returns whether the button was clicked.
fn render_tick_profile_card(app: &App, ui: &mut Ui) -> bool {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::TickProfileTitle));
        hint(ui, t.get(TranslationKey::TickProfileHint));
        ui.add_space(6.0);
        let waiting = crate::tick_profile::request_path(app.mods_config_path.as_deref()).is_file();
        let label = t.get(TranslationKey::TickProfileBtn);
        let clicked = button_if(ui, !waiting, None, label, ButtonStyle::Secondary)
            .on_hover_text(t.get(TranslationKey::TickProfileBtnHint))
            .clicked();
        if waiting {
            wrapped(ui, t.get(TranslationKey::TickProfileWaiting), THEME.accent_amber);
        }
        let Some(profile) = app.analyzer.tick_profile.as_ref() else {
            return clicked;
        };
        ui.add_space(8.0);
        let run = [
            local_date_time(profile.written_unix),
            profile.game.clone().unwrap_or_else(|| "?".into()),
            profile.ticks.to_string(),
        ];
        hint(
            ui,
            &fmt(t.get(TranslationKey::TickProfileRun), &[&run[0], &run[1], &run[2]]),
        );
        let ms = [profile.tick_ms, profile.mods_ms()].map(|ms| format!("{ms:.2}"));
        let color = if profile.tick_ms > crate::tick_profile::TICK_BUDGET_MS {
            THEME.accent_amber
        } else {
            THEME.text_secondary
        };
        wrapped(
            ui,
            &fmt(t.get(TranslationKey::TickProfileTotal), &[&ms[0], &ms[1]]),
            color,
        );
        if profile.skipped_methods > 0 {
            let skipped = profile.skipped_methods.to_string();
            let text = fmt(t.get(TranslationKey::TickProfileSkipped), &[&skipped]);
            wrapped(ui, &text, THEME.accent_amber);
        }
        part_errors(ui, t, &profile.errors);
        ui.add_space(6.0);
        if profile.mods.is_empty() {
            hint(ui, t.get(TranslationKey::TickProfileNoMods));
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        few_rows(ui, "tick_profile", REPORT_ROWS, profile.mods.len(), |ui, i| {
            let m = &profile.mods[i];
            let name = if m.name.is_empty() { &m.id } else { &m.name };
            let load = tr!(
                "{} мс · {}%",
                "{} ms · {}%",
                "{} 毫秒 · {}%",
                format!("{:.3}", m.ms),
                format!("{:.1}", profile.share(m))
            );
            let methods: Vec<String> = m.methods.iter().map(|x| format!("{:.3} — {}", x.ms, x.name)).collect();
            fold_row(
                ui,
                ("tick_profile", &m.id),
                |ui| row_end(ui, &load, THEME.text_secondary),
                |ui| row_name(ui, name, THEME.text_primary),
                |ui| lines(ui, methods.iter().map(String::as_str)),
            );
        });
        clicked
    })
}

fn size_text(t: I18n, bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        fmt(t.get(TranslationKey::CompanionGb), &[&format!("{:.1}", mb / 1024.0)])
    } else {
        fmt(t.get(TranslationKey::CompanionMb), &[&format!("{mb:.0}")])
    }
}

fn report_textures(ui: &mut Ui, t: I18n, report: &CompanionReport) {
    group_title(ui, t.get(TranslationKey::CompanionVramTitle));
    let Some(textures) = &report.textures else {
        // A failed part is already among the errors; otherwise it is 1.7.
        if !report.errors.iter().any(|e| e.starts_with("textures")) {
            hint(ui, t.get(TranslationKey::CompanionVramNotOn17));
        }
        return;
    };
    let mut total = fmt(
        t.get(TranslationKey::CompanionVramTotal),
        &[
            &size_text(t, textures.all_bytes),
            &textures.all_count.to_string(),
            &size_text(t, textures.vram_mb * 1024 * 1024),
        ],
    );
    // Unity counts it only with texture streaming on; RimWorld 1.6 gives 0.
    if textures.engine_bytes > 0 {
        total.push_str(" · ");
        let engine = size_text(t, textures.engine_bytes);
        total.push_str(&fmt(t.get(TranslationKey::CompanionVramEngine), &[&engine]));
    }
    wrapped(ui, &total, THEME.text_secondary);
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    let heaviest = report.heaviest_mods();
    few_rows(ui, "companion_vram", REPORT_ROWS, heaviest.len(), |ui, i| {
        let m = &heaviest[i];
        let end = |ui: &mut Ui| {
            row_end(ui, &size_text(t, m.bytes), THEME.text_primary);
            row_end(
                ui,
                &tr!("текстур: {}", "textures: {}", "纹理：{}", m.count),
                THEME.text_muted,
            );
            if m.uncompressed > 0 {
                let loose = [m.uncompressed.to_string(), size_text(t, m.uncompressed_bytes)];
                let text = fmt(
                    t.get(TranslationKey::CompanionVramUncompressed),
                    &[&loose[0], &loose[1]],
                );
                if let Some(tag) = tag_if_fits(ui, &text, THEME.accent_amber) {
                    tag.on_hover_text(t.get(TranslationKey::CompanionVramUncompressedHint));
                }
            }
        };
        let start = |ui: &mut Ui| row_name(ui, report.mod_name(m.mod_index), THEME.text_primary);
        wide_row(ui, false, Sense::hover(), end, start);
    });
}

/// Replaced defs. Pairs where one mod names the other in About.xml (an add-on, a patch) are
/// folded away as intended; the rest come with a question, not a verdict, and with buttons to both
/// mods' Workshop pages, where their authors say how they are meant to be used.
fn report_defs(app: &App, ui: &mut Ui, report: &CompanionReport) {
    use crate::companion_report::{pair_is_declared, OverridePair};
    let t = app.i18n;
    group_title(ui, t.get(TranslationKey::CompanionDefsTitle));
    hint(ui, t.get(TranslationKey::CompanionDefsHint));
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    let find_mod = |id: &str| crate::app::lookup_mod(&app.mod_index, &app.all_mods, id);
    let (between, over_game) = report.override_pairs();
    let (intended, unexplained): (Vec<OverridePair>, Vec<OverridePair>) = between.into_iter().partition(|p| {
        let (w, l) = report.pair_ids(p);
        pair_is_declared(find_mod(w), w, find_mod(l), l)
    });
    let pages = |ui: &mut Ui, p: &OverridePair| {
        let (w, l) = report.pair_ids(p);
        for (index, id) in [(p.winner, w), (p.loser, l)] {
            if let Some(item) = find_mod(id).and_then(crate::app::workshop_id_of) {
                let label = fmt(t.get(TranslationKey::CompanionDefsPage), &[report.mod_name(index)]);
                if small_button(ui, &label, ButtonStyle::Secondary).clicked() {
                    open_in_workshop_tab(ui.ctx(), &item);
                }
            }
        }
    };
    let pairs = |ui: &mut Ui, id: &str, pairs: &[OverridePair]| {
        few_rows(ui, id, REPORT_ROWS, pairs.len(), |ui, i| {
            let p = &pairs[i];
            let title = tr!(
                "«{}» заменил у «{}»",
                "\"{}\" replaced in \"{}\"",
                "「{}」替换了「{}」",
                report.mod_name(p.winner),
                report.mod_name(p.loser)
            );
            let count = p.defs.len().to_string();
            fold_row(
                ui,
                (id, p.winner, p.loser),
                |ui| row_end(ui, &count, THEME.text_muted),
                |ui| row_name(ui, &title, THEME.text_primary),
                |ui| {
                    ui.horizontal_wrapped(|ui| pages(ui, p));
                    lines(ui, p.defs.iter().map(String::as_str));
                },
            );
        });
    };
    if unexplained.is_empty() && intended.is_empty() {
        wrapped(ui, t.get(TranslationKey::CompanionDefsNone), THEME.accent_emerald);
    }
    if !unexplained.is_empty() {
        let count = unexplained.len().to_string();
        let text = fmt(t.get(TranslationKey::CompanionDefsBetween), &[&count]);
        wrapped(ui, &text, THEME.accent_amber);
        hint(ui, t.get(TranslationKey::CompanionDefsCheck));
        ui.add_space(4.0);
        pairs(ui, "companion_defs", &unexplained);
    }
    for (id, title, list) in [
        (
            "companion_defs_intended",
            TranslationKey::CompanionDefsIntended,
            &intended,
        ),
        ("companion_defs_game", TranslationKey::CompanionDefsOverGame, &over_game),
    ] {
        if !list.is_empty() {
            ui.add_space(8.0);
            let title = fmt(t.get(title), &[&list.len().to_string()]);
            fold(ui, id, &title, false, |ui| pairs(ui, id, list));
        }
    }
}

fn report_patches(ui: &mut Ui, t: I18n, report: &CompanionReport) {
    use crate::companion_report::PatchRisk;
    group_title(ui, t.get(TranslationKey::CompanionPatchesTitle));
    let Some(harmony) = &report.harmony else {
        if !report.errors.iter().any(|e| e.starts_with("harmony")) {
            hint(ui, t.get(TranslationKey::CompanionPatchesNoHarmony));
        }
        return;
    };
    hint(ui, t.get(TranslationKey::CompanionPatchesHint));
    let methods = report.shared_methods();
    let count = |risk: PatchRisk| methods.iter().filter(|m| m.risk == risk).count().to_string();
    let summary = fmt(
        t.get(TranslationKey::CompanionPatchesSummary),
        &[
            harmony.version.as_deref().unwrap_or("?"),
            &harmony.patched_methods.to_string(),
            &methods.len().to_string(),
            &count(PatchRisk::High),
            &count(PatchRisk::Some),
        ],
    );
    wrapped(ui, &summary, THEME.text_secondary);
    if methods.is_empty() {
        wrapped(ui, t.get(TranslationKey::CompanionPatchesNone), THEME.accent_emerald);
        return;
    }
    let can_cancel = t.get(TranslationKey::CompanionPatchCanCancel);
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    few_rows(ui, "companion_patches", REPORT_ROWS, methods.len(), |ui, i| {
        let m = &methods[i];
        let color = match m.risk {
            PatchRisk::High => THEME.accent_rose,
            PatchRisk::Some => THEME.accent_amber,
            PatchRisk::Low => THEME.text_primary,
        };
        let mods = tr!("модов: {}", "mods: {}", "模组：{}", m.patchers.len());
        fold_row(
            ui,
            ("companion_patches", &m.method),
            |ui| row_end(ui, &mods, THEME.text_muted),
            |ui| row_name(ui, crate::companion_report::short_method(&m.method), color),
            |ui| {
                hint(ui, &m.method);
                for p in &m.patchers {
                    let mut kinds = p.kinds.join(", ");
                    if p.skips {
                        kinds.push_str(" · ");
                        kinds.push_str(can_cancel);
                    }
                    wrapped(ui, &format!("{} ({kinds})", p.name), THEME.text_secondary);
                }
            },
        );
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineLevel {
    Error,
    Warning,
    Info,
}

fn classify_log_line(line: &str) -> LineLevel {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error")
        || lower.contains("exception")
        || lower.contains("failed to")
        || lower.contains("could not load")
        || lower.contains("device_removed")
        || lower.contains("crash")
    {
        LineLevel::Error
    } else if lower.contains("warning") || lower.contains("warn") {
        LineLevel::Warning
    } else {
        LineLevel::Info
    }
}

/// A matching log line: (line number, byte start, byte end, level).
type LogRow = (usize, usize, usize, LineLevel);
/// The last filter of the full log view: (search, level, log file, log size) and its rows.
type FilterCache = (
    (String, LogLevelFilter, std::path::PathBuf, usize),
    std::sync::Arc<Vec<LogRow>>,
);

/// Lines of `content` of the given level that contain `filter` (already lower case).
fn filter_log_lines(content: &str, filter: &str, level_filter: LogLevelFilter) -> Vec<LogRow> {
    let mut rows = Vec::new();
    let mut start = 0usize;
    for (idx, raw) in content.split_inclusive('\n').enumerate() {
        let line = raw.trim_end_matches(['\n', '\r']);
        let (line_start, line_end) = (start, start + line.len());
        start += raw.len();
        let level = classify_log_line(line);
        let matches_level = match level_filter {
            LogLevelFilter::All => true,
            LogLevelFilter::Errors => level == LineLevel::Error,
            LogLevelFilter::Warnings => level == LineLevel::Warning,
            LogLevelFilter::Info => level == LineLevel::Info,
        };
        if matches_level && (filter.is_empty() || line.to_lowercase().contains(filter)) {
            rows.push((idx + 1, line_start, line_end, level));
        }
    }
    rows
}

fn render_full_log_view(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let Some(ref report) = app.analyzer.report else { return };

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        for (level, key) in [
            (LogLevelFilter::All, TranslationKey::AnalyzerFilterAll),
            (LogLevelFilter::Errors, TranslationKey::AnalyzerFilterErrors),
            (LogLevelFilter::Warnings, TranslationKey::AnalyzerFilterWarnings),
            (LogLevelFilter::Info, TranslationKey::AnalyzerFilterInfo),
        ] {
            let on = app.analyzer.level_filter == level;
            if chip(ui, None, t.get(key), 0, on).clicked() {
                app.analyzer.level_filter = level;
            }
        }
        let find = t.get(TranslationKey::AnalyzerFilterHint);
        search_input_width(ui, &mut app.analyzer.filter_text, find, 260.0);
    });
    ui.add_space(6.0);

    let filter_text = app.analyzer.filter_text.trim().to_lowercase();
    let level_filter = app.analyzer.level_filter;

    // Matching lines, worked out again only when the search, the level or the log change: a
    // log has tens of thousands of lines, too many to sort through every frame.
    let key = (
        filter_text,
        level_filter,
        report.log_path.clone(),
        report.raw_content.len(),
    );
    let cache_id = egui::Id::unique("analyzer_full_log_filter");
    let cached: Option<FilterCache> = ui.data(|d| d.get_temp(cache_id));
    let rows = match cached {
        Some(c) if c.0 == key => c.1,
        _ => {
            let rows = std::sync::Arc::new(filter_log_lines(&report.raw_content, &key.0, level_filter));
            ui.data_mut(|d| d.insert_temp(cache_id, (key, rows.clone())));
            rows
        }
    };
    let filtered_lines: Vec<(usize, &str, LineLevel)> = rows
        .iter()
        .map(|&(line_no, start, end, level)| (line_no, &report.raw_content[start..end], level))
        .collect();

    let total_lines = report.total_lines;
    let shown_count = filtered_lines.len();

    let shown = format!(
        "{}: {shown_count} / {total_lines}",
        t.get(TranslationKey::AnalyzerTabFullLog)
    );
    hint(ui, &shown);
    ui.add_space(4.0);

    const LOG_ROW_H: f32 = 20.0;
    sunken(ui, |ui| {
        egui::ScrollArea::both()
            .id_salt("analyzer_full_log_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, LOG_ROW_H, filtered_lines.len(), |ui, range| {
                for &(line_no, line_text, level) in &filtered_lines[range] {
                    let text_color = match level {
                        LineLevel::Error => THEME.accent_rose,
                        LineLevel::Warning => THEME.accent_amber,
                        LineLevel::Info => THEME.text_secondary,
                    };

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.allocate_ui(egui::vec2(50.0, LOG_ROW_H), |ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    egui::RichText::new(format!("{}", line_no))
                                        .color(THEME.text_muted)
                                        .monospace()
                                        .size(11.0),
                                );
                            });
                        });

                        let resp = ui.add(
                            egui::Label::new(egui::RichText::new(line_text).color(text_color).monospace().size(11.0))
                                .selectable(true),
                        );

                        resp.context_menu(|ui| {
                            if ui.button(t.get(TranslationKey::AnalyzerCopyLine)).clicked() {
                                ui.ctx().copy_text(line_text.to_string());
                                ui.close();
                            }
                        });
                    });
                }
            });
    });
}

/// The names a report puts between backticks (it may go to GitHub), in the quotes of the
/// interface; quotes that came with a name from the log go.
fn quoted(text: &str) -> String {
    let (open, close) = tr!("«|»", "\"|\"", "「|」").split_once('|').unwrap_or_default();
    let mut out = String::new();
    for (i, part) in text.split('`').enumerate() {
        if i % 2 == 0 {
            out.push_str(part);
        } else {
            out.push_str(open);
            out.push_str(part.trim_matches(['\'', '"']));
            out.push_str(close);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    #[test]
    fn names_in_a_report_are_in_plain_quotes() {
        let text = quoted("Missing ThingDef `'Things/Smoke'` in `Mod`");
        assert!(!text.contains('`') && !text.contains('\''), "{text}");
        assert!(text.contains(tr!(
            "«Things/Smoke» in «Mod»",
            "\"Things/Smoke\" in \"Mod\"",
            "「Things/Smoke」 in 「Mod」"
        )));
    }

    #[test]
    fn what_the_companion_found_is_read_in_rows_that_open() {
        let report: CompanionReport =
            serde_json::from_str(include_str!("../../tests/data/companion_report_sample.json")).unwrap();
        let app = App::default();
        let (between, _) = report.override_pairs();
        let pair = &between[0];
        let methods = report.shared_methods();
        let mut screen = Screen::new(640.0, 4000.0, 1.5);
        let page = |ui: &mut Ui| render_companion_report(&app, ui, &report);
        screen.draw(page);
        assert_eq!(screen.unreadable(), [""; 0]);
        // What was replaced, and who patches a method, is behind their rows.
        let title = tr!(
            "«{}» заменил у «{}»",
            "\"{}\" replaced in \"{}\"",
            "「{}」替换了「{}」",
            report.mod_name(pair.winner),
            report.mod_name(pair.loser)
        );
        let short = crate::companion_report::short_method(&methods[0].method);
        let patcher = methods[0].patchers[0].name.as_str();
        for (row, inside) in [(title.as_str(), pair.defs[0].as_str()), (short, patcher)] {
            assert!(!screen.shows(inside), "{inside}");
            // A long name is cut in its row.
            let start: String = row.chars().take(12).collect();
            for shown in [true, false] {
                screen.click(screen.text(&start).center(), page);
                assert_eq!(screen.shows(inside), shown, "{row}");
            }
        }
    }

    #[test]
    fn a_mod_the_log_points_at_shows_its_line() {
        let culprit = crate::analyzer::CrashCulprit {
            mod_name: "A mod with a long name that does not fit into one line".into(),
            package_id: Some("some.author.a.mod.with.a.long.name".into()),
            mod_dir: None,
            severity: ErrorSeverity::DefException,
            headline: "Something is wrong with its files".into(),
            explanation: "What that means, and what to do about it".into(),
            stack_trace_excerpt: "at Verse.Something.DoIt(Thing thing) [0x0001] in <somewhere>:0".into(),
            occurrences: 3,
        };
        let report = LogReport {
            culprits: vec![culprit],
            ..Default::default()
        };
        let mut screen = Screen::new(420.0, 900.0, 1.5);
        screen.draw(|ui| {
            render_culprits(&App::default(), ui, &report);
        });
        assert_eq!(screen.unreadable(), [""; 0]);
        assert!(screen.shows("at Verse.Something"));
    }

    #[test]
    fn the_suspect_goes_off_with_the_mods_that_need_it() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        let needs = |id: &str, needs: &[&str]| crate::models::ModInfo {
            package_id: id.into(),
            name: format!("Mod {id}"),
            dependencies: needs.iter().map(|n| n.to_string()).collect(),
            ..Default::default()
        };
        app.all_mods = vec![
            needs("bad.mod", &[]),
            needs("needs.bad", &["Bad.Mod"]),
            needs("needs.both", &["needs.bad"]),
            needs("other.mod", &[]),
        ];
        app.rebuild_mod_index();
        let all = ["ludeon.rimworld", "bad.mod", "needs.bad", "needs.both", "other.mod"];
        app.active_mods = all.map(String::from).to_vec();
        let suspect = Suspect {
            package_id: "Bad.Mod".into(),
            name: "A bad mod with quite a long name of its own".into(),
            failed: Failed::NewGame,
            reasons: vec!["its objects were loaded broken: Some_Long_Name_Of_A_Gun, Another_Long_One +5".into()],
        };
        app.analyzer.report = Some(LogReport {
            suspect: Some(suspect.clone()),
            ..Default::default()
        });
        let button = tr!("Отключить мод", "Turn the mod off", "关闭该模组");
        let mut asked = None;
        for (width, scale) in [(420.0, 1.5), (1000.0, 1.0)] {
            let mut screen = Screen::new(width, 700.0, scale);
            screen.draw(|ui| asked = suspect_card(&app, ui, &suspect));
            assert_eq!(screen.unreadable(), [""; 0], "{width}");
            let at = screen.text(button).center();
            screen.click(at, |ui| asked = suspect_card(&app, ui, &suspect).or(asked.take()));
        }
        assert_eq!(asked.as_deref(), Some("Bad.Mod"));
        app.ask_to_turn_off("Bad.Mod");
        let Some(crate::app::PendingQuestion::TurnOff(ids)) = app.pending_question.take() else {
            panic!("no question");
        };
        assert_eq!(ids, ["bad.mod", "needs.bad", "needs.both"]);
        assert_eq!(app.active_mods.len(), 5, "nothing before the answer");
        app.turn_off(&ids);
        assert_eq!(app.active_mods, ["ludeon.rimworld", "other.mod"]);
        let mut screen = Screen::new(600.0, 700.0, 1.0);
        screen.draw(|ui| asked = suspect_card(&app, ui, &suspect));
        assert!(!screen.shows(button), "it is off already");
    }

    #[test]
    fn full_log_filter_slices_lines_exactly() {
        let log = "Loading mods\r\nException: boom\r\nWarning: careful\nplain line\n";
        let all = filter_log_lines(log, "", LogLevelFilter::All);
        assert_eq!(all.len(), 4);
        let text: Vec<&str> = all.iter().map(|&(_, s, e, _)| &log[s..e]).collect();
        assert_eq!(
            text,
            ["Loading mods", "Exception: boom", "Warning: careful", "plain line"]
        );

        let errors = filter_log_lines(log, "", LogLevelFilter::Errors);
        assert_eq!(
            errors.iter().map(|r| r.0).collect::<Vec<_>>(),
            [2],
            "line numbers from 1"
        );

        let found = filter_log_lines(log, "careful", LogLevelFilter::All);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].3, LineLevel::Warning);
    }
}
