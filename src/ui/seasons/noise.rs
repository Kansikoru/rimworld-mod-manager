//! Smooth procedural noise, curl-noise flow fields, and a shared wind simulation.
//!
//! Used instead of raw sine sums so wind gusts, snowdrift ridges, and firefly trails feel
//! organic and never repeat mechanically.

use eframe::egui::{Pos2, Vec2};

/// Deterministic integer hash in 0..1 for particle `i` and `salt`.
pub(super) fn rnd(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B).rotate_left(13);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x & 0xFF_FFFF) as f32 / 0x100_0000 as f32
}

/// Fast stateful xorshift32 PRNG for live particle spawning.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rng(u32);

impl Rng {
    pub(super) fn new(seed: u32) -> Self {
        Self(if seed == 0 { 0xA341_316C } else { seed })
    }

    pub(super) fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Uniform float in [0, 1).
    pub(super) fn f32(&mut self) -> f32 {
        (self.next_u32() & 0xFF_FFFF) as f32 / 0x100_0000 as f32
    }

    /// Uniform float in [lo, hi).
    pub(super) fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
}

/// Quintic Hermite fade curve (C2 continuous, zero derivative at 0 and 1).
#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Lattice hash for 1D noise in [-1, 1].
fn hash1(n: i32, seed: u32) -> f32 {
    let mut x = (n as u32).wrapping_mul(0x27D4_EB2D) ^ seed.wrapping_mul(0x9E37_79B9);
    x ^= x >> 15;
    x = x.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    ((x & 0xFFFF) as f32 / 32_767.5) - 1.0
}

/// Lattice hash for 2D noise in [-1, 1].
fn hash2(ix: i32, iy: i32, seed: u32) -> f32 {
    let mut x = (ix as u32).wrapping_mul(0x27D4_EB2D)
        ^ (iy as u32).wrapping_mul(0x1656_67B1).rotate_left(11)
        ^ seed.wrapping_mul(0x9E37_79B9);
    x ^= x >> 15;
    x = x.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    ((x & 0xFFFF) as f32 / 32_767.5) - 1.0
}

/// Smooth 1D value noise in [-1, 1].
pub(super) fn value1(x: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let xf = x - xi as f32;
    let u = fade(xf);
    lerp(hash1(xi, seed), hash1(xi + 1, seed), u)
}

/// Smooth 2D value noise in [-1, 1].
pub(super) fn value2(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let xf = x - xi as f32;
    let yf = y - yi as f32;
    let u = fade(xf);
    let v = fade(yf);
    let a = hash2(xi, yi, seed);
    let b = hash2(xi + 1, yi, seed);
    let c = hash2(xi, yi + 1, seed);
    let d = hash2(xi + 1, yi + 1, seed);
    lerp(lerp(a, b, u), lerp(c, d, u), v)
}

/// 3-octave fractional Brownian motion in 1D, normalized roughly to [-1, 1].
pub(super) fn fbm1(x: f32, seed: u32) -> f32 {
    let n0 = value1(x, seed);
    let n1 = value1(x * 2.03 + 17.3, seed.wrapping_add(31));
    let n2 = value1(x * 4.07 - 9.1, seed.wrapping_add(73));
    (n0 * 0.58 + n1 * 0.29 + n2 * 0.13).clamp(-1.0, 1.0)
}

/// 3-octave fractional Brownian motion in 2D, normalized roughly to [-1, 1].
pub(super) fn fbm2(x: f32, y: f32, seed: u32) -> f32 {
    let n0 = value2(x, y, seed);
    let n1 = value2(x * 2.02 + 11.7, y * 2.02 - 5.3, seed.wrapping_add(41));
    let n2 = value2(x * 4.05 - 7.9, y * 4.05 + 19.1, seed.wrapping_add(97));
    (n0 * 0.58 + n1 * 0.29 + n2 * 0.13).clamp(-1.0, 1.0)
}

/// 2D divergence-free curl of a smooth scalar potential, giving meandering flow vectors
/// for fireflies, butterflies, and swirling eddies.
pub(super) fn curl2(x: f32, y: f32, seed: u32) -> Vec2 {
    const EPS: f32 = 0.08;
    let dpsi_dy = (fbm2(x, y + EPS, seed) - fbm2(x, y - EPS, seed)) / (2.0 * EPS);
    let dpsi_dx = (fbm2(x + EPS, y, seed) - fbm2(x - EPS, y, seed)) / (2.0 * EPS);
    Vec2::new(dpsi_dy, -dpsi_dx)
}

/// Shared atmospheric wind sampled by snowfall, leaves, petals, grass, garland, and scarves.
/// Combines a slow prevailing drift with smooth noise-driven gusts.
#[derive(Clone, Copy, Debug)]
pub(super) struct WindSample {
    /// Horizontal wind speed in px/s (positive = blowing right).
    pub(super) base_x: f32,
    /// Current gust intensity in 0..1.
    pub(super) gust: f32,
}

impl WindSample {
    /// Evaluates the wind state at simulation time `t` (seconds).
    pub(super) fn at(t: f64) -> Self {
        // Keep time wrapped on a long 10-hour period so f32 precision stays crisp forever.
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let slow_dir = fbm1(tf * 0.055, 101);
        let gust_raw = fbm1(tf * 0.16 + 40.0, 211) * 0.5 + 0.5;
        // Occasional clear surges rather than constant strong wind.
        let gust = ((gust_raw - 0.52) / 0.48).clamp(0.0, 1.0);
        let gust = gust * gust * (3.0 - 2.0 * gust);
        // Gentle prevailing breeze slightly biased right, amplified during gusts.
        let dir = (slow_dir + 0.28).clamp(-1.0, 1.0);
        let base_x = dir * (14.0 + 46.0 * gust);
        Self { base_x, gust }
    }

    /// Spatial wind velocity at screen point `(x, y)` with subtle local turbulence.
    pub(super) fn local(self, x: f32, y: f32, t: f64) -> Vec2 {
        let tf = (t.rem_euclid(36_000.0)) as f32;
        let nx = x * 0.0045 - tf * 0.18;
        let ny = y * 0.0045 + tf * 0.07;
        let swirl = curl2(nx, ny, 307);
        let turb = 8.0 + 18.0 * self.gust;
        Vec2::new(self.base_x + swirl.x * turb, swirl.y * turb * 0.45)
    }
}

/// Captures hover cursor motion across arbitrarily high input frame rates (60–1000 Hz) so a
/// fast swipe between 25 Hz fixed physics ticks never misses particles or snow along its path.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CursorTracker {
    last_frame_pos: Option<Pos2>,
    last_tick_pos: Option<Pos2>,
    vel: Vec2,
}

/// A cursor sweep segment consumed by one fixed physics tick.
#[derive(Clone, Copy, Debug)]
pub(super) struct CursorSweep {
    pub(super) from: Pos2,
    pub(super) to: Pos2,
    pub(super) vel: Vec2,
    pub(super) speed: f32,
}

impl CursorTracker {
    /// Records the latest pointer position on every rendered frame (before fixed stepping).
    pub(super) fn observe(&mut self, pointer: Option<Pos2>, raw_dt: f32) {
        if let Some(cur) = pointer {
            if self.last_tick_pos.is_none() {
                self.last_tick_pos = Some(cur);
            }
            if let Some(prev) = self.last_frame_pos {
                if raw_dt > 0.0005 {
                    let delta = cur - prev;
                    if delta.length_sq() > 0.25 {
                        let instant = delta / raw_dt;
                        let clamped = if instant.length() > 1100.0 {
                            instant.normalized() * 1100.0
                        } else {
                            instant
                        };
                        // Hold peak swipe momentum smoothly so brief stops between frames don't erase a flick.
                        self.vel = self.vel * 0.35 + clamped * 0.65;
                    }
                }
            }
        } else {
            self.vel *= 0.65;
            self.last_tick_pos = None;
        }
        self.last_frame_pos = pointer;
    }

    /// Consumes the sweep segment since the previous fixed tick.
    pub(super) fn take_tick(&mut self, fixed_dt: f32) -> Option<CursorSweep> {
        let cur = self.last_frame_pos?;
        let from = self.last_tick_pos.unwrap_or(cur);
        self.last_tick_pos = Some(cur);
        // Combine segment velocity over the fixed tick with smoothed instantaneous velocity.
        let seg_vel = (cur - from) / fixed_dt.max(0.001);
        let seg_clamped = if seg_vel.length() > 1100.0 {
            seg_vel.normalized() * 1100.0
        } else {
            seg_vel
        };
        let vel = if seg_clamped.length_sq() > self.vel.length_sq() {
            seg_clamped
        } else {
            self.vel
        };
        let speed = vel.length();
        // Gently decay residual velocity for the next tick if the pointer is now still.
        self.vel *= 0.52;
        Some(CursorSweep {
            from,
            to: cur,
            vel,
            speed,
        })
    }
}

/// Closest point on segment `a..b` to `p` and the vector from that closest point to `p`.
#[inline]
pub(super) fn offset_from_segment(p: Pos2, a: Pos2, b: Pos2) -> Vec2 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 1e-4 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p - (a + ab * t)
}
