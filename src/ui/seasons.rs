//! The seasonal look, chosen by today's date or in Settings → Appearance: snow in winter (with
//! a garland, greeting, and Dec 31 / Jan 1 fireworks around New Year), petals and blossoms in
//! spring, curl-noise fireflies and butterflies in summer, and 3D-tumbling veined leaves in
//! autumn.
//!
//! Soft procedural sprites are generated once per `egui::Context` and tinted live from `THEME`
//! so every theme and accent works seamlessly. Physics (wind gusts, snow heightfield with
//! avalanching, tab shedding, and Workshop scenes) advance at a fixed 25 Hz step while the
//! window is in front, costing nothing when turned off.

mod backdrop;
mod noise;
mod pawn;
mod pixel_art;
mod scenes;
mod snow;
mod sprites;
mod tabs;

use std::sync::atomic::{AtomicU8, Ordering};

use eframe::egui::{self, Color32, Rect, Ui, Vec2};
use serde::{Deserialize, Serialize};

use super::theme::{mix, THEME};
use crate::i18n::tr;

pub use snow::is_fireworks_day;

/// Fixed physics simulation step (25 FPS, matching `keep_moving`).
const FIXED_DT: f32 = 1.0 / 25.0;

/// Maximum elapsed frame time integrated after a pause/focus-loss so nothing ever jumps.
const MAX_FRAME_DT: f64 = 0.12;

/// What the user chose in Settings → Appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SeasonPref {
    /// By today's date.
    #[default]
    Auto,
    NewYear,
    Winter,
    Spring,
    Summer,
    Autumn,
    Off,
}

/// The look being shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Season {
    /// Winter with a garland and a greeting: 20 December to 10 January.
    NewYear,
    Winter,
    Spring,
    Summer,
    Autumn,
}

impl Season {
    const ALL: [Season; 5] = [
        Season::NewYear,
        Season::Winter,
        Season::Spring,
        Season::Summer,
        Season::Autumn,
    ];

    /// The season of a calendar day (the northern one: most players live there).
    pub fn of_day(month: u32, day: u32) -> Season {
        match (month, day) {
            (12, d) if d >= 20 => Season::NewYear,
            (1, d) if d <= 10 => Season::NewYear,
            (12 | 1 | 2, _) => Season::Winter,
            (3..=5, _) => Season::Spring,
            (6..=8, _) => Season::Summer,
            _ => Season::Autumn,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Season::NewYear => tr!("Новый год", "New Year", "新年"),
            Season::Winter => tr!("Зима", "Winter", "冬季"),
            Season::Spring => tr!("Весна", "Spring", "春季"),
            Season::Summer => tr!("Лето", "Summer", "夏季"),
            Season::Autumn => tr!("Осень", "Autumn", "秋季"),
        }
    }
}

impl SeasonPref {
    pub const ALL: [SeasonPref; 7] = [
        SeasonPref::Auto,
        SeasonPref::NewYear,
        SeasonPref::Winter,
        SeasonPref::Spring,
        SeasonPref::Summer,
        SeasonPref::Autumn,
        SeasonPref::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SeasonPref::Auto => tr!("По дате", "By date", "按日期"),
            SeasonPref::NewYear => Season::NewYear.label(),
            SeasonPref::Winter => Season::Winter.label(),
            SeasonPref::Spring => Season::Spring.label(),
            SeasonPref::Summer => Season::Summer.label(),
            SeasonPref::Autumn => Season::Autumn.label(),
            SeasonPref::Off => tr!("Выключено", "Off", "关闭"),
        }
    }

    /// The look this choice shows on a calendar day (`None`: off).
    pub fn season_on(self, month: u32, day: u32) -> Option<Season> {
        match self {
            SeasonPref::Auto => Some(Season::of_day(month, day)),
            SeasonPref::NewYear => Some(Season::NewYear),
            SeasonPref::Winter => Some(Season::Winter),
            SeasonPref::Spring => Some(Season::Spring),
            SeasonPref::Summer => Some(Season::Summer),
            SeasonPref::Autumn => Some(Season::Autumn),
            SeasonPref::Off => None,
        }
    }

    pub fn season_today(self) -> Option<Season> {
        use chrono::Datelike;
        let today = chrono::Local::now().date_naive();
        self.season_on(today.month(), today.day())
    }
}

/// 0: none, else the index in `Season::ALL` + 1.
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Chooses the look by `pref` and today's date (at start and after a change in Settings).
/// `RWMM_SEASON` (newyear, winter, spring, summer, autumn, off) overrides it for screenshots;
/// the screenshot mode shows none without it, so the README pictures stay the same all year.
pub fn set(pref: SeasonPref) {
    let forced = std::env::var("RWMM_SEASON").ok().filter(|s| !s.is_empty());
    let season = match forced.as_deref().map(str::to_lowercase).as_deref() {
        Some("newyear") => Some(Season::NewYear),
        Some("winter") => Some(Season::Winter),
        Some("spring") => Some(Season::Spring),
        Some("summer") => Some(Season::Summer),
        Some("autumn") => Some(Season::Autumn),
        Some(_) => None,
        None if crate::app::taking_picture() => None,
        None => pref.season_today(),
    };
    let index = season.and_then(|s| Season::ALL.iter().position(|x| *x == s));
    CURRENT.store(index.map_or(0, |i| i as u8 + 1), Ordering::Relaxed);
}

/// The look shown now (`None`: off).
pub fn current() -> Option<Season> {
    let index = CURRENT.load(Ordering::Relaxed) as usize;
    index.checked_sub(1).and_then(|i| Season::ALL.get(i).copied())
}

/// Quick clicks on the logo's gear in the side bar. Settings show only "on / off" for the
/// seasonal look; the fifth quick click in a row opens the choice of one season all year.
/// The gear turns a fifth of a circle with each click.
#[derive(Debug, Default)]
pub struct GearClicks {
    /// Quick clicks in a row so far.
    count: u8,
    /// When the last one was (seconds, egui's clock).
    last: f64,
    /// All clicks ever: how far the gear has turned.
    turns: u32,
}

impl GearClicks {
    const NEEDED: u8 = 5;
    /// The longest pause between two clicks of one row.
    const GAP: f64 = 1.5;

    /// A click at `now`; `true` when it is the fifth quick one in a row (the row starts over).
    pub fn click(&mut self, now: f64) -> bool {
        self.turns = self.turns.wrapping_add(1);
        if now - self.last > Self::GAP {
            self.count = 0;
        }
        self.last = now;
        self.count += 1;
        if self.count >= Self::NEEDED {
            self.count = 0;
            return true;
        }
        false
    }

    /// The gear's turn, in radians.
    pub fn angle(&self) -> f32 {
        self.turns as f32 * std::f32::consts::TAU / 5.0
    }
}

// ---------------------------------------------------------------- shared timing & theme palette

/// Advances a fixed-timestep accumulator from wall-clock `t`, clamping long pauses (e.g.
/// window unfocused or minimized) to `MAX_FRAME_DT` so animations resume smoothly without jumps.
fn step_dt(t: f64, last_time: &mut f64, accum: &mut f32) -> u32 {
    let delta = (t - *last_time).clamp(0.0, MAX_FRAME_DT) as f32;
    *last_time = t;
    *accum = (*accum + delta).min(FIXED_DT * 3.0);
    let mut steps = 0u32;
    while *accum >= FIXED_DT {
        *accum -= FIXED_DT;
        steps += 1;
    }
    steps
}

/// Asks for the next frame in 40 ms (25 FPS) while the window is in front and not minimized.
fn keep_moving(ctx: &egui::Context) {
    let (focused, minimized) = ctx.input(|i| {
        let v = i.viewport();
        (v.focused.unwrap_or(true), v.minimized.unwrap_or(false))
    });
    if focused && !minimized {
        ctx.request_repaint_after(std::time::Duration::from_millis(40));
    }
}

fn bulb_color(k: u32) -> Color32 {
    match k % 5 {
        0 => THEME.accent_rose,
        1 => THEME.accent_amber,
        2 => THEME.accent_emerald,
        3 => THEME.accent_info,
        _ => THEME.accent_cyan,
    }
}

/// Theme-derived seasonal color helpers (zero hardcoded RGB constants).
mod palette {
    use super::*;

    /// Snow lighting ramp derived from the active theme: slightly cooled with `accent_info`
    /// so warm themes like RimWorld show crisp snow instead of beige sand.
    #[derive(Clone, Copy)]
    pub(super) struct SnowPalette {
        pub(super) crest_hi: Color32,
        pub(super) crest_lo: Color32,
        pub(super) body_mid: Color32,
        pub(super) base_shadow: Color32,
    }

    pub(super) fn snow_colors() -> SnowPalette {
        let cool_white = mix(THEME.text_primary, THEME.accent_info, 0.14);
        let crest_hi = mix(THEME.text_primary, THEME.accent_info, 0.08);
        let crest_lo = mix(cool_white, THEME.bg_surface, 0.16);
        let body_mid = mix(cool_white, THEME.bg_surface, 0.34);
        let cool_shadow = mix(THEME.bg_surface, THEME.accent_info, 0.18);
        let base_shadow = mix(cool_shadow, THEME.bg_dark, 0.36);
        SnowPalette {
            crest_hi,
            crest_lo,
            body_mid,
            base_shadow,
        }
    }

    /// Two-tone `(upper_side, underside)` color pair for autumn leaves.
    pub(super) fn leaf_pair(k: u32) -> (Color32, Color32) {
        match k % 4 {
            0 => (THEME.accent_amber, mix(THEME.accent_amber, THEME.bg_surface, 0.38)),
            1 => (
                mix(THEME.accent_rose, THEME.accent_amber, 0.45),
                mix(THEME.accent_rose, THEME.bg_surface, 0.42),
            ),
            2 => (
                mix(THEME.accent_amber, THEME.text_primary, 0.22),
                mix(THEME.accent_amber, THEME.accent_emerald, 0.35),
            ),
            _ => (
                mix(THEME.accent_emerald, THEME.accent_amber, 0.62),
                mix(THEME.accent_emerald, THEME.bg_surface, 0.44),
            ),
        }
    }

    /// Soft `(tip_highlight, base_tint)` pair for spring blossom petals.
    pub(super) fn petal_pair(k: u32) -> (Color32, Color32) {
        if k.is_multiple_of(3) {
            (THEME.text_primary, mix(THEME.accent_rose, THEME.text_primary, 0.55))
        } else {
            (
                mix(THEME.accent_rose, THEME.text_primary, 0.42),
                mix(THEME.accent_rose, THEME.bg_surface, 0.18),
            )
        }
    }

    pub(super) fn firefly_color() -> Color32 {
        mix(THEME.accent_amber, THEME.accent_emerald, 0.32)
    }
}

// ---------------------------------------------------------------- public entry points

/// Snow (petals, fireflies, leaves) over the main window, under windows, menus and tooltips;
/// the New Year garland along its top. Called after the panels are drawn.
pub fn paint_backdrop(ui: &Ui) {
    let Some(season) = current() else {
        return;
    };
    backdrop::paint_backdrop_inner(ui, season);
    keep_moving(ui.ctx());
}

/// The text of the status bar: the snow at the bottom of the window stays lower than it.
pub fn keep_readable(ctx: &egui::Context, text: Rect) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(READABLE), text));
}

const READABLE: &str = "seasons_readable_text";

/// Snow piles up on a side bar tab nobody opens (grass grows, a butterfly lands, leaves fall),
/// sheds lightly on hover, and shakes off on click. The chosen tab stays clean.
pub fn nav_item(ui: &Ui, rect: Rect, id: egui::Id, clicked: bool, selected: bool) {
    let Some(season) = current() else {
        return;
    };
    tabs::paint_nav_item(ui, rect, id, clicked, selected, season);
    keep_moving(ui.ctx());
}

/// What lies behind a tab's icon and name (the plate its snow rests on). Called before they are
/// drawn; `nav_item` goes after.
pub fn nav_item_under(ui: &Ui, rect: Rect, id: egui::Id, selected: bool) {
    if let Some(season) = current() {
        tabs::paint_under_nav_item(ui, rect, id, selected, season);
    }
}

/// The Workshop's details column with nothing picked: a card as big as `size` with an
/// interactive seasonal scene around `text`. `false` (nothing drawn) when no season is shown or
/// the column is too small for it.
pub fn empty_scene(ui: &mut Ui, size: Vec2, text: &str) -> bool {
    let Some(season) = current() else {
        return false;
    };
    let drawn = scenes::paint_empty_scene(ui, size, text, season);
    if drawn {
        keep_moving(ui.ctx());
    }
    drawn
}

// ---------------------------------------------------------------- unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use noise::{curl2, fbm1, rnd, value1, WindSample};
    use snow::SnowDrift;
    use sprites::build_atlas_image;
    use tabs::{gathered, GATHER_DELAY, GATHER_TIME};

    #[test]
    fn the_season_follows_the_calendar() {
        assert_eq!(Season::of_day(12, 1), Season::Winter);
        assert_eq!(Season::of_day(12, 19), Season::Winter);
        assert_eq!(Season::of_day(12, 20), Season::NewYear);
        assert_eq!(Season::of_day(12, 31), Season::NewYear);
        assert_eq!(Season::of_day(1, 10), Season::NewYear);
        assert_eq!(Season::of_day(1, 11), Season::Winter);
        assert_eq!(Season::of_day(2, 29), Season::Winter);
        assert_eq!(Season::of_day(3, 1), Season::Spring);
        assert_eq!(Season::of_day(5, 31), Season::Spring);
        assert_eq!(Season::of_day(6, 1), Season::Summer);
        assert_eq!(Season::of_day(8, 31), Season::Summer);
        assert_eq!(Season::of_day(9, 1), Season::Autumn);
        assert_eq!(Season::of_day(11, 30), Season::Autumn);
    }

    #[test]
    fn five_quick_gear_clicks_open_the_seasons() {
        let mut gear = GearClicks::default();
        for k in 0..4 {
            assert!(!gear.click(10.0 + k as f64 * 0.3));
        }
        assert!(gear.click(11.2), "the fifth quick click opens it");
        // A pause breaks the row: five more are needed.
        let mut gear = GearClicks::default();
        for k in 0..4 {
            assert!(!gear.click(10.0 + k as f64 * 0.3));
        }
        assert!(!gear.click(20.0));
        for k in 1..4 {
            assert!(!gear.click(20.0 + k as f64 * 0.3));
        }
        assert!(gear.click(21.2));
        // The gear keeps turning a fifth per click: nine clicks so far.
        assert!((gear.angle() - 9.0 * std::f32::consts::TAU / 5.0).abs() < 1e-4);
    }

    #[test]
    fn a_chosen_season_stays_all_year() {
        assert_eq!(SeasonPref::Auto.season_on(7, 1), Some(Season::Summer));
        assert_eq!(SeasonPref::Winter.season_on(7, 1), Some(Season::Winter));
        assert_eq!(SeasonPref::NewYear.season_on(7, 1), Some(Season::NewYear));
        assert_eq!(SeasonPref::Off.season_on(12, 31), None);
    }

    #[test]
    fn fireworks_trigger_only_on_dec_31_and_jan_1() {
        assert!(is_fireworks_day(12, 31));
        assert!(is_fireworks_day(1, 1));
        assert!(!is_fireworks_day(12, 30));
        assert!(!is_fireworks_day(1, 2));
        assert!(!is_fireworks_day(12, 25));
        assert!(!is_fireworks_day(7, 4));
    }

    /// Runs a scene in a column of `size` for `frames` frames with a click every sixth one;
    /// whether it was drawn.
    fn run_scene(season: Season, size: Vec2, frames: usize) -> bool {
        use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
        let ctx = egui::Context::default();
        let mut drawn = false;
        for frame in 0..frames {
            let pos = Pos2::new(size.x * (frame % 7) as f32 / 7.0, size.y * (frame % 5) as f32 / 5.0);
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let mut events = vec![Event::PointerMoved(pos)];
            if frame % 6 == 0 {
                events.extend([button(true), button(false)]);
            }
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 900.0))),
                time: Some(1.0 + frame as f64 * 0.04),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                drawn = scenes::paint_empty_scene(ui, size, "Pick a mod to see its description", season);
            });
            output.textures_delta.clear();
        }
        drawn
    }

    /// A column too low for a scene gets the plain card: summer's butterflies and New Year's
    /// fireworks crashed the program below 60 points.
    #[test]
    fn a_scene_never_breaks_in_a_small_column() {
        for season in Season::ALL {
            for height in [0.0, 1.0, 30.0, 60.0, 64.0, 119.0] {
                assert!(!run_scene(season, Vec2::new(300.0, height), 3), "{season:?}, {height}");
            }
            assert!(!run_scene(season, Vec2::new(60.0, 400.0), 3), "{season:?}, narrow");
            assert!(run_scene(season, scenes::SCENE_MIN, 300), "{season:?}, the smallest");
            assert!(run_scene(season, Vec2::new(300.0, 290.0), 300), "{season:?}");
        }
    }

    #[test]
    fn tabs_gather_slowly_and_fill_up() {
        assert_eq!(gathered(0.0), 0.0);
        assert_eq!(gathered(GATHER_DELAY), 0.0);
        let half = gathered(GATHER_DELAY + GATHER_TIME / 2.0);
        assert!(half > 0.4 && half < 0.6, "{half}");
        assert_eq!(gathered(GATHER_DELAY + GATHER_TIME), 1.0);
        assert_eq!(gathered(1e6), 1.0);
    }

    #[test]
    fn particles_are_steady_and_in_range() {
        for i in 0..500 {
            let v = rnd(i, 3);
            assert!((0.0..1.0).contains(&v));
            assert_eq!(v, rnd(i, 3));
        }
    }

    #[test]
    fn smooth_noise_and_wind_are_bounded_and_continuous() {
        let mut prev = fbm1(0.0, 42);
        let mut min_w = f32::INFINITY;
        let mut max_w = f32::NEG_INFINITY;
        for step in 1..400 {
            let x = step as f32 * 0.05;
            let n = fbm1(x, 42);
            assert!((-1.0..=1.0).contains(&n), "fbm1 out of range: {n}");
            assert!((n - prev).abs() < 0.25, "noise jumped: {prev} -> {n}");
            prev = n;

            let v1 = value1(x, 7);
            assert!((-1.0..=1.0).contains(&v1));

            let c = curl2(x, x * 0.7, 99);
            assert!(c.x.is_finite() && c.y.is_finite());

            let w = WindSample::at(step as f64 * 0.25);
            assert!((0.0..=1.0).contains(&w.gust));
            assert!(w.base_x.is_finite());
            min_w = min_w.min(w.base_x);
            max_w = max_w.max(w.base_x);
        }
        assert!(max_w - min_w > 10.0, "wind should vary over time: {min_w}..{max_w}");
    }

    #[test]
    fn snow_heightfield_deposits_avalanches_and_scoops_smoothly() {
        let mut drift = SnowDrift::new(300.0);
        let before = drift.height_at(150.0);

        // Repeatedly dropping flakes in one spot builds a mound that spreads past the angle of repose.
        for _ in 0..40 {
            drift.deposit(150.0, 2.5, 100.0);
            drift.relax(WindSample { base_x: 0.0, gust: 0.0 }, FIXED_DT);
        }
        let peak = drift.height_at(150.0);
        assert!(peak > before + 20.0, "snow should accumulate: {before} -> {peak}");

        // Scooping removes snow cleanly and avalanching prevents a sheer vertical cliff.
        let removed = drift.scoop(150.0, 24.0, 40.0, 6.0);
        assert!(removed > 10.0, "scoop should remove volume: {removed}");
        for _ in 0..10 {
            drift.relax(WindSample { base_x: 0.0, gust: 0.0 }, FIXED_DT);
        }
        for pair in drift.heights.windows(2) {
            let slope = (pair[0] - pair[1]).abs();
            assert!(slope < 3.0, "slope should slump naturally without cliffs: {slope}");
        }

        // Hover-sweeping snow right-to-left pushes snow into a mound on the left.
        let mut sweep_drift = SnowDrift::new(300.0);
        for _ in 0..20 {
            sweep_drift.deposit(160.0, 2.0, 80.0);
        }
        let left_before = sweep_drift.height_at(125.0);
        let displaced = sweep_drift.push_sweep(160.0, -320.0, 32.0, 14.0, 90.0, 4.0);
        assert!(displaced > 1.0, "sweep should displace snow: {displaced}");
        assert!(
            sweep_drift.height_at(125.0) > left_before,
            "sweeping left should push snow into a mound on the left"
        );
    }

    #[test]
    fn step_dt_clamps_long_pauses() {
        let mut last = 10.0;
        let mut accum = 0.0;
        // Simulating a 10-minute focus loss: only at most 3 fixed ticks run so nothing teleports.
        let steps = step_dt(610.0, &mut last, &mut accum);
        assert!(steps <= 3, "pause should be clamped: {steps}");
        assert_eq!(last, 610.0);
    }

    #[test]
    fn sprite_atlas_has_expected_dimensions_and_clean_tile_borders() {
        let img = build_atlas_image();
        assert_eq!(img.size, [256, 256]);
        // Tile outer boundary pixels must be transparent so bilinear sampling never bleeds.
        for tile in 0..16 {
            let ox = (tile % 4) * 64;
            let oy = (tile / 4) * 64;
            for k in 0..64 {
                assert_eq!(img.pixels[oy * 256 + (ox + k)].a(), 0);
                assert_eq!(img.pixels[(oy + 63) * 256 + (ox + k)].a(), 0);
                assert_eq!(img.pixels[(oy + k) * 256 + ox].a(), 0);
                assert_eq!(img.pixels[(oy + k) * 256 + (ox + 63)].a(), 0);
            }
        }
        // Center of SoftGlow (tile 0) should be opaque white.
        let center = img.pixels[32 * 256 + 32];
        assert!(center.a() > 220 && center.r() > 240, "{center:?}");
    }

    #[test]
    fn cursor_tracker_captures_fast_high_hz_swipes_across_fixed_ticks() {
        use eframe::egui::Pos2;
        use noise::{offset_from_segment, CursorTracker};

        let mut tracker = CursorTracker::default();
        // Simulate 4 high-Hz (125 Hz, 8ms) pointer moves between 25 Hz fixed ticks, sweeping right-to-left.
        tracker.observe(Some(Pos2::new(500.0, 200.0)), 0.008);
        tracker.observe(Some(Pos2::new(460.0, 200.0)), 0.008);
        tracker.observe(Some(Pos2::new(420.0, 200.0)), 0.008);
        tracker.observe(Some(Pos2::new(380.0, 200.0)), 0.008);

        let sweep = tracker.take_tick(FIXED_DT).expect("sweep present");
        assert!(
            sweep.vel.x < -300.0,
            "right-to-left swipe velocity should be strongly negative: {:?}",
            sweep.vel
        );
        // Particle sitting at the midpoint of the fast swipe must be hit by the segment distance.
        let mid_dist = offset_from_segment(Pos2::new(440.0, 205.0), sweep.from, sweep.to).length();
        assert!(
            mid_dist <= 10.0,
            "fast swipe should not skip midpoint particles: {mid_dist}"
        );
    }
}
