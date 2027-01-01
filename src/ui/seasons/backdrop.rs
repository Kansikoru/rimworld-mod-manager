//! Full-window seasonal backdrop (`paint_backdrop`):
//! - Multi-layer snowfall, fluttering petals, curl-noise fireflies, 3D-tumbling autumn leaves.
//! - Hover-only momentum cursor sweeping (no click needed): moving the cursor sends airborne
//!   particles AND resting floor snow/leaves/petals flying along the cursor's direction with
//!   real inertia so you can sweep them aside or gather them into a heap.
//! - Bottom-of-window floor accumulation: snowdrifts (anti-aliased), resting autumn leaves, and
//!   spring petals gradually gather along the very bottom edge, while a compact utility snowplow
//!   / street-sweeper rover with spinning wheels, headlight beam, and pulsing amber roof beacon
//!   periodically drives along the bottom to clear it away.

use std::f32::consts::TAU;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Pos2, Rect, Ui, Vec2};

use super::noise::{curl2, offset_from_segment, CursorSweep, CursorTracker, Rng, WindSample};
use super::pawn::{draw_garland, draw_sweeper, SweeperKind};
use super::snow::{Lump, SnowClod, SnowDrift};
use super::sprites::{atlas, Sprite, SpriteBatch};
use super::{palette, step_dt, Season, FIXED_DT};
use crate::ui::theme::{mix, THEME};

/// Maximum height of the unobtrusive bottom-edge floor snowdrift across the main window.
/// Kept under the 28px `bottom_status_bar` text baseline so status text stays 100% crisp.
const FLOOR_MAX_SNOW: f32 = 8.5;

/// How high snow shaken off the tabs may pile up there. It stays until the cursor sweeps it
/// aside or the plow has driven by often enough.
const HEAP_MAX: f32 = 20.0;

/// A heap this high calls the plow.
const HEAP_CALLS_PLOW: f32 = 13.0;

/// What the plow takes off a heap in one go: a high one needs it to come back.
const PLOW_BITE: f32 = 8.0;

#[derive(Clone, Copy, Debug)]
struct BackdropParticle {
    pos: Pos2,
    vel: Vec2,
    /// Depth layer: 0 = far, 1 = mid, 2 = near.
    layer: u8,
    variant: u8,
    size: f32,
    angle: f32,
    spin: f32,
    tilt: f32,
    tilt_speed: f32,
    phase: f32,
}

/// Resting or cursor-swept autumn leaf / spring petal gathered along the bottom of the window.
#[derive(Clone, Copy, Debug)]
struct FloorItem {
    pos: Pos2,
    vel: Vec2,
    size: f32,
    angle: f32,
    spin: f32,
    tilt: f32,
    tilt_speed: f32,
    variant: u8,
    resting: bool,
    depth: f32,
}

/// Periodic compact snowplow / sweeper rover driving along the very bottom of the window.
#[derive(Clone, Debug)]
struct SweeperState {
    /// Active horizontal position in window coordinates (`None` while parked off-screen).
    x: Option<f32>,
    /// Travel direction: `+1.0` left-to-right, `-1.0` right-to-left.
    facing: f32,
    wheel_angle: f32,
    cooldown: f32,
    /// How high the snow stays behind the plow in this pass, for each column of the drift.
    leaves: Vec<f32>,
}

impl Default for SweeperState {
    fn default() -> Self {
        Self {
            x: None,
            facing: 1.0,
            wheel_angle: 0.0,
            cooldown: 14.0,
            leaves: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct BackdropState {
    season: Season,
    last_time: f64,
    last_frame_time: f64,
    accum: f32,
    last_rect: Rect,
    /// The window the floor clutter was last placed for (`follow_floor`).
    floor_rect: Rect,
    cursor: CursorTracker,
    rng: Rng,
    particles: Vec<BackdropParticle>,
    /// Anti-aliased bottom-edge snowdrift across the full window (Winter & New Year).
    floor_snow: SnowDrift,
    /// The text at the bottom of the window the snow must not cover.
    readable: Option<Rect>,
    /// Snow shaken off the tabs, on its way down.
    lumps: Vec<Lump>,
    /// Flying snow clods & powder puffs kicked up by cursor sweeps or the snowplow.
    floor_clods: Vec<SnowClod>,
    /// Resting & cursor-swept leaves (Autumn) or petals (Spring) gathered along the bottom edge.
    floor_items: Vec<FloorItem>,
    /// Periodic sweeper/snowplow vehicle that clears the bottom edge.
    sweeper: SweeperState,
}

impl BackdropState {
    fn new(season: Season, rect: Rect, t: f64) -> Self {
        let mut rng = Rng::new(0x5EA5_0001 ^ (season as u32).wrapping_mul(0x9E37_79B9));
        let mut floor_snow = SnowDrift::with_cell_width(rect.width(), 4.0, false);
        let mut floor_items = Vec::with_capacity(130);

        // Seed a light starter dusting along the very bottom so the window bottom feels alive soon.
        match season {
            Season::NewYear | Season::Winter => {
                for _ in 0..18 {
                    let lx = rng.range(0.0, rect.width());
                    floor_snow.deposit(lx, rng.range(1.2, 2.8), 10.0);
                }
                floor_snow.relax(WindSample { base_x: 8.0, gust: 0.1 }, FIXED_DT);
            }
            Season::Autumn => {
                let init = (rect.width() / 28.0).clamp(18.0, 48.0) as usize;
                for k in 0..init {
                    floor_items.push(FloorItem {
                        pos: Pos2::new(
                            rect.left() + rng.range(10.0, (rect.width() - 10.0).max(12.0)),
                            rect.bottom() - rng.range(2.2, 6.5),
                        ),
                        vel: Vec2::ZERO,
                        size: rng.range(10.5, 16.0),
                        angle: rng.range(0.0, TAU),
                        spin: 0.0,
                        tilt: rng.range(-0.6, 0.6),
                        tilt_speed: 0.0,
                        variant: (rng.next_u32() % 12) as u8,
                        resting: true,
                        depth: (k as f32 / init.max(1) as f32).clamp(0.25, 1.0),
                    });
                }
            }
            Season::Spring => {
                let init = (rect.width() / 32.0).clamp(16.0, 42.0) as usize;
                for k in 0..init {
                    floor_items.push(FloorItem {
                        pos: Pos2::new(
                            rect.left() + rng.range(10.0, (rect.width() - 10.0).max(12.0)),
                            rect.bottom() - rng.range(2.0, 5.8),
                        ),
                        vel: Vec2::ZERO,
                        size: rng.range(6.8, 10.2),
                        angle: rng.range(0.0, TAU),
                        spin: 0.0,
                        tilt: rng.range(-0.5, 0.5),
                        tilt_speed: 0.0,
                        variant: (rng.next_u32() % 6) as u8,
                        resting: true,
                        depth: (k as f32 / init.max(1) as f32).clamp(0.30, 1.0),
                    });
                }
            }
            Season::Summer => {}
        }

        let mut s = Self {
            season,
            last_time: t,
            last_frame_time: t,
            accum: 0.0,
            last_rect: rect,
            floor_rect: rect,
            cursor: CursorTracker::default(),
            rng,
            particles: Vec::new(),
            floor_snow,
            readable: None,
            lumps: Vec::new(),
            floor_clods: Vec::with_capacity(48),
            floor_items,
            sweeper: SweeperState::default(),
        };
        s.repopulate(rect);
        s
    }

    fn desired_count(season: Season, rect: Rect) -> usize {
        let area = rect.area().max(1.0);
        match season {
            Season::NewYear | Season::Winter => (area / 14_500.0).clamp(38.0, 92.0) as usize,
            Season::Spring => (area / 28_000.0).clamp(18.0, 44.0) as usize,
            Season::Summer => (area / 52_000.0).clamp(12.0, 24.0) as usize,
            Season::Autumn => (area / 32_000.0).clamp(18.0, 40.0) as usize,
        }
    }

    fn repopulate(&mut self, rect: Rect) {
        let target = Self::desired_count(self.season, rect);
        self.particles.clear();
        self.particles.reserve(target);
        for i in 0..target {
            let mut p = self.spawn_particle(rect, i, target, false);
            p.pos = Pos2::new(
                rect.left() + self.rng.f32() * rect.width(),
                rect.top() + self.rng.f32() * rect.height(),
            );
            self.particles.push(p);
        }
    }

    fn spawn_particle(&mut self, rect: Rect, idx: usize, total: usize, from_edge: bool) -> BackdropParticle {
        let frac = idx as f32 / total.max(1) as f32;
        let layer = if frac < 0.45 {
            0
        } else if frac < 0.85 {
            1
        } else {
            2
        };
        let variant = (self.rng.next_u32() % 12) as u8;
        let (size, fall_speed) = match self.season {
            Season::NewYear | Season::Winter => match layer {
                0 => (self.rng.range(2.6, 4.4), self.rng.range(14.0, 23.0)),
                1 => (self.rng.range(4.8, 7.6), self.rng.range(26.0, 40.0)),
                _ => (self.rng.range(8.5, 13.5), self.rng.range(44.0, 64.0)),
            },
            Season::Spring => match layer {
                0 => (self.rng.range(5.5, 7.5), self.rng.range(11.0, 17.0)),
                1 => (self.rng.range(7.8, 10.5), self.rng.range(17.0, 26.0)),
                _ => (self.rng.range(11.0, 14.0), self.rng.range(24.0, 34.0)),
            },
            Season::Autumn => match layer {
                0 => (self.rng.range(8.5, 11.5), self.rng.range(16.0, 24.0)),
                1 => (self.rng.range(12.0, 16.0), self.rng.range(24.0, 36.0)),
                _ => (self.rng.range(16.5, 21.0), self.rng.range(32.0, 46.0)),
            },
            Season::Summer => (self.rng.range(4.0, 7.0), 0.0),
        };
        let pos = if from_edge {
            Pos2::new(rect.left() + self.rng.f32() * rect.width(), rect.top() - size)
        } else {
            Pos2::new(
                rect.left() + self.rng.f32() * rect.width(),
                rect.top() + self.rng.f32() * rect.height(),
            )
        };
        BackdropParticle {
            pos,
            vel: Vec2::new(self.rng.range(-6.0, 6.0), fall_speed),
            layer,
            variant,
            size,
            angle: self.rng.range(0.0, TAU),
            spin: self.rng.range(-1.8, 1.8),
            tilt: self.rng.range(0.0, TAU),
            tilt_speed: self.rng.range(1.2, 3.2),
            phase: self.rng.range(0.0, TAU),
        }
    }

    fn update(&mut self, rect: Rect, t: f64, pointer: Option<Pos2>) {
        // Observe cursor on every rendered frame (60–1000 Hz) so fast swipes are never missed
        // between 25 Hz fixed physics ticks.
        let raw_dt = (t - self.last_frame_time).clamp(0.0, 0.12) as f32;
        self.last_frame_time = t;
        self.cursor.observe(pointer, raw_dt);

        self.follow_floor(rect);
        self.floor_snow.resize(rect.width());
        if (rect.width() - self.last_rect.width()).abs() > 140.0
            || (rect.height() - self.last_rect.height()).abs() > 140.0
        {
            self.last_rect = rect;
            self.repopulate(rect);
        }

        let steps = step_dt(t, &mut self.last_time, &mut self.accum);
        for _ in 0..steps {
            let sweep = self.cursor.take_tick(FIXED_DT);
            self.tick(rect, t, sweep, FIXED_DT);
        }
    }

    /// What lies on the window's bottom edge goes along when the window is resized: the leaves
    /// and petals (resting or in the air), the snow clods and the sweeper keep their height above
    /// the edge and spread over the new width. Their positions are kept in window coordinates,
    /// so without this they stayed on the old floor line. The snowdrift needs nothing: its
    /// heights are counted from the edge already.
    fn follow_floor(&mut self, rect: Rect) {
        let old = self.floor_rect;
        // A minimized or not yet laid out window: keep the floor as it was until it is back.
        if old == rect || rect.width() < 40.0 || rect.height() < 40.0 || old.width() < 40.0 {
            return;
        }
        let scale = rect.width() / old.width();
        let dy = rect.bottom() - old.bottom();
        let place = |p: Pos2| Pos2::new(rect.left() + (p.x - old.left()) * scale, p.y + dy);
        for item in &mut self.floor_items {
            item.pos = place(item.pos);
        }
        for clod in &mut self.floor_clods {
            clod.pos = place(clod.pos);
        }
        for lump in &mut self.lumps {
            lump.pos = place(lump.pos);
        }
        if let Some(x) = &mut self.sweeper.x {
            *x = rect.left() + (*x - old.left()) * scale;
        }
        self.floor_rect = rect;
    }

    fn tick(&mut self, rect: Rect, t: f64, sweep: Option<CursorSweep>, dt: f32) {
        let wind = WindSample::at(t);
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let pad = 24.0;
        let min_x = rect.left() - pad;
        let max_x = rect.right() + pad;
        let min_y = rect.top() - pad;
        let max_y = rect.bottom() + 6.0;
        let w = (max_x - min_x).max(1.0);

        let mut snow_landings: Vec<(f32, f32)> = Vec::new();
        let mut item_landings: Vec<FloorItem> = Vec::new();

        for p in &mut self.particles {
            let depth_scale = match p.layer {
                0 => 0.45,
                1 => 0.85,
                _ => 1.30,
            };

            match self.season {
                Season::Summer => {
                    let flow = curl2(p.pos.x * 0.0035 + p.phase * 0.2, p.pos.y * 0.0035 - tf * 0.08, 701);
                    let target_v = flow * (24.0 + 10.0 * depth_scale);
                    p.vel += (target_v - p.vel) * (1.8 * dt).min(1.0);
                    let margin = 45.0;
                    if p.pos.x < rect.left() + margin {
                        p.vel.x += 18.0 * dt;
                    } else if p.pos.x > rect.right() - margin {
                        p.vel.x -= 18.0 * dt;
                    }
                    if p.pos.y < rect.top() + margin {
                        p.vel.y += 16.0 * dt;
                    } else if p.pos.y > rect.bottom() - margin {
                        p.vel.y -= 16.0 * dt;
                    }
                }
                Season::NewYear | Season::Winter => {
                    let local_w = wind.local(p.pos.x, p.pos.y, t);
                    let flutter = (tf * 1.4 + p.phase).sin() * 7.0 * depth_scale;
                    let target_vx = local_w.x * depth_scale + flutter;
                    let base_vy = match p.layer {
                        0 => 17.0,
                        1 => 31.0,
                        _ => 50.0,
                    };
                    let target_vy = (base_vy + local_w.y * 0.5 * depth_scale).max(8.0);
                    // Low air-drag damping lets cursor-swept particles coast smoothly by inertia!
                    p.vel.x += (target_vx - p.vel.x) * (1.55 * dt).min(1.0);
                    p.vel.y += (target_vy - p.vel.y) * (1.65 * dt).min(1.0);
                }
                Season::Spring => {
                    let local_w = wind.local(p.pos.x, p.pos.y, t);
                    let glide = p.tilt.sin() * 14.0 * depth_scale;
                    let target_vx = (local_w.x + 12.0) * depth_scale + glide;
                    let target_vy = (16.0 * depth_scale + p.tilt.cos().abs() * 10.0).max(7.0);
                    p.vel.x += (target_vx - p.vel.x) * (1.5 * dt).min(1.0);
                    p.vel.y += (target_vy - p.vel.y) * (1.5 * dt).min(1.0);
                }
                Season::Autumn => {
                    let local_w = wind.local(p.pos.x, p.pos.y, t);
                    let rock = p.tilt.sin() * 22.0 * depth_scale;
                    let target_vx = local_w.x * (0.9 * depth_scale) + rock;
                    let target_vy = (23.0 * depth_scale + p.tilt.cos().abs() * 14.0 - wind.gust * 8.0).max(9.0);
                    p.vel.x += (target_vx - p.vel.x) * (1.45 * dt).min(1.0);
                    p.vel.y += (target_vy - p.vel.y) * (1.5 * dt).min(1.0);
                }
            }

            // Hover-only momentum cursor sweep along the full `from..to` segment so even a fast
            // right-to-left swipe at 125–1000 Hz carries airborne particles along its path.
            if let Some(sw) = sweep {
                let delta = offset_from_segment(p.pos, sw.from, sw.to);
                let dist_sq = delta.length_sq();
                let radius = 96.0;
                if dist_sq > 0.25 && dist_sq < radius * radius {
                    let dist = dist_sq.sqrt();
                    let influence = (1.0 - dist / radius).powf(1.35) * (0.45 + 0.55 * depth_scale);
                    let outward = (delta / dist) * (72.0 * influence * dt);
                    let inertia_carry = sw.vel * (0.72 * influence * (dt * 12.0).min(1.0));
                    p.vel += outward + inertia_carry;
                    p.spin += sw.vel.x * 0.015 * influence * dt;
                    if sw.speed > 75.0 {
                        p.tilt_speed = (p.tilt_speed + sw.speed * 0.013 * influence * dt).min(10.0);
                    }
                }
            }

            p.pos += p.vel * dt;
            p.angle = (p.angle + p.spin * dt).rem_euclid(TAU);
            p.tilt = (p.tilt + p.tilt_speed * dt).rem_euclid(TAU);

            if self.season != Season::Summer {
                if p.pos.x < min_x {
                    p.pos.x += w;
                } else if p.pos.x > max_x {
                    p.pos.x -= w;
                }
                if p.pos.y > max_y {
                    // Deposit real snow / leaves / petals onto the bottom floor of the window!
                    let lx = (p.pos.x - rect.left()).clamp(0.0, rect.width());
                    match self.season {
                        Season::NewYear | Season::Winter => {
                            let amt = match p.layer {
                                0 => 0.75,
                                1 => 1.45,
                                _ => 2.15,
                            };
                            snow_landings.push((lx, amt));
                        }
                        Season::Autumn => {
                            if self.floor_items.len() + item_landings.len() < 120 {
                                item_landings.push(FloorItem {
                                    pos: Pos2::new(rect.left() + lx, rect.bottom() - self.rng.range(2.2, 6.8)),
                                    vel: Vec2::ZERO,
                                    size: p.size.clamp(10.5, 16.5),
                                    angle: p.angle,
                                    spin: 0.0,
                                    tilt: self.rng.range(-0.55, 0.55),
                                    tilt_speed: 0.0,
                                    variant: p.variant,
                                    resting: true,
                                    depth: self.rng.range(0.45, 1.0),
                                });
                            }
                        }
                        Season::Spring => {
                            if self.floor_items.len() + item_landings.len() < 96 {
                                item_landings.push(FloorItem {
                                    pos: Pos2::new(rect.left() + lx, rect.bottom() - self.rng.range(2.0, 6.0)),
                                    vel: Vec2::ZERO,
                                    size: p.size.clamp(6.8, 10.8),
                                    angle: p.angle,
                                    spin: 0.0,
                                    tilt: self.rng.range(-0.5, 0.5),
                                    tilt_speed: 0.0,
                                    variant: p.variant % 6,
                                    resting: true,
                                    depth: self.rng.range(0.45, 1.0),
                                });
                            }
                        }
                        Season::Summer => {}
                    }
                    p.pos.y = rect.top() - p.size - self.rng.range(2.0, 18.0);
                    p.pos.x = rect.left() + self.rng.f32() * rect.width();
                    p.vel.x *= 0.35;
                } else if p.pos.y < min_y {
                    p.pos.y = min_y;
                    p.vel.y = p.vel.y.abs() * 0.4;
                }
            }
        }

        // Apply bottom floor snow/item deposits.
        for (lx, amt) in snow_landings {
            self.floor_snow.deposit(lx, amt, FLOOR_MAX_SNOW);
        }
        self.floor_items.extend(item_landings);

        // Step bottom-edge clutter physics, cursor momentum sweeping, and periodic sweeper vehicle!
        self.step_floor(rect, wind, sweep, dt);
    }

    /// The lumps fall and become a part of the drift where they land.
    fn land_lumps(&mut self, rect: Rect, wind: WindSample, dt: f32) {
        let Self {
            lumps,
            floor_snow,
            floor_clods,
            rng,
            ..
        } = self;
        lumps.retain_mut(|lump| {
            lump.step(wind, dt);
            let lx = (lump.pos.x - rect.left()).clamp(0.0, rect.width());
            let ground = rect.bottom() - floor_snow.height_at(lx);
            if lump.pos.y < ground {
                return true;
            }
            floor_snow.deposit(lx, floor_snow.amount_for(lump.area), HEAP_MAX);
            if floor_clods.len() < 56 {
                let at = Pos2::new(lump.pos.x, ground - 2.0);
                let up = Vec2::new(rng.range(-30.0, 30.0), rng.range(-26.0, -8.0));
                floor_clods.push(SnowClod::spawn_puff(at, up, rng.range(8.0, 13.0), rng));
            }
            false
        });
    }

    fn step_floor(&mut self, rect: Rect, wind: WindSample, sweep: Option<CursorSweep>, dt: f32) {
        if self.season == Season::Summer {
            return;
        }

        match self.season {
            Season::NewYear | Season::Winter => {
                // Slow steady bottom dusting so the snowplow has regular work even on wide screens.
                if self.sweeper.x.is_none() {
                    for h in self.floor_snow.heights.iter_mut().filter(|h| **h < FLOOR_MAX_SNOW) {
                        *h = (*h + 0.28 * dt).min(FLOOR_MAX_SNOW);
                    }
                }
                self.land_lumps(rect, wind, dt);

                // Hover-only cursor snow sweeping along the bottom edge (pushes snow sideways into a pile!).
                if let Some(sw) = sweep {
                    let near_bottom = sw.from.y.max(sw.to.y) >= rect.bottom() - FLOOR_MAX_SNOW - 28.0;
                    if sw.speed > 34.0 && near_bottom {
                        let strength = ((sw.speed - 34.0) / 420.0).clamp(0.18, 1.0);
                        let dx = (sw.to.x - sw.from.x).abs();
                        let substeps = ((dx / 16.0).ceil() as usize).clamp(1, 8);
                        let mut total_displaced = 0.0_f32;
                        for s_i in 0..substeps {
                            let u = (s_i as f32 + 0.5) / substeps as f32;
                            let x = sw.from.x + (sw.to.x - sw.from.x) * u;
                            let lx = (x - rect.left()).clamp(0.0, rect.width());
                            total_displaced += self.floor_snow.push_sweep(
                                lx,
                                sw.vel.x,
                                32.0,
                                (8.5 * strength) / (substeps as f32).sqrt(),
                                HEAP_MAX,
                                0.0,
                            );
                        }
                        if total_displaced > 0.5 && self.floor_clods.len() < 56 {
                            let lx = (sw.to.x - rect.left()).clamp(0.0, rect.width());
                            let sy = rect.bottom() - self.floor_snow.height_at(lx);
                            let origin = Pos2::new(sw.to.x, sy.min(rect.bottom() - 3.0));
                            let n_clods = (2 + (total_displaced * 0.18) as usize).clamp(2, 5);
                            for _ in 0..n_clods {
                                let vel = Vec2::new(
                                    sw.vel.x * self.rng.range(0.35, 0.78) + self.rng.range(-20.0, 20.0),
                                    -self.rng.range(30.0, 92.0) * strength,
                                );
                                self.floor_clods.push(SnowClod::spawn_clod(
                                    origin + Vec2::new(self.rng.range(-8.0, 8.0), 0.0),
                                    vel,
                                    self.rng.range(3.2, 5.8),
                                    &mut self.rng,
                                ));
                            }
                            self.floor_clods.push(SnowClod::spawn_puff(
                                origin,
                                Vec2::new(sw.vel.x * 0.30, self.rng.range(-26.0, -8.0)),
                                self.rng.range(9.0, 14.0),
                                &mut self.rng,
                            ));
                        }
                    }
                }

                self.floor_snow.relax(wind, dt);
                if let Some(text) = self.readable {
                    let under = (text.left() - rect.left() - 6.0, text.right() - rect.left() + 6.0);
                    self.floor_snow
                        .sink(under, (rect.bottom() - text.bottom() - 2.0).max(2.0), dt);
                }

                // Launch the mini snowplow once enough snow has piled along the bottom!
                self.sweeper.cooldown = (self.sweeper.cooldown - dt).max(0.0);
                let much = self.floor_snow.average_height() >= 5.6 || self.floor_snow.top() >= HEAP_CALLS_PLOW;
                if self.sweeper.x.is_none() && self.sweeper.cooldown <= 0.0 && much {
                    self.sweeper.facing = -self.sweeper.facing;
                    let heights = self.floor_snow.heights.iter();
                    self.sweeper.leaves = heights.map(|h| (h - PLOW_BITE).max(0.0)).collect();
                    self.sweeper.x = Some(if self.sweeper.facing > 0.0 {
                        rect.left() - 36.0
                    } else {
                        rect.right() + 36.0
                    });
                }

                // Drive the mini snowplow across the bottom edge, scooping snow and spraying clods!
                if let Some(sx) = &mut self.sweeper.x {
                    let speed = 82.0;
                    *sx += speed * self.sweeper.facing * dt;
                    self.sweeper.wheel_angle = (self.sweeper.wheel_angle + (speed / 4.8) * dt).rem_euclid(TAU);

                    let blade_x = *sx + 23.0 * self.sweeper.facing;
                    let blade_lx = blade_x - rect.left();
                    if blade_lx >= -10.0 && blade_lx <= rect.width() + 10.0 {
                        let leaves = self.sweeper.leaves.get(self.floor_snow.col_of_x(blade_lx));
                        let leaves = leaves.copied().unwrap_or(0.0);
                        let removed = self.floor_snow.scoop(blade_lx, 26.0, FLOOR_MAX_SNOW + 10.0, leaves);
                        if removed > 0.8 && self.floor_clods.len() < 64 {
                            let origin = Pos2::new(blade_x, rect.bottom() - 6.0);
                            for _ in 0..3 {
                                let vel = Vec2::new(
                                    self.sweeper.facing * self.rng.range(60.0, 140.0),
                                    self.rng.range(-105.0, -45.0),
                                );
                                self.floor_clods.push(SnowClod::spawn_clod(
                                    origin + Vec2::new(self.rng.range(-4.0, 4.0), self.rng.range(-3.0, 1.0)),
                                    vel,
                                    self.rng.range(3.2, 5.8),
                                    &mut self.rng,
                                ));
                            }
                            if self.rng.f32() < 0.55 {
                                self.floor_clods.push(SnowClod::spawn_puff(
                                    origin,
                                    Vec2::new(self.sweeper.facing * 50.0, self.rng.range(-36.0, -14.0)),
                                    self.rng.range(9.0, 14.0),
                                    &mut self.rng,
                                ));
                            }
                        }
                    }

                    let done = if self.sweeper.facing > 0.0 {
                        *sx > rect.right() + 48.0
                    } else {
                        *sx < rect.left() - 48.0
                    };
                    if done {
                        self.sweeper.x = None;
                        // Back at once for what is left of a heap.
                        let more = self.floor_snow.top() > FLOOR_MAX_SNOW;
                        self.sweeper.cooldown = if more { 3.0 } else { 24.0 };
                    }
                }

                self.floor_clods.retain_mut(|c| c.step(wind, dt));
            }
            Season::Autumn | Season::Spring => {
                // Hover-only cursor sweep lifts resting bottom leaves/petals along the full swipe
                // segment so they fly aside with real inertia or pile into a raised 3D heap!
                if let Some(sw) = sweep {
                    let near_bottom = sw.from.y.max(sw.to.y) >= rect.bottom() - 48.0;
                    if sw.speed > 30.0 && near_bottom {
                        let r = 78.0;
                        for item in &mut self.floor_items {
                            let d = offset_from_segment(item.pos, sw.from, sw.to).length();
                            if d < r {
                                let k = (1.0 - d / r).powf(1.15);
                                item.resting = false;
                                item.vel.x = (item.vel.x + sw.vel.x * 0.74 * k + self.rng.range(-18.0, 18.0) * k)
                                    .clamp(-360.0, 360.0);
                                item.vel.y = (item.vel.y - (32.0 + sw.speed * 0.14) * k).clamp(-195.0, 30.0);
                                item.spin = (sw.vel.x * 0.026 + self.rng.range(-4.0, 4.0)).clamp(-12.0, 12.0);
                                item.tilt_speed = self.rng.range(4.0, 9.0);
                            }
                        }
                    }
                }

                // Launch the mini leaf/petal street-sweeper once enough clutter has gathered!
                self.sweeper.cooldown = (self.sweeper.cooldown - dt).max(0.0);
                let trigger_count = if self.season == Season::Autumn { 58 } else { 48 };
                if self.sweeper.x.is_none() && self.sweeper.cooldown <= 0.0 && self.floor_items.len() >= trigger_count {
                    self.sweeper.facing = -self.sweeper.facing;
                    self.sweeper.x = Some(if self.sweeper.facing > 0.0 {
                        rect.left() - 36.0
                    } else {
                        rect.right() + 36.0
                    });
                }

                let mut sweeper_clearing = false;
                if let Some(sx) = &mut self.sweeper.x {
                    sweeper_clearing = true;
                    let speed = 88.0;
                    *sx += speed * self.sweeper.facing * dt;
                    self.sweeper.wheel_angle = (self.sweeper.wheel_angle + (speed / 4.8) * dt).rem_euclid(TAU);

                    let brush_x = *sx + 21.0 * self.sweeper.facing;
                    for item in &mut self.floor_items {
                        if (item.pos.x - brush_x).abs() < 26.0 && item.pos.y >= rect.bottom() - 28.0 {
                            item.resting = false;
                            item.vel = Vec2::new(
                                self.sweeper.facing * self.rng.range(85.0, 195.0),
                                self.rng.range(-115.0, -40.0),
                            );
                            item.spin = self.rng.range(-10.0, 10.0);
                            item.tilt_speed = self.rng.range(5.0, 10.0);
                        }
                    }

                    let done = if self.sweeper.facing > 0.0 {
                        *sx > rect.right() + 48.0
                    } else {
                        *sx < rect.left() - 48.0
                    };
                    if done {
                        self.sweeper.x = None;
                        self.sweeper.cooldown = 26.0;
                    }
                }

                // Track 32 horizontal density bins so swept leaves/petals genuinely stack into a
                // raised 3D heap where they accumulate instead of flattening onto a single line.
                let mut pile_bins = [0u16; 32];
                let inv_w = 32.0 / rect.width().max(1.0);
                for it in &self.floor_items {
                    if it.resting {
                        let b = (((it.pos.x - rect.left()) * inv_w) as usize).min(31);
                        pile_bins[b] = pile_bins[b].saturating_add(1);
                    }
                }

                // Simulate airborne swept leaves/petals: gather into 3D piles when cursor-swept,
                // or fly cleanly off-screen when cleared by the sweeper vehicle!
                let mut i = 0;
                while i < self.floor_items.len() {
                    let item = &mut self.floor_items[i];
                    if !item.resting {
                        item.vel.x += (wind.base_x * 0.45 - item.vel.x) * (1.25 * dt).min(1.0);
                        item.vel.y += 165.0 * dt;
                        item.pos += item.vel * dt;
                        item.angle = (item.angle + item.spin * dt).rem_euclid(TAU);
                        item.tilt = (item.tilt + item.tilt_speed * dt).rem_euclid(TAU);

                        if sweeper_clearing && (item.pos.x < rect.left() - 18.0 || item.pos.x > rect.right() + 18.0) {
                            self.floor_items.swap_remove(i);
                            continue;
                        }
                        if !sweeper_clearing {
                            if item.pos.x < rect.left() + 10.0 {
                                item.pos.x = rect.left() + 10.0;
                                item.vel.x = item.vel.x.abs() * 0.2;
                            } else if item.pos.x > rect.right() - 10.0 {
                                item.pos.x = rect.right() - 10.0;
                                item.vel.x = -item.vel.x.abs() * 0.2;
                            }
                        }
                        let b = (((item.pos.x - rect.left()) * inv_w) as usize).min(31);
                        let local_stack = (pile_bins[b] as f32 * 0.95).min(9.0);
                        let floor_y = rect.bottom() - self.rng.range(2.0, 6.2) - local_stack;
                        if item.pos.y >= floor_y && item.vel.y > 0.0 {
                            item.pos.y = floor_y;
                            item.vel = Vec2::ZERO;
                            item.resting = true;
                            item.depth = (0.45 + local_stack / 20.0).clamp(0.45, 1.0);
                            item.tilt = self.rng.range(-0.55, 0.55);
                            pile_bins[b] = pile_bins[b].saturating_add(1);
                        }
                    }
                    i += 1;
                }
            }
            Season::Summer => {}
        }
    }

    fn paint(&self, p: &egui::Painter, rect: Rect, sprites: &mut SpriteBatch, t: f64, pointer: Option<Pos2>) {
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let snow_pal = palette::snow_colors();
        let firefly_col = palette::firefly_color();

        // 1. Bottom-of-window floor accumulation (snowdrift, resting leaves, or resting petals).
        match self.season {
            Season::NewYear | Season::Winter => {
                self.floor_snow.paint_styled(p, rect, t, sprites, 0.0, false, 0.78);
                for clod in &self.floor_clods {
                    clod.paint(sprites);
                }
                for lump in &self.lumps {
                    lump.paint(sprites);
                }
            }
            Season::Autumn => {
                for item in &self.floor_items {
                    let flip = item.tilt.cos();
                    let squash = 0.24 + 0.76 * flip.abs();
                    let (front, back) = palette::leaf_pair(item.variant as u32);
                    let shade = if item.resting { 0.62 + 0.38 * item.depth } else { 1.0 };
                    let (top, bot) = if flip >= 0.0 { (front, back) } else { (back, front) };
                    let top = mix(THEME.bg_dark, top, shade);
                    let bot = mix(THEME.bg_dark, bot, shade);
                    let sp = match item.variant % 3 {
                        0 => Sprite::LeafMaple,
                        1 => Sprite::LeafBirch,
                        _ => Sprite::LeafOak,
                    };
                    sprites.quad_gradient(
                        item.pos,
                        item.size,
                        item.size * squash,
                        item.angle,
                        sp,
                        top.gamma_multiply(0.86),
                        bot.gamma_multiply(0.86),
                    );
                }
            }
            Season::Spring => {
                for item in &self.floor_items {
                    let squash = 0.28 + 0.72 * item.tilt.cos().abs();
                    let (hi, lo) = palette::petal_pair(item.variant as u32);
                    sprites.quad_gradient(
                        item.pos,
                        item.size,
                        item.size * 0.68 * squash,
                        item.angle,
                        Sprite::Petal,
                        hi.gamma_multiply(0.76),
                        lo.gamma_multiply(0.76),
                    );
                }
            }
            Season::Summer => {}
        }

        // 2. Active mini snowplow / street-sweeper rover driving along the bottom edge!
        if let Some(sx) = self.sweeper.x {
            let kind = match self.season {
                Season::NewYear | Season::Winter => SweeperKind::Snowplow,
                Season::Autumn => SweeperKind::LeafSweeper,
                Season::Spring => SweeperKind::PetalSweeper,
                Season::Summer => SweeperKind::PetalSweeper,
            };
            let sweeper_hovered = pointer
                .is_some_and(|pt| (pt.x - sx).abs() < 34.0 && pt.y >= rect.bottom() - 34.0 && pt.y <= rect.bottom());
            draw_sweeper(
                p,
                sprites,
                sx,
                rect.bottom(),
                self.sweeper.facing,
                self.sweeper.wheel_angle,
                t,
                sweeper_hovered,
                kind,
            );
        }

        // 3. Airborne multi-layer particles across the window.
        for pt in &self.particles {
            match self.season {
                Season::NewYear | Season::Winter => {
                    let (sprite, alpha, col) = match pt.layer {
                        0 => (Sprite::SoftDot, 0.25, snow_pal.crest_lo),
                        1 => {
                            let sp = match pt.variant % 3 {
                                0 => Sprite::SnowCrystalA,
                                1 => Sprite::SnowCrystalB,
                                _ => Sprite::SoftDot,
                            };
                            (sp, 0.42, snow_pal.crest_hi)
                        }
                        _ => {
                            let sp = if pt.variant % 3 == 0 {
                                Sprite::SnowCrystalA
                            } else {
                                Sprite::SoftDot
                            };
                            (sp, 0.26, snow_pal.crest_hi)
                        }
                    };
                    let tumble = 0.82 + 0.18 * pt.tilt.cos().abs();
                    sprites.quad(
                        pt.pos,
                        pt.size,
                        pt.size * tumble,
                        pt.angle,
                        sprite,
                        col.gamma_multiply(alpha),
                    );
                }
                Season::Spring => {
                    let alpha = match pt.layer {
                        0 => 0.26,
                        1 => 0.44,
                        _ => 0.34,
                    };
                    let (top_c, bot_c) = palette::petal_pair(pt.variant as u32);
                    let squash = 0.28 + 0.72 * pt.tilt.cos().abs();
                    sprites.quad_gradient(
                        pt.pos,
                        pt.size,
                        pt.size * 0.68 * squash,
                        pt.angle,
                        Sprite::Petal,
                        top_c.gamma_multiply(alpha),
                        bot_c.gamma_multiply(alpha),
                    );
                }
                Season::Autumn => {
                    let alpha = match pt.layer {
                        0 => 0.30,
                        1 => 0.50,
                        _ => 0.38,
                    };
                    let flip = pt.tilt.cos();
                    let squash = 0.22 + 0.78 * flip.abs();
                    let (front, back) = palette::leaf_pair(pt.variant as u32);
                    let (c_top, c_bot) = if flip >= 0.0 { (front, back) } else { (back, front) };
                    let sprite = match pt.variant % 3 {
                        0 => Sprite::LeafMaple,
                        1 => Sprite::LeafBirch,
                        _ => Sprite::LeafOak,
                    };
                    sprites.quad_gradient(
                        pt.pos,
                        pt.size,
                        pt.size * squash,
                        pt.angle,
                        sprite,
                        c_top.gamma_multiply(alpha),
                        c_bot.gamma_multiply(alpha),
                    );
                }
                Season::Summer => {
                    let blink =
                        ((tf * (0.45 + 0.25 * (pt.variant as f32 / 12.0)) + pt.phase).sin() * 0.5 + 0.5).powi(3);
                    let glow_a = 0.06 + 0.28 * blink;
                    let core_a = 0.18 + 0.72 * blink;
                    let halo_sz = pt.size * (3.0 + 1.8 * blink);
                    let core_col = mix(firefly_col, THEME.text_primary, 0.45 * blink);
                    sprites.quad(
                        pt.pos,
                        halo_sz,
                        halo_sz,
                        0.0,
                        Sprite::SoftGlow,
                        firefly_col.gamma_multiply(glow_a),
                    );
                    sprites.quad(
                        pt.pos,
                        pt.size * (0.9 + 0.45 * blink),
                        pt.size * (0.9 + 0.45 * blink),
                        0.0,
                        Sprite::FireflyCore,
                        core_col.gamma_multiply(core_a),
                    );
                }
            }
        }
    }
}

/// Paints the full-window seasonal atmosphere (snowfall, petals, fireflies, leaves, bottom-edge
/// clutter + periodic sweeper rover, and the New Year garland) over panels and under popups.
pub(super) fn paint_backdrop_inner(ui: &Ui, season: Season) {
    let ctx = ui.ctx();
    let rect = ctx.content_rect();
    if rect.width() < 2.0 || rect.height() < 2.0 {
        return;
    }
    let (t, pointer) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
    let key = egui::Id::unique("seasons_backdrop_state");
    let state_arc: Arc<Mutex<BackdropState>> = ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(key, || Arc::new(Mutex::new(BackdropState::new(season, rect, t))))
            .clone()
    });

    let tex = atlas(ctx);
    let p = ui.painter().with_clip_rect(rect);
    let mut sprites = SpriteBatch::new(&tex);

    if let Ok(mut guard) = state_arc.lock() {
        let state = &mut *guard;
        if state.season != season {
            *state = BackdropState::new(season, rect, t);
        }
        state.lumps.extend(super::tabs::take_shaken_snow(ctx));
        state.readable = ctx.data(|d| d.get_temp(egui::Id::unique(super::READABLE)));
        state.update(rect, t, pointer);
        state.paint(&p, rect, &mut sprites, t, pointer);
    }

    if season == Season::NewYear {
        let wind = WindSample::at(t);
        draw_garland(
            &p,
            &mut sprites,
            rect.left(),
            rect.right(),
            rect.top() + 1.0,
            t,
            wind,
            155.0,
            false,
        );
    }

    if !sprites.is_empty() {
        p.add(sprites.into_shape());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Snow shaken off the tabs piles up at the bottom, stays there while it snows on, and goes
    /// only after the plow has come more than once, or the cursor has swept it aside.
    #[test]
    fn shaken_snow_piles_up_until_it_is_cleared() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1300.0, 800.0));
        let calm = WindSample { base_x: 0.0, gust: 0.0 };
        let mut state = BackdropState::new(Season::Winter, rect, 0.0);
        state.sweeper.cooldown = 1e6;
        let area = |s: &BackdropState| s.floor_snow.heights.iter().sum::<f32>() * 4.0;
        let before = area(&state);
        // Three tabs full of snow, one after another.
        for _ in 0..3 {
            for k in 0..17 {
                state.lumps.push(Lump {
                    pos: Pos2::new(18.0 + 12.0 * k as f32, 300.0),
                    vel: Vec2::ZERO,
                    area: 70.0,
                    rot: 0.0,
                    rot_vel: 0.0,
                });
            }
            for _ in 0..75 {
                state.land_lumps(rect, calm, FIXED_DT);
                state.floor_snow.relax(calm, FIXED_DT);
            }
        }
        assert!(state.lumps.is_empty(), "all of it came down");
        let heap = state.floor_snow.top();
        assert!(heap > HEAP_CALLS_PLOW && heap <= HEAP_MAX, "{heap}");
        let added = area(&state) - before;
        assert!((2400.0..=3700.0).contains(&added), "3570 fell, {added} lies there");
        assert!(state.floor_snow.height_at(1000.0) < 6.0, "only under the tabs");

        // Snowing on doesn't level it.
        for _ in 0..250 {
            state.step_floor(rect, calm, None, FIXED_DT);
        }
        assert!(
            state.floor_snow.top() > FLOOR_MAX_SNOW + 2.0,
            "{}",
            state.floor_snow.top()
        );

        // The cursor clears it by hand.
        let mut swept = state.clone();
        for k in 0..40 {
            let x = 30.0 + (k % 8) as f32 * 30.0;
            let sweep = CursorSweep {
                from: Pos2::new(x, 792.0),
                to: Pos2::new(x + 30.0, 792.0),
                vel: Vec2::new(750.0, 0.0),
                speed: 750.0,
            };
            swept.step_floor(rect, calm, Some(sweep), FIXED_DT);
        }
        assert!(
            swept.floor_snow.height_at(100.0) < FLOOR_MAX_SNOW,
            "{}",
            swept.floor_snow.height_at(100.0)
        );

        // The plow takes a part of it, and comes back for the rest.
        state.sweeper.cooldown = 0.0;
        let (mut passes, mut driving, mut after_first) = (0, false, 0.0);
        for _ in 0..25 * 90 {
            state.step_floor(rect, calm, None, FIXED_DT);
            if driving && state.sweeper.x.is_none() {
                passes += 1;
                if passes == 1 {
                    after_first = state.floor_snow.top();
                }
                if state.floor_snow.top() <= FLOOR_MAX_SNOW {
                    break;
                }
            }
            driving = state.sweeper.x.is_some();
        }
        assert!(after_first < heap, "{after_first}");
        assert!((2..=4).contains(&passes), "{passes} passes");
        assert!(state.floor_snow.top() <= FLOOR_MAX_SNOW);
    }

    /// A heap as high as it gets sinks under the text of the status bar, and only there.
    #[test]
    fn the_snow_stays_under_the_status_text() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1300.0, 800.0));
        let calm = WindSample { base_x: 0.0, gust: 0.0 };
        let mut state = BackdropState::new(Season::Winter, rect, 0.0);
        state.sweeper.cooldown = 1e6;
        state.floor_snow.heights.fill(HEAP_MAX);
        let text = Rect::from_min_max(Pos2::new(270.0, 778.0), Pos2::new(400.0, 793.0));
        state.readable = Some(text);
        for _ in 0..50 {
            state.step_floor(rect, calm, None, FIXED_DT);
        }
        for x in [270.0, 335.0, 400.0] {
            let height = state.floor_snow.height_at(x);
            assert!(height < rect.bottom() - text.bottom(), "{height} at {x}");
        }
        assert!(state.floor_snow.height_at(900.0) > HEAP_MAX - 1.0);
    }

    /// Leaves and petals lying on the floor stay on the window's bottom edge when the window
    /// gets taller, shorter or narrower (they stayed on the old line before).
    #[test]
    fn the_floor_follows_a_resized_window() {
        for season in [Season::Autumn, Season::Spring] {
            let small = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 640.0));
            let mut state = BackdropState::new(season, small, 0.0);
            let above: Vec<f32> = state.floor_items.iter().map(|i| small.bottom() - i.pos.y).collect();
            assert!(!above.is_empty());

            for big in [
                Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0)),
                Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0)),
            ] {
                state.follow_floor(big);
                for (item, was) in state.floor_items.iter().zip(&above) {
                    let now = big.bottom() - item.pos.y;
                    assert!((now - was).abs() < 0.01, "{season:?}: {was} above the floor, now {now}");
                    assert!(
                        big.x_range().contains(item.pos.x),
                        "{season:?}: {} is off the window",
                        item.pos.x
                    );
                }
            }

            // A minimized window doesn't squash the floor.
            let before: Vec<Pos2> = state.floor_items.iter().map(|i| i.pos).collect();
            state.follow_floor(Rect::from_min_size(Pos2::ZERO, Vec2::new(10.0, 10.0)));
            assert!(state.floor_items.iter().map(|i| i.pos).eq(before));
        }
    }
}
