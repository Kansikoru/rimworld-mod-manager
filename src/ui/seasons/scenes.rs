//! Stateful seasonal scenes for the Workshop's empty right column (`empty_scene`).
//!
//! Each season maintains its own lightweight fixed-timestep simulation (snow heightfield &
//! text-line caps, individual resting leaves, staged spring blooms & rain puddles, curl-noise
//! summer fireflies & articulated butterflies) and responds gently to hover and click.

use std::f32::consts::{PI, TAU};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use super::noise::{curl2, fbm1, offset_from_segment, rnd, CursorSweep, CursorTracker, Rng, WindSample};
use super::pawn::{
    draw_bubble, draw_butterfly, draw_fir_tree, draw_garland, draw_pawn, draw_sleeping_pawn, PawnOutfit,
};
use super::snow::{fireworks_active_today, FireworkSystem, SnowClod, SnowDrift, TextSnowCaps};
use super::sprites::{atlas, Sprite, SpriteBatch};
use super::{palette, step_dt, Season, FIXED_DT};
use crate::i18n::tr;
use crate::ui::theme::{hairline, mix, THEME};

/// Shared stateful container for whichever season is currently open in the empty column.
#[derive(Clone, Debug)]
struct SceneState {
    season: Season,
    /// The column the scene was last laid out in (`follow`).
    scene_rect: Rect,
    last_time: f64,
    last_frame_time: f64,
    accum: f32,
    cursor: CursorTracker,
    rng: Rng,
    winter: WinterState,
    autumn: AutumnState,
    spring: SpringState,
    summer: SummerState,
}

impl SceneState {
    fn new(season: Season, rect: Rect, t: f64) -> Self {
        let mut rng = Rng::new(0x5CE4_2026 ^ (season as u32).wrapping_mul(0x27D4_EB2D));
        let winter = WinterState::new(rect, &mut rng);
        let autumn = AutumnState::new(rect, &mut rng);
        let spring = SpringState::new(rect, &mut rng);
        let summer = SummerState::new(rect, &mut rng);
        Self {
            season,
            scene_rect: rect,
            last_time: t,
            last_frame_time: t,
            accum: 0.0,
            cursor: CursorTracker::default(),
            rng,
            winter,
            autumn,
            spring,
            summer,
        }
    }

    /// The column moves and changes size with the window. Its particles are kept in window
    /// coordinates, so they are carried along: what lies on the ground keeps its height above
    /// the column's bottom, what is in the air keeps its place in the column. Without this
    /// a resized window left the leaf heap and the petals on the old ground line.
    fn follow(&mut self, rect: Rect) {
        let old = self.scene_rect;
        // A minimized or not yet laid out window: keep the scene as it was until it is back.
        if old == rect || rect.width() < 40.0 || rect.height() < 40.0 || old.width() < 40.0 || old.height() < 40.0 {
            return;
        }
        let sx = rect.width() / old.width();
        let sy = rect.height() / old.height();
        let x = |x: f32| rect.left() + (x - old.left()) * sx;
        let ground = |p: Pos2| Pos2::new(x(p.x), rect.bottom() - (old.bottom() - p.y));
        let air = |p: Pos2| Pos2::new(x(p.x), rect.top() + (p.y - old.top()) * sy);

        let w = &mut self.winter;
        w.flakes.iter_mut().for_each(|f| f.pos = air(f.pos));
        w.clods.iter_mut().for_each(|c| c.pos = air(c.pos));
        if let Some(sx) = &mut w.shoveler_x {
            *sx = x(*sx);
        }

        let a = &mut self.autumn;
        a.falling.iter_mut().for_each(|l| l.pos = air(l.pos));
        a.heap.iter_mut().for_each(|l| l.pos = ground(l.pos));
        a.rain.iter_mut().for_each(|r| r.pos = air(r.pos));
        a.ripples.iter_mut().for_each(|r| r.pos = ground(r.pos));
        if let Some(rx) = &mut a.raker_x {
            *rx = x(*rx);
        }

        let s = &mut self.spring;
        for petal in &mut s.petals {
            petal.pos = if petal.resting {
                ground(petal.pos)
            } else {
                air(petal.pos)
            };
        }
        s.can_drops.iter_mut().for_each(|d| d.pos = air(d.pos));
        s.rain.iter_mut().for_each(|r| r.pos = air(r.pos));
        s.ripples.iter_mut().for_each(|r| r.pos = ground(r.pos));

        let su = &mut self.summer;
        su.fireflies.iter_mut().for_each(|f| f.pos = air(f.pos));
        su.butterflies.iter_mut().for_each(|b| b.pos = air(b.pos));
        if let Some((at, _)) = &mut su.attract {
            *at = air(*at);
        }

        self.scene_rect = rect;
    }
}

/// The smallest column a scene fits in: it places things at fixed distances from the edges.
pub(super) const SCENE_MIN: Vec2 = Vec2::new(120.0, 120.0);

/// Renders the Workshop empty column card with its interactive seasonal scene. `false` (nothing
/// drawn) in a column below `SCENE_MIN` (a very low window at a large zoom).
pub(super) fn paint_empty_scene(ui: &mut Ui, size: Vec2, text: &str, season: Season) -> bool {
    if size.x < SCENE_MIN.x || size.y < SCENE_MIN.y {
        return false;
    }
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return true;
    }

    let ctx = ui.ctx();
    let (t, pointer) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
    let clicked_pos = if response.clicked() {
        response.interact_pointer_pos()
    } else {
        None
    };

    let outer = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    outer.rect(
        rect,
        egui::CornerRadius::same(8),
        THEME.bg_surface,
        Stroke::new(1.0, hairline()),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(1.0);
    let p = outer.with_clip_rect(inner.intersect(ui.clip_rect()));

    // Layout the hint text so we know every row's exact bounds (for snow settling on letters).
    let mut job = egui::text::LayoutJob::simple(
        text.to_string(),
        FontId::proportional(13.0),
        THEME.text_muted,
        (inner.width() - 64.0).max(80.0),
    );
    job.halign = egui::Align::Center;
    let galley = p.layout_job(job);
    let text_top = inner.top() + inner.height() * 0.65 - galley.size().y * 0.5;
    let text_at = Pos2::new(inner.center().x, text_top);
    let row_rects: Vec<Rect> = galley
        .rows
        .iter()
        .map(|row| row.rect().translate(text_at.to_vec2()))
        .collect();
    let text_bottom = row_rects
        .iter()
        .map(|r| r.bottom())
        .fold(text_top + galley.size().y, f32::max);

    let key = egui::Id::unique("seasons_empty_scene_state");
    let state_arc: Arc<Mutex<SceneState>> = ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(key, || Arc::new(Mutex::new(SceneState::new(season, inner, t))))
            .clone()
    });

    let tex = atlas(ctx);
    let mut back_sprites = SpriteBatch::new(&tex);
    let mut front_sprites = SpriteBatch::new(&tex);

    if let Ok(mut guard) = state_arc.lock() {
        let st = &mut *guard;
        if st.season != season {
            *st = SceneState::new(season, inner, t);
        }
        st.follow(inner);
        let raw_dt = (t - st.last_frame_time).clamp(0.0, 0.12) as f32;
        st.last_frame_time = t;
        st.cursor.observe(pointer, raw_dt);

        let steps = step_dt(t, &mut st.last_time, &mut st.accum);
        let rng = &mut st.rng;

        match season {
            Season::NewYear | Season::Winter => {
                let new_year = season == Season::NewYear;
                st.winter.sync(inner, &row_rects);
                if let Some(click) = clicked_pos {
                    st.winter.on_click(inner, click, new_year, rng);
                }
                for _ in 0..steps {
                    let sweep = st.cursor.take_tick(FIXED_DT);
                    st.winter.step(inner, text_bottom, t, sweep, new_year, FIXED_DT, rng);
                }
                st.winter.paint(
                    &p,
                    inner,
                    t,
                    new_year,
                    text_at,
                    galley,
                    &mut back_sprites,
                    &mut front_sprites,
                );
            }
            Season::Autumn => {
                if let Some(click) = clicked_pos {
                    st.autumn.on_click(inner, click, rng);
                }
                for _ in 0..steps {
                    let sweep = st.cursor.take_tick(FIXED_DT);
                    st.autumn.step(inner, t, sweep, FIXED_DT, rng);
                }
                p.galley(text_at, galley, THEME.text_muted);
                st.autumn.paint(&p, inner, t, &mut back_sprites, &mut front_sprites);
            }
            Season::Spring => {
                if let Some(click) = clicked_pos {
                    st.spring.on_click(inner, click, rng);
                }
                for _ in 0..steps {
                    let sweep = st.cursor.take_tick(FIXED_DT);
                    st.spring.step(inner, t, sweep, FIXED_DT, rng);
                }
                p.galley(text_at, galley, THEME.text_muted);
                st.spring.paint(&p, inner, t, &mut back_sprites, &mut front_sprites);
            }
            Season::Summer => {
                if let Some(click) = clicked_pos {
                    st.summer.on_click(click);
                }
                for _ in 0..steps {
                    st.summer.step(inner, t, pointer, FIXED_DT, rng);
                }
                // Subtle warm twilight horizon gradient goes behind the text.
                st.summer.paint_sky(&p, inner);
                p.galley(text_at, galley, THEME.text_muted);
                st.summer.paint(&p, inner, t, &mut back_sprites, &mut front_sprites);
            }
        }
    }

    // Back sprites are already flushed before foreground shapes inside each paint call when needed;
    // flush any remaining front sprites here.
    if !back_sprites.is_empty() {
        p.add(back_sprites.into_shape());
    }
    if !front_sprites.is_empty() {
        p.add(front_sprites.into_shape());
    }
    true
}

// ========================================================================= WINTER & NEW YEAR

#[derive(Clone, Copy, Debug)]
struct SceneFlake {
    pos: Pos2,
    vel: Vec2,
    size: f32,
    layer: u8,
    variant: u8,
    angle: f32,
    spin: f32,
    phase: f32,
}

#[derive(Clone, Debug)]
struct WinterState {
    drift: SnowDrift,
    text_caps: TextSnowCaps,
    flakes: Vec<SceneFlake>,
    clods: Vec<SnowClod>,
    fireworks: FireworkSystem,
    /// Snow thickness resting on the fir tree boughs (0..1).
    tree_snow: f32,
    /// Active shoveling colonist state: `None` while waiting for snow to pile up.
    shoveler_x: Option<f32>,
    shovel_cycle: f32,
    shovel_cooldown: f32,
    /// Keeps track of whether the current swing already carved its bite out of the drift.
    swing_bit: bool,
    /// Timer to trigger automatic initial dig on a pleasant rhythm.
    elapsed: f32,
}

impl WinterState {
    fn new(rect: Rect, rng: &mut Rng) -> Self {
        let mut drift = SnowDrift::new(rect.width());
        // Pre-seed a realistic gentle drift curve so even early frames look volumetric.
        for _ in 0..14 {
            let lx = rng.range(0.0, rect.width());
            drift.deposit(lx, rng.range(2.0, 4.5), 26.0);
        }
        drift.relax(
            WindSample {
                base_x: 10.0,
                gust: 0.2,
            },
            FIXED_DT,
        );

        let count = (rect.area() / 2_900.0).clamp(58.0, 96.0) as usize;
        let mut flakes = Vec::with_capacity(count);
        for i in 0..count {
            let layer = if i * 100 < count * 40 {
                0
            } else if i * 100 < count * 84 {
                1
            } else {
                2
            };
            flakes.push(Self::spawn_flake(rect, layer, false, rng));
        }

        Self {
            drift,
            text_caps: TextSnowCaps::default(),
            flakes,
            clods: Vec::with_capacity(48),
            fireworks: FireworkSystem::default(),
            tree_snow: 0.35,
            shoveler_x: None,
            shovel_cycle: 0.0,
            shovel_cooldown: 4.0,
            swing_bit: false,
            elapsed: 0.0,
        }
    }

    fn spawn_flake(rect: Rect, layer: u8, top_only: bool, rng: &mut Rng) -> SceneFlake {
        let (size, vy) = match layer {
            0 => (rng.range(2.6, 4.2), rng.range(18.0, 30.0)),
            1 => (rng.range(4.6, 7.2), rng.range(32.0, 50.0)),
            _ => (rng.range(7.8, 11.2), rng.range(48.0, 70.0)),
        };
        let x = rect.left() + rng.range(-12.0, rect.width() + 12.0);
        let y = if top_only {
            rect.top() - rng.range(2.0, 18.0)
        } else {
            rect.top() + rng.f32() * rect.height()
        };
        SceneFlake {
            pos: Pos2::new(x, y),
            vel: Vec2::new(rng.range(-8.0, 8.0), vy),
            size,
            layer,
            variant: (rng.next_u32() % 6) as u8,
            angle: rng.range(0.0, TAU),
            spin: rng.range(-2.2, 2.2),
            phase: rng.range(0.0, TAU),
        }
    }

    fn sync(&mut self, rect: Rect, row_rects: &[Rect]) {
        self.drift.resize(rect.width());
        self.text_caps.sync_rows(row_rects);
    }

    fn on_click(&mut self, rect: Rect, click: Pos2, new_year: bool, rng: &mut Rng) {
        let local_x = click.x - rect.left();
        let surface_y = rect.bottom() - self.drift.height_at(local_x);

        // On New Year's Eve / Day (or upper sky in New Year), launch a celebratory firework!
        let fire_rocket = new_year && (fireworks_active_today() || click.y < surface_y - 40.0);
        if fire_rocket {
            self.fireworks.launch(rect, click, rng);
        }

        // Clicking near/on the snowdrift or in winter splashes snow clods + powder cloud!
        let burst_pos = if click.y >= surface_y - 36.0 || !fire_rocket {
            let scooped = self.drift.scoop(local_x, 26.0, 14.0, 5.0);
            let origin = Pos2::new(click.x, click.y.min(surface_y));
            let n_clods = (7 + (scooped * 0.25) as usize).clamp(7, 14);
            for _ in 0..n_clods {
                let ang = rng.range(-PI * 0.88, -PI * 0.12);
                let spd = rng.range(55.0, 145.0);
                self.clods.push(SnowClod::spawn_clod(
                    origin + Vec2::new(rng.range(-8.0, 8.0), rng.range(-4.0, 4.0)),
                    Vec2::angled(ang) * spd,
                    rng.range(4.2, 8.0),
                    rng,
                ));
            }
            for _ in 0..5 {
                self.clods.push(SnowClod::spawn_puff(
                    origin + Vec2::new(rng.range(-10.0, 10.0), rng.range(-6.0, 2.0)),
                    Vec2::new(rng.range(-30.0, 30.0), rng.range(-45.0, -15.0)),
                    rng.range(12.0, 20.0),
                    rng,
                ));
            }
            Some(origin)
        } else {
            None
        };

        // Shake nearby snow off the text lines too.
        let shed = self.text_caps.shake(burst_pos.or(Some(click)), 90.0, 0.75);
        for (pt, amt) in shed {
            self.clods.push(SnowClod::spawn_clod(
                pt,
                Vec2::new(rng.range(-22.0, 22.0), rng.range(-20.0, 5.0)),
                (3.0 + amt * 0.7).min(6.5),
                rng,
            ));
        }
        // Knock a bit of snow off the fir tree if clicked near it.
        if (click.x - (rect.right() - 48.0)).abs() < 60.0 {
            self.tree_snow = (self.tree_snow - 0.30).max(0.08);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        rect: Rect,
        text_bottom: f32,
        t: f64,
        sweep: Option<CursorSweep>,
        new_year: bool,
        dt: f32,
        rng: &mut Rng,
    ) {
        self.elapsed += dt;
        let wind = WindSample::at(t);
        let tf = (t.rem_euclid(36_000.0)) as f32;
        // Max drift height climbs over the lower hint text while leaving the planted fir tree's
        // upper tiers and star clearly visible above the snow.
        let target_full = (rect.bottom() - text_bottom + 24.0).clamp(85.0, 145.0);

        // Advance falling snowflakes: when flakes hit the text or the snowdrift, they deposit snow!
        for f in &mut self.flakes {
            let depth_scale = match f.layer {
                0 => 0.50,
                1 => 0.90,
                _ => 1.28,
            };
            let lw = wind.local(f.pos.x, f.pos.y, t);
            let sway = (tf * 1.6 + f.phase).sin() * 9.0 * depth_scale;
            f.vel.x += (lw.x * depth_scale + sway - f.vel.x) * (1.7 * dt).min(1.0);
            let base_vy = match f.layer {
                0 => 24.0,
                1 => 42.0,
                _ => 60.0,
            };
            f.vel.y += ((base_vy + lw.y * 0.35).max(12.0) - f.vel.y) * (1.6 * dt).min(1.0);

            // High-Hz segment cursor sweep pushes snowflakes along cursor velocity with inertia!
            if let Some(sw) = sweep {
                let delta = offset_from_segment(f.pos, sw.from, sw.to);
                let d2 = delta.length_sq();
                let radius = 82.0;
                if d2 > 0.25 && d2 < radius * radius {
                    let d = d2.sqrt();
                    let k = (1.0 - d / radius).powf(1.4);
                    let wake = (delta / d) * (76.0 * k * dt);
                    let carry = sw.vel * (0.68 * k * (dt * 12.0).min(1.0));
                    f.vel += wake + carry;
                    f.spin += sw.vel.x * 0.010 * k * dt;
                }
            }

            f.pos += f.vel * dt;
            f.angle = (f.angle + f.spin * dt).rem_euclid(TAU);

            // Wrap horizontally.
            if f.pos.x < rect.left() - 10.0 {
                f.pos.x += rect.width() + 20.0;
            } else if f.pos.x > rect.right() + 10.0 {
                f.pos.x -= rect.width() + 20.0;
            }

            // Catch on text rows!
            if f.layer >= 1 && self.text_caps.try_catch(f.pos, 1.35, rng) {
                *f = Self::spawn_flake(rect, f.layer, true, rng);
                continue;
            }

            // Land on the snowdrift heightfield and build real organic mounds!
            let local_x = f.pos.x - rect.left();
            let surface_y = rect.bottom() - self.drift.height_at(local_x);
            if f.pos.y >= surface_y {
                let deposit = match f.layer {
                    0 => 4.2,
                    1 => 8.2,
                    _ => 11.8,
                };
                self.drift.deposit(local_x, deposit, target_full);
                if local_x > rect.width() - 96.0 {
                    self.tree_snow = (self.tree_snow + 0.018).min(1.0);
                }
                *f = Self::spawn_flake(rect, f.layer, true, rng);
            }
        }

        // Hover-only high-Hz segment cursor snow sweeping across the drift, text caps, and fir tree!
        if let Some(sw) = sweep {
            let hits_card = rect.contains(sw.from) || rect.contains(sw.to);
            if hits_card && sw.speed > 32.0 {
                let seg_len = (sw.to.x - sw.from.x).abs();
                let samples = ((seg_len / 20.0).ceil() as usize).clamp(1, 6);
                let strength = ((sw.speed - 32.0) / 420.0).clamp(0.15, 1.0);
                for s in 0..samples {
                    let frac = (s as f32 + 0.5) / samples as f32;
                    let pt = sw.from.lerp(sw.to, frac);
                    if !rect.contains(pt) {
                        continue;
                    }
                    let lx = pt.x - rect.left();
                    let surface_y = rect.bottom() - self.drift.height_at(lx);
                    if pt.y >= surface_y - 28.0 {
                        let displaced = self.drift.push_sweep(
                            lx,
                            sw.vel.x,
                            32.0,
                            (15.0 * strength / samples as f32).max(4.0),
                            target_full + 18.0,
                            6.0,
                        );
                        if displaced > 0.8 && self.clods.len() < 76 {
                            let origin = Pos2::new(pt.x, pt.y.min(surface_y + 4.0));
                            for _ in 0..2 {
                                let vel = Vec2::new(
                                    sw.vel.x * rng.range(0.35, 0.78) + rng.range(-22.0, 22.0),
                                    (sw.vel.y * 0.35).min(-20.0) - rng.range(28.0, 86.0) * strength,
                                );
                                self.clods.push(SnowClod::spawn_clod(
                                    origin + Vec2::new(rng.range(-8.0, 8.0), rng.range(-3.0, 3.0)),
                                    vel,
                                    rng.range(3.6, 6.4),
                                    rng,
                                ));
                            }
                            if s == samples - 1 {
                                self.clods.push(SnowClod::spawn_puff(
                                    origin,
                                    Vec2::new(sw.vel.x * 0.30, rng.range(-30.0, -10.0)),
                                    rng.range(10.0, 16.0),
                                    rng,
                                ));
                            }
                        }
                    }
                }
                let shed = self
                    .text_caps
                    .shake(Some(sw.to), 48.0, 0.35 * (sw.speed / 300.0).min(1.0));
                for (pt, amt) in shed {
                    if self.clods.len() < 78 {
                        self.clods.push(SnowClod::spawn_clod(
                            pt,
                            Vec2::new(sw.vel.x * 0.42 + rng.range(-15.0, 15.0), rng.range(-25.0, 5.0)),
                            (3.0 + amt * 0.55).min(6.0),
                            rng,
                        ));
                    }
                }
                let tree_center = Pos2::new(rect.right() - 56.0, rect.bottom() - 75.0);
                if offset_from_segment(tree_center, sw.from, sw.to).length() < 64.0 {
                    self.tree_snow = (self.tree_snow - 0.18 * dt * (sw.speed / 160.0).min(2.5)).max(0.05);
                }
            }
        }

        // Gentle wind-sculpted blanket accretion when not actively being shoveled.
        if self.shoveler_x.is_none() {
            let n = self.drift.heights.len();
            for i in 0..n {
                let u = i as f32 / n.max(1) as f32;
                let dune = 0.72 + 0.42 * (fbm1(u * 3.6 + 2.4, 389) * 0.5 + 0.5);
                let add = 7.2 * dune * dt;
                self.drift.heights[i] = (self.drift.heights[i] + add).min(target_full);
                let target_back = (self.drift.heights[i] * 0.94 + 8.0).min(target_full * 0.96);
                self.drift.back_heights[i] = self.drift.back_heights[i] * 0.98 + target_back * 0.02;
            }
        }

        // Occasional spindrift snow dust whipped off the crest during wind gusts!
        if wind.gust > 0.55 && self.clods.len() < 42 && rng.f32() < wind.gust * 0.45 {
            let lx = rng.range(10.0, rect.width() - 10.0);
            let sy = rect.bottom() - self.drift.height_at(lx);
            self.clods.push(SnowClod::spawn_puff(
                Pos2::new(rect.left() + lx, sy - 1.0),
                Vec2::new(wind.base_x * 1.45, rng.range(-16.0, -4.0)),
                rng.range(8.0, 14.0),
                rng,
            ));
        }

        // Relax snowdrift slopes (angle-of-repose avalanching) and gently dust text caps.
        self.drift.relax(wind, dt);
        if self.shoveler_x.is_none() {
            self.text_caps.dust(dt);
        }
        self.text_caps.relax();

        // Trigger the colonist shoveler once the snow has piled high enough.
        self.shovel_cooldown = (self.shovel_cooldown - dt).max(0.0);
        if self.shoveler_x.is_none()
            && self.shovel_cooldown <= 0.0
            && self.drift.average_height() >= (target_full * 0.62).max(82.0)
        {
            self.shoveler_x = Some(-22.0);
            self.shovel_cycle = 0.0;
            self.swing_bit = false;
        }

        // Step the active shoveling colonist across the card.
        if let Some(sx) = &mut self.shoveler_x {
            let walk_speed = 46.0;
            *sx += walk_speed * dt;
            let prev_phase = self.shovel_cycle.fract();
            self.shovel_cycle += 1.45 * dt;
            let cur_phase = self.shovel_cycle.fract();
            if cur_phase < prev_phase {
                self.swing_bit = false;
            }

            // Carve a wide, gently sloped scoop out of the heightfield on each shovel stroke!
            let blade_local_x = *sx + 22.0;
            let floor_h = 10.0;
            if cur_phase > 0.32 && !self.swing_bit && blade_local_x > -10.0 && blade_local_x < rect.width() + 10.0 {
                self.swing_bit = true;
                let cut = (target_full * 0.85).max(58.0);
                let removed = self.drift.scoop(blade_local_x, 58.0, cut, floor_h);
                // Keep the path cleanly cleared right under the colonist's boots.
                self.drift.scoop(*sx + 2.0, 36.0, cut, floor_h);
                // Shoveling near the planted fir tree also shakes loose snow off its boughs.
                if (blade_local_x - (rect.width() - 56.0)).abs() < 64.0 {
                    self.tree_snow = (self.tree_snow - 0.14).max(0.12);
                }

                if removed > 4.0 && self.clods.len() < 64 {
                    let blade_y = rect.bottom() - self.drift.height_at(blade_local_x).min(24.0) - 6.0;
                    let origin = Pos2::new(rect.left() + blade_local_x, blade_y);
                    // Launch arcing snow clods forward and upward!
                    let n_clods = (5 + (removed * 0.08) as usize).clamp(5, 11);
                    for _ in 0..n_clods {
                        let vel = Vec2::new(rng.range(48.0, 128.0) + wind.base_x * 0.3, rng.range(-155.0, -78.0));
                        self.clods.push(SnowClod::spawn_clod(
                            origin + Vec2::new(rng.range(-4.0, 4.0), rng.range(-4.0, 4.0)),
                            vel,
                            rng.range(4.0, 7.6),
                            rng,
                        ));
                    }
                    // Accompanying powder dust puff.
                    for _ in 0..3 {
                        self.clods.push(SnowClod::spawn_puff(
                            origin + Vec2::new(rng.range(0.0, 12.0), rng.range(-8.0, 0.0)),
                            Vec2::new(rng.range(20.0, 62.0), rng.range(-55.0, -18.0)),
                            rng.range(11.0, 18.0),
                            rng,
                        ));
                    }
                    // Vibrations from digging gently shed snow from text lines above the colonist.
                    let shed = self
                        .text_caps
                        .shake(Some(Pos2::new(origin.x, rect.center().y)), 75.0, 0.48);
                    for (pt, amt) in shed {
                        self.clods.push(SnowClod::spawn_clod(
                            pt,
                            Vec2::new(rng.range(-18.0, 18.0), rng.range(-12.0, 6.0)),
                            (3.0 + amt * 0.6).min(6.0),
                            rng,
                        ));
                    }
                }
            }

            if *sx > rect.width() + 34.0 {
                self.shoveler_x = None;
                self.shovel_cooldown = 7.0;
            }
        }

        // Advance flying snow clods & powder puffs (capped for guaranteed performance).
        self.clods.retain_mut(|c| c.step(wind, dt));
        if self.clods.len() > 80 {
            let excess = self.clods.len() - 80;
            self.clods.drain(0..excess);
        }

        // Fireworks on Dec 31 / Jan 1 (or manually clicked in New Year).
        let auto_fire = new_year && fireworks_active_today();
        self.fireworks.step(rect, dt, auto_fire, rng);
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        p: &Painter,
        rect: Rect,
        t: f64,
        new_year: bool,
        text_at: Pos2,
        galley: Arc<egui::Galley>,
        back_sprites: &mut SpriteBatch,
        front_sprites: &mut SpriteBatch,
    ) {
        let wind = WindSample::at(t);
        let snow_pal = palette::snow_colors();

        // 1. Far-layer snowfall + fireworks behind the text and tree.
        for f in &self.flakes {
            if f.layer == 0 {
                back_sprites.quad(
                    f.pos,
                    f.size,
                    f.size,
                    f.angle,
                    Sprite::SoftDot,
                    snow_pal.crest_lo.gamma_multiply(0.32),
                );
            }
        }
        self.fireworks.paint(back_sprites);
        if !back_sprites.is_empty() {
            let batch = std::mem::replace(back_sprites, SpriteBatch::new(&atlas(p.ctx())));
            p.add(batch.into_shape());
        }

        // 2. Hint text + snow pillows perched on the letters!
        p.galley(text_at, galley, THEME.text_muted);

        // 3. Layered snow-laden fir tree anchored firmly on the ground (never moves up/down
        //    with the snowdrift!); snow piles up around its lower trunk and gets cleared away.
        let tree_local_x = (rect.width() - 56.0).max(24.0);
        let tree_base = Pos2::new(rect.left() + tree_local_x, rect.bottom() - 5.0);
        draw_fir_tree(p, front_sprites, tree_base, 1.92, t, wind, self.tree_snow, new_year);
        // Flush tree snow mantles & ornament glows before painting the foreground drift around its base.
        if !front_sprites.is_empty() {
            let batch = std::mem::replace(front_sprites, SpriteBatch::new(&atlas(p.ctx())));
            p.add(batch.into_shape());
        }

        // 4. Text snow caps and contact shadow where the rising snowdrift touches the text.
        self.text_caps.paint(p, &self.drift, rect, front_sprites);

        // 5. Volumetric shaded snowdrift (distant ridge, 3-band lit/shaded mesh, grain, sparkles).
        self.drift.paint(p, rect, t, front_sprites, self.fireworks.flash);

        // 6. Active shoveling colonist standing on the cleared path with arcing clods.
        if let Some(sx) = self.shoveler_x {
            let px = rect.left() + sx;
            let ground_h = self.drift.height_at(sx).clamp(4.0, 20.0);
            let feet = Pos2::new(px, rect.bottom() - ground_h + 2.0);
            let s = 18.5;
            let hand = draw_pawn(
                p,
                front_sprites,
                feet,
                s,
                t,
                wind,
                PawnOutfit::Winter { new_year },
                self.shovel_cycle * 0.75,
                1.0,
            );

            // Shovel swinging from dig-down to heave-up.
            let swing = (self.shovel_cycle * TAU).sin();
            let lift = ((-swing).max(0.0)).powf(1.2);
            let blade = hand + Vec2::new(20.0 + 4.0 * lift, 8.0 - 11.0 * lift);
            let handle_col = mix(THEME.accent_amber, THEME.bg_surface, 0.42);
            p.line_segment([hand + Vec2::new(-5.0, -3.0), blade], Stroke::new(2.6, handle_col));
            // Angled metallic shovel scoop with highlight rim.
            let metal = mix(THEME.text_secondary, THEME.accent_info, 0.25);
            let metal_hi = THEME.text_primary.gamma_multiply(0.8);
            p.add(Shape::convex_polygon(
                vec![
                    blade + Vec2::new(-2.0, -4.5),
                    blade + Vec2::new(8.5, -3.0 - 2.0 * lift),
                    blade + Vec2::new(9.5, 4.0 - 2.0 * lift),
                    blade + Vec2::new(-1.5, 4.5),
                ],
                metal,
                Stroke::NONE,
            ));
            p.line_segment(
                [blade + Vec2::new(-1.5, -4.0), blade + Vec2::new(8.0, -2.6 - 2.0 * lift)],
                Stroke::new(1.0, metal_hi),
            );

            if new_year {
                let fade_in = ((sx - 24.0) / 36.0).clamp(0.0, 1.0);
                let fade_out = ((rect.width() - 24.0 - sx) / 36.0).clamp(0.0, 1.0);
                let bubble_alpha = fade_in.min(fade_out);
                if bubble_alpha > 0.02 {
                    draw_bubble(
                        p,
                        feet + Vec2::new(4.0, -s * 2.55),
                        tr!("С Новым годом", "Happy New Year", "新年快乐"),
                        bubble_alpha,
                    );
                }
            }
        }

        // 7. Flying snow clods, powder puffs, and mid/near snowflakes in front of the drift.
        for c in &self.clods {
            c.paint(front_sprites);
        }
        for f in &self.flakes {
            if f.layer >= 1 {
                let (sp, alpha) = if f.layer == 1 {
                    let s = match f.variant % 3 {
                        0 => Sprite::SnowCrystalA,
                        1 => Sprite::SnowCrystalB,
                        _ => Sprite::SoftDot,
                    };
                    (s, 0.64)
                } else {
                    let s = if f.variant % 2 == 0 {
                        Sprite::SnowCrystalA
                    } else {
                        Sprite::SoftDot
                    };
                    (s, 0.42)
                };
                front_sprites.quad(
                    f.pos,
                    f.size,
                    f.size,
                    f.angle,
                    sp,
                    snow_pal.crest_hi.gamma_multiply(alpha),
                );
            }
        }

        // 8. Soft frost tufts nestled along the top card edge corners (subtle frame snow).
        let frost_alpha = (self.tree_snow * 0.65).clamp(0.15, 0.55);
        for (cx, w) in [(rect.left() + 26.0, 44.0), (rect.right() - 28.0, 48.0)] {
            front_sprites.quad_gradient(
                Pos2::new(cx, rect.top() + 2.5),
                w,
                7.5,
                0.0,
                Sprite::SnowClump,
                snow_pal.crest_hi.gamma_multiply(frost_alpha),
                snow_pal.base_shadow.gamma_multiply(frost_alpha * 0.7),
            );
        }

        // 9. New Year luminous garland across the top of the card.
        if new_year {
            draw_garland(
                p,
                front_sprites,
                rect.left() + 8.0,
                rect.right() - 8.0,
                rect.top() + 2.0,
                t,
                wind,
                96.0,
                true,
            );
        }
    }
}

// ========================================================================= AUTUMN

#[derive(Clone, Copy, Debug)]
struct AutumnLeaf {
    pos: Pos2,
    vel: Vec2,
    size: f32,
    angle: f32,
    spin: f32,
    tilt: f32,
    tilt_speed: f32,
    variant: u8,
    resting: bool,
    /// Depth shade 0..1 for resting leaves (deeper leaves sit darker under top leaves).
    depth: f32,
}

#[derive(Clone, Copy, Debug)]
struct RainStreak {
    pos: Pos2,
    speed: f32,
    len: f32,
    alpha: f32,
}

#[derive(Clone, Copy, Debug)]
struct WaterRipple {
    pos: Pos2,
    age: f32,
    max_age: f32,
    max_size: f32,
}

#[derive(Clone, Debug)]
struct AutumnState {
    falling: Vec<AutumnLeaf>,
    heap: Vec<AutumnLeaf>,
    rain: Vec<RainStreak>,
    ripples: Vec<WaterRipple>,
    raker_x: Option<f32>,
    rake_phase: f32,
    rake_cooldown: f32,
}

impl AutumnState {
    fn new(rect: Rect, rng: &mut Rng) -> Self {
        let n_fall = (rect.area() / 6_800.0).clamp(22.0, 44.0) as usize;
        let mut falling = Vec::with_capacity(n_fall);
        for _ in 0..n_fall {
            falling.push(Self::spawn_falling(rect, false, rng));
        }

        // Start with a rich layered blanket of individual resting leaves (zero flat brown bar!).
        let init_heap = (rect.width() / 4.2).clamp(68.0, 102.0) as usize;
        let mut heap = Vec::with_capacity(200);
        for k in 0..init_heap {
            let lx = rng.range(6.0, rect.width() - 6.0);
            let mound = 12.0 + 34.0 * (fbm1(lx * 0.014 + 2.0, 313) * 0.5 + 0.5);
            let y = rect.bottom() - rng.range(4.0, mound);
            heap.push(AutumnLeaf {
                pos: Pos2::new(rect.left() + lx, y),
                vel: Vec2::ZERO,
                size: rng.range(12.0, 18.0),
                angle: rng.range(0.0, TAU),
                spin: 0.0,
                tilt: rng.range(-0.65, 0.65),
                tilt_speed: 0.0,
                variant: (rng.next_u32() % 12) as u8,
                resting: true,
                depth: (k as f32 / init_heap.max(1) as f32).clamp(0.20, 1.0),
            });
        }

        let mut rain = Vec::with_capacity(28);
        for _ in 0..28 {
            rain.push(RainStreak {
                pos: Pos2::new(
                    rect.left() + rng.f32() * rect.width(),
                    rect.top() + rng.f32() * rect.height(),
                ),
                speed: rng.range(260.0, 360.0),
                len: rng.range(14.0, 24.0),
                alpha: rng.range(0.22, 0.45),
            });
        }

        Self {
            falling,
            heap,
            rain,
            ripples: Vec::with_capacity(18),
            raker_x: None,
            rake_phase: 0.0,
            rake_cooldown: 6.0,
        }
    }

    fn spawn_falling(rect: Rect, top_only: bool, rng: &mut Rng) -> AutumnLeaf {
        AutumnLeaf {
            pos: Pos2::new(
                rect.left() + rng.range(-10.0, rect.width() + 10.0),
                if top_only {
                    rect.top() - rng.range(4.0, 24.0)
                } else {
                    rect.top() + rng.f32() * rect.height() * 0.85
                },
            ),
            vel: Vec2::new(rng.range(-12.0, 12.0), rng.range(22.0, 42.0)),
            size: rng.range(11.5, 17.5),
            angle: rng.range(0.0, TAU),
            spin: rng.range(-2.6, 2.6),
            tilt: rng.range(0.0, TAU),
            tilt_speed: rng.range(1.6, 3.8),
            variant: (rng.next_u32() % 12) as u8,
            resting: false,
            depth: 1.0,
        }
    }

    /// Smoothly modulates intermittent autumn rain showers (0 = dry, up to 1 = light drizzle).
    fn rain_intensity(t: f64) -> f32 {
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let raw = fbm1(tf * 0.045 + 12.0, 677) * 0.5 + 0.5;
        ((raw - 0.62) / 0.38).clamp(0.0, 1.0)
    }

    fn on_click(&mut self, _rect: Rect, click: Pos2, rng: &mut Rng) {
        // Clicking creates a playful wind vortex lifting nearby leaves off the pile!
        for l in &mut self.heap {
            let d = l.pos.distance(click);
            if d < 95.0 {
                let k = 1.0 - d / 95.0;
                l.resting = false;
                l.vel = Vec2::new(
                    (l.pos.x - click.x) * 1.4 + rng.range(-45.0, 65.0) * k,
                    rng.range(-140.0, -55.0) * (0.4 + 0.6 * k),
                );
                l.spin = rng.range(-7.0, 7.0);
                l.tilt_speed = rng.range(3.0, 7.5);
            }
        }
    }

    fn step(&mut self, rect: Rect, t: f64, sweep: Option<CursorSweep>, dt: f32, rng: &mut Rng) {
        let wind = WindSample::at(t);
        let rain_k = Self::rain_intensity(t);

        // Estimate local heap ceiling at `x` based on leaf density so the pile grows organically.
        let heap_count = self.heap.len() as f32;
        let max_pile_h = (rect.height() * 0.22).clamp(36.0, 76.0);

        // Update falling leaves.
        let mut landed = Vec::new();
        for l in &mut self.falling {
            let lw = wind.local(l.pos.x, l.pos.y, t);
            let rock = l.tilt.sin() * 24.0;
            l.vel.x += (lw.x + rock - l.vel.x) * (1.65 * dt).min(1.0);
            l.vel.y += ((28.0 + l.tilt.cos().abs() * 16.0) - l.vel.y) * (1.6 * dt).min(1.0);
            // High-Hz segment cursor sweep pushes falling leaves along cursor velocity!
            if let Some(sw) = sweep {
                let delta = offset_from_segment(l.pos, sw.from, sw.to);
                let d2 = delta.length_sq();
                let r = 84.0;
                if d2 > 0.25 && d2 < r * r {
                    let d = d2.sqrt();
                    let k = (1.0 - d / r).powf(1.35);
                    l.vel += (delta / d) * (68.0 * k * dt) + sw.vel * (0.72 * k * (dt * 12.0).min(1.0));
                    l.spin += sw.vel.x * 0.015 * k * dt;
                    l.tilt_speed = (l.tilt_speed + sw.speed * 0.015 * k * dt).min(10.0);
                }
            }
            l.pos += l.vel * dt;
            l.angle = (l.angle + l.spin * dt).rem_euclid(TAU);
            l.tilt = (l.tilt + l.tilt_speed * dt).rem_euclid(TAU);

            if l.pos.x < rect.left() - 16.0 {
                l.pos.x += rect.width() + 32.0;
            } else if l.pos.x > rect.right() + 16.0 {
                l.pos.x -= rect.width() + 32.0;
            }

            let mound_profile = fbm1((l.pos.x - rect.left()) * 0.016 + 2.0, 313) * 0.5 + 0.5;
            let fill = (heap_count / 120.0).clamp(0.15, 1.0);
            let floor_y = rect.bottom() - (4.0 + max_pile_h * fill * (0.45 + 0.55 * mound_profile));
            if l.pos.y >= floor_y {
                if self.heap.len() < 190 {
                    let mut settled = *l;
                    settled.pos.y = floor_y + rng.range(-3.0, 6.0);
                    settled.vel = Vec2::ZERO;
                    settled.resting = true;
                    settled.tilt = rng.range(-0.6, 0.6);
                    settled.depth = (0.45 + 0.55 * fill).clamp(0.2, 1.0);
                    landed.push(settled);
                }
                *l = Self::spawn_falling(rect, true, rng);
            }
        }
        self.heap.extend(landed);

        // Wind gusts lift a few loose top leaves from the heap and tumble them along.
        if wind.gust > 0.48 {
            for l in &mut self.heap {
                if l.resting && l.depth > 0.65 && rng.f32() < wind.gust * 0.025 {
                    l.resting = false;
                    l.vel = Vec2::new(wind.base_x * rng.range(1.2, 2.2), rng.range(-78.0, -28.0));
                    l.spin = rng.range(-6.0, 6.0);
                    l.tilt_speed = rng.range(3.0, 6.5);
                }
            }
        }

        // Trigger the raking colonist once enough leaves have gathered.
        self.rake_cooldown = (self.rake_cooldown - dt).max(0.0);
        if self.raker_x.is_none() && self.rake_cooldown <= 0.0 && self.heap.len() >= 106 {
            self.raker_x = Some(-24.0);
            self.rake_phase = 0.0;
        }

        // Advance raker sweeping leaves into an airborne rolling wave.
        if let Some(rx) = &mut self.raker_x {
            *rx += 44.0 * dt;
            self.rake_phase += 1.35 * dt;
            let rake_world_x = rect.left() + *rx + 22.0 + (self.rake_phase * TAU).sin() * 5.0;
            for l in &mut self.heap {
                let dx = l.pos.x - rake_world_x;
                if dx > -16.0 && dx < 18.0 && l.pos.y > rect.bottom() - max_pile_h - 12.0 {
                    l.resting = false;
                    l.vel = Vec2::new(rng.range(68.0, 145.0), rng.range(-105.0, -32.0));
                    l.spin = rng.range(-8.0, 8.0);
                    l.tilt_speed = rng.range(4.0, 8.0);
                }
            }
            if *rx > rect.width() + 34.0 {
                self.raker_x = None;
                self.rake_cooldown = 8.0;
            }
        }

        // High-Hz segment cursor sweep on resting autumn leaves: swiping right-to-left (or any
        // direction) lifts leaves by inertia and visibly piles them into a raised 3D mound!
        if let Some(sw) = sweep {
            if (rect.contains(sw.from) || rect.contains(sw.to)) && sw.speed > 28.0 {
                let r = 74.0;
                for l in &mut self.heap {
                    let d = offset_from_segment(l.pos, sw.from, sw.to).length();
                    if d < r {
                        let k = (1.0 - d / r).powf(1.2);
                        l.resting = false;
                        l.vel.x += (sw.vel.x * 0.72 * k + rng.range(-18.0, 18.0) * k).clamp(-300.0, 300.0);
                        l.vel.y = (l.vel.y + sw.vel.y * 0.25 * k - (36.0 + sw.speed * 0.14) * k).clamp(-200.0, 40.0);
                        l.spin = (sw.vel.x * 0.025 + rng.range(-4.0, 4.0)).clamp(-12.0, 12.0);
                        l.tilt_speed = rng.range(3.5, 8.5);
                    }
                }
            }
        }

        // Local 16-bin pile density so swept leaves visibly mound higher wherever you push them!
        let mut bins = [0u16; 16];
        let inv_w = 1.0 / rect.width().max(1.0);
        for l in &self.heap {
            if l.resting {
                let b = (((l.pos.x - rect.left()) * inv_w * 16.0).floor() as usize).min(15);
                bins[b] = bins[b].saturating_add(1);
            }
        }

        let raking = self.raker_x.is_some();
        let mut i = 0;
        while i < self.heap.len() {
            let l = &mut self.heap[i];
            if !l.resting {
                l.vel.x += (wind.base_x * 0.65 - l.vel.x) * (1.3 * dt).min(1.0);
                l.vel.y += 175.0 * dt;
                l.pos += l.vel * dt;
                l.angle = (l.angle + l.spin * dt).rem_euclid(TAU);
                l.tilt = (l.tilt + l.tilt_speed * dt).rem_euclid(TAU);
                if raking && (l.pos.x > rect.right() + 20.0 || l.pos.x < rect.left() - 20.0) {
                    self.heap.swap_remove(i);
                    continue;
                }
                if !raking {
                    if l.pos.x < rect.left() + 8.0 {
                        l.pos.x = rect.left() + 8.0;
                        l.vel.x = l.vel.x.abs() * 0.25;
                    } else if l.pos.x > rect.right() - 8.0 {
                        l.pos.x = rect.right() - 8.0;
                        l.vel.x = -l.vel.x.abs() * 0.25;
                    }
                }
                let b = (((l.pos.x - rect.left()) * inv_w * 16.0).floor() as usize).min(15);
                let stack_h = (6.0 + bins[b] as f32 * 2.4).min(max_pile_h);
                let settle_y = rect.bottom() - rng.range(4.0, stack_h);
                if l.pos.y >= settle_y && l.vel.y > 0.0 {
                    l.pos.y = settle_y;
                    l.vel = Vec2::ZERO;
                    l.resting = true;
                    l.depth = (0.35 + (stack_h / max_pile_h) * 0.65).clamp(0.35, 1.0);
                    l.tilt = rng.range(-0.6, 0.6);
                    bins[b] = bins[b].saturating_add(1);
                }
            }
            i += 1;
        }

        // Occasional autumn drizzle & bottom ripples.
        if rain_k > 0.03 {
            let slant = wind.base_x * 0.85;
            for drop in &mut self.rain {
                drop.pos.x += slant * dt;
                drop.pos.y += drop.speed * dt;
                if drop.pos.y >= rect.bottom() - 4.0 {
                    if self.ripples.len() < 16 && rng.f32() < 0.28 * rain_k {
                        self.ripples.push(WaterRipple {
                            pos: Pos2::new(drop.pos.x, rect.bottom() - rng.range(2.0, 7.0)),
                            age: 0.0,
                            max_age: rng.range(0.55, 0.95),
                            max_size: rng.range(14.0, 24.0),
                        });
                    }
                    drop.pos = Pos2::new(
                        rect.left() + rng.range(-20.0, rect.width() + 20.0),
                        rect.top() - rng.range(4.0, 30.0),
                    );
                }
            }
        }
        self.ripples.retain_mut(|r| {
            r.age += dt;
            r.age < r.max_age
        });
    }

    fn paint(&self, p: &Painter, rect: Rect, t: f64, back_sprites: &mut SpriteBatch, front_sprites: &mut SpriteBatch) {
        let wind = WindSample::at(t);
        let rain_k = Self::rain_intensity(t);

        // Soft ground ambient shadow underneath the leaf pile (gives cohesive depth without a solid brown bar).
        let pile_shadow_alpha = (self.heap.len() as f32 / 110.0).clamp(0.15, 0.45);
        for k in 0..7u32 {
            let x = rect.left() + (k as f32 + 0.5) * rect.width() / 7.0;
            back_sprites.quad(
                Pos2::new(x, rect.bottom() - 4.0),
                rect.width() * 0.26,
                26.0,
                0.0,
                Sprite::SoftShadow,
                THEME.bg_dark.gamma_multiply(pile_shadow_alpha),
            );
        }

        // Light autumn rain behind the foreground heap.
        if rain_k > 0.03 {
            let rain_col = mix(THEME.accent_info, THEME.text_secondary, 0.35);
            let slant_angle = (wind.base_x * 0.85).atan2(310.0);
            for drop in &self.rain {
                back_sprites.quad(
                    drop.pos,
                    2.6,
                    drop.len,
                    -slant_angle,
                    Sprite::RainDrop,
                    rain_col.gamma_multiply(drop.alpha * rain_k),
                );
            }
            for r in &self.ripples {
                let q = (r.age / r.max_age).clamp(0.0, 1.0);
                let sz = 4.0 + r.max_size * q;
                back_sprites.quad(
                    r.pos,
                    sz,
                    sz * 0.36,
                    0.0,
                    Sprite::Ripple,
                    rain_col.gamma_multiply((1.0 - q) * 0.42 * rain_k),
                );
            }
        }

        // Individual resting & airborne heap leaves (darker bottom leaves, brighter top leaves).
        for l in &self.heap {
            let shade = if l.resting { 0.55 + 0.45 * l.depth } else { 1.0 };
            paint_leaf_sprite(back_sprites, l, 0.92 * shade, shade);
        }

        if !back_sprites.is_empty() {
            let batch = std::mem::replace(back_sprites, SpriteBatch::new(&atlas(p.ctx())));
            p.add(batch.into_shape());
        }

        // Raking colonist.
        if let Some(rx) = self.raker_x {
            let feet = Pos2::new(rect.left() + rx, rect.bottom() - 5.0);
            let s = 18.5;
            let hand = draw_pawn(
                p,
                front_sprites,
                feet,
                s,
                t,
                wind,
                PawnOutfit::Autumn,
                self.rake_phase * 0.8,
                1.0,
            );
            let sweep = (self.rake_phase * TAU).sin();
            let head = hand + Vec2::new(22.0 + 5.5 * sweep, 12.0 - 2.0 * sweep.abs());
            let handle_col = mix(THEME.accent_amber, THEME.bg_surface, 0.45);
            p.line_segment([hand + Vec2::new(-4.0, -4.0), head], Stroke::new(2.4, handle_col));
            // Rake crossbar and angled tines.
            let tine_col = THEME.text_secondary;
            p.line_segment(
                [head + Vec2::new(-7.0, -1.0), head + Vec2::new(7.0, 1.0)],
                Stroke::new(2.2, handle_col),
            );
            for k in 0..5 {
                let ox = -6.0 + k as f32 * 3.0;
                p.line_segment(
                    [head + Vec2::new(ox, 0.0), head + Vec2::new(ox - 1.5, 5.5)],
                    Stroke::new(1.3, tine_col),
                );
            }
        }

        // Falling foreground leaves.
        for l in &self.falling {
            paint_leaf_sprite(front_sprites, l, 0.82, 1.0);
        }
    }
}

fn paint_leaf_sprite(sprites: &mut SpriteBatch, l: &AutumnLeaf, alpha: f32, shade: f32) {
    let flip = l.tilt.cos();
    let squash = 0.24 + 0.76 * flip.abs();
    let (front, back) = palette::leaf_pair(l.variant as u32);
    let (top, bot) = if flip >= 0.0 { (front, back) } else { (back, front) };
    let top = mix(THEME.bg_dark, top, shade);
    let bot = mix(THEME.bg_dark, bot, shade);
    let sprite = match l.variant % 3 {
        0 => Sprite::LeafMaple,
        1 => Sprite::LeafBirch,
        _ => Sprite::LeafOak,
    };
    sprites.quad_gradient(
        l.pos,
        l.size,
        l.size * squash,
        l.angle,
        sprite,
        top.gamma_multiply(alpha),
        bot.gamma_multiply(alpha),
    );
}

// ========================================================================= SPRING

#[derive(Clone, Copy, Debug)]
struct SpringPetal {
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
    resting: bool,
}

#[derive(Clone, Copy, Debug)]
struct WaterDrop {
    pos: Pos2,
    vel: Vec2,
    life: f32,
}

#[derive(Clone, Debug)]
struct SpringState {
    cycle_t: f32,
    petals: Vec<SpringPetal>,
    can_drops: Vec<WaterDrop>,
    rain: Vec<RainStreak>,
    ripples: Vec<WaterRipple>,
    released_burst: bool,
}

/// Natural asymmetrical wildflower stems clustered across the spring meadow (never an
/// evenly-spaced picket fence!), returning `(x, max_height, root_lean, variant, is_small_daisy)`.
fn spring_flower_layout(rect: Rect) -> Vec<(f32, f32, f32, u32, bool)> {
    let w = (rect.width() - 36.0).max(60.0);
    let left = rect.left() + 18.0;
    type StemSpec = (f32, f32, f32, bool);
    // Four organic clusters leaving open breathing room around the rain puddle (~0.64).
    let clusters: &[(f32, &[StemSpec])] = &[
        (
            0.12,
            &[
                (-16.0, 28.0, -5.5, true),
                (-4.0, 54.0, -2.5, false),
                (9.0, 40.0, 4.5, false),
                (22.0, 22.0, 7.0, true),
            ],
        ),
        (
            0.36,
            &[
                (-11.0, 36.0, -4.5, false),
                (2.0, 62.0, 1.5, false),
                (15.0, 26.0, 6.0, true),
            ],
        ),
        (
            0.78,
            &[
                (-14.0, 24.0, -6.0, true),
                (-2.0, 48.0, -1.5, false),
                (10.0, 58.0, 3.5, false),
                (21.0, 32.0, 7.5, false),
            ],
        ),
        (0.92, &[(-7.0, 34.0, -4.0, false), (5.0, 22.0, 4.5, true)]),
    ];
    let mut out = Vec::with_capacity(14);
    let mut idx = 0u32;
    for &(frac, stems) in clusters {
        let cx = left + frac * w;
        for &(dx, h, lean, small) in stems {
            let x = (cx + dx).clamp(rect.left() + 14.0, rect.right() - 14.0);
            out.push((x, h, lean, idx, small));
            idx += 1;
        }
    }
    out
}

impl SpringState {
    fn new(rect: Rect, rng: &mut Rng) -> Self {
        let mut petals = Vec::with_capacity(48);
        for _ in 0..18 {
            petals.push(Self::spawn_ambient_petal(rect, false, rng));
        }
        let mut rain = Vec::with_capacity(24);
        for _ in 0..24 {
            rain.push(RainStreak {
                pos: Pos2::new(
                    rect.left() + rng.f32() * rect.width(),
                    rect.top() + rng.f32() * rect.height(),
                ),
                speed: rng.range(240.0, 330.0),
                len: rng.range(12.0, 20.0),
                alpha: rng.range(0.22, 0.42),
            });
        }
        Self {
            // Start slightly into bloom growth so early frames already have lively sprouts.
            cycle_t: 4.0,
            petals,
            can_drops: Vec::with_capacity(24),
            rain,
            ripples: Vec::with_capacity(20),
            released_burst: false,
        }
    }

    fn spawn_ambient_petal(rect: Rect, from_edge: bool, rng: &mut Rng) -> SpringPetal {
        SpringPetal {
            pos: Pos2::new(
                if from_edge {
                    rect.left() - rng.range(4.0, 16.0)
                } else {
                    rect.left() + rng.f32() * rect.width()
                },
                rect.top() + rng.f32() * rect.height() * 0.85,
            ),
            vel: Vec2::new(rng.range(14.0, 32.0), rng.range(10.0, 22.0)),
            size: rng.range(7.0, 11.5),
            angle: rng.range(0.0, TAU),
            spin: rng.range(-2.5, 2.5),
            tilt: rng.range(0.0, TAU),
            tilt_speed: rng.range(1.8, 4.2),
            variant: (rng.next_u32() % 6) as u8,
            life: 0.0,
            max_life: 0.0, // 0 = persistent ambient petal
            resting: false,
        }
    }

    fn shower_intensity(t: f64) -> f32 {
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let raw = fbm1(tf * 0.055 + 29.0, 743) * 0.5 + 0.5;
        ((raw - 0.58) / 0.42).clamp(0.0, 1.0)
    }

    fn on_click(&mut self, rect: Rect, click: Pos2, rng: &mut Rng) {
        // Add a splash ripple at the puddle level + a cheerful flurry of floating blossom petals.
        self.ripples.push(WaterRipple {
            pos: Pos2::new(click.x, (rect.bottom() - 6.0).min(click.y.max(rect.bottom() - 26.0))),
            age: 0.0,
            max_age: 0.9,
            max_size: 28.0,
        });
        for _ in 0..8 {
            if self.petals.len() >= 64 {
                break;
            }
            let ang = rng.range(0.0, TAU);
            let spd = rng.range(24.0, 72.0);
            self.petals.push(SpringPetal {
                pos: click,
                vel: Vec2::angled(ang) * spd + Vec2::new(15.0, -25.0),
                size: rng.range(7.0, 11.0),
                angle: rng.range(0.0, TAU),
                spin: rng.range(-5.0, 5.0),
                tilt: rng.range(0.0, TAU),
                tilt_speed: rng.range(3.0, 6.5),
                variant: (rng.next_u32() % 6) as u8,
                life: rng.range(1.8, 3.0),
                max_life: 3.0,
                resting: false,
            });
        }
    }

    fn step(&mut self, rect: Rect, t: f64, sweep: Option<CursorSweep>, dt: f32, rng: &mut Rng) {
        const CYCLE: f32 = 22.0;
        let prev_ph = self.cycle_t / CYCLE;
        self.cycle_t = (self.cycle_t + dt).rem_euclid(CYCLE);
        let ph = self.cycle_t / CYCLE;
        if ph < prev_ph {
            self.released_burst = false;
        }

        let wind = WindSample::at(t);
        let ground = rect.bottom() - 7.0;

        // Release real petals from every clustered flower when the breeze lifts them around ph ≈ 0.78!
        if ph >= 0.78 && !self.released_burst {
            self.released_burst = true;
            for (x, h, lean, k, _) in spring_flower_layout(rect) {
                for _ in 0..3 {
                    if self.petals.len() >= 68 {
                        break;
                    }
                    self.petals.push(SpringPetal {
                        pos: Pos2::new(x + lean + rng.range(-5.0, 5.0), ground - h + rng.range(-4.0, 4.0)),
                        vel: Vec2::new(rng.range(26.0, 70.0) + wind.base_x.max(0.0), rng.range(-52.0, -18.0)),
                        size: rng.range(6.8, 10.2),
                        angle: rng.range(0.0, TAU),
                        spin: rng.range(-5.0, 5.0),
                        tilt: rng.range(0.0, TAU),
                        tilt_speed: rng.range(2.8, 6.0),
                        variant: (k % 6) as u8,
                        life: rng.range(2.0, 3.4),
                        max_life: 3.4,
                        resting: false,
                    });
                }
            }
        }

        // Spawn water droplets from the colonist's watering can during ph 0.02..0.38.
        if (0.02..0.38).contains(&ph) && self.can_drops.len() < 22 && rng.f32() < 0.65 {
            let walk_prog = (ph - 0.02) / 0.36;
            let px = rect.left() - 22.0 + (rect.width() + 44.0) * walk_prog;
            let spout = Pos2::new(px + 25.0, ground - 21.0);
            self.can_drops.push(WaterDrop {
                pos: spout,
                vel: Vec2::new(rng.range(18.0, 38.0), rng.range(-12.0, 8.0)),
                life: 0.75,
            });
        }
        self.can_drops.retain_mut(|d| {
            d.life -= dt;
            d.vel.y += 220.0 * dt;
            d.pos += d.vel * dt;
            if d.pos.y >= ground {
                if self.ripples.len() < 18 {
                    self.ripples.push(WaterRipple {
                        pos: Pos2::new(d.pos.x, ground + 1.0),
                        age: 0.0,
                        max_age: 0.45,
                        max_size: 11.0,
                    });
                }
                return false;
            }
            d.life > 0.0
        });

        // Update ambient, burst, and resting meadow petals (with hover-only momentum sweeping!).
        let mut rest_count = self.petals.iter().filter(|p| p.resting).count();
        let mut i = 0;
        while i < self.petals.len() {
            let pt = &mut self.petals[i];
            if let Some(sw) = sweep {
                let delta = offset_from_segment(pt.pos, sw.from, sw.to);
                let d2 = delta.length_sq();
                let r = 82.0;
                if d2 < r * r && sw.speed > 26.0 {
                    let d = d2.sqrt().max(0.5);
                    let k = (1.0 - d / r).powf(1.3);
                    if pt.resting {
                        pt.resting = false;
                        rest_count = rest_count.saturating_sub(1);
                        pt.vel = Vec2::new(
                            sw.vel.x * 0.72 * k + rng.range(-16.0, 16.0) * k,
                            -rng.range(36.0, 95.0) * k,
                        );
                        pt.spin = (sw.vel.x * 0.025 + rng.range(-4.0, 4.0)).clamp(-12.0, 12.0);
                    } else {
                        pt.vel += (delta / d) * (66.0 * k * dt) + sw.vel * (0.72 * k * (dt * 12.0).min(1.0));
                        pt.spin += sw.vel.x * 0.015 * k * dt;
                    }
                }
            }
            if pt.resting {
                i += 1;
                continue;
            }
            let lw = wind.local(pt.pos.x, pt.pos.y, t);
            let flutter = pt.tilt.sin() * 16.0;
            pt.vel.x += (lw.x + 14.0 + flutter - pt.vel.x) * (1.8 * dt).min(1.0);
            pt.vel.y += ((14.0 + pt.tilt.cos().abs() * 12.0) - pt.vel.y) * (1.6 * dt).min(1.0);
            pt.pos += pt.vel * dt;
            pt.angle = (pt.angle + pt.spin * dt).rem_euclid(TAU);
            pt.tilt = (pt.tilt + pt.tilt_speed * dt).rem_euclid(TAU);

            if pt.max_life > 0.0 {
                // Settle fallen burst petals softly on the spring meadow so users can sweep them into drifts!
                if pt.pos.y >= ground - rng.range(1.0, 10.0) && rest_count < 42 {
                    pt.pos.x = pt.pos.x.clamp(rect.left() + 8.0, rect.right() - 8.0);
                    pt.pos.y = ground - rng.range(1.0, 9.0);
                    pt.vel = Vec2::ZERO;
                    pt.resting = true;
                    pt.life = pt.max_life;
                    rest_count += 1;
                    i += 1;
                    continue;
                }
                pt.life -= dt;
                if pt.life <= 0.0 {
                    self.petals.swap_remove(i);
                    continue;
                }
            } else {
                if pt.pos.x > rect.right() + 14.0 {
                    pt.pos.x = rect.left() - 12.0;
                } else if pt.pos.x < rect.left() - 14.0 {
                    pt.pos.x = rect.right() + 12.0;
                }
                if pt.pos.y > rect.bottom() + 10.0 {
                    *pt = Self::spawn_ambient_petal(rect, false, rng);
                    pt.pos.y = rect.top() - 8.0;
                }
            }
            i += 1;
        }

        // Intermittent spring shower & puddle ripples.
        let rain_k = Self::shower_intensity(t);
        if rain_k > 0.04 {
            let slant = wind.base_x * 0.7;
            for drop in &mut self.rain {
                drop.pos.x += slant * dt;
                drop.pos.y += drop.speed * dt;
                if drop.pos.y >= ground {
                    if self.ripples.len() < 18 && rng.f32() < 0.32 * rain_k {
                        self.ripples.push(WaterRipple {
                            pos: Pos2::new(drop.pos.x, ground + rng.range(-1.0, 3.0)),
                            age: 0.0,
                            max_age: rng.range(0.50, 0.88),
                            max_size: rng.range(13.0, 24.0),
                        });
                    }
                    drop.pos = Pos2::new(
                        rect.left() + rng.range(-18.0, rect.width() + 18.0),
                        rect.top() - rng.range(4.0, 26.0),
                    );
                }
            }
        }
        self.ripples.retain_mut(|r| {
            r.age += dt;
            r.age < r.max_age
        });
    }

    fn paint(&self, p: &Painter, rect: Rect, t: f64, back_sprites: &mut SpriteBatch, front_sprites: &mut SpriteBatch) {
        const CYCLE: f32 = 22.0;
        let ph = self.cycle_t / CYCLE;
        let wind = WindSample::at(t);
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let ground = rect.bottom() - 7.0;
        let rain_k = Self::shower_intensity(t);

        // 1. Soft anti-aliased rolling moss/meadow hill at the bottom (smooth undulating ground).
        let steps = ((rect.width() / 4.0).ceil() as usize).max(16);
        let mut soil = Mesh::default();
        let top_moss = mix(THEME.accent_emerald, THEME.bg_surface, 0.58);
        let mid_moss = mix(THEME.accent_emerald, THEME.bg_dark, 0.76);
        let bot_earth = mix(THEME.bg_dark, THEME.accent_amber, 0.07);
        let moss_clear = Color32::from_rgba_unmultiplied(top_moss.r(), top_moss.g(), top_moss.b(), 0);
        for i in 0..=steps {
            let u = i as f32 / steps as f32;
            let x = rect.left() + u * rect.width();
            let h = 9.0 + 7.5 * (fbm1(u * 2.8 + 1.1, 431) * 0.5 + 0.5);
            let y_top = rect.bottom() - h;
            let y_mid = rect.bottom() - h * 0.45;
            soil.colored_vertex(Pos2::new(x, y_top - 2.2), moss_clear);
            soil.colored_vertex(Pos2::new(x, y_top), top_moss);
            soil.colored_vertex(Pos2::new(x, y_mid), mid_moss);
            soil.colored_vertex(Pos2::new(x, rect.bottom()), bot_earth);
            if i > 0 {
                let k = (i as u32) * 4;
                let prev = k - 4;
                for band in 0..3u32 {
                    soil.add_triangle(prev + band, prev + band + 1, k + band);
                    soil.add_triangle(prev + band + 1, k + band, k + band + 1);
                }
            }
        }
        p.add(Shape::mesh(soil));

        // Subtle rainwater puddle reflection near center-right during/after showers.
        let puddle_x = rect.center().x + rect.width() * 0.14;
        back_sprites.quad(
            Pos2::new(puddle_x, ground + 1.5),
            68.0,
            10.0,
            0.0,
            Sprite::SoftGlow,
            THEME.accent_info.gamma_multiply(0.14 + 0.14 * rain_k),
        );

        // Passing spring rain streaks & puddle ripples.
        let water_col = mix(THEME.accent_info, THEME.text_primary, 0.25);
        if rain_k > 0.04 {
            let slant_angle = (wind.base_x * 0.7).atan2(280.0);
            for drop in &self.rain {
                back_sprites.quad(
                    drop.pos,
                    2.4,
                    drop.len,
                    -slant_angle,
                    Sprite::RainDrop,
                    water_col.gamma_multiply(drop.alpha * rain_k),
                );
            }
        }
        for r in &self.ripples {
            let q = (r.age / r.max_age).clamp(0.0, 1.0);
            let sz = 4.0 + r.max_size * q;
            back_sprites.quad(
                r.pos,
                sz,
                sz * 0.34,
                0.0,
                Sprite::Ripple,
                water_col.gamma_multiply((1.0 - q) * 0.52),
            );
        }
        if !back_sprites.is_empty() {
            let batch = std::mem::replace(back_sprites, SpriteBatch::new(&atlas(p.ctx())));
            p.add(batch.into_shape());
        }

        // 2. Organic clumped grass tufts (varying spacing, height, and natural outward fan —
        //    never a mechanical comb of evenly spaced vertical ticks!).
        let grass_deep = mix(THEME.accent_emerald, THEME.bg_dark, 0.60);
        let grass_base = mix(THEME.accent_emerald, THEME.bg_surface, 0.42);
        let grass_tip = mix(THEME.accent_emerald, THEME.accent_amber, 0.22);
        let n_tufts = ((rect.width() / 24.0) as u32).clamp(6, 26);
        for ti in 0..n_tufts {
            let jitter = (rnd(ti, 519) - 0.5) * 0.65;
            let u = ((ti as f32 + 0.5 + jitter) / n_tufts as f32).clamp(0.03, 0.97);
            // Leave a calm mossy clearing around the rainwater puddle (~0.64).
            if (u - 0.64).abs() < 0.06 {
                continue;
            }
            let cx = rect.left() + u * rect.width();
            let hill_y = rect.bottom() - (7.5 + 6.0 * (fbm1(u * 2.8 + 1.1, 431) * 0.5 + 0.5));
            let blades = 2 + (ti % 3);
            for b in 0..blades {
                let k = ti * 7 + b;
                let fan_frac = if blades > 1 {
                    b as f32 / (blades - 1) as f32 - 0.5
                } else {
                    0.0
                };
                let bx = cx + fan_frac * (4.0 + 3.0 * rnd(k, 520));
                let gh = (6.5 + 15.5 * rnd(k, 521)) * (1.0 - fan_frac.abs() * 0.35);
                let natural_arch = fan_frac * (6.0 + 5.0 * rnd(k, 522));
                let wave_bend =
                    fbm1(bx * 0.016 - tf * 0.52, 523) * (3.5 + 5.5 * wind.gust) + wind.base_x * 0.12 + natural_arch;
                let p0 = Pos2::new(bx, hill_y + 3.0);
                let p1 = Pos2::new(bx + wave_bend * 0.26, hill_y - gh * 0.40);
                let p2 = Pos2::new(bx + wave_bend * 0.66, hill_y - gh * 0.76);
                let p3 = Pos2::new(bx + wave_bend, hill_y - gh);
                let base_c = if b == 0 { grass_deep } else { grass_base };
                p.add(Shape::line(vec![p0, p1, p2], Stroke::new(1.4, base_c)));
                p.add(Shape::line(
                    vec![p2, p3],
                    Stroke::new(0.95, grass_tip.gamma_multiply(0.85)),
                ));
            }
        }

        // 3. Clustered asymmetrical wildflowers: gracefully arching stems, veined leaves, varied
        //    heights, and mixed open 5-petal blooms & companion meadow daisies.
        let wilt = smoothstep((ph - 0.88) / 0.10);
        let stem_col = mix(THEME.accent_emerald, THEME.bg_surface, 0.28);
        for (x, max_h, root_lean, k, is_small) in spring_flower_layout(rect) {
            let grow = smoothstep((ph - 0.06 - (k % 5) as f32 * 0.022) / 0.30) * (1.0 - wilt);
            if grow <= 0.02 {
                continue;
            }
            let u = ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
            let root_y = rect.bottom() - (7.5 + 6.0 * (fbm1(u * 2.8 + 1.1, 431) * 0.5 + 0.5));
            let h = max_h * grow;
            let wind_sway = (fbm1(x * 0.015 - tf * 0.5, 541) * (4.5 + 6.5 * wind.gust) + wind.base_x * 0.14) * grow;
            let bend = root_lean * grow + wind_sway;
            let p0 = Pos2::new(x, root_y + 2.0);
            let p1 = Pos2::new(x + bend * 0.24, root_y - h * 0.36);
            let p2 = Pos2::new(x + bend * 0.64, root_y - h * 0.72);
            let top = Pos2::new(x + bend, root_y - h);
            let stem_w = if is_small { 1.35 } else { 1.85 };
            p.add(Shape::line(vec![p0, p1, p2, top], Stroke::new(stem_w, stem_col)));

            // Pair of asymmetrically placed veined stem leaves.
            if grow > 0.35 && !is_small {
                let l_sz = 11.0 * grow;
                let leaf_col = mix(THEME.accent_emerald, THEME.bg_surface, 0.20);
                front_sprites.quad(
                    p1 + Vec2::new(-5.5 * grow, 1.0),
                    l_sz,
                    l_sz * 0.52,
                    -2.45 + bend * 0.025,
                    Sprite::LeafBirch,
                    leaf_col,
                );
                front_sprites.quad(
                    p2 + Vec2::new(5.5 * grow, 2.5 * grow),
                    l_sz * 0.9,
                    l_sz * 0.48,
                    -0.62 + bend * 0.025,
                    Sprite::LeafBirch,
                    leaf_col,
                );
            }

            // Staged bud -> cup -> full 5-petal blossom -> bare center after wind carries petals off.
            let phase_off = (k % 4) as f32 * 0.018;
            let bud = smoothstep((ph - 0.34 - phase_off) / 0.10) * (1.0 - wilt);
            let open = smoothstep((ph - 0.44 - phase_off) / 0.16);
            let shed = smoothstep((ph - 0.77) / 0.08);
            let petal_presence = (open * (1.0 - shed)).clamp(0.0, 1.0);
            let bloom_scale = if is_small { 0.72 } else { 1.0 };

            if bud > 0.02 {
                let (c_hi, c_lo) = palette::petal_pair(k + 1);
                if petal_presence < 0.12 && shed < 0.5 {
                    front_sprites.quad_gradient(
                        top + Vec2::new(0.0, -2.0 * bud),
                        6.2 * bud * bloom_scale,
                        8.8 * bud * bloom_scale,
                        -PI * 0.5 + bend * 0.03,
                        Sprite::Petal,
                        c_hi,
                        c_lo,
                    );
                } else if petal_presence > 0.02 {
                    let radius = (2.8 + 4.4 * open) * petal_presence * bloom_scale;
                    let p_len = (6.2 + 4.8 * open) * petal_presence * bloom_scale;
                    let p_wid = (4.4 + 3.0 * open) * petal_presence * bloom_scale;
                    let base_ang = rnd(k, 2) * TAU + bend * 0.02;
                    for j in 0..5u32 {
                        let a = base_ang + j as f32 / 5.0 * TAU;
                        let pos = top + Vec2::angled(a) * radius;
                        front_sprites.quad_gradient(pos, p_len, p_wid, a, Sprite::Petal, c_hi, c_lo);
                    }
                }
                if open > 0.25 {
                    let center_r = (2.5 * open * bloom_scale * (1.0 - wilt * 0.8)).max(0.8);
                    p.circle_filled(top, center_r, THEME.accent_amber);
                    p.circle_filled(
                        top + Vec2::new(-0.5, -0.5),
                        center_r * 0.45,
                        THEME.text_primary.gamma_multiply(0.72),
                    );
                }
            }
        }

        // 4. Watering colonist walking across during early growth phase.
        if (0.02..0.40).contains(&ph) {
            let walk_prog = (ph - 0.02) / 0.38;
            let feet = Pos2::new(rect.left() - 22.0 + (rect.width() + 44.0) * walk_prog, ground + 1.0);
            let s = 18.5;
            let hand = draw_pawn(
                p,
                front_sprites,
                feet,
                s,
                t,
                wind,
                PawnOutfit::Spring,
                walk_prog * 7.5,
                1.0,
            );
            let can = hand + Vec2::new(8.0, 2.0);
            let can_col = mix(THEME.accent_info, THEME.bg_surface, 0.22);
            p.rect_filled(
                Rect::from_center_size(can, Vec2::new(12.0, 9.0)),
                egui::CornerRadius::same(2),
                can_col,
            );
            p.line_segment(
                [can + Vec2::new(5.0, 0.0), can + Vec2::new(13.0, -5.0)],
                Stroke::new(2.0, can_col),
            );
            p.circle_filled(can + Vec2::new(13.5, -5.5), 2.2, THEME.text_secondary);
        }

        // Watering droplets + fluttering 3D petals.
        for d in &self.can_drops {
            front_sprites.quad(
                d.pos,
                3.0,
                6.5,
                d.vel.x.atan2(d.vel.y),
                Sprite::RainDrop,
                water_col.gamma_multiply(0.82),
            );
        }
        for pt in &self.petals {
            let alpha = if pt.max_life > 0.0 {
                (pt.life / pt.max_life).clamp(0.0, 1.0) * 0.85
            } else {
                0.72
            };
            let squash = 0.28 + 0.72 * pt.tilt.cos().abs();
            let (hi, lo) = palette::petal_pair(pt.variant as u32);
            front_sprites.quad_gradient(
                pt.pos,
                pt.size,
                pt.size * 0.68 * squash,
                pt.angle,
                Sprite::Petal,
                hi.gamma_multiply(alpha),
                lo.gamma_multiply(alpha),
            );
        }
    }
}

// ========================================================================= SUMMER

#[derive(Clone, Copy, Debug)]
struct SummerFirefly {
    pos: Pos2,
    vel: Vec2,
    phase: f32,
    speed: f32,
    size: f32,
}

#[derive(Clone, Copy, Debug)]
struct SummerButterfly {
    pos: Pos2,
    vel: Vec2,
    flap_phase: f32,
    flap_speed: f32,
    size: f32,
    variant: u8,
}

#[derive(Clone, Debug)]
struct SummerState {
    fireflies: Vec<SummerFirefly>,
    butterflies: Vec<SummerButterfly>,
    attract: Option<(Pos2, f32)>,
}

impl SummerState {
    fn new(rect: Rect, rng: &mut Rng) -> Self {
        let n = (rect.area() / 8_500.0).clamp(12.0, 26.0) as usize;
        let mut fireflies = Vec::with_capacity(n);
        for _ in 0..n {
            fireflies.push(SummerFirefly {
                pos: Pos2::new(
                    rect.left() + rng.range(0.08, 0.92) * rect.width(),
                    rect.top() + rng.range(0.14, 0.86) * rect.height(),
                ),
                vel: Vec2::ZERO,
                phase: rng.range(0.0, TAU),
                speed: rng.range(0.55, 1.15),
                size: rng.range(4.2, 6.8),
            });
        }
        let butterflies = vec![
            SummerButterfly {
                pos: Pos2::new(rect.center().x - 35.0, rect.bottom() - 72.0),
                vel: Vec2::new(26.0, -8.0),
                flap_phase: 0.2,
                flap_speed: 2.9,
                size: 10.2,
                variant: 0,
            },
            SummerButterfly {
                pos: Pos2::new(rect.center().x + 48.0, rect.top() + rect.height() * 0.34),
                vel: Vec2::new(-22.0, 6.0),
                flap_phase: 0.72,
                flap_speed: 3.3,
                size: 9.0,
                variant: 1,
            },
        ];
        Self {
            fireflies,
            butterflies,
            attract: None,
        }
    }

    fn on_click(&mut self, click: Pos2) {
        self.attract = Some((click, 2.2));
        for b in &mut self.butterflies {
            let dir = (b.pos - click).normalized();
            b.vel += dir * 32.0 + Vec2::new(0.0, -24.0);
        }
    }

    fn step(&mut self, rect: Rect, t: f64, pointer: Option<Pos2>, dt: f32, _rng: &mut Rng) {
        let tf = (t.rem_euclid(36_000.0)) as f32;
        if let Some((_, timer)) = &mut self.attract {
            *timer -= dt;
            if *timer <= 0.0 {
                self.attract = None;
            }
        }

        // Curl-noise meandering fireflies!
        for ff in &mut self.fireflies {
            let flow = curl2(ff.pos.x * 0.0065 + ff.phase * 0.35, ff.pos.y * 0.0065 - tf * 0.12, 811);
            let mut desired = flow * (28.0 * ff.speed);

            // Gently beckon toward recent click ripple or hover cursor.
            if let Some((target, _)) = self.attract {
                let to = target - ff.pos;
                let dist = to.length();
                if dist > 18.0 && dist < 170.0 {
                    desired += (to / dist) * 34.0;
                }
            } else if let Some(cursor) = pointer {
                let to = cursor - ff.pos;
                let dist = to.length();
                if dist > 24.0 && dist < 110.0 {
                    desired += (to / dist) * 16.0;
                }
            }

            // Soft box-keeping margins so fireflies stay gracefully inside the card.
            let m = 26.0;
            if ff.pos.x < rect.left() + m {
                desired.x += 28.0;
            } else if ff.pos.x > rect.right() - m {
                desired.x -= 28.0;
            }
            if ff.pos.y < rect.top() + m {
                desired.y += 24.0;
            } else if ff.pos.y > rect.bottom() - 28.0 {
                desired.y -= 28.0;
            }

            ff.vel += (desired - ff.vel) * (2.2 * dt).min(1.0);
            ff.pos += ff.vel * dt;
        }

        // Smooth noise-steered gliding butterflies.
        let home = Pos2::new(rect.center().x, rect.bottom() - 88.0);
        for (idx, b) in self.butterflies.iter_mut().enumerate() {
            let flow = curl2(b.pos.x * 0.005 + idx as f32 * 5.0, b.pos.y * 0.005 + tf * 0.14, 887);
            let anchor = if idx == 0 {
                home
            } else {
                Pos2::new(rect.center().x, rect.top() + rect.height() * 0.36)
            };
            let pull = (anchor - b.pos) * 0.28;
            let desired = flow * 42.0 + pull;
            b.vel += (desired - b.vel) * (1.6 * dt).min(1.0);
            let spd = b.vel.length();
            if spd > 64.0 {
                b.vel *= 64.0 / spd;
            } else if spd < 14.0 {
                b.vel = b.vel.normalized() * 14.0;
            }
            b.pos += b.vel * dt;
            b.pos.x = b.pos.x.clamp(rect.left() + 18.0, rect.right() - 18.0);
            b.pos.y = b.pos.y.clamp(rect.top() + 24.0, rect.bottom() - 36.0);
            b.flap_phase = (b.flap_phase + b.flap_speed * dt).rem_euclid(1.0);
        }
    }

    fn paint_sky(&self, p: &Painter, rect: Rect) {
        // Subtle warm twilight horizon gradient near the lower third of the card.
        let mut sky = Mesh::default();
        let top_col = Color32::TRANSPARENT;
        let horizon = mix(THEME.accent_amber, THEME.accent_info, 0.38).gamma_multiply(0.065);
        let y0 = rect.top() + rect.height() * 0.45;
        let y1 = rect.bottom();
        sky.colored_vertex(Pos2::new(rect.left(), y0), top_col);
        sky.colored_vertex(Pos2::new(rect.right(), y0), top_col);
        sky.colored_vertex(Pos2::new(rect.right(), y1), horizon);
        sky.colored_vertex(Pos2::new(rect.left(), y1), horizon);
        sky.add_triangle(0, 1, 2);
        sky.add_triangle(0, 2, 3);
        p.add(Shape::mesh(sky));
    }

    fn paint(&self, p: &Painter, rect: Rect, t: f64, back_sprites: &mut SpriteBatch, front_sprites: &mut SpriteBatch) {
        let wind = WindSample::at(t);
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let ground = rect.bottom() - 8.0;

        // Soft rolling twilight meadow hill + organic clumped grass tufts (no mechanical comb!).
        let steps = ((rect.width() / 5.0).ceil() as usize).max(16);
        let mut hill = Mesh::default();
        let hill_top = mix(THEME.accent_emerald, THEME.bg_surface, 0.72);
        let hill_bot = mix(THEME.bg_dark, THEME.accent_emerald, 0.06);
        let hill_clear = Color32::from_rgba_unmultiplied(hill_top.r(), hill_top.g(), hill_top.b(), 0);
        for i in 0..=steps {
            let u = i as f32 / steps as f32;
            let x = rect.left() + u * rect.width();
            // Gentle rise in the center supporting the sleeping colonist's bedroll.
            let knoll = (1.0 - ((u - 0.5) * 2.2).powi(2)).max(0.0) * 5.0;
            let h = 6.0 + knoll + 4.0 * (fbm1(u * 2.4 + 2.3, 613) * 0.5 + 0.5);
            let y_top = rect.bottom() - h;
            hill.colored_vertex(Pos2::new(x, y_top - 2.2), hill_clear);
            hill.colored_vertex(Pos2::new(x, y_top), hill_top);
            hill.colored_vertex(Pos2::new(x, rect.bottom()), hill_bot);
            if i > 0 {
                let k = (i as u32) * 3;
                let prev = k - 3;
                hill.add_triangle(prev, prev + 1, k);
                hill.add_triangle(prev + 1, k, k + 1);
                hill.add_triangle(prev + 1, prev + 2, k + 1);
                hill.add_triangle(prev + 2, k + 1, k + 2);
            }
        }
        p.add(Shape::mesh(hill));

        let grass_deep = mix(THEME.accent_emerald, THEME.bg_dark, 0.66);
        let grass_col = mix(THEME.accent_emerald, THEME.bg_surface, 0.56);
        let n_tufts = ((rect.width() / 28.0) as u32).clamp(6, 22);
        for ti in 0..n_tufts {
            let jitter = (rnd(ti, 615) - 0.5) * 0.6;
            let u = ((ti as f32 + 0.5 + jitter) / n_tufts as f32).clamp(0.03, 0.97);
            // Keep grass shorter/sparser right underneath the sleeping blanket.
            if (u - 0.5).abs() < 0.11 {
                continue;
            }
            let cx = rect.left() + u * rect.width();
            let knoll = (1.0 - ((u - 0.5) * 2.2).powi(2)).max(0.0) * 5.0;
            let hill_y = rect.bottom() - (5.0 + knoll + 4.0 * (fbm1(u * 2.4 + 2.3, 613) * 0.5 + 0.5));
            let blades = 2 + (ti % 3);
            for b in 0..blades {
                let k = ti * 7 + b;
                let fan = if blades > 1 {
                    b as f32 / (blades - 1) as f32 - 0.5
                } else {
                    0.0
                };
                let bx = cx + fan * 5.5;
                let gh = (6.0 + 13.0 * rnd(k, 617)) * (1.0 - fan.abs() * 0.3);
                let arch = fan * 6.5;
                let bend = fbm1(bx * 0.018 - tf * 0.32, 619) * 3.5 + wind.base_x * 0.08 + arch;
                let p0 = Pos2::new(bx, hill_y + 2.5);
                let p1 = Pos2::new(bx + bend * 0.30, hill_y - gh * 0.45);
                let p2 = Pos2::new(bx + bend * 0.68, hill_y - gh * 0.78);
                let p3 = Pos2::new(bx + bend, hill_y - gh);
                p.add(Shape::line(vec![p0, p1, p2], Stroke::new(1.3, grass_deep)));
                p.add(Shape::line(vec![p2, p3], Stroke::new(0.95, grass_col)));
            }
        }

        // Click golden ripple if active.
        if let Some((pos, timer)) = self.attract {
            let q = 1.0 - (timer / 2.2).clamp(0.0, 1.0);
            let sz = 10.0 + 48.0 * q;
            back_sprites.quad(
                pos,
                sz,
                sz,
                0.0,
                Sprite::Ripple,
                THEME.accent_amber.gamma_multiply((1.0 - q) * 0.40),
            );
        }

        // Sleeping colonist on woven blanket.
        draw_sleeping_pawn(p, back_sprites, rect.center().x, ground, t);
        if !back_sprites.is_empty() {
            let batch = std::mem::replace(back_sprites, SpriteBatch::new(&atlas(p.ctx())));
            p.add(batch.into_shape());
        }

        // Curl-noise wandering fireflies with soft bioluminescent halo + warm pinpoint core.
        let ff_col = palette::firefly_color();
        for ff in &self.fireflies {
            let blink = ((tf * (0.65 * ff.speed) + ff.phase).sin() * 0.5 + 0.5).powi(3);
            let glow_sz = ff.size * (3.2 + 2.2 * blink);
            let core_col = mix(ff_col, THEME.text_primary, 0.50 * blink);
            front_sprites.quad(
                ff.pos,
                glow_sz,
                glow_sz,
                0.0,
                Sprite::SoftGlow,
                ff_col.gamma_multiply(0.08 + 0.36 * blink),
            );
            front_sprites.quad(
                ff.pos,
                ff.size * (0.85 + 0.50 * blink),
                ff.size * (0.85 + 0.50 * blink),
                0.0,
                Sprite::FireflyCore,
                core_col.gamma_multiply(0.24 + 0.72 * blink),
            );
        }

        // Graceful articulated butterflies with realistic wing-flap foreshortening.
        for b in &self.butterflies {
            let heading = b.vel.y.atan2(b.vel.x);
            let flap = (b.flap_phase * TAU).sin() * 0.5 + 0.5;
            let (pri, acc) = if b.variant == 0 {
                (THEME.accent_amber, THEME.accent_rose)
            } else {
                (THEME.accent_info, THEME.accent_cyan)
            };
            draw_butterfly(p, front_sprites, b.pos, b.size, heading, flap, pri, acc, 0.90);
        }
    }
}

#[inline]
fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Workshop column changes size and moves with the window: the leaf heap and the
    /// petals on the ground stay on its bottom, nothing is left outside it.
    #[test]
    fn the_scene_follows_a_resized_column() {
        let small = Rect::from_min_size(Pos2::new(900.0, 150.0), Vec2::new(320.0, 480.0));
        let mut st = SceneState::new(Season::Autumn, small, 0.0);
        // Spring petals lying on the ground, as after a while of falling.
        for petal in st.spring.petals.iter_mut().take(5) {
            petal.resting = true;
            petal.pos.y = small.bottom() - 4.0;
        }
        let heap: Vec<f32> = st.autumn.heap.iter().map(|l| small.bottom() - l.pos.y).collect();
        assert!(!heap.is_empty());

        let big = Rect::from_min_size(Pos2::new(1240.0, 150.0), Vec2::new(420.0, 700.0));
        st.follow(big);
        for (leaf, was) in st.autumn.heap.iter().zip(&heap) {
            assert!((big.bottom() - leaf.pos.y - was).abs() < 0.01);
            assert!(big.x_range().contains(leaf.pos.x), "{}", leaf.pos.x);
        }
        for petal in st.spring.petals.iter().filter(|p| p.resting) {
            assert!((big.bottom() - petal.pos.y - 4.0).abs() < 0.01);
        }
        for leaf in &st.autumn.falling {
            assert!(big.expand(40.0).contains(leaf.pos), "{:?}", leaf.pos);
        }

        // A minimized window doesn't squash the scene.
        let before: Vec<Pos2> = st.autumn.heap.iter().map(|l| l.pos).collect();
        st.follow(Rect::from_min_size(Pos2::ZERO, Vec2::new(10.0, 10.0)));
        assert!(st.autumn.heap.iter().map(|l| l.pos).eq(before));
    }
}
