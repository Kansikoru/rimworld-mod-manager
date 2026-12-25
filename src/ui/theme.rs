use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};
use serde::{Deserialize, Serialize};
use std::sync::RwLock;

/// Interface colors of a theme (F9 of the plan: themes and accent palettes).
/// Field names are kept from the first theme so every screen picks up any palette:
/// `accent_cyan` is the main accent, `accent_purple` the filled primary button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColors {
    /// Window background.
    pub bg_dark: Color32,
    /// Panels and bars.
    pub bg_surface: Color32,
    pub bg_surface_hover: Color32,
    /// Cards, list rows, secondary buttons.
    pub bg_card: Color32,
    pub bg_sidebar: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,

    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,

    /// Main accent: soft lavender.
    pub accent_cyan: Color32,
    pub accent_cyan_hover: Color32,
    /// Filled primary buttons: deep violet.
    pub accent_purple: Color32,
    pub accent_purple_hover: Color32,
    /// Success: soft mint.
    pub accent_emerald: Color32,
    /// Danger: soft rose.
    pub accent_rose: Color32,
    /// Warning: soft amber.
    pub accent_amber: Color32,
    /// Info: soft sky.
    pub accent_info: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

// The surfaces and the text of every theme stay near grey, only faintly tinted: people look at
// them for hours and the mods' own pictures carry the color. A theme's color lives in its
// accent: the selection, links and the one filled button of a screen.

/// The first theme: soft lavender on a graphite faintly tinted violet.
const LAVENDER: ThemeColors = ThemeColors {
    bg_dark: rgb(0x131216),
    bg_surface: rgb(0x18171C),
    bg_surface_hover: rgb(0x26242C),
    bg_card: rgb(0x1D1C22),
    bg_sidebar: rgb(0x131216),
    border_subtle: rgb(0x2A2830),
    border_strong: rgb(0x3D3A45),
    text_primary: rgb(0xEEEDF2),
    text_secondary: rgb(0xC4C2CC),
    text_muted: rgb(0x8C8996),
    accent_cyan: rgb(0xB69CFF),
    accent_cyan_hover: rgb(0xCDB8FF),
    // Deep enough for the light text on it (4.5:1).
    accent_purple: rgb(0x7054D2),
    accent_purple_hover: rgb(0x7C5CE0),
    accent_emerald: rgb(0x6EE7B7),
    accent_rose: rgb(0xF47FA0),
    accent_amber: rgb(0xFBBF77),
    accent_info: rgb(0x8EC5FF),
};

/// Neutral dark grey with a calm blue accent.
const DARK: ThemeColors = ThemeColors {
    bg_dark: rgb(0x121212),
    bg_surface: rgb(0x1A1A1A),
    bg_surface_hover: rgb(0x2A2A2A),
    bg_card: rgb(0x1F1F1F),
    bg_sidebar: rgb(0x121212),
    border_subtle: rgb(0x2C2C2C),
    border_strong: rgb(0x454545),
    text_primary: rgb(0xF2F2F2),
    text_secondary: rgb(0xCFCFCF),
    text_muted: rgb(0x8C8C8C),
    accent_cyan: rgb(0x8AB4F8),
    accent_cyan_hover: rgb(0xA8C7FA),
    accent_purple: rgb(0x3B6FD8),
    accent_purple_hover: rgb(0x4C7FE6),
    accent_emerald: rgb(0x6EE7B7),
    accent_rose: rgb(0xF47F8E),
    accent_amber: rgb(0xF6C177),
    accent_info: rgb(0x8EC5FF),
};

/// Mint teal on a graphite faintly tinted teal.
const MINT: ThemeColors = ThemeColors {
    bg_dark: rgb(0x111414),
    bg_surface: rgb(0x161A1A),
    bg_surface_hover: rgb(0x232929),
    bg_card: rgb(0x1B2020),
    bg_sidebar: rgb(0x111414),
    border_subtle: rgb(0x272E2E),
    border_strong: rgb(0x394242),
    text_primary: rgb(0xECF2F1),
    text_secondary: rgb(0xC0C9C8),
    text_muted: rgb(0x86918F),
    accent_cyan: rgb(0x39C5BB),
    accent_cyan_hover: rgb(0x62D8CF),
    accent_purple: rgb(0x187A73),
    accent_purple_hover: rgb(0x1E8A82),
    accent_emerald: rgb(0x7FE0A8),
    accent_rose: rgb(0xFF7AA2),
    accent_amber: rgb(0xF7C26B),
    accent_info: rgb(0x7FD3F7),
};

/// The game's own look: slate windows, warm off-white text, gold highlights.
const RIMWORLD: ThemeColors = ThemeColors {
    bg_dark: rgb(0x16181A),
    bg_surface: rgb(0x1E2124),
    bg_surface_hover: rgb(0x2E3338),
    bg_card: rgb(0x24282C),
    bg_sidebar: rgb(0x16181A),
    border_subtle: rgb(0x33383D),
    border_strong: rgb(0x4B5259),
    text_primary: rgb(0xEAE5D7),
    text_secondary: rgb(0xCBC4B2),
    text_muted: rgb(0x938D7E),
    accent_cyan: rgb(0xE0C068),
    accent_cyan_hover: rgb(0xEDD08A),
    accent_purple: rgb(0x8A6B2B),
    accent_purple_hover: rgb(0xA07F33),
    accent_emerald: rgb(0x8CC47A),
    accent_rose: rgb(0xE0664F),
    accent_amber: rgb(0xEAA640),
    accent_info: rgb(0x86B4E0),
};

/// The base look of the window. A first start gets `RimWorld` (`UiPrefs::default`); the
/// `Default` here is what a prefs file from before the themes had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeKind {
    #[default]
    Lavender,
    Dark,
    /// Called "Miku" at first (a saved choice still loads).
    #[serde(alias = "Miku")]
    Mint,
    RimWorld,
}

impl ThemeKind {
    pub const ALL: [ThemeKind; 4] = [
        ThemeKind::Lavender,
        ThemeKind::Dark,
        ThemeKind::Mint,
        ThemeKind::RimWorld,
    ];

    pub fn colors(self) -> ThemeColors {
        match self {
            ThemeKind::Lavender => LAVENDER,
            ThemeKind::Dark => DARK,
            ThemeKind::Mint => MINT,
            ThemeKind::RimWorld => RIMWORLD,
        }
    }

    pub fn key(self) -> crate::i18n::TranslationKey {
        use crate::i18n::TranslationKey as K;
        match self {
            ThemeKind::Lavender => K::ThemeLavender,
            ThemeKind::Dark => K::ThemeDark,
            ThemeKind::Mint => K::ThemeMint,
            ThemeKind::RimWorld => K::ThemeRimWorld,
        }
    }
}

/// The accent of buttons, selection and links: the theme's own, or one of six palettes. Any other
/// color is `with_own_accent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Accent {
    #[default]
    Theme,
    Lavender,
    Ocean,
    Emerald,
    Amber,
    Rose,
    Graphite,
}

impl Accent {
    pub const ALL: [Accent; 7] = [
        Accent::Theme,
        Accent::Lavender,
        Accent::Ocean,
        Accent::Emerald,
        Accent::Amber,
        Accent::Rose,
        Accent::Graphite,
    ];

    /// Main accent, its hover, filled button, its hover; `None`: the theme's own.
    fn colors(self) -> Option<[Color32; 4]> {
        let hex = match self {
            Accent::Theme => return None,
            Accent::Lavender => [0xB69CFF, 0xCDB8FF, 0x7054D2, 0x7C5CE0],
            Accent::Ocean => [0x7CC7FF, 0xA3D8FF, 0x2F7FD0, 0x3B90E0],
            Accent::Emerald => [0x6EE7B7, 0x96F0CE, 0x178A5F, 0x1F9D6E],
            Accent::Amber => [0xFBBF77, 0xFCD29E, 0xB8731B, 0xCC8424],
            Accent::Rose => [0xF7A1B8, 0xFAC0D0, 0xC9406A, 0xD9527C],
            Accent::Graphite => [0xC8CCD4, 0xDDE0E6, 0x5A606B, 0x6B7280],
        };
        Some(hex.map(rgb))
    }

    /// The color shown on the palette's button (the theme's own one for `Theme`).
    pub fn swatch(self, theme: ThemeKind) -> Color32 {
        self.colors().map_or(theme.colors().accent_cyan, |c| c[0])
    }

    pub fn key(self) -> crate::i18n::TranslationKey {
        use crate::i18n::TranslationKey as K;
        match self {
            Accent::Theme => K::AccentTheme,
            Accent::Lavender => K::AccentLavender,
            Accent::Ocean => K::AccentOcean,
            Accent::Emerald => K::AccentEmerald,
            Accent::Amber => K::AccentAmber,
            Accent::Rose => K::AccentRose,
            Accent::Graphite => K::AccentGraphite,
        }
    }
}

/// A theme with an accent palette on top.
pub fn build(theme: ThemeKind, accent: Accent) -> ThemeColors {
    let mut c = theme.colors();
    if let Some([main, main_hover, fill, fill_hover]) = accent.colors() {
        c.accent_cyan = main;
        c.accent_cyan_hover = main_hover;
        c.accent_purple = fill;
        c.accent_purple_hover = fill_hover;
    }
    c
}

/// A theme with any color as its accent. It stays as picked where it can be read; a color too dark
/// for these dark themes gets lighter, and a filled button takes a shade its light text is seen
/// on. The names of DLCs and versions are written in that shade too, so it can't be too dark.
pub fn with_own_accent(theme: ThemeKind, [r, g, b]: [u8; 3]) -> ThemeColors {
    let c = theme.colors();
    let own = Color32::from_rgb(r, g, b);
    let main = lighter(own, |x| contrast(x, c.bg_card) >= 4.0);
    let fill = darker(own, |x| contrast(c.text_primary, x) >= 4.0);
    let fill = lighter(fill, |x| contrast(x, c.bg_card) >= 2.5);
    ThemeColors {
        accent_cyan: main,
        accent_cyan_hover: mix(main, Color32::WHITE, 0.3),
        accent_purple: fill,
        accent_purple_hover: mix(fill, Color32::WHITE, 0.1),
        ..c
    }
}

/// `color` as light as it takes to be `enough`: brighter first, and only then paler.
fn lighter(color: Color32, enough: impl Fn(Color32) -> bool) -> Color32 {
    let [r, g, b, _] = color.to_array();
    // Almost black has no color to speak of: it goes to grey.
    let top = u16::from(r.max(g).max(b).max(48));
    let [r, g, b] = [r, g, b].map(|v| (u16::from(v) * 255 / top) as u8);
    toward(
        toward(color, Color32::from_rgb(r, g, b), &enough),
        Color32::WHITE,
        &enough,
    )
}

/// `color` as dark as it takes to be `enough`: the white in it goes first, then the light.
fn darker(color: Color32, enough: impl Fn(Color32) -> bool) -> Color32 {
    let [r, g, b, _] = color.to_array();
    let white = r.min(g).min(b);
    let deep = Color32::from_rgb(r - white, g - white, b - white);
    toward(toward(color, deep, &enough), Color32::BLACK, &enough)
}

/// `color` mixed with `end` only as far as it takes to be `enough`.
fn toward(color: Color32, end: Color32, enough: impl Fn(Color32) -> bool) -> Color32 {
    if enough(color) {
        return color;
    }
    let (mut near, mut far) = (0.0, 1.0);
    for _ in 0..8 {
        let middle = (near + far) / 2.0;
        if enough(mix(color, end, middle)) {
            far = middle;
        } else {
            near = middle;
        }
    }
    mix(color, end, far)
}

/// Contrast of two colors by their relative luminance (WCAG), from 1 to 21.
fn contrast(a: Color32, b: Color32) -> f64 {
    let luminance = |c: Color32| {
        let ch = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    };
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The colors on the screen. A set is never freed: what `THEME` gave out stays valid for the
/// whole run. It takes 76 bytes, so even an accent dragged for a minute costs next to nothing.
static CURRENT: RwLock<&'static ThemeColors> = RwLock::new(&LAVENDER);

/// Chooses the colors every screen reads through `THEME` (then `apply_theme`).
pub fn set_theme(colors: ThemeColors) {
    let mut current = CURRENT.write().unwrap_or_else(|e| e.into_inner());
    if **current != colors {
        *current = Box::leak(Box::new(colors));
    }
}

/// The colors of the chosen theme: `THEME.accent_cyan` and so on, as before.
pub struct CurrentTheme;

impl std::ops::Deref for CurrentTheme {
    type Target = ThemeColors;
    fn deref(&self) -> &ThemeColors {
        *CURRENT.read().unwrap_or_else(|e| e.into_inner())
    }
}

pub static THEME: CurrentTheme = CurrentTheme;

/// `color` mixed into `base` at `amount` (0..1) — an opaque "tinted" background.
pub fn mix(base: Color32, color: Color32, amount: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color32::from_rgb(m(base.r(), color.r()), m(base.g(), color.g()), m(base.b(), color.b()))
}

/// Badge / chip background: the color at 18% over a card.
pub fn tint(color: Color32) -> Color32 {
    mix(THEME.bg_card, color, 0.18)
}

/// The edge of a card or panel: a hairline of the text color at 9%, on any surface under it.
pub fn hairline() -> Color32 {
    THEME.text_primary.gamma_multiply(0.09)
}

/// Gives egui's own widgets the colors of the chosen theme (at start and after a change).
pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();

    visuals.override_text_color = Some(THEME.text_primary);
    visuals.panel_fill = THEME.bg_dark;
    visuals.window_fill = THEME.bg_surface;
    visuals.window_stroke = Stroke::new(1.0_f32, THEME.border_strong);
    visuals.extreme_bg_color = THEME.bg_dark;
    visuals.faint_bg_color = THEME.bg_card;
    visuals.hyperlink_color = THEME.accent_cyan;

    // Normal widgets
    visuals.widgets.noninteractive.bg_fill = THEME.bg_surface;
    visuals.widgets.noninteractive.weak_bg_fill = THEME.bg_surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, THEME.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, THEME.text_secondary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    // Inactive buttons / inputs. `bg_fill` also paints slider tracks, checkbox boxes and
    // scrollbar handles: they need a visible color on a card (buttons use `weak_bg_fill`).
    visuals.widgets.inactive.bg_fill = THEME.border_strong;
    visuals.widgets.inactive.weak_bg_fill = THEME.bg_card;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, THEME.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, THEME.text_secondary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    // Hovered
    visuals.widgets.hovered.bg_fill = THEME.bg_surface_hover;
    visuals.widgets.hovered.weak_bg_fill = THEME.bg_surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, THEME.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, THEME.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    // Pressed
    visuals.widgets.active.bg_fill = THEME.accent_purple;
    visuals.widgets.active.weak_bg_fill = THEME.accent_purple;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, THEME.accent_cyan);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, THEME.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    // Open menus / combo boxes
    visuals.widgets.open.bg_fill = THEME.bg_surface_hover;
    visuals.widgets.open.weak_bg_fill = THEME.bg_surface_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, THEME.border_strong);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = tint(THEME.accent_cyan);
    visuals.selection.stroke = Stroke::new(1.0_f32, THEME.accent_cyan);

    // Softer shapes: rounder windows and menus, a light shadow, round slider handles.
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(90),
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(70),
    };
    visuals.handle_shape = egui::style::HandleShape::Circle;
    visuals.slider_trailing_fill = true;

    ctx.set_visuals(visuals);

    // egui 0.37 made buttons roomier (padding 8x2, height 20); the layout of every tab is
    // made for the earlier 4x1 and 18 px.
    ctx.global_style_mut(|style| {
        style.spacing.button_padding = egui::vec2(4.0, 1.0);
        style.spacing.interact_size = egui::vec2(40.0, 18.0);
        // Thin scrollbars that keep their own 6 px (so row buttons never sit under them) and
        // widen under the mouse, a thin slider rail,
        // bigger checkboxes, roomier menus.
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        style.spacing.slider_rail_height = 4.0;
        style.spacing.icon_width = 16.0;
        style.spacing.icon_width_inner = 9.0;
        style.spacing.icon_spacing = 6.0;
        style.spacing.menu_margin = egui::Margin::same(6);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_and_accent_is_built_and_chosen() {
        // The theme's own accent keeps the theme as it is; a palette changes only the accent.
        for theme in ThemeKind::ALL {
            assert_eq!(build(theme, Accent::Theme), theme.colors());
            let ocean = build(theme, Accent::Ocean);
            assert_eq!(ocean.bg_card, theme.colors().bg_card);
            assert_eq!(ocean.accent_cyan, rgb(0x7CC7FF));
        }
        assert_eq!(Accent::Theme.swatch(ThemeKind::Mint), rgb(0x39C5BB));

        set_theme(build(ThemeKind::RimWorld, Accent::Rose));
        assert_eq!(THEME.bg_dark, RIMWORLD.bg_dark);
        assert_eq!(THEME.accent_purple, rgb(0xC9406A));
        set_theme(LAVENDER);
        assert_eq!(*THEME, LAVENDER);
    }

    #[test]
    fn text_stays_readable_on_every_theme() {
        // Relative luminance contrast (WCAG): body text at least 7:1 on the window and the
        // cards, muted text at least 3:1, the filled button's text at least 3:1.
        for theme in ThemeKind::ALL {
            for accent in Accent::ALL {
                let c = build(theme, accent);
                let name = format!("{theme:?}/{accent:?}");
                assert!(contrast(c.text_primary, c.bg_dark) >= 7.0, "{name}");
                assert!(contrast(c.text_primary, c.bg_card) >= 7.0, "{name}");
                assert!(contrast(c.text_muted, c.bg_card) >= 3.0, "{name}");
                assert!(contrast(c.accent_cyan, c.bg_card) >= 3.0, "{name}: accent");
                assert!(
                    contrast(c.text_primary, c.accent_purple) >= 3.0,
                    "{name}: filled button"
                );
            }
        }
    }

    #[test]
    fn any_own_accent_can_be_read() {
        let steps = || (0..=255u8).step_by(51);
        for theme in ThemeKind::ALL {
            for (r, g, b) in steps().flat_map(|r| steps().flat_map(move |g| steps().map(move |b| (r, g, b)))) {
                let c = with_own_accent(theme, [r, g, b]);
                let name = format!("{theme:?}/{r},{g},{b}");
                assert!(contrast(c.accent_cyan, c.bg_card) >= 4.0, "{name}: accent");
                assert!(
                    contrast(c.text_primary, c.accent_purple) >= 4.0,
                    "{name}: filled button"
                );
                assert!(
                    contrast(c.text_primary, c.accent_purple_hover) >= 3.0,
                    "{name}: under the mouse"
                );
                // A tag's name on its own tint: no worse than with the palettes.
                let tag = mix(c.bg_card, c.accent_purple, 0.18);
                assert!(contrast(c.accent_purple, tag) >= 2.0, "{name}: tag");
                // Only the accent is another one.
                let own = theme.colors();
                let back = ThemeColors {
                    accent_cyan: own.accent_cyan,
                    accent_cyan_hover: own.accent_cyan_hover,
                    accent_purple: own.accent_purple,
                    accent_purple_hover: own.accent_purple_hover,
                    ..c
                };
                assert_eq!(back, own, "{name}");
            }
        }
    }

    #[test]
    fn an_own_accent_stays_the_color_that_was_picked() {
        for theme in ThemeKind::ALL {
            // Light enough as it is, like the main color of every palette: not touched.
            for accent in Accent::ALL {
                let picked = accent.swatch(theme);
                let c = with_own_accent(theme, [picked.r(), picked.g(), picked.b()]);
                assert_eq!(c.accent_cyan, picked, "{theme:?}/{accent:?}");
            }
            // A dark blue becomes a bright one, not a grey one; a pale one gives a deep button.
            let dark = with_own_accent(theme, [0, 0, 90]);
            assert!(dark.accent_cyan.b() == 255 && dark.accent_cyan.r() < 130, "{theme:?}");
            let pale = with_own_accent(theme, [170, 200, 255]).accent_purple;
            assert!(pale.b() > pale.r() + 80, "{theme:?}: {pale:?}");
        }
    }
}
