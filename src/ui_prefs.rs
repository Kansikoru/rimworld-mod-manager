//! Interface preferences (font and text size), saved to
//! `%LOCALAPPDATA%\RimWorldModManager\ui_prefs.json`.
//!
//! egui draws text without hinting (no snapping of letter stems to the pixel grid, no ClearType),
//! so thin fonts at small sizes look soft. A heavier font and a slightly larger size help a lot;
//! which one is most comfortable depends on the monitor, so the user can choose.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiFont {
    SegoeUi,
    SegoeUiSemibold,
    Verdana,
    Tahoma,
    Arial,
    Montserrat,
    MontserratSemibold,
    /// Linux fonts (Noto Sans comes with most desktops, DejaVu with nearly every system).
    NotoSans,
    DejaVuSans,
    LiberationSans,
}

/// Segoe UI Semibold on Windows; the bundled Montserrat elsewhere (Segoe UI isn't there).
impl Default for UiFont {
    fn default() -> Self {
        if cfg!(windows) {
            UiFont::SegoeUiSemibold
        } else {
            UiFont::Montserrat
        }
    }
}

impl UiFont {
    pub const ALL: [UiFont; 10] = [
        UiFont::SegoeUiSemibold,
        UiFont::SegoeUi,
        UiFont::Montserrat,
        UiFont::MontserratSemibold,
        UiFont::NotoSans,
        UiFont::DejaVuSans,
        UiFont::LiberationSans,
        UiFont::Verdana,
        UiFont::Tahoma,
        UiFont::Arial,
    ];

    /// The fonts this system has: the bundled ones and those whose own file is installed
    /// (looked up once, the font folders don't change while the app runs).
    pub fn available() -> &'static [UiFont] {
        static AVAILABLE: std::sync::OnceLock<Vec<UiFont>> = std::sync::OnceLock::new();
        AVAILABLE.get_or_init(|| {
            UiFont::ALL
                .into_iter()
                .filter(|f| f.bundled().is_some() || crate::platform::has_system_font(f.files()[0]))
                .collect()
        })
    }

    /// The font actually drawn: this one when the system has it, else the bundled default (a
    /// font chosen on another system, e.g. settings moved from Windows to Linux).
    pub fn in_use(self) -> UiFont {
        if self.bundled().is_some() || UiFont::available().contains(&self) {
            self
        } else {
            UiFont::Montserrat
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            UiFont::SegoeUi => "Segoe UI",
            UiFont::SegoeUiSemibold => "Segoe UI Semibold",
            UiFont::Verdana => "Verdana",
            UiFont::Tahoma => "Tahoma",
            UiFont::Arial => "Arial",
            UiFont::Montserrat => "Montserrat",
            UiFont::MontserratSemibold => "Montserrat SemiBold",
            UiFont::NotoSans => "Noto Sans",
            UiFont::DejaVuSans => "DejaVu Sans",
            UiFont::LiberationSans => "Liberation Sans",
        }
    }

    /// Font files to try, in order: the font's own file first (`available` looks for that
    /// one), then fonts that fill in letters it lacks — Segoe UI on Windows, Noto Sans or
    /// DejaVu Sans on Linux.
    pub fn files(&self) -> &'static [&'static str] {
        match self {
            UiFont::SegoeUi | UiFont::Montserrat | UiFont::MontserratSemibold => {
                &["segoeui.ttf", "NotoSans-Regular.ttf", "DejaVuSans.ttf"]
            }
            UiFont::SegoeUiSemibold => &["seguisb.ttf", "segoeui.ttf"],
            UiFont::Verdana => &["verdana.ttf", "segoeui.ttf", "DejaVuSans.ttf"],
            UiFont::Tahoma => &["tahoma.ttf", "segoeui.ttf", "DejaVuSans.ttf"],
            UiFont::Arial => &["arial.ttf", "segoeui.ttf", "DejaVuSans.ttf"],
            UiFont::NotoSans => &["NotoSans-Regular.ttf", "DejaVuSans.ttf"],
            UiFont::DejaVuSans => &["DejaVuSans.ttf", "NotoSans-Regular.ttf"],
            UiFont::LiberationSans => &["LiberationSans-Regular.ttf", "DejaVuSans.ttf"],
        }
    }

    /// Fonts shipped inside the program (not part of Windows). For these, `files()`
    /// is the fallback for letters the bundled font doesn't have.
    pub fn bundled(&self) -> Option<&'static [u8]> {
        match self {
            UiFont::Montserrat => Some(include_bytes!("../assets/fonts/Montserrat-Medium.ttf")),
            UiFont::MontserratSemibold => Some(include_bytes!("../assets/fonts/Montserrat-SemiBold.ttf")),
            _ => None,
        }
    }
}

/// Which tabs the side bar shows. Any tab can be hidden but Settings (or hidden tabs
/// couldn't come back). `Default` shows them all (a prefs file from before a tab could be
/// hidden); a first start shows only Mods and Workshop (`first_start`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TabPrefs {
    #[serde(default)]
    pub hide_mods: bool,
    #[serde(default)]
    pub hide_workshop: bool,
    #[serde(default)]
    pub hide_sets: bool,
    #[serde(default)]
    pub hide_saves: bool,
    #[serde(default)]
    pub hide_translations: bool,
    #[serde(default)]
    pub hide_optimizer: bool,
    #[serde(default)]
    pub hide_analyzer: bool,
    /// Names next to the icons in the side bar (off: icons only, names on hover).
    #[serde(default)]
    pub sidebar_labels: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiPrefs {
    #[serde(default)]
    pub font: UiFont,
    /// Multiplier for every text size (1.0 = sizes as designed).
    #[serde(default = "default_text_scale")]
    pub text_scale: f32,
    #[serde(default)]
    pub tabs: TabPrefs,
    /// Mods tab: the mod's details in a full-height strip on the right (true) or as a card
    /// under the active list (false).
    #[serde(default = "default_true")]
    pub details_side: bool,
    /// Mods tab: what part of the two lists' width the available one takes.
    #[serde(default = "default_list_split")]
    pub list_split: f32,
    /// The mod's card is in a window of its own (it comes back here when that is closed), and
    /// where that window was.
    #[serde(default)]
    pub card_window: bool,
    #[serde(default)]
    pub card_place: Option<crate::ui::windows::Place>,
    /// Theme and accent palette (F9 of the plan).
    #[serde(default)]
    pub theme: crate::ui::theme::ThemeKind,
    #[serde(default)]
    pub accent: crate::ui::theme::Accent,
    /// Any color as the accent, kept while a palette is chosen. Two fields and not one more
    /// `Accent`: an older version could not read such a file and would lose every setting in it.
    #[serde(default)]
    pub own_accent: Option<[u8; 3]>,
    /// The accent is `own_accent`; the palette waits.
    #[serde(default)]
    pub use_own_accent: bool,
    /// The icon of the window and its taskbar button: the theme's colors, the exe's, or own ones.
    #[serde(default)]
    pub icon: crate::ui::app_icon::IconLook,
    /// The own colors, once the user asked for them.
    #[serde(default)]
    pub own_icon: Option<crate::ui::app_icon::OwnIcon>,
    /// Seasonal look: by the date (the default), one season all year, or off.
    #[serde(default)]
    pub season: crate::ui::seasons::SeasonPref,
    /// The start question about the seasonal look was answered (it is asked once).
    #[serde(default)]
    pub season_asked: bool,
    /// The first window with the offer of a tour was answered. Settings from before it: no
    /// first start any more.
    #[serde(default = "default_true")]
    pub guide_asked: bool,
    /// Settings show the choice of a season, not only on and off (`seasons::GearClicks`).
    #[serde(default)]
    pub seasons_unlocked: bool,
}

impl UiPrefs {
    /// The colors of the interface: the theme with the accent the user chose.
    pub fn colors(&self) -> crate::ui::theme::ThemeColors {
        use crate::ui::theme::{build, with_own_accent};
        match self.own_accent {
            Some(rgb) if self.use_own_accent => with_own_accent(self.theme, rgb),
            _ => build(self.theme, self.accent),
        }
    }

    /// The seasonal look to show: the saved choice once the logo's gear opened the choice of a
    /// season; before that only on (by the date) or off, whatever an older version saved.
    pub fn season_shown(&self) -> crate::ui::seasons::SeasonPref {
        use crate::ui::seasons::SeasonPref;
        match self.season {
            _ if self.seasons_unlocked => self.season,
            SeasonPref::Off => SeasonPref::Off,
            _ => SeasonPref::Auto,
        }
    }
}

impl TabPrefs {
    /// The very first start: Mods and Workshop; the rest is turned on in Settings → Tabs.
    pub fn first_start() -> Self {
        Self {
            hide_sets: true,
            hide_saves: true,
            hide_translations: true,
            hide_optimizer: true,
            hide_analyzer: true,
            ..Self::default()
        }
    }
}

fn default_text_scale() -> f32 {
    1.1
}

fn default_true() -> bool {
    true
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            font: UiFont::default(),
            text_scale: default_text_scale(),
            tabs: TabPrefs::first_start(),
            details_side: true,
            list_split: default_list_split(),
            card_window: false,
            card_place: None,
            // The game's own look for a first start; a file saved before the themes keeps the
            // Lavender it had (`ThemeKind::default`).
            theme: crate::ui::theme::ThemeKind::RimWorld,
            accent: Default::default(),
            own_accent: None,
            use_own_accent: false,
            icon: Default::default(),
            own_icon: None,
            season: Default::default(),
            season_asked: false,
            guide_asked: false,
            seasons_unlocked: false,
        }
    }
}

fn default_list_split() -> f32 {
    0.5
}

pub const TEXT_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.9..=1.5;

impl UiPrefs {
    pub fn path() -> PathBuf {
        crate::game_install::manager_data_dir().join("ui_prefs.json")
    }

    pub fn load() -> Self {
        let mut prefs: UiPrefs = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        prefs.text_scale = prefs
            .text_scale
            .clamp(*TEXT_SCALE_RANGE.start(), *TEXT_SCALE_RANGE.end());
        prefs
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::fs_util::save_json(&Self::path(), self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_prefs_files_load_with_all_tabs_shown() {
        let old = r#"{ "font": "Montserrat", "text_scale": 1.15 }"#;
        let prefs: UiPrefs = serde_json::from_str(old).unwrap();
        assert_eq!(prefs.font, UiFont::Montserrat);
        assert_eq!(prefs.tabs, TabPrefs::default());
        assert!(!prefs.tabs.hide_sets && !prefs.tabs.hide_analyzer);
        // Saved before themes: the first theme with its own accent.
        assert_eq!(prefs.theme, crate::ui::theme::ThemeKind::Lavender);
        assert_eq!(prefs.accent, crate::ui::theme::Accent::Theme);
        // Saved before the choice of an icon: in the theme's colors.
        assert_eq!(
            (prefs.icon, prefs.own_icon),
            (crate::ui::app_icon::IconLook::Theme, None)
        );
        // Saved before the card could leave the tab: it is on the tab.
        assert_eq!((prefs.card_window, prefs.card_place), (false, None));
        // Saved before the seasons: on, by the date, and the question still to be asked.
        assert_eq!(prefs.season, crate::ui::seasons::SeasonPref::Auto);
        assert!(!prefs.season_asked && !prefs.seasons_unlocked);
    }

    #[test]
    fn tab_choices_survive_saving() {
        let mut prefs = UiPrefs::default();
        prefs.tabs.hide_translations = false;
        prefs.tabs.hide_mods = true;
        prefs.tabs.sidebar_labels = true;
        let back: UiPrefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(back, prefs);
    }

    #[test]
    fn first_start_shows_only_mods_and_workshop() {
        let tabs = UiPrefs::default().tabs;
        assert!(!tabs.hide_mods && !tabs.hide_workshop);
        assert!(tabs.hide_sets && tabs.hide_saves && tabs.hide_translations);
        assert!(tabs.hide_optimizer && tabs.hide_analyzer);
    }

    #[test]
    fn a_season_is_by_the_date_until_the_choice_is_opened() {
        use crate::ui::seasons::SeasonPref;
        // Saved by an older version that let anyone pick one.
        let mut prefs = UiPrefs {
            season: SeasonPref::NewYear,
            ..Default::default()
        };
        assert_eq!(prefs.season_shown(), SeasonPref::Auto);
        prefs.season = SeasonPref::Off;
        assert_eq!(prefs.season_shown(), SeasonPref::Off);
        prefs.seasons_unlocked = true;
        prefs.season = SeasonPref::NewYear;
        assert_eq!(prefs.season_shown(), SeasonPref::NewYear);
    }

    #[test]
    fn first_start_has_the_games_own_look() {
        let prefs = UiPrefs::default();
        assert_eq!(prefs.theme, crate::ui::theme::ThemeKind::RimWorld);
        assert_eq!(prefs.accent, crate::ui::theme::Accent::Theme);
    }

    #[test]
    fn an_own_accent_is_kept_while_a_palette_is_chosen() {
        use crate::ui::theme::{build, with_own_accent, Accent, ThemeKind};
        let mut prefs = UiPrefs {
            theme: ThemeKind::Dark,
            accent: Accent::Rose,
            own_accent: Some([255, 200, 0]),
            ..Default::default()
        };
        assert_eq!(prefs.colors(), build(ThemeKind::Dark, Accent::Rose));
        prefs.use_own_accent = true;
        assert_eq!(prefs.colors(), with_own_accent(ThemeKind::Dark, [255, 200, 0]));
        // Not picked yet (a file edited by hand): the palette.
        prefs.own_accent = None;
        assert_eq!(prefs.colors(), build(ThemeKind::Dark, Accent::Rose));
    }

    #[test]
    fn theme_choice_survives_saving() {
        let prefs = UiPrefs {
            theme: crate::ui::theme::ThemeKind::Mint,
            accent: crate::ui::theme::Accent::Amber,
            own_accent: Some([200, 0, 90]),
            use_own_accent: true,
            icon: crate::ui::app_icon::IconLook::Own,
            own_icon: Some(crate::ui::app_icon::OwnIcon {
                planet: [1, 20, 255],
                gear: [0, 128, 7],
                background: [9, 9, 9],
                with_background: true,
            }),
            ..Default::default()
        };
        let back: UiPrefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(back, prefs);
        // The theme was called "Miku" at first: such a file keeps the theme and the font.
        let old: UiPrefs = serde_json::from_str(r#"{ "font": "Montserrat", "theme": "Miku" }"#).unwrap();
        assert_eq!(
            (old.theme, old.font),
            (crate::ui::theme::ThemeKind::Mint, UiFont::Montserrat)
        );
    }
}
