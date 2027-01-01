//! Tabs the player has taken out of the program into windows of their own.

use super::*;

use crate::ui::windows::Place;

#[derive(Default)]
pub struct TabWindow {
    open: bool,
    /// Where it was, for the next time it is opened.
    place: Option<Place>,
}

/// The name of a tab's window for `ui::windows`.
fn key(tab: AppTab) -> String {
    format!("tab {tab:?}")
}

impl App {
    /// The tab is in a window of its own. Settings never is: the program has to show something.
    pub fn tab_in_window(&self, tab: AppTab) -> bool {
        self.tab_windows.get(&tab).is_some_and(|window| window.open)
    }

    fn put_tab(&mut self, tab: AppTab, in_window: bool) {
        self.tab_windows.entry(tab).or_default().open = in_window;
        if !in_window {
            self.current_tab = tab;
        } else if self.current_tab == tab {
            self.current_tab = self.first_tab();
        }
    }

    /// The first tab shown in the program itself.
    pub(crate) fn first_tab(&self) -> AppTab {
        let mut tabs = self.visible_tabs().into_iter();
        tabs.find(|tab| !self.tab_in_window(*tab)).unwrap_or(AppTab::Settings)
    }

    /// What takes a tab out: an item in the menu of its row in the side bar, and the button at the
    /// row's end where there is room for it.
    pub(super) fn tab_window_button(&mut self, ui: &egui::Ui, tab: AppTab, item: &egui::Response, button: bool) {
        let out = self.tab_in_window(tab);
        let mut change = false;
        item.context_menu(|ui| {
            let label = if out {
                tr!("Вернуть в программу", "Put back into the program", "放回程序中")
            } else {
                tr!("Открыть в отдельном окне", "Open in its own window", "在独立窗口中打开")
            };
            if ui.button(label).clicked() {
                change = true;
                ui.close();
            }
        });
        if button {
            let hint = if out {
                tr!(
                    "Вкладка в отдельном окне. Нажмите, чтобы вернуть её в программу",
                    "The tab is in its own window. Click to put it back into the program",
                    "该标签页位于独立窗口中。点击可放回程序"
                )
            } else {
                tr!(
                    "Открепить: эта вкладка в отдельном окне",
                    "Detach: this tab in a window of its own",
                    "分离：在独立窗口中显示此标签页"
                )
            };
            change |= crate::ui::components::nav_end_button(ui, item, ICON_EXTERNAL)
                .on_hover_text(hint)
                .clicked();
        }
        if change {
            self.put_tab(tab, !out);
        }
    }

    /// The windows, each with its tab.
    pub(super) fn render_tab_windows(&mut self, ctx: &egui::Context) {
        for tab in AppTab::ALL.into_iter().filter(|tab| *tab != AppTab::Settings) {
            if !self.tab_in_window(tab) {
                continue;
            }
            let mut place = self.tab_windows.get(&tab).and_then(|window| window.place);
            let (title, size) = (self.tab_name(tab), egui::vec2(1000.0, 720.0));
            let open = windows::pane(ctx, &key(tab), title, false, size, &mut place, |ui| {
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
                    crate::ui::view_search::open(ctx);
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                }
                self.accept_drops(ui.ctx());
                egui::CentralPanel::default()
                    .frame(super::page_frame())
                    .show(ui, |ui| self.render_tab(tab, ui));
            });
            self.tab_windows.insert(tab, TabWindow { open, place });
            if !open {
                self.current_tab = tab;
            }
        }
    }

    /// Something leads to a tab that is in its own window: that window comes to the front, and
    /// the program goes on with the tab it showed.
    pub(super) fn go_to_tab_window(&mut self, ctx: &egui::Context, shown: AppTab) {
        if self.tab_in_window(self.current_tab) {
            windows::show_pane(ctx, &key(self.current_tab));
            self.current_tab = if self.tab_in_window(shown) {
                self.first_tab()
            } else {
                shown
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_never_shows_a_tab_that_is_in_its_own_window() {
        let mut app = App::build(None);
        app.ui_prefs.tabs = Default::default();
        let ctx = egui::Context::default();
        app.current_tab = AppTab::Mods;
        app.put_tab(AppTab::Mods, true);
        assert_eq!(app.current_tab, AppTab::Sets);
        // "Open in the mods" and the like.
        app.current_tab = AppTab::Mods;
        app.go_to_tab_window(&ctx, AppTab::Workshop);
        assert_eq!(app.current_tab, AppTab::Workshop);
        // From the window itself, while the program shows the last one that was left.
        for tab in app.visible_tabs() {
            if tab != AppTab::Settings {
                app.put_tab(tab, true);
            }
        }
        assert_eq!(app.current_tab, AppTab::Settings);
        // Back in the program: there it is.
        app.put_tab(AppTab::Saves, false);
        assert_eq!(app.current_tab, AppTab::Saves);
        app.go_to_tab_window(&ctx, AppTab::Settings);
        assert_eq!(app.current_tab, AppTab::Saves);
    }
}
