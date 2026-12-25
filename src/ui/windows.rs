//! The program's other windows. Each is a window of the system: it goes past the edges of the
//! program's own and to another screen. Where the system shows one window at a time (Steam
//! Deck's Game Mode), and in tests, it is a window inside the program.

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, pos2, vec2, Pos2, Rect, Ui, Vec2, ViewportBuilder, ViewportId};

use super::components::{hint, secondary_button, styled_button, wrapped, ButtonStyle};
use super::theme::THEME;
use crate::i18n::tr;

/// Around what is in a window.
const MARGIN: f32 = 16.0;
/// The title bar of a window of the system, about.
const TITLE_BAR: f32 = 32.0;

/// A size or a place asked for. Once the window has had it, any other one is the player's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Asked {
    value: Vec2,
    had: bool,
    by_hand: bool,
    /// Frames it has been waited for: some systems place and size windows as they like.
    waited: u8,
}

impl Asked {
    fn new(value: Vec2) -> Self {
        Self {
            value,
            had: false,
            by_hand: false,
            waited: 0,
        }
    }

    fn ask(&mut self, value: Vec2) {
        if !self.by_hand && value != self.value {
            *self = Self::new(value);
        }
    }

    fn see(&mut self, now: Vec2) {
        let same = (now - self.value).abs().max_elem() < 2.0;
        self.by_hand |= self.had && !same;
        self.had |= same;
        self.waited = self.waited.saturating_add(1);
    }

    fn on_the_way(&self) -> bool {
        !self.had && self.waited < 5
    }
}

/// An open window as its last frame left it.
#[derive(Clone, Copy)]
struct Shown {
    frame: u64,
    /// Frames it has been open. It is seen from the third on, with its size and its colors.
    age: u32,
    size: Asked,
    position: Option<Asked>,
}

impl Shown {
    fn of(ctx: &egui::Context, id: egui::Id, size: Vec2, position: Option<Pos2>) -> Self {
        let frame = ctx.cumulative_frame_nr();
        let before = ctx.data(|d| d.get_temp::<Self>(id));
        let mut shown = before.filter(|s| frame <= s.frame + 1).unwrap_or(Self {
            frame,
            age: 0,
            size: Asked::new(size),
            position: position.map(|p| Asked::new(p.to_vec2())),
        });
        if shown.frame < frame {
            shown.frame = frame;
            shown.age += 1;
        }
        let (outer, inner) = rects(ctx, id);
        if let Some(inner) = inner {
            shown.size.see(inner.size());
        }
        if let (Some(outer), Some(position)) = (outer, &mut shown.position) {
            position.see(outer.min.to_vec2());
        }
        shown
    }

    fn builder(&self, title: &str) -> ViewportBuilder {
        let builder = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(self.size.value)
            .with_visible(self.age >= 2)
            // Pictures of the program are taken off screen: they take no focus.
            .with_active(!crate::app::taking_picture());
        match self.position {
            Some(position) => builder.with_position(position.value.to_pos2()),
            None => builder,
        }
    }

    fn keep(self, ctx: &egui::Context, id: egui::Id) {
        if self.age < 3 || self.size.on_the_way() {
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.insert_temp(id, self));
    }
}

/// Where the window is on the screen: with its frame, and without.
fn rects(ctx: &egui::Context, id: egui::Id) -> (Option<Rect>, Option<Rect>) {
    let of = |v: &egui::ViewportInfo| (v.outer_rect, v.inner_rect);
    ctx.input(|i| i.raw.viewports.get(&ViewportId::from_hash_of(id)).map(of))
        .unwrap_or_default()
}

/// The window of the program that has the keyboard: a tab may be in one of its own.
fn window_in_use(ctx: &egui::Context) -> Option<Rect> {
    ctx.input(|i| {
        let mut windows = i.raw.viewports.values();
        let in_use = windows.find(|window| window.focused == Some(true));
        in_use.unwrap_or(i.viewport()).outer_rect
    })
}

/// A window as high as what is in it, until the player gives it a size of their own.
/// `contents` gets the height it may take; what is higher scrolls.
/// False: it was closed, by its button or with Escape.
pub fn dialog(ctx: &egui::Context, key: &str, title: &str, width: f32, mut contents: impl FnMut(&mut Ui, f32)) -> bool {
    let id = egui::Id::unique(("window", key));
    if ctx.embed_viewports() {
        let screen = ctx.content_rect();
        let width = width.min(screen.width() - 64.0).max(240.0);
        let room = (screen.height() - 96.0).max(200.0);
        // Escape is for the window above the others.
        let above = ctx.memory(|m| {
            let visible = |layer: &egui::LayerId| layer.order == egui::Order::Middle && m.areas().is_visible(layer);
            m.layer_ids().filter(visible).last()
        });
        let escape = above.is_none_or(|top| top.id == id) && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let window = |window: egui::Window<'static>| window.resizable(false);
        return inside(ctx, id, title, window, |ui| {
            ui.set_width(width);
            fitted(ui, room, &mut contents);
        }) && !escape;
    }
    if !can_show(ctx, id) {
        return true;
    }

    let screen = ctx.input(|i| i.viewport().monitor_size);
    // Not higher than the program, but for a small one.
    let highest = screen.map_or(f32::INFINITY, |s| s.y - 80.0);
    let room = (ctx.content_rect().height() + TITLE_BAR).max(600.0).min(highest) - TITLE_BAR - 2.0 * MARGIN;
    let mut shown = Shown::of(ctx, id, vec2(width, 100.0) + Vec2::splat(2.0 * MARGIN), None);
    let builder = shown
        .builder(title)
        .with_taskbar(false)
        .with_minimize_button(false)
        .with_maximize_button(false)
        .with_window_type(egui::X11WindowType::Dialog);
    let mut open = true;
    let mut height = 0.0;
    native(ctx, id, builder, |ui, close| {
        let escape = !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(egui::Key::Escape));
        open &= !close && !escape;
        let all = ui.max_rect().shrink(MARGIN);
        let size = if shown.size.by_hand {
            all.size()
        } else {
            vec2(width, room)
        };
        let place = egui::UiBuilder::new().max_rect(Rect::from_min_size(all.min, size));
        height = ui.scope_builder(place, |ui| fitted(ui, size.y, &mut contents)).inner;
    });
    let before = shown.size.value;
    shown.size.ask((vec2(width, height) + Vec2::splat(2.0 * MARGIN)).ceil());
    let size = shown.size.value;
    // In the middle of the window it was asked for in; with more to show it grows both ways.
    let place = match shown.position {
        Some(_) if size == before => None,
        Some(position) => Some(position.value - (size - before) / 2.0),
        None => window_in_use(ctx).map(|w| w.center().to_vec2() - (size + vec2(0.0, TITLE_BAR)) / 2.0),
    };
    if let Some(place) = place {
        // Its title bar stays where the mouse can reach it.
        let program = ctx.input(|i| i.viewport().outer_rect).map_or(place.y, |w| w.top());
        let highest = shown.position.map_or(program, |p| p.value.y.min(program));
        let place = vec2(place.x, place.y.max(highest)).round();
        shown.position.get_or_insert(Asked::new(place)).ask(place);
    }
    shown.keep(ctx, id);
    open
}

/// Where a window is and the size of its inside: x, y, width, height.
pub type Place = [f32; 4];

/// A part of the program in a window of its own, of any size. `place` is where it was the last
/// time and where it is now; `size` is for the first time. A `tool` stays above the program's
/// window, any other one is on the taskbar and goes behind it as well.
/// False: it was closed, the part goes back to where it came from.
pub fn pane(
    ctx: &egui::Context,
    key: &str,
    title: &str,
    tool: bool,
    size: Vec2,
    place: &mut Option<Place>,
    mut contents: impl FnMut(&mut Ui),
) -> bool {
    let id = pane_id(key);
    if ctx.embed_viewports() {
        let window = |window: egui::Window<'static>| window.default_size(size);
        return inside(ctx, id, title, window, contents);
    }
    if !can_show(ctx, id) {
        return true;
    }
    let size = place.map_or(size, |[_, _, w, h]| vec2(w, h));
    let at = |at: Pos2| [at.x, at.y, size.x, size.y];
    let mut position = place.map(|[x, y, ..]| pos2(x, y));
    if let (Some(program), false) = (
        ctx.input(|i| i.viewport().outer_rect),
        position.is_some_and(|p| on_a_screen(ctx, &at(p))),
    ) {
        // Beside the program; where there is no room, over its right side.
        let beside = [
            program.right_top(),
            program.left_top() - vec2(size.x + TITLE_BAR / 2.0, 0.0),
        ];
        let over = program.right_top() + vec2(-size.x - TITLE_BAR, 2.0 * TITLE_BAR);
        position = Some(beside.into_iter().find(|p| on_a_screen(ctx, &at(*p))).unwrap_or(over));
    }
    let shown = Shown::of(ctx, id, size, position);
    let builder = shown
        .builder(title)
        .with_min_inner_size([300.0, 240.0])
        // A tool doesn't take the keyboard from the program when it comes up.
        .with_active(!tool && !crate::app::taking_picture())
        .with_taskbar(!tool && !crate::app::taking_picture())
        .with_minimize_button(!tool)
        .with_maximize_button(!tool);
    let mut open = true;
    native(ctx, id, builder, |ui, close| {
        open &= !close;
        contents(ui);
    });
    if let (true, (outer, Some(inner))) = (shown.age > 3, rects(ctx, id)) {
        // Where the system tells no place (Wayland) only the size is remembered.
        let at = outer.map_or(Pos2::ZERO, |outer| outer.min);
        *place = Some([at.x, at.y, inner.width(), inner.height()]);
    }
    shown.keep(ctx, id);
    open
}

fn pane_id(key: &str) -> egui::Id {
    egui::Id::unique(("pane", key))
}

/// Brings the window of a `pane` to the front.
pub fn show_pane(ctx: &egui::Context, key: &str) {
    if crate::app::taking_picture() {
        return;
    }
    let window = ViewportId::from_hash_of(pane_id(key));
    ctx.send_viewport_cmd_to(window, egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd_to(window, egui::ViewportCommand::Focus);
}

/// Whether a window put there could be seen and moved: its screen may be gone since.
#[cfg(windows)]
fn on_a_screen(ctx: &egui::Context, [x, y, width, _]: &Place) -> bool {
    #[repr(C)]
    struct Point(i32, i32);
    #[link(name = "user32")]
    extern "system" {
        fn MonitorFromPoint(point: Point, otherwise: u32) -> isize;
    }
    let pixels = ctx.pixels_per_point();
    let title_bar = Point(
        ((x + width / 2.0) * pixels) as i32,
        ((y + TITLE_BAR / 2.0) * pixels) as i32,
    );
    unsafe { MonitorFromPoint(title_bar, 0) != 0 }
}

/// The others place a window themselves.
#[cfg(not(windows))]
fn on_a_screen(_ctx: &egui::Context, _place: &Place) -> bool {
    false
}

/// The contents at their own height, scrolling above `room`; the height they take.
fn fitted(ui: &mut Ui, room: f32, contents: &mut impl FnMut(&mut Ui, f32)) -> f32 {
    let all = egui::ScrollArea::vertical()
        .id_salt("window_contents")
        .max_height(room)
        .min_scrolled_height(room)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contents(ui, room);
        });
    all.content_size.y.min(room)
}

/// A list in a window: it scrolls, and what is under it (`below` high) stays in sight.
/// `room` is the height the whole contents may take.
pub fn list_above<R>(ui: &mut Ui, room: f32, below: f32, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let above = ui.cursor().top() - ui.min_rect().top();
    egui::ScrollArea::vertical()
        .id_salt("window_list")
        .max_height((room - above - below).max(80.0))
        .auto_shrink([false, true])
        .show(ui, contents)
        .inner
}

/// A small window with a question. `contents` say what is asked; true: Enter was pressed in
/// their field. The answer: true for the button, false when the window was closed.
pub fn ask(
    ctx: &egui::Context,
    key: &str,
    title: &str,
    (button, style): (&str, ButtonStyle),
    mut contents: impl FnMut(&mut Ui) -> bool,
) -> Option<bool> {
    let mut answer = None;
    let open = dialog(ctx, key, title, 400.0, |ui, _| {
        if contents(ui) {
            answer = Some(true);
        }
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if styled_button(ui, None, button, style).clicked() {
                answer = Some(true);
            }
            if secondary_button(ui, tr!("Отмена", "Cancel", "取消")).clicked() {
                answer = Some(false);
            }
        });
    });
    answer.or((!open).then_some(false))
}

/// The field of such a question: its name, what was wrong with the last answer, a hint. It has
/// the cursor from the start. True: Enter was pressed.
pub fn field(ui: &mut Ui, label: &str, value: &mut String, error: Option<&str>, hint_text: Option<&str>) -> bool {
    ui.label(label);
    let field = egui::TextEdit::singleline(value).margin(egui::Margin::symmetric(8, 6));
    let field = ui.add(field.desired_width(f32::INFINITY));
    // Before it gets the cursor back: a field that has it hasn't lost it.
    let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
    if let Some(error) = error {
        wrapped(ui, error, THEME.accent_rose);
    }
    if let Some(text) = hint_text {
        hint(ui, text);
    }
    entered
}

/// eframe 0.37 can't make a window while the program's own is minimized, it stops the program: that
/// one comes back first. Unless the player has put everything away: then the new window waits.
fn can_show(ctx: &egui::Context, id: egui::Id) -> bool {
    let (there, minimized, seen) = ctx.input(|i| {
        let windows = &i.raw.viewports;
        let program = windows.get(&ViewportId::ROOT);
        (
            windows.contains_key(&ViewportId::from_hash_of(id)),
            program.is_some_and(|w| w.minimized == Some(true)),
            windows.values().any(|w| w.visible() != Some(false)),
        )
    });
    if !there && minimized && seen {
        ctx.send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
    }
    there || !minimized
}

fn native(ctx: &egui::Context, id: egui::Id, builder: ViewportBuilder, mut contents: impl FnMut(&mut Ui, bool)) {
    let window = ViewportId::from_hash_of(id);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<ViewportId>>(drawn_id()).push(window));
    ctx.show_viewport_immediate(window, builder, |ui, _| {
        wait_for_screen(ui, false);
        ui.painter().rect_filled(ui.max_rect(), 0.0, THEME.bg_surface);
        let close = ui.input(|i| i.viewport().close_requested());
        contents(ui, close);
    });
    keep_icons(ctx);
}

/// egui throws away an icon that wasn't in the last frame, and counts the frames by the window it
/// drew last. Each has a count of its own, so with two of them icons still in use would vanish:
/// after every window the count goes back to that of the program's own.
fn keep_icons(ctx: &egui::Context) {
    let last_frame = ctx.cumulative_pass_nr_for(ViewportId::ROOT).saturating_sub(1);
    let loaders = ctx.loaders();
    loaders.image.lock().iter().for_each(|l| l.end_pass(last_frame));
    loaders.texture.lock().iter().for_each(|l| l.end_pass(last_frame));
}

/// Whether a window waits for the screen to show its frame. Each would wait in its turn, and with
/// two of them the program would draw half as many frames a second: only its own window waits.
#[cfg(windows)]
fn wait_for_screen(ui: &Ui, wait: bool) {
    #[link(name = "opengl32")]
    extern "system" {
        fn wglGetProcAddress(name: *const std::ffi::c_char) -> Option<extern "system" fn(i32) -> i32>;
    }
    let set = move |_: egui::PaintCallbackInfo, _: &eframe::egui_glow::Painter| {
        if let Some(interval) = unsafe { wglGetProcAddress(c"wglSwapIntervalEXT".as_ptr()) } {
            interval(wait as i32);
            ANOTHER_DRAWN.fetch_or(!wait, Ordering::Relaxed);
        }
    };
    ui.painter().add(egui::PaintCallback {
        rect: ui.max_rect(),
        callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(set)),
    });
}

#[cfg(not(windows))]
fn wait_for_screen(_ui: &Ui, _wait: bool) {}

/// Another window was drawn since the program's own.
static ANOTHER_DRAWN: AtomicBool = AtomicBool::new(false);

fn inside(
    ctx: &egui::Context,
    id: egui::Id,
    title: &str,
    look: impl FnOnce(egui::Window<'static>) -> egui::Window<'static>,
    contents: impl FnOnce(&mut Ui),
) -> bool {
    let mut open = true;
    look(egui::Window::new(title.to_string()))
        .id(id)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .show(ctx, contents);
    open
}

/// Where the windows of this frame are listed.
fn drawn_id() -> egui::Id {
    egui::Id::unique("windows_drawn")
}

/// Called at the end of every frame. A window that is closed now gives the keyboard back to the
/// program's own: Windows would give it to none.
pub fn end_frame(ctx: &egui::Context, frame: &eframe::Frame) {
    let drawn: Vec<ViewportId> = ctx.data_mut(|d| d.remove_temp(drawn_id())).unwrap_or_default();
    let closed = |(id, window): (&ViewportId, &egui::ViewportInfo)| {
        *id != ViewportId::ROOT && window.focused == Some(true) && !drawn.contains(id)
    };
    if ctx.input(|i| i.raw.viewports.iter().any(closed)) && !crate::app::taking_picture() {
        give_keyboard(ctx, frame);
    }
}

/// To the program's own window, from another one of it.
#[cfg(windows)]
fn give_keyboard(_ctx: &egui::Context, frame: &eframe::Frame) {
    #[link(name = "user32")]
    extern "system" {
        fn SetActiveWindow(hwnd: isize) -> isize;
    }
    if let Some(program) = program_window(frame) {
        unsafe { SetActiveWindow(program) };
    }
}

#[cfg(not(windows))]
fn give_keyboard(ctx: &egui::Context, _frame: &eframe::Frame) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

#[cfg(windows)]
fn program_window(frame: &eframe::Frame) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(window) => Some(window.hwnd.get()),
        _ => None,
    }
}

/// Called before every frame, and alone while all the windows are minimized. Nothing is drawn then,
/// so nobody would see that one of them is back and the program's own isn't: a frame does.
pub fn before_frame(ctx: &egui::Context) {
    let hidden = ctx.input(|i| {
        let mut windows = i.raw.viewports.values();
        windows.len() > 1 && windows.all(|window| window.visible() == Some(false))
    });
    // The frame that was asked for comes this way as well.
    let asked = egui::Id::unique("frame_while_hidden");
    if hidden && ctx.data_mut(|d| d.remove_temp::<()>(asked)).is_none() {
        ctx.data_mut(|d| d.insert_temp(asked, ()));
        ctx.send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
    }
}

/// Called at the start of every frame, with the program's own window.
pub fn begin_frame(root: &Ui, frame: &eframe::Frame) {
    if ANOTHER_DRAWN.swap(false, Ordering::Relaxed) {
        wait_for_screen(root, true);
    }
    dress(frame);
}

/// The title bars in the theme's colors (Windows 11; an older one ignores it): the caption like
/// the side bar, its text like the program's, the border like the cards'. The other windows get
/// the program's icon too, and those without a button to minimize them stay above the program's
/// own and off the taskbar. Does something only for a new window or theme.
#[cfg(windows)]
fn dress(frame: &eframe::Frame) {
    use std::cell::RefCell;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const u32, size: u32) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(thread: u32, each: extern "system" fn(isize, isize) -> i32, found: isize) -> i32;
        fn GetClassNameW(hwnd: isize, name: *mut u16, size: i32) -> i32;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn SendMessageW(hwnd: isize, message: u32, wparam: usize, lparam: isize) -> isize;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    const GWL_STYLE: i32 = -16;
    const GWLP_HWNDPARENT: i32 = -8;
    const WS_MINIMIZEBOX: isize = 0x0002_0000;
    const WM_GETICON: u32 = 0x7F;
    const WM_SETICON: u32 = 0x80;

    extern "system" fn each(hwnd: isize, found: isize) -> i32 {
        let mut name = [0u16; 32];
        let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
        // What winit calls its windows; the thread has some of the system's as well.
        if String::from_utf16_lossy(&name[..len.max(0) as usize]) == "Window Class" {
            unsafe { &mut *(found as *mut Vec<isize>) }.push(hwnd);
        }
        1
    }

    let Some(program) = program_window(frame) else {
        return;
    };
    let mut windows: Vec<isize> = Vec::new();
    unsafe { EnumThreadWindows(GetCurrentThreadId(), each, &mut windows as *mut _ as isize) };

    let color = |c: egui::Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    // DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR.
    let colors = [
        (34, color(THEME.border_subtle)),
        (35, color(THEME.bg_surface)),
        (36, color(THEME.text_primary)),
    ];
    let icons = [0, 1].map(|which| unsafe { SendMessageW(program, WM_GETICON, which, 0) });
    type Look = ([(u32, u32); 3], [isize; 2]);
    thread_local!(static DRESSED: RefCell<Vec<(isize, Look)>> = const { RefCell::new(Vec::new()) });
    DRESSED.with_borrow_mut(|dressed| {
        dressed.retain(|(hwnd, look)| windows.contains(hwnd) && *look == (colors, icons));
        for hwnd in windows {
            if dressed.iter().any(|(known, _)| *known == hwnd) {
                continue;
            }
            for (attribute, value) in colors {
                unsafe { DwmSetWindowAttribute(hwnd, attribute, &value, 4) };
            }
            if hwnd != program {
                for (which, icon) in icons.into_iter().enumerate() {
                    unsafe { SendMessageW(hwnd, WM_SETICON, which, icon) };
                }
                if unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } & WS_MINIMIZEBOX == 0 {
                    unsafe { SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, program) };
                }
            }
            dressed.push((hwnd, (colors, icons)));
        }
    });
}

#[cfg(not(windows))]
fn dress(_frame: &eframe::Frame) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    #[test]
    fn what_the_player_does_to_a_window_stays() {
        let (small, large, own) = (vec2(400.0, 200.0), vec2(400.0, 350.0), vec2(700.0, 500.0));
        let mut size = Asked::new(small);
        // The system takes a moment, and rounds.
        size.see(vec2(300.0, 100.0));
        assert!(size.on_the_way() && !size.by_hand);
        size.see(small + vec2(0.4, -0.6));
        assert!(!size.on_the_way() && !size.by_hand);
        // More to show: larger, and that is still not the player.
        size.ask(large);
        size.see(small);
        size.see(large);
        assert!(size.had && !size.by_hand);
        // An edge was dragged: from now on nothing else is asked for.
        size.see(own);
        size.ask(small);
        assert!(size.by_hand && size.value == large);

        // A system that sizes windows itself is not asked for ever.
        let mut tiled = Asked::new(small);
        for _ in 0..5 {
            tiled.see(own);
        }
        assert!(!tiled.on_the_way() && !tiled.by_hand);
    }

    #[test]
    fn while_the_program_is_minimized_a_new_window_waits_for_it() {
        use egui::ViewportCommand::{Minimized, RequestPaintWhileHidden};
        let (old, new) = (egui::Id::unique("old"), egui::Id::unique("new"));
        let ctx = egui::Context::default();
        // What the program asks of its own window, and whether the windows can be shown.
        let run = |program: bool, other: bool| {
            let window = |minimized| egui::ViewportInfo {
                minimized: Some(minimized),
                occluded: Some(false),
                ..Default::default()
            };
            let windows = [
                (ViewportId::ROOT, window(program)),
                (ViewportId::from_hash_of(old), window(other)),
            ];
            let input = egui::RawInput {
                viewports: windows.into_iter().collect(),
                ..Default::default()
            };
            let mut shown = (false, false);
            let mut commands = ctx.run_logic(&input, before_frame).viewport_commands;
            let mut output = ctx.run_ui(input, |ui| shown = (can_show(ui.ctx(), old), can_show(ui.ctx(), new)));
            output.textures_delta.clear();
            let later = output.viewport_output.remove(&ViewportId::ROOT);
            let mut commands = commands.remove(&ViewportId::ROOT).unwrap_or_default();
            commands.extend(later.into_iter().flat_map(|v| v.commands));
            commands.retain(|c| matches!(c, Minimized(_) | RequestPaintWhileHidden));
            (shown, commands)
        };
        assert_eq!(run(false, false), ((true, true), vec![]));
        assert_eq!(run(true, false), ((true, false), vec![Minimized(false)]));
        // All of them: every other time a frame is asked for, to see whether one is back.
        assert_eq!(run(true, true), ((true, false), vec![RequestPaintWhileHidden]));
        assert_eq!(run(true, true), ((true, false), vec![]));
        assert_eq!(run(true, true), ((true, false), vec![RequestPaintWhileHidden]));
    }

    /// 24.12.2026: with the mod's card and a tab in windows of their own, the program's window had
    /// lost some of its icons.
    #[test]
    fn icons_stay_while_several_windows_are_open() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        egui_extras::install_image_loaders(&ctx);
        // The pictures the other windows have thrown away before the program's own is painted.
        let gone = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let thrown = gone.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut window| {
            let ids = [ViewportId::ROOT, window.ids.this];
            let input = egui::RawInput {
                viewport_id: window.ids.this,
                viewports: ids.map(|id| (id, Default::default())).into_iter().collect(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui));
            thrown.borrow_mut().extend(output.textures_delta.free.iter().copied());
            output.textures_delta.clear();
        });
        let icon = |ui: &mut Ui, size: f32| {
            let icon = crate::ui::icons::ICON_SEARCH;
            ui.add(crate::ui::icons::svg_icon(
                icon,
                Vec2::splat(size),
                egui::Color32::WHITE,
            ));
        };
        for frame in 0..20 {
            gone.borrow_mut().clear();
            let mut output = ctx.run_ui(Default::default(), |ui| {
                icon(ui, 14.0);
                icon(ui, 20.0);
                let window = |key: &str| {
                    let builder = ViewportBuilder::default();
                    native(ui.ctx(), egui::Id::unique(key), builder, |ui, _| icon(ui, 14.0));
                };
                // Opened later and drawn first.
                if frame > 9 {
                    window("tab");
                }
                window("card");
            });
            output.textures_delta.clear();
            let painted = ctx.tessellate(output.shapes, 1.0).into_iter();
            let mut pictures = painted.filter_map(|p| match p.primitive {
                egui::epaint::Primitive::Mesh(mesh) => Some(mesh.texture_id),
                _ => None,
            });
            assert!(
                !pictures.any(|picture| gone.borrow().contains(&picture)),
                "frame {frame}"
            );
        }
    }

    #[test]
    fn a_question_is_answered_with_its_buttons_and_keys() {
        let mut screen = Screen::new(640.0, 480.0, 1.5);
        let mut name = String::from("Old");
        let mut ask = |screen: &mut Screen, keys: &str| {
            let mut answer = None;
            let mut page = |ui: &mut Ui| {
                let button = ("Rename", ButtonStyle::Primary);
                let answered = super::ask(ui.ctx(), "test", "Another name", button, |ui| {
                    field(ui, "Name", &mut name, Some("There is one already"), Some("A hint"))
                });
                answer = answer.or(answered);
            };
            screen.draw(&mut page);
            screen.draw(&mut page);
            assert_eq!(screen.unreadable(), [""; 0]);
            match keys {
                "enter" => screen.key(egui::Key::Enter, &mut page),
                "escape" => screen.key(egui::Key::Escape, &mut page),
                text if screen.shows(text) => screen.click(screen.text(text).center(), &mut page),
                text => screen.write(text, &mut page),
            }
            answer
        };
        // The field has the cursor from the start.
        assert_eq!(ask(&mut screen, "er"), None);
        assert_eq!(ask(&mut screen, "enter"), Some(true));
        assert_eq!(ask(&mut screen, "escape"), Some(false));
        assert_eq!(ask(&mut screen, "Rename"), Some(true));
        let cancel = tr!("Отмена", "Cancel", "取消");
        assert_eq!(ask(&mut screen, cancel), Some(false));
        assert_eq!(name, "Older");
    }
}
