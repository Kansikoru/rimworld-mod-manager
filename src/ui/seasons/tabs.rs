//! Seasonal accumulation on unopened side-bar tabs (`nav_item`).
//!
//! Snow gathers as an uneven cap along the top edge, on a faint plate (never covering the tab's
//! letters), leaves settle near the outer corners,
//! grass sways gently along the bottom corners, and a butterfly perches on the right edge.
//! Hovering sheds light crumbs / rustles what gathered; clicking shakes it all off with physics.

use std::f32::consts::TAU;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use super::noise::{fbm1, rnd, Rng, WindSample};
use super::pawn::draw_butterfly;
use super::snow::{paint_cap, Lump};
use super::sprites::{atlas, Sprite, SpriteBatch};
use super::{palette, step_dt, Season, FIXED_DT};
use crate::ui::theme::{mix, THEME};

/// Seconds before anything starts to gather on an unopened tab, and until it is full.
pub(super) const GATHER_DELAY: f64 = 8.0;
pub(super) const GATHER_TIME: f64 = 150.0;

/// How much has gathered on a tab left alone for `idle` seconds (0..1).
pub(super) fn gathered(idle: f64) -> f32 {
    let x = ((idle - GATHER_DELAY) / GATHER_TIME) as f32;
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[derive(Clone, Copy, Debug)]
struct TabParticle {
    pos: Pos2,
    vel: Vec2,
    size: f32,
    angle: f32,
    spin: f32,
    tilt: f32,
    tilt_speed: f32,
    variant: u8,
    life: f32,
    max_life: f32,
    kind: TabParticleKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabParticleKind {
    SnowClod,
    SnowDust,
    Leaf,
    Petal,
    Butterfly,
    Firefly,
}

#[derive(Clone, Debug)]
struct TabState {
    since: f64,
    last_time: f64,
    accum: f32,
    /// Small temporary reduction from hovering/brushing snow off the tab (0..0.35).
    hover_brushed: f32,
    hover_shed_timer: f32,
    rng: Rng,
    particles: Vec<TabParticle>,
}

impl TabState {
    fn new(seed: u32, t: f64) -> Self {
        Self {
            since: 0.0,
            last_time: t,
            accum: 0.0,
            hover_brushed: 0.0,
            hover_shed_timer: 0.0,
            rng: Rng::new(seed ^ 0x7AB5_1337),
            particles: Vec::new(),
        }
    }

    fn spawn_click_shake(&mut self, rect: Rect, season: Season, seed: u32, amount: f32) {
        if amount < 0.03 {
            return;
        }
        match season {
            Season::NewYear | Season::Winter => {
                // The snow itself falls to the bottom of the window (`shaken_snow`); here is only
                // the powder it leaves in the air.
                let n = (3 + (amount * 5.0) as usize).min(8);
                for k in 0..n {
                    let x = rect.left() + 6.0 + self.rng.f32() * (rect.width() - 12.0).max(4.0);
                    let max_life = self.rng.range(0.65, 1.25);
                    self.particles.push(TabParticle {
                        pos: Pos2::new(x, rect.top() + self.rng.range(1.0, 6.0)),
                        vel: Vec2::new(self.rng.range(-26.0, 26.0), self.rng.range(-28.0, 12.0)),
                        size: self.rng.range(9.0, 15.0),
                        angle: self.rng.range(0.0, TAU),
                        spin: self.rng.range(-7.0, 7.0),
                        tilt: 0.0,
                        tilt_speed: 0.0,
                        variant: k as u8,
                        life: max_life,
                        max_life,
                        kind: TabParticleKind::SnowDust,
                    });
                }
            }
            Season::Autumn => {
                let n = (amount * 6.0).ceil() as usize;
                for k in 0..n.max(2) {
                    let pos = tab_leaf_pos(rect, seed, k as u32);
                    let max_life = self.rng.range(0.85, 1.4);
                    self.particles.push(TabParticle {
                        pos,
                        vel: Vec2::new(self.rng.range(45.0, 115.0), self.rng.range(-55.0, -10.0)),
                        size: self.rng.range(9.5, 13.5),
                        angle: self.rng.range(0.0, TAU),
                        spin: self.rng.range(-8.0, 8.0),
                        tilt: self.rng.range(0.0, TAU),
                        tilt_speed: self.rng.range(4.0, 8.5),
                        variant: seed.wrapping_add(k as u32) as u8,
                        life: max_life,
                        max_life,
                        kind: TabParticleKind::Leaf,
                    });
                }
            }
            Season::Spring => {
                let n = 4 + (amount * 7.0) as usize;
                for k in 0..n {
                    let x = rect.left() + 8.0 + self.rng.f32() * (rect.width() - 16.0).max(4.0);
                    let max_life = self.rng.range(0.75, 1.3);
                    self.particles.push(TabParticle {
                        pos: Pos2::new(x, rect.bottom() - 3.0),
                        vel: Vec2::new(self.rng.range(18.0, 58.0), self.rng.range(-52.0, -18.0)),
                        size: self.rng.range(6.0, 9.0),
                        angle: self.rng.range(0.0, TAU),
                        spin: self.rng.range(-6.0, 6.0),
                        tilt: self.rng.range(0.0, TAU),
                        tilt_speed: self.rng.range(3.5, 7.0),
                        variant: k as u8,
                        life: max_life,
                        max_life,
                        kind: TabParticleKind::Petal,
                    });
                }
            }
            Season::Summer => {
                if amount > 0.25 {
                    let pos = tab_butterfly_pos(rect, seed);
                    if seed.is_multiple_of(2) {
                        self.particles.push(TabParticle {
                            pos,
                            vel: Vec2::new(56.0, -48.0),
                            size: 7.0,
                            angle: 0.0,
                            spin: 0.0,
                            tilt: 0.0,
                            tilt_speed: 14.0,
                            variant: ((seed / 2) % 2) as u8,
                            life: 1.45,
                            max_life: 1.45,
                            kind: TabParticleKind::Butterfly,
                        });
                    } else {
                        for k in 0..3 {
                            self.particles.push(TabParticle {
                                pos: pos + Vec2::new(self.rng.range(-6.0, 6.0), self.rng.range(-3.0, 3.0)),
                                vel: Vec2::new(self.rng.range(16.0, 52.0), self.rng.range(-48.0, -14.0)),
                                size: self.rng.range(3.6, 5.2),
                                angle: 0.0,
                                spin: 0.0,
                                tilt: k as f32 * 1.9,
                                tilt_speed: 5.5,
                                variant: k as u8,
                                life: 1.2,
                                max_life: 1.2,
                                kind: TabParticleKind::Firefly,
                            });
                        }
                    }
                }
            }
        }
    }

    fn spawn_hover_shed(&mut self, rect: Rect, season: Season, seed: u32, pointer: Option<Pos2>) {
        if self.particles.len() >= 18 {
            return;
        }
        match season {
            Season::NewYear | Season::Winter => {
                let x = pointer
                    .map(|pt| (pt.x + self.rng.range(-18.0, 18.0)).clamp(rect.left() + 5.0, rect.right() - 5.0))
                    .unwrap_or_else(|| rect.left() + self.rng.range(6.0, (rect.width() - 6.0).max(7.0)));
                let max_life = self.rng.range(0.55, 0.95);
                self.particles.push(TabParticle {
                    pos: Pos2::new(x, rect.top() + self.rng.range(2.0, 6.0)),
                    vel: Vec2::new(self.rng.range(-12.0, 12.0), self.rng.range(4.0, 18.0)),
                    size: self.rng.range(2.8, 4.8),
                    angle: self.rng.range(0.0, TAU),
                    spin: self.rng.range(-4.0, 4.0),
                    tilt: 0.0,
                    tilt_speed: 0.0,
                    variant: 0,
                    life: max_life,
                    max_life,
                    kind: TabParticleKind::SnowClod,
                });
            }
            Season::Autumn => {
                let pos = tab_leaf_pos(rect, seed, self.rng.next_u32() % 5);
                let max_life = self.rng.range(0.65, 1.05);
                self.particles.push(TabParticle {
                    pos,
                    vel: Vec2::new(self.rng.range(18.0, 44.0), self.rng.range(-18.0, 8.0)),
                    size: self.rng.range(7.0, 9.5),
                    angle: self.rng.range(0.0, TAU),
                    spin: self.rng.range(-6.0, 6.0),
                    tilt: self.rng.range(0.0, TAU),
                    tilt_speed: self.rng.range(3.5, 6.0),
                    variant: (self.rng.next_u32() % 12) as u8,
                    life: max_life,
                    max_life,
                    kind: TabParticleKind::Leaf,
                });
            }
            Season::Spring => {
                let x = rect.left() + self.rng.range(8.0, (rect.width() - 8.0).max(9.0));
                let max_life = self.rng.range(0.65, 1.05);
                self.particles.push(TabParticle {
                    pos: Pos2::new(x, rect.bottom() - 4.0),
                    vel: Vec2::new(self.rng.range(14.0, 36.0), self.rng.range(-32.0, -10.0)),
                    size: self.rng.range(5.5, 8.0),
                    angle: self.rng.range(0.0, TAU),
                    spin: self.rng.range(-4.0, 4.0),
                    tilt: self.rng.range(0.0, TAU),
                    tilt_speed: self.rng.range(3.0, 5.5),
                    variant: (self.rng.next_u32() % 6) as u8,
                    life: max_life,
                    max_life,
                    kind: TabParticleKind::Petal,
                });
            }
            Season::Summer => {}
        }
    }

    fn step_particles(&mut self, wind: WindSample, dt: f32) {
        self.particles.retain_mut(|pt| {
            pt.life -= dt;
            if pt.life <= 0.0 {
                return false;
            }
            match pt.kind {
                TabParticleKind::SnowClod => {
                    pt.vel.x += (wind.base_x * 0.45 - pt.vel.x) * (1.2 * dt).min(1.0);
                    pt.vel.y += 175.0 * dt;
                }
                TabParticleKind::SnowDust => {
                    pt.vel.x += (wind.base_x * 0.65 - pt.vel.x) * (2.5 * dt).min(1.0);
                    pt.vel.y += (16.0 - pt.vel.y) * (2.2 * dt).min(1.0);
                    pt.size += 8.0 * dt;
                }
                TabParticleKind::Leaf => {
                    pt.vel.x += (wind.base_x * 0.75 - pt.vel.x) * (1.6 * dt).min(1.0);
                    pt.vel.y += 95.0 * dt;
                }
                TabParticleKind::Petal => {
                    pt.vel.x += (wind.base_x * 0.65 + 14.0 - pt.vel.x) * (2.0 * dt).min(1.0);
                    pt.vel.y += (8.0 - pt.vel.y) * (1.4 * dt).min(1.0);
                }
                TabParticleKind::Butterfly => {
                    let s = pt.max_life - pt.life;
                    pt.vel.y = -48.0 + (s * 12.0).sin() * 24.0;
                }
                TabParticleKind::Firefly => {
                    pt.vel.x += (wind.base_x * 0.4 + (pt.tilt * 1.3).sin() * 14.0 - pt.vel.x) * (1.8 * dt).min(1.0);
                    pt.vel.y += (-18.0 + (pt.tilt * 1.7).cos() * 12.0 - pt.vel.y) * (1.8 * dt).min(1.0);
                }
            }
            pt.pos += pt.vel * dt;
            pt.angle = (pt.angle + pt.spin * dt).rem_euclid(TAU);
            pt.tilt = (pt.tilt + pt.tilt_speed * dt).rem_euclid(TAU);
            true
        });
    }
}

/// The snow lying on a tab, as the lumps it falls down in: as much of it as there was.
fn shaken_snow(rect: Rect, seed: u32, depth: f32, rng: &mut Rng) -> Vec<Lump> {
    let pieces = (rect.width() / 12.0).ceil().clamp(3.0, 24.0);
    let wide = rect.width() / pieces;
    let mut out = Vec::new();
    for k in 0..pieces as u32 {
        let x = rect.left() + (k as f32 + 0.5) * wide;
        let height = tab_snow_height(rect, seed, depth, x);
        if height > 0.6 {
            out.push(Lump {
                pos: Pos2::new(x + rng.range(-2.0, 2.0), tab_top(rect, x) - height * 0.3),
                vel: Vec2::new(rng.range(-16.0, 16.0), rng.range(-34.0, 40.0)),
                area: height * wide,
                rot: rng.range(0.0, TAU),
                rot_vel: rng.range(-5.0, 5.0),
            });
        }
    }
    out
}

/// The lumps shaken off the tabs in this frame, on their way to `backdrop`, which is drawn
/// after the tabs and lets them fall onto the drift at the bottom.
fn falling_id() -> egui::Id {
    egui::Id::unique("seasons_shaken_snow")
}

pub(super) fn take_shaken_snow(ctx: &egui::Context) -> Vec<Lump> {
    ctx.data_mut(|d| d.remove_temp::<Vec<Lump>>(falling_id()))
        .unwrap_or_default()
}

/// Paints seasonal effects over a side-bar navigation item (`nav_item`).
pub(super) fn paint_nav_item(ui: &Ui, rect: Rect, id: egui::Id, clicked: bool, selected: bool, season: Season) {
    let ctx = ui.ctx();
    let (t, pointer) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
    let hovered = pointer.is_some_and(|pos| rect.contains(pos));
    let seed = (id.value() ^ (id.value() >> 32)) as u32;
    let key = id.with("season_tab_v2");

    let state_arc: Arc<Mutex<TabState>> = ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(key, || Arc::new(Mutex::new(TabState::new(seed, t))))
            .clone()
    });

    let tex = atlas(ctx);
    let p = ui.painter();
    let mut sprites = SpriteBatch::new(&tex);
    let wind = WindSample::at(t);

    if let Ok(mut guard) = state_arc.lock() {
        let tab = &mut *guard;
        let raw_depth = gathered(t - tab.since);
        let eff_depth = (raw_depth - tab.hover_brushed).clamp(0.0, 1.0);

        if clicked {
            tab.spawn_click_shake(rect, season, seed, eff_depth);
            if matches!(season, Season::NewYear | Season::Winter) {
                let lumps = shaken_snow(rect, seed, eff_depth, &mut tab.rng);
                ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Lump>>(falling_id()).extend(lumps));
            }
            tab.hover_brushed = 0.0;
        }
        if clicked || selected {
            tab.since = t;
            tab.hover_brushed = 0.0;
        }

        let steps = step_dt(t, &mut tab.last_time, &mut tab.accum);
        for _ in 0..steps {
            if hovered && !selected && !clicked && eff_depth > 0.08 {
                tab.hover_shed_timer += FIXED_DT;
                if tab.hover_shed_timer >= 0.14 {
                    tab.hover_shed_timer = 0.0;
                    tab.spawn_hover_shed(rect, season, seed, pointer);
                    tab.hover_brushed = (tab.hover_brushed + 0.012).min(0.28);
                }
            } else {
                tab.hover_shed_timer = 0.0;
                tab.hover_brushed = (tab.hover_brushed - FIXED_DT * 0.04).max(0.0);
            }
            tab.step_particles(wind, FIXED_DT);
        }

        if !(clicked || selected) && eff_depth > 0.01 {
            match season {
                Season::NewYear | Season::Winter => {
                    paint_tab_snow_cap(p, &mut sprites, rect, seed, eff_depth, t);
                }
                Season::Autumn => {
                    paint_tab_leaves(&mut sprites, rect, seed, eff_depth, hovered, t);
                }
                Season::Spring => {
                    paint_tab_spring(p, &mut sprites, rect, seed, eff_depth, wind, hovered, t);
                }
                Season::Summer => {
                    if eff_depth > 0.25 {
                        let fade = ((eff_depth - 0.25) / 0.25).clamp(0.0, 1.0);
                        let tf = (t.rem_euclid(36_000.0)) as f32;
                        let at = tab_butterfly_pos(rect, seed);
                        // Vary idle summer tabs so they don't look like cloned identical butterflies:
                        // half host a perched butterfly, half host a quiet drifting firefly.
                        if seed.is_multiple_of(2) {
                            let speed = if hovered { 2.6 } else { 0.65 };
                            let raw_flap = ((tf * speed + rnd(seed, 4) * 6.0).sin() * 0.5 + 0.5).powf(0.8);
                            let flap = 0.38 + 0.62 * raw_flap;
                            let (pri, acc) = if (seed / 2).is_multiple_of(2) {
                                (THEME.accent_amber, THEME.accent_rose)
                            } else {
                                (THEME.accent_info, THEME.accent_cyan)
                            };
                            draw_butterfly(p, &mut sprites, at, 5.8, -0.35, flap, pri, acc, 0.90 * fade);
                        } else {
                            let phase = rnd(seed, 7) * TAU;
                            let drift = Vec2::new((tf * 0.9 + phase).sin() * 4.5, (tf * 1.3 + phase).cos() * 2.2);
                            let pos = at + drift;
                            let blink = ((tf * 1.4 + phase).sin() * 0.5 + 0.5).powi(2);
                            let col = palette::firefly_color();
                            let core = mix(col, THEME.text_primary, 0.45 * blink);
                            sprites.quad(
                                pos,
                                13.0 + 5.0 * blink,
                                13.0 + 5.0 * blink,
                                0.0,
                                Sprite::SoftGlow,
                                col.gamma_multiply((0.14 + 0.28 * blink) * fade),
                            );
                            sprites.quad(
                                pos,
                                4.4 + 1.4 * blink,
                                4.4 + 1.4 * blink,
                                0.0,
                                Sprite::FireflyCore,
                                core.gamma_multiply((0.45 + 0.50 * blink) * fade),
                            );
                        }
                    }
                }
            }
        }

        // Paint active shedding / click shake-off particles.
        paint_tab_particles(p, &mut sprites, &tab.particles);
    }

    if !sprites.is_empty() {
        p.add(sprites.into_shape());
    }
}

/// The tab's rounded corner.
const TAB_CORNER: f32 = 8.0;

/// The y of a tab's top edge at `x`, with its rounded corners.
fn tab_top(rect: Rect, x: f32) -> f32 {
    let into = (x - rect.left()).min(rect.right() - x).clamp(0.0, TAB_CORNER);
    let d = TAB_CORNER - into;
    rect.top() + TAB_CORNER - (TAB_CORNER * TAB_CORNER - d * d).max(0.0).sqrt()
}

/// How much snow lies on a tab's top edge at `x`: first in patches, then nearly all along it,
/// uneven and different on each tab. Never so much that it reaches the name of this tab or of
/// the one above.
fn tab_snow_height(rect: Rect, seed: u32, depth: f32, x: f32) -> f32 {
    let off = rnd(seed, 11) * 190.0;
    let dx = x - rect.left();
    let wide = fbm1(dx * 0.030 + off, 431) * 0.5 + 0.5;
    let fine = fbm1(dx * 0.11 + off, 433) * 0.5 + 0.5;
    let lumps = wide * 0.72 + fine * 0.28;
    // What is bare: most of the edge at first, only the hollows in the end.
    let bare = 0.68 - 0.42 * depth;
    let lies = ((lumps - bare) / 0.30).clamp(0.0, 1.0);
    let ends = ((x - rect.left()).min(rect.right() - x) / 12.0).clamp(0.0, 1.0);
    TAB_SNOW_MAX * depth.sqrt() * lies.sqrt() * (0.45 + 0.55 * lumps) * ends.sqrt()
}

/// The thickest snow on a tab, in points.
const TAB_SNOW_MAX: f32 = 9.5;

/// A faint plate under the name of a tab with snow on it. A tab that isn't chosen has no
/// background, and snow on an edge nobody sees looked like dashes hanging in the air.
pub(super) fn paint_under_nav_item(ui: &Ui, rect: Rect, id: egui::Id, selected: bool, season: Season) {
    if selected || !matches!(season, Season::NewYear | Season::Winter) {
        return;
    }
    let state: Option<Arc<Mutex<TabState>>> = ui.ctx().data(|d| d.get_temp(id.with("season_tab_v2")));
    let Some(since) = state.and_then(|s| s.lock().ok().map(|s| s.since)) else {
        return;
    };
    let depth = gathered(ui.input(|i| i.time) - since);
    if depth > 0.01 {
        let plate = mix(THEME.bg_surface, palette::snow_colors().crest_lo, 0.07);
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(TAB_CORNER as u8),
            plate.gamma_multiply((depth * 2.0).min(1.0)),
        );
    }
}

/// The snow on a tab's top edge, with a glint on it now and then.
fn paint_tab_snow_cap(p: &Painter, sprites: &mut SpriteBatch, rect: Rect, seed: u32, depth: f32, t: f64) {
    if rect.width() < 14.0 {
        return;
    }
    let height = |x: f32| tab_snow_height(rect, seed, depth, x);
    paint_cap(p, rect.left(), rect.right(), |x| tab_top(rect, x), height);

    let tf = (t.rem_euclid(36_000.0)) as f32;
    let glint = ((tf * 0.55 + rnd(seed, 11) * 19.0).sin() * 0.5 + 0.5).powi(8);
    let x = rect.left() + rect.width() * (0.15 + 0.7 * rnd(seed, 37));
    let h = height(x);
    if glint > 0.14 && h > 3.0 {
        sprites.quad(
            Pos2::new(x, tab_top(rect, x) - h * 0.5),
            6.5 * glint,
            6.5 * glint,
            0.0,
            Sprite::Sparkle,
            palette::snow_colors().crest_hi.gamma_multiply(0.80 * glint),
        );
    }
}

/// Resting leaf positions kept near the outer right and top/bottom corners (clear of text).
fn tab_leaf_pos(rect: Rect, seed: u32, k: u32) -> Pos2 {
    let w = rect.width();
    if w < 54.0 {
        // Compact icon-only tab: hug top-right and bottom-right corners.
        let x = rect.right() - 5.0 - rnd(seed, k + 10) * 14.0;
        let y = if k.is_multiple_of(2) {
            rect.top() + 4.0 + rnd(seed, k + 20) * 3.0
        } else {
            rect.bottom() - 4.0 - rnd(seed, k + 20) * 3.0
        };
        return Pos2::new(x, y);
    }
    // Wide tab: tuck leaves into the extreme top/bottom corners so neither the center label nor
    // right-hand count badges (like `142` or `3`) are ever obscured.
    let slot = k % 5;
    match slot {
        0 => Pos2::new(
            rect.left() + 8.0 + rnd(seed, k + 13) * 14.0,
            rect.top() + 3.2 + rnd(seed, k + 53) * 2.0,
        ),
        1 => Pos2::new(
            rect.right() - 8.0 - rnd(seed, k + 3) * 14.0,
            rect.bottom() - 3.2 - rnd(seed, k + 41) * 2.2,
        ),
        2 => Pos2::new(
            rect.right() - 8.0 - rnd(seed, k + 7) * 14.0,
            rect.top() + 3.2 + rnd(seed, k + 47) * 2.0,
        ),
        3 => Pos2::new(
            rect.left() + 14.0 + rnd(seed, k + 19) * 20.0,
            rect.bottom() - 3.2 - rnd(seed, k + 59) * 2.2,
        ),
        _ => Pos2::new(
            rect.right() - 48.0 - rnd(seed, k + 23) * 14.0,
            rect.bottom() - 3.0 - rnd(seed, k + 61) * 2.0,
        ),
    }
}

/// Where a butterfly sits (or a firefly hovers): on the tab's top edge, in the gap between the
/// names of this tab and the one above. Lower down it covered letters of the longer names.
fn tab_butterfly_pos(rect: Rect, seed: u32) -> Pos2 {
    let w = rect.width();
    let x = if w < 54.0 {
        rect.right() - 9.0
    } else if w >= 120.0 {
        rect.right() - 46.0 - rnd(seed, 3) * 18.0
    } else {
        rect.right() - 16.0 - rnd(seed, 3) * 12.0
    };
    Pos2::new(x, rect.top() - 1.0)
}

fn paint_tab_leaves(sprites: &mut SpriteBatch, rect: Rect, seed: u32, depth: f32, hovered: bool, t: f64) {
    let tf = (t.rem_euclid(36_000.0)) as f32;
    let n = (depth * 5.0).ceil().clamp(1.0, 5.0) as u32;
    for k in 0..n {
        let fade = (depth * 5.0 - k as f32).clamp(0.0, 1.0);
        let pos = tab_leaf_pos(rect, seed, k);
        let rustle = if hovered {
            (tf * 9.0 + k as f32 * 2.1).sin() * 0.22
        } else {
            0.0
        };
        let angle = rnd(seed, k + 90) * TAU + rustle;
        let sz = 8.0 + 2.6 * rnd(seed, k + 71);
        // Subtle drop shadow under each resting leaf.
        sprites.quad(
            pos + Vec2::new(0.8, 1.2),
            sz * 1.1,
            sz * 0.7,
            angle,
            Sprite::SoftShadow,
            THEME.bg_dark.gamma_multiply(0.35 * fade),
        );
        let (front, back) = palette::leaf_pair(seed.wrapping_add(k));
        let sp = match (seed + k) % 3 {
            0 => Sprite::LeafMaple,
            1 => Sprite::LeafBirch,
            _ => Sprite::LeafOak,
        };
        sprites.quad_gradient(
            pos,
            sz,
            sz * 0.85,
            angle,
            sp,
            front.gamma_multiply(0.90 * fade),
            back.gamma_multiply(0.90 * fade),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_tab_spring(
    p: &Painter,
    sprites: &mut SpriteBatch,
    rect: Rect,
    seed: u32,
    depth: f32,
    wind: WindSample,
    hovered: bool,
    t: f64,
) {
    let tf = (t.rem_euclid(36_000.0)) as f32;
    let base_col = mix(THEME.accent_emerald, THEME.bg_surface, 0.36);
    let tip_col = mix(THEME.accent_emerald, THEME.accent_amber, 0.18);
    let w = rect.width();
    if w < 14.0 || depth < 0.08 {
        return;
    }
    let depth = ((depth - 0.08) / 0.92).clamp(0.0, 1.0);

    // Sparse, gracefully arched botanical corner sprigs (avoids dense spiky "eyelash" grass).
    let sprig_anchors: Vec<(f32, f32)> = if w < 54.0 {
        vec![(rect.left() + w * 0.25, -1.0), (rect.right() - w * 0.24, 1.0)]
    } else {
        vec![
            (rect.left() + 12.0 + rnd(seed, 2) * 10.0, -1.0),
            (rect.right() - 14.0 - rnd(seed, 3) * 12.0, 1.0),
        ]
    };

    for (ti, &(cx, side_dir)) in sprig_anchors.iter().enumerate() {
        let stems = if ti == 1 && w >= 54.0 { 3u32 } else { 2u32 };
        for b in 0..stems {
            let spread = (b as f32 - (stems as f32 - 1.0) * 0.5) * 4.5;
            let x = (cx + spread).clamp(rect.left() + 5.0, rect.right() - 5.0);
            let k = (ti as u32) * 6 + b;
            let h = (4.6 + 4.4 * rnd(seed, k)) * depth;
            let arch = side_dir * (1.6 + 1.8 * (b as f32 / stems.max(1) as f32)) + spread * 0.22;
            let hover_sway = if hovered {
                (tf * 7.5 + x * 0.14).sin() * 2.0
            } else {
                0.0
            };
            let lean =
                fbm1(x * 0.04 - tf * 0.55, 547) * (1.8 + 2.6 * wind.gust) + wind.base_x * 0.04 + arch + hover_sway;
            let p0 = Pos2::new(x, rect.bottom() - 0.5);
            let p1 = Pos2::new(x + lean * 0.30, rect.bottom() - h * 0.42);
            let p2 = Pos2::new(x + lean * 0.68, rect.bottom() - h * 0.78);
            let p3 = Pos2::new(x + lean, rect.bottom() - h);
            p.add(Shape::line(vec![p0, p1, p2], Stroke::new(1.25, base_col)));
            p.add(Shape::line(vec![p2, p3], Stroke::new(0.9, tip_col)));

            // Delicate blossom bud perched on the tallest outer sprig.
            if depth > 0.38 && ti == 1 && b == stems - 1 {
                let (hi, lo) = palette::petal_pair(seed.wrapping_add(k));
                let b_sz = 5.4 * depth;
                sprites.quad_gradient(
                    p3 + Vec2::new(0.0, -0.8),
                    b_sz,
                    b_sz * 0.82,
                    0.35 * side_dir,
                    Sprite::Petal,
                    hi,
                    lo,
                );
            }
        }
    }
}

fn paint_tab_particles(p: &Painter, sprites: &mut SpriteBatch, particles: &[TabParticle]) {
    let pal = palette::snow_colors();
    for pt in particles {
        let frac = (pt.life / pt.max_life).clamp(0.0, 1.0);
        match pt.kind {
            TabParticleKind::SnowClod => {
                let a = (frac * 1.4).min(1.0) * 0.90;
                sprites.quad_gradient(
                    pt.pos,
                    pt.size,
                    pt.size * 0.9,
                    pt.angle,
                    Sprite::SnowClump,
                    pal.crest_hi.gamma_multiply(a),
                    pal.body_mid.gamma_multiply(a),
                );
            }
            TabParticleKind::SnowDust => {
                let a = (frac * (1.0 - frac) * 3.0).min(1.0) * 0.30;
                sprites.quad(
                    pt.pos,
                    pt.size,
                    pt.size,
                    pt.angle,
                    Sprite::SmokePuff,
                    pal.crest_hi.gamma_multiply(a),
                );
            }
            TabParticleKind::Leaf => {
                let a = (frac * 1.3).min(1.0) * 0.88;
                let flip = pt.tilt.cos();
                let squash = 0.25 + 0.75 * flip.abs();
                let (front, back) = palette::leaf_pair(pt.variant as u32);
                let (top, bot) = if flip >= 0.0 { (front, back) } else { (back, front) };
                let sp = match pt.variant % 3 {
                    0 => Sprite::LeafMaple,
                    1 => Sprite::LeafBirch,
                    _ => Sprite::LeafOak,
                };
                sprites.quad_gradient(
                    pt.pos,
                    pt.size,
                    pt.size * squash,
                    pt.angle,
                    sp,
                    top.gamma_multiply(a),
                    bot.gamma_multiply(a),
                );
            }
            TabParticleKind::Petal => {
                let a = (frac * 1.2).min(1.0) * 0.85;
                let squash = 0.3 + 0.7 * pt.tilt.cos().abs();
                let (hi, lo) = palette::petal_pair(pt.variant as u32);
                sprites.quad_gradient(
                    pt.pos,
                    pt.size,
                    pt.size * 0.68 * squash,
                    pt.angle,
                    Sprite::Petal,
                    hi.gamma_multiply(a),
                    lo.gamma_multiply(a),
                );
            }
            TabParticleKind::Butterfly => {
                let flap = pt.tilt.sin() * 0.5 + 0.5;
                let (pri, acc) = if pt.variant == 0 {
                    (THEME.accent_amber, THEME.accent_rose)
                } else {
                    (THEME.accent_info, THEME.accent_cyan)
                };
                draw_butterfly(
                    p,
                    sprites,
                    pt.pos,
                    pt.size,
                    pt.vel.y.atan2(pt.vel.x),
                    flap,
                    pri,
                    acc,
                    (frac * 1.4).min(1.0) * 0.92,
                );
            }
            TabParticleKind::Firefly => {
                let a = (frac * 1.3).min(1.0);
                let col = palette::firefly_color();
                sprites.quad(
                    pt.pos,
                    pt.size * 3.0,
                    pt.size * 3.0,
                    0.0,
                    Sprite::SoftGlow,
                    col.gamma_multiply(0.35 * a),
                );
                sprites.quad(
                    pt.pos,
                    pt.size,
                    pt.size,
                    0.0,
                    Sprite::FireflyCore,
                    mix(col, THEME.text_primary, 0.45).gamma_multiply(0.92 * a),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names are 14 pt, centered in a row of 36: nothing of theirs is higher than 10 points
    /// below the tab's top or lower than 10 above its bottom.
    const CLEAR: f32 = 10.0;

    #[test]
    fn nothing_on_a_tab_covers_its_name_or_the_one_above() {
        let rect = Rect::from_min_size(Pos2::new(12.0, 300.0), Vec2::new(202.0, 36.0));
        for seed in 0..200 {
            for step in 0..=202 {
                let x = rect.left() + step as f32;
                let h = tab_snow_height(rect, seed, 1.0, x);
                assert!((0.0..=TAB_SNOW_MAX).contains(&h), "{h}");
                // `paint_cap`: 72% above the edge, 28% below it.
                assert!(
                    tab_top(rect, x) + h * 0.28 + 1.3 < rect.top() + CLEAR + 2.0,
                    "into the name"
                );
                assert!(h * 0.72 + 0.9 < CLEAR, "into the name above");
            }
            let at = tab_butterfly_pos(rect, seed);
            // Its wings reach 1.2 of its size (5.8) to each side.
            assert!(at.y + 7.0 < rect.top() + CLEAR && at.y - 7.0 > rect.top() - CLEAR);
        }
    }

    /// What lay on the tab is what falls down.
    #[test]
    fn a_click_shakes_off_all_the_snow_there_was() {
        let mut rng = Rng::new(7);
        for rect in [
            Rect::from_min_size(Pos2::new(12.0, 300.0), Vec2::new(202.0, 36.0)),
            Rect::from_min_size(Pos2::new(12.0, 300.0), Vec2::new(40.0, 36.0)),
        ] {
            for seed in 0..40 {
                let lumps = shaken_snow(rect, seed, 1.0, &mut rng);
                let fell: f32 = lumps.iter().map(|l| l.area).sum();
                let lay: f32 = (0..rect.width() as u32)
                    .map(|x| tab_snow_height(rect, seed, 1.0, rect.left() + x as f32 + 0.5))
                    .sum();
                assert!((fell - lay).abs() < lay * 0.25 + 12.0, "{lay} on the tab, {fell} fell");
            }
            assert!(shaken_snow(rect, 1, 0.0, &mut rng).is_empty());
        }
    }

    #[test]
    fn snow_on_a_tab_grows_from_patches() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(202.0, 36.0));
        let covered = |depth: f32| {
            let lies = |seed: u32| (0..202).filter(move |x| tab_snow_height(rect, seed, depth, *x as f32) > 1.0);
            (0..50).map(|seed| lies(seed).count()).sum::<usize>() as f32 / (50.0 * 202.0)
        };
        let (none, some, full) = (covered(0.0), covered(0.3), covered(1.0));
        assert_eq!(none, 0.0);
        assert!(some > 0.05 && some < 0.6, "{some}");
        assert!(full > some + 0.2, "{some} -> {full}");
    }
}
