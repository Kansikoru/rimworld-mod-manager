//! The program's icon in the window's title bar and on the taskbar, and the logo of the side bar
//! with it: in the theme's colors, in the exe's own, or in any the user picks (Settings →
//! Appearance). It is the drawing the exe's icon was made from, with other colors put in; the
//! icon of the exe file never changes.

use super::color_picker::gradient;
use super::icons::{ICON_LOGO_ACCENT, ICON_LOGO_BODY};
use super::theme::mix;
use crate::ui_prefs::UiPrefs;
use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};

/// The planet and the gear on a tile, with stars and an orbit.
const BIG: &str = include_str!("../../assets/icon.svg");
/// Only the planet and the gear, larger: clearer at the sizes of a title bar and a taskbar.
const SMALL: &str = include_str!("../../assets/icon_small.svg");
/// The small drawing is used up to this size, as in the exe's icon.
const SMALL_UP_TO: u32 = 64;

/// The colors of the icon, as chosen in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum IconLook {
    /// The theme's: the planet in the accent, the gear in the color of the text.
    #[default]
    Theme,
    /// The exe's own: an orange planet and a silver gear.
    Classic,
    /// The user's (`OwnIcon`).
    Own,
}

/// The user's own colors; they are kept while another look is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnIcon {
    pub planet: [u8; 3],
    pub gear: [u8; 3],
    pub background: [u8; 3],
    /// Off: only the planet and the gear.
    pub with_background: bool,
}

impl OwnIcon {
    /// Where the user starts from: the colors of the theme.
    pub fn from_theme(prefs: &UiPrefs) -> Self {
        let c = prefs.colors();
        let rgb = |c: Color32| [c.r(), c.g(), c.b()];
        Self {
            planet: rgb(c.accent_cyan),
            gear: rgb(c.text_primary),
            background: rgb(c.bg_card),
            with_background: false,
        }
    }
}

/// When the icon has a tile under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tile {
    /// Only in big pictures (`SMALL_UP_TO`).
    Big,
    Always,
    Never,
}

/// The icon to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon {
    /// The planet, the gear and the tile; `None`: as in the exe.
    colors: Option<[Color32; 3]>,
    tile: Tile,
}

impl Icon {
    /// The icon chosen in Settings.
    pub fn chosen(prefs: &UiPrefs) -> Self {
        let of = |own: OwnIcon, tile| Self {
            colors: Some([own.planet, own.gear, own.background].map(|[r, g, b]| Color32::from_rgb(r, g, b))),
            tile,
        };
        match prefs.icon {
            IconLook::Classic => Self {
                colors: None,
                tile: Tile::Big,
            },
            IconLook::Theme => of(OwnIcon::from_theme(prefs), Tile::Big),
            IconLook::Own => {
                let own = prefs.own_icon.unwrap_or_else(|| OwnIcon::from_theme(prefs));
                let tile = if own.with_background { Tile::Always } else { Tile::Never };
                of(own, tile)
            }
        }
    }

    /// The drawing in the icon's colors.
    fn svg(&self, small: bool) -> String {
        let svg = match (self.tile, small) {
            (Tile::Always, true) => on_tile(SMALL),
            (Tile::Never, _) | (Tile::Big, true) => SMALL.to_string(),
            (Tile::Big | Tile::Always, false) => BIG.to_string(),
        };
        let Some(colors) = self.colors else {
            return svg;
        };
        let shades = shades(colors);
        // All at once: one by one, a new color could be taken for the next one to replace.
        static CODE: OnceLock<regex::Regex> = OnceLock::new();
        let code = CODE.get_or_init(|| regex::Regex::new("#[0-9A-F]{6}").expect("a valid pattern"));
        code.replace_all(&svg, |found: &regex::Captures| {
            match shades.iter().find(|(from, _)| *from == &found[0]) {
                Some((_, c)) => format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b()),
                None => found[0].to_string(),
            }
        })
        .into_owned()
    }

    /// The icon as a square picture of `size` pixels.
    pub fn draw(&self, size: u32) -> egui::ColorImage {
        self.pixels(size <= SMALL_UP_TO, size)
    }

    fn pixels(&self, small: bool, size: u32) -> egui::ColorImage {
        let hint = egui::SizeHint::Size {
            width: size,
            height: size,
            maintain_aspect_ratio: false,
        };
        egui_extras::image::load_svg_bytes_with_size(self.svg(small).as_bytes(), hint, &Default::default())
            .unwrap_or_else(|_| egui::ColorImage::filled([size as usize; 2], Color32::TRANSPARENT))
    }

    /// The picture a window is created with. Empty on Windows: there `show_on_window` draws both
    /// sizes itself, and eframe would later put one scaled picture over them.
    pub fn data(&self) -> egui::IconData {
        if cfg!(windows) {
            return egui::IconData::default();
        }
        let size = 256;
        egui::IconData {
            rgba: self
                .draw(size)
                .pixels
                .iter()
                .flat_map(|p| p.to_srgba_unmultiplied())
                .collect(),
            width: size,
            height: size,
        }
    }
}

/// The colors in the drawings and what goes in their place: the planet from its lit side to
/// the shadow, its highlight, then the gear and the tile from top to bottom.
fn shades([planet, gear, tile]: [Color32; 3]) -> [(&'static str, Color32); 8] {
    let lighter = |c, amount| mix(c, Color32::WHITE, amount);
    let darker = |c, amount| mix(c, Color32::BLACK, amount);
    [
        ("#FFC27A", lighter(planet, 0.35)),
        ("#E07A3C", planet),
        ("#8A3A1C", darker(planet, 0.45)),
        ("#FFE1B8", lighter(planet, 0.7)),
        ("#F2F4F7", lighter(gear, 0.15)),
        ("#9AA1AD", darker(gear, 0.25)),
        ("#2F3134", lighter(tile, 0.05)),
        ("#161719", darker(tile, 0.3)),
    ]
}

/// The small drawing on the big one's tile, a little smaller to leave an edge.
fn on_tile(svg: &str) -> String {
    svg.replace(
        "</defs>",
        r##"</defs><rect width="256" height="256" rx="56" fill="url(#tile)"/><g transform="translate(30 30) scale(0.766)">"##,
    )
    .replace("</svg>", "</g></svg>")
}

/// The middle of the gear in the logo, as a part of its size: the gear turns around it.
pub const LOGO_GEAR: egui::Vec2 = egui::vec2(192.0 / 256.0, 70.0 / 256.0);
/// The exe's own colors for the logo: an orange planet, a silver gear, the tile.
const CLASSIC: [Color32; 3] = [
    Color32::from_rgb(0xE0, 0x7A, 0x3C),
    Color32::from_rgb(0xD5, 0xD9, 0xE0),
    Color32::from_rgb(0x2F, 0x31, 0x34),
];

/// The logo of the side bar in the icon's colors, on the tile if the user's icon always has one.
/// The gear is a layer of its own: a click on it turns it.
pub fn paint_logo(ui: &egui::Ui, icon: Icon, rect: egui::Rect, gear_angle: f32) {
    let colors = icon.colors.unwrap_or(CLASSIC);
    if icon.tile == Tile::Always {
        let [.., (_, top), (_, bottom)] = shades(colors);
        let picture = egui::ColorImage::new([1, 2], vec![top, bottom]);
        let round = egui::CornerRadius::same((rect.width() * 56.0 / 256.0) as u8);
        gradient(ui, egui::Id::unique("logo_tile"), rect, round, 0.0, picture);
    }
    let [planet, gear, _] = colors;
    egui::Image::new(ICON_LOGO_BODY).tint(planet).paint_at(ui, rect);
    egui::Image::new(ICON_LOGO_ACCENT)
        .tint(gear)
        .rotate(gear_angle, LOGO_GEAR)
        .paint_at(ui, rect);
}

/// The icon as the window has it (off Windows that is one big picture), for Settings. It is
/// drawn again only when it changes.
pub fn paint(ui: &egui::Ui, icon: Icon, rect: egui::Rect) {
    let size = ((rect.width() * ui.ctx().pixels_per_point()).round() as u32).clamp(16, 256);
    let id = egui::Id::unique("app_icon_preview");
    let kept: Option<(Icon, u32, egui::TextureHandle)> = ui.data(|d| d.get_temp(id));
    let texture = match kept {
        Some((i, s, texture)) if (i, s) == (icon, size) => texture,
        _ => {
            let texture =
                ui.ctx()
                    .load_texture("app_icon_preview", icon.pixels(cfg!(windows), size), Default::default());
            ui.data_mut(|d| d.insert_temp(id, (icon, size, texture.clone())));
            texture
        }
    };
    let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    ui.painter().image(texture.id(), rect, whole, Color32::WHITE);
}

/// Gives the window and its taskbar button the icon chosen in Settings. Called every frame; it
/// touches the window only when the icon has changed, and not while a color is being dragged.
pub fn show_on_window(ctx: &egui::Context, frame: &eframe::Frame, prefs: &UiPrefs) {
    static SHOWN: Mutex<Option<Icon>> = Mutex::new(None);
    let icon = Icon::chosen(prefs);
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if *shown == Some(icon) || (shown.is_some() && ctx.input(|i| i.pointer.any_down())) {
        return;
    }
    if set_on_window(ctx, frame, &icon) {
        *shown = Some(icon);
    }
}

/// Both icons of the window: the small one for the title bar and the big one the taskbar shows
/// (eframe sets only the small one, so the taskbar had a blank page). False: no window yet.
#[cfg(windows)]
fn set_on_window(_ctx: &egui::Context, frame: &eframe::Frame, icon: &Icon) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn CreateIcon(
            instance: isize,
            width: i32,
            height: i32,
            planes: u8,
            bits: u8,
            mask: *const u8,
            colors: *const u8,
        ) -> isize;
        fn DestroyIcon(icon: isize) -> i32;
        fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn SetClassLongPtrW(hwnd: isize, index: i32, value: isize) -> usize;
    }
    const WM_SETICON: u32 = 0x0080;
    /// The icons the window has now: Windows doesn't free them itself.
    static SET: Mutex<[isize; 2]> = Mutex::new([0; 2]);

    let Ok(handle) = frame.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return true;
    };
    let mut set = SET.lock().unwrap_or_else(|e| e.into_inner());
    // (ICON_SMALL / ICON_BIG, SM_CXSMICON / SM_CXICON, GCLP_HICONSM / GCLP_HICON). The window
    // class gets them too: winit leaves its icons empty, and the taskbar may ask the class.
    for (which, metric, class_index) in [(0usize, 49, -34), (1, 11, -14)] {
        let size = unsafe { GetSystemMetrics(metric) }.clamp(16, 256) as u32;
        // Blue first. The mask (a bit per pixel, rows of whole 16-bit words) only has to be
        // there: the transparency is in the pixels.
        let colors: Vec<u8> = icon
            .draw(size)
            .pixels
            .iter()
            .flat_map(|p| {
                let [r, g, b, a] = p.to_srgba_unmultiplied();
                [b, g, r, a]
            })
            .collect();
        let mask = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
        unsafe {
            let new = CreateIcon(0, size as i32, size as i32, 1, 32, mask.as_ptr(), colors.as_ptr());
            if new != 0 {
                SendMessageW(win.hwnd.get(), WM_SETICON, which, new);
                SetClassLongPtrW(win.hwnd.get(), class_index, new);
                let old = std::mem::replace(&mut set[which], new);
                if old != 0 {
                    DestroyIcon(old);
                }
            }
        }
    }
    true
}

/// X11 shows it at once; Wayland and macOS don't change a running window's icon.
#[cfg(not(windows))]
fn set_on_window(ctx: &egui::Context, _frame: &eframe::Frame, icon: &Icon) -> bool {
    let data = std::sync::Arc::new(icon.data());
    ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(data)));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{Accent, ThemeKind};

    fn own(with_background: bool) -> UiPrefs {
        UiPrefs {
            icon: IconLook::Own,
            own_icon: Some(OwnIcon {
                planet: [200, 20, 20],
                gear: [20, 200, 20],
                background: [20, 20, 200],
                with_background,
            }),
            ..Default::default()
        }
    }

    /// The pixel at a point of the 256 × 256 drawing.
    fn at(picture: &egui::ColorImage, x: usize, y: usize) -> [u8; 4] {
        let [w, h] = picture.size;
        picture.pixels[y * h / 256 * w + x * w / 256].to_srgba_unmultiplied()
    }

    /// A color edited in a drawing would stay orange or grey in every theme.
    #[test]
    fn the_drawings_have_the_colors_to_replace() {
        let icon = Icon::chosen(&own(true));
        for (code, _) in shades([Color32::RED, Color32::GREEN, Color32::BLUE]) {
            for (drawing, small) in [(SMALL, true), (BIG, false)] {
                assert!(drawing.contains(code), "{code}");
                assert!(!icon.svg(small).contains(code), "{code}");
            }
        }
    }

    #[test]
    fn own_colors_are_where_they_were_put() {
        for size in [16, 20, 24, 32, 40, 48, 64] {
            let picture = Icon::chosen(&own(true)).draw(size);
            assert_eq!(picture.size, [size as usize; 2]);
            let [r, g, b, a] = at(&picture, 100, 150);
            assert!(
                a == 255 && r > g + 40 && r > b + 40,
                "planet at {size}: {r} {g} {b} {a}"
            );
            let [r, g, b, _] = at(&picture, 180, 54);
            assert!(g > r + 40 && g > b + 40, "gear at {size}: {r} {g} {b}");
            let [r, g, b, a] = at(&picture, 224, 200);
            assert!(
                a == 255 && b > r + 40 && b > g + 40,
                "background at {size}: {r} {g} {b} {a}"
            );
        }
        for size in [16, 32, 256] {
            let without = Icon::chosen(&own(false)).draw(size);
            assert_eq!(at(&without, 224, 224)[3], 0, "no background at {size}");
        }
        let window = Icon::chosen(&own(true)).data();
        assert_eq!(window.rgba.len(), (window.width * window.height * 4) as usize);
        assert_eq!(window.is_empty(), cfg!(windows));
    }

    #[test]
    fn the_icon_follows_the_theme_unless_told_otherwise() {
        let mut prefs = UiPrefs::default();
        assert_eq!(prefs.icon, IconLook::Theme);
        let mut icon = |theme, accent| {
            (prefs.theme, prefs.accent) = (theme, accent);
            Icon::chosen(&prefs)
        };
        let seen = ThemeKind::ALL.map(|theme| icon(theme, Accent::Theme));
        for (i, theme) in ThemeKind::ALL.into_iter().enumerate() {
            assert!(!seen[..i].contains(&seen[i]), "{theme:?} looks like another theme");
            assert_ne!(
                icon(theme, Accent::Rose),
                seen[i],
                "{theme:?}: the accent changes it too"
            );
        }
        // So does the user's own accent.
        let mut red = UiPrefs {
            own_accent: Some([255, 70, 70]),
            use_own_accent: true,
            ..Default::default()
        };
        assert_eq!(Icon::chosen(&red).colors.unwrap()[0], Color32::from_rgb(255, 70, 70));
        red.use_own_accent = false;
        assert_ne!(Icon::chosen(&red).colors.unwrap()[0], Color32::from_rgb(255, 70, 70));
        // The tile only under a big picture, like in the exe's icon.
        assert_eq!(at(&seen[0].draw(32), 224, 224)[3], 0);
        assert_eq!(at(&seen[0].draw(256), 224, 224)[3], 255);

        prefs.icon = IconLook::Classic;
        let classic = Icon::chosen(&prefs);
        prefs.theme = ThemeKind::Mint;
        assert_eq!(Icon::chosen(&prefs), classic);
        assert_eq!(classic.svg(false), BIG);

        // Own colors not picked yet: the theme's, so choosing them changes nothing at first.
        prefs.icon = IconLook::Own;
        let start = Icon::chosen(&prefs).draw(32);
        prefs.icon = IconLook::Theme;
        assert_eq!(start.pixels, Icon::chosen(&prefs).draw(32).pixels);
    }
}
