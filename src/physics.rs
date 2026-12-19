//! 2D top-down rigid-disc physics for Korona in metres.
//!
//! Coordinate convention:
//! - Origin `(0.0, 0.0)` is at the board centre.
//! - `+X` points East (right when South shoots).
//! - `+Y` points North (far rail when South shoots).

use macroquad::math::{vec2, Vec2};

/// Outer board width and length in metres (3 ft × 3 ft).
pub const BOARD_OUTER: f32 = 0.9144;
/// Inner rail-to-rail playfield width and length in metres.
pub const PLAY_AREA: f32 = 0.880;
/// Half-extent `H` of the inner playfield (`0.440 m`).
pub const HALF_PLAY: f32 = PLAY_AREA * 0.5;
/// Perimeter wooden rail thickness in metres (`(0.9144 - 0.880) / 2`).
pub const RAIL_THICKNESS: f32 = 0.0172;
/// Perimeter wooden rail height above the birch play surface (`20 mm`).
pub const RAIL_HEIGHT: f32 = 0.020;

/// Corner pocket opening radius (`Ø85 mm`).
pub const R_POCKET: f32 = 0.0425;
/// Inset of each corner pocket centre from the inner rail corner (`22 mm`).
pub const POCKET_INSET: f32 = 0.022;
/// Absolute X/Y coordinate of each corner pocket centre (`0.418 m`).
pub const POCKET_COORD: f32 = HALF_PLAY - POCKET_INSET;

/// Game piece (`nappula`) outer radius (`Ø30 mm`).
pub const R_DISC: f32 = 0.015;
/// Game piece height (`12 mm`).
pub const DISC_HEIGHT: f32 = 0.012;
/// Game piece centre hole radius (`Ø8 mm`).
pub const DISC_HOLE_R: f32 = 0.004;

/// Striker (`molo` / `plutsi`) outer radius (`Ø45 mm`).
pub const R_MOLO: f32 = 0.0225;
/// Striker height (`15 mm`).
pub const MOLO_HEIGHT: f32 = 0.015;
/// Striker centre hole radius (`Ø10 mm`).
pub const MOLO_HOLE_R: f32 = 0.005;

/// Cue stick (`maila`) length (`0.98 m`) and tapered radii (`Ø14 mm` butt -> `Ø7 mm` tip).
#[allow(dead_code)]
pub const CUE_LENGTH: f32 = 0.98;
pub const CUE_BUTT_R: f32 = 0.007;
pub const CUE_TIP_R: f32 = 0.0035;

/// Centre circle inked marking radius (`0.110 m`).
pub const CENTER_CIRCLE_R: f32 = 0.110;
/// Baseline inset from each inner rail (`0.125 m`).
pub const BASELINE_INSET: f32 = 0.125;
/// Distance from board centre to each baseline (`0.315 m`).
pub const BASELINE_OFFSET: f32 = HALF_PLAY - BASELINE_INSET;
/// Half-length of each baseline between perpendicular ristikko end-crosses (`0.255 m`).
pub const BASELINE_HALF_SPAN: f32 = 0.255;

/// Fixed simulation timestep (`240 Hz`) to prevent fast-break tunneling.
pub const DT: f32 = 1.0 / 240.0;
/// Maximum physics sub-steps executed per rendered frame.
pub const MAX_SUBSTEPS_PER_FRAME: usize = 8;
/// Sliding speed threshold below which discs snap cleanly to rest (`0.008 m/s`).
pub const STOP_SPEED: f32 = 0.008;
/// Safety cap in seconds after which a shot is forcibly settled.
pub const MAX_SHOT_TIME: f32 = 12.0;

/// Centres of the four corner pockets: `[SW, SE, NE, NW]`.
pub const POCKETS: [Vec2; 4] = [
    Vec2::new(-POCKET_COORD, -POCKET_COORD),
    Vec2::new(POCKET_COORD, -POCKET_COORD),
    Vec2::new(POCKET_COORD, POCKET_COORD),
    Vec2::new(-POCKET_COORD, POCKET_COORD),
];

/// Coordinate along a rail where the corner pocket cutout begins (`~0.38164 m`).
pub fn pocket_cutout_start() -> f32 {
    POCKET_COORD - (R_POCKET * R_POCKET - POCKET_INSET * POCKET_INSET).sqrt()
}

/// Selectable physics feel preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicsPreset {
    /// Strict tournament feel: potato-starch-dusted birch friction, realistic wooden rail
    /// energy absorption, clean corner entry required, and 2.65 m/s rail-hop threshold.
    Realistic,
    /// Accessible, livelier feel: lower friction, livelier rebounds, generous pocket
    /// funneling, and higher 3.55 m/s rail-hop threshold.
    Forgiving,
}

impl PhysicsPreset {
    pub fn params(self) -> PhysicsParams {
        match self {
            PhysicsPreset::Realistic => PhysicsParams::REALISTIC,
            PhysicsPreset::Forgiving => PhysicsParams::FORGIVING,
        }
    }

    pub fn id_str(self) -> &'static str {
        match self {
            PhysicsPreset::Realistic => "realistic",
            PhysicsPreset::Forgiving => "forgiving",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PhysicsPreset::Realistic => "Realistic",
            PhysicsPreset::Forgiving => "Forgiving",
        }
    }
}

/// Tuned physical constants for a physics preset.
#[derive(Clone, Copy, Debug)]
pub struct PhysicsParams {
    /// Sliding kinetic friction deceleration (`m/s²`).
    pub mu_g: f32,
    /// Coefficient of restitution for disc–disc and molo–disc impacts.
    pub e_disc: f32,
    /// Coefficient of restitution for disc–rail and molo–rail impacts.
    pub e_rail: f32,
    /// Relative mass of the molo striker.
    pub m_molo: f32,
    /// Relative mass of a standard game piece (`1.0`).
    pub m_disc: f32,
    /// Maximum initial molo strike speed at 100% power (`m/s`).
    pub v_max: f32,
    /// Pocket capture radius tightening factor: capture within `R_POCKET - factor * r`.
    pub pocket_margin_factor: f32,
    /// Normal rail impact speed (`m/s`) above which a free disc/molo hops the 20 mm rail.
    pub hop_normal_speed: f32,
}

impl PhysicsParams {
    /// Tournament-accurate birch plywood & wooden rail parameters.
    pub const REALISTIC: Self = Self {
        mu_g: 1.05,
        e_disc: 0.86,
        e_rail: 0.72,
        m_molo: 2.4,
        m_disc: 1.0,
        v_max: 2.85,
        pocket_margin_factor: 0.35,
        hop_normal_speed: 2.65,
    };

    /// Livelier, higher-restitution preset with generous corner pocket funneling.
    pub const FORGIVING: Self = Self {
        mu_g: 0.95,
        e_disc: 0.92,
        e_rail: 0.84,
        m_molo: 2.6,
        m_disc: 1.0,
        v_max: 2.40,
        pocket_margin_factor: 0.10,
        hop_normal_speed: 3.55,
    };

    /// Effective pocket capture distance from pocket centre for a body of radius `r`.
    #[inline]
    pub fn capture_radius(&self, r: f32) -> f32 {
        R_POCKET - self.pocket_margin_factor * r
    }
}

/// Cardinal rail identifier (`0=South, 1=West, 2=North, 3=East`, matching seat indices).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailId {
    South = 0,
    West = 1,
    North = 2,
    East = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyState {
    OnBoard,
    Pocketed { pocket_idx: usize },
    LeftBoard,
}

#[derive(Clone, Debug)]
pub struct Disc {
    pub id: usize,
    pub side: u8,
    pub color_id: u8,
    pub pos: Vec2,
    pub vel: Vec2,
    pub state: BodyState,
}

#[derive(Clone, Debug)]
pub struct Molo {
    pub pos: Vec2,
    pub vel: Vec2,
    pub state: BodyState,
    pub visible: bool,
}

impl Default for Molo {
    fn default() -> Self {
        Self {
            pos: vec2(0.0, -BASELINE_OFFSET),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
            visible: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StepAudio {
    pub max_disc_impulse: f32,
    pub max_rail_speed: f32,
    pub pocket_drops: u32,
}

impl StepAudio {
    pub fn merge(&mut self, other: StepAudio) {
        self.max_disc_impulse = self.max_disc_impulse.max(other.max_disc_impulse);
        self.max_rail_speed = self.max_rail_speed.max(other.max_rail_speed);
        self.pocket_drops += other.pocket_drops;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PocketDropEvent {
    pub pocket_idx: usize,
    pub color_id: u8,
    pub is_molo: bool,
}

/// Per-stroke telemetry consumed by `rules.rs` when all bodies settle.
#[derive(Clone, Debug, Default)]
pub struct ShotReport {
    pub elapsed: f32,
    pub start_positions: Vec<(usize, Vec2)>,
    pub hit_disc_ids: Vec<usize>,
    pub molo_hit_any_disc: bool,
    pub molo_rails_hit: [bool; 4],
    pub pocketed_discs: Vec<(usize, u8, usize)>,
    pub left_board_discs: Vec<(usize, u8)>,
    pub molo_pocketed: bool,
    pub molo_left_board: bool,
    pub recent_drops: Vec<PocketDropEvent>,
}

impl ShotReport {
    pub fn new(discs: &[Disc]) -> Self {
        let start_positions = discs
            .iter()
            .filter(|d| d.state == BodyState::OnBoard)
            .map(|d| (d.id, d.pos))
            .collect();
        Self {
            start_positions,
            ..Self::default()
        }
    }

    fn record_hit(&mut self, id: usize) {
        if !self.hit_disc_ids.contains(&id) {
            self.hit_disc_ids.push(id);
        }
    }

    /// Returns whether `disc_id` was struck or displaced by more than `0.5 mm` during the stroke.
    pub fn disc_was_moved_or_hit(&self, disc_id: usize, discs: &[Disc]) -> bool {
        if self.hit_disc_ids.contains(&disc_id) {
            return true;
        }
        if self.pocketed_discs.iter().any(|(id, _, _)| *id == disc_id)
            || self.left_board_discs.iter().any(|(id, _)| *id == disc_id)
        {
            return true;
        }
        if let (Some((_, start)), Some(curr)) = (
            self.start_positions.iter().find(|(id, _)| *id == disc_id),
            discs.iter().find(|d| d.id == disc_id),
        ) {
            return start.distance_squared(curr.pos) > 0.0005 * 0.0005;
        }
        false
    }
}

/// Complete physical board state.
#[derive(Clone, Debug)]
pub struct PhysicsWorld {
    pub preset: PhysicsPreset,
    pub discs: Vec<Disc>,
    pub molo: Molo,
    pub accum: f32,
    pub report: ShotReport,
}

impl PhysicsWorld {
    pub fn new(preset: PhysicsPreset) -> Self {
        Self {
            preset,
            discs: Vec::new(),
            molo: Molo::default(),
            accum: 0.0,
            report: ShotReport::default(),
        }
    }

    pub fn begin_shot(&mut self, molo_vel: Vec2) {
        self.molo.state = BodyState::OnBoard;
        self.molo.visible = true;
        self.molo.vel = molo_vel;
        self.accum = 0.0;
        self.report = ShotReport::new(&self.discs);
    }

    pub fn is_settled(&self) -> bool {
        if self.report.elapsed >= MAX_SHOT_TIME {
            return true;
        }
        if self.molo.state == BodyState::OnBoard && self.molo.vel.length_squared() > 0.0 {
            return false;
        }
        for d in &self.discs {
            if d.state == BodyState::OnBoard && d.vel.length_squared() > 0.0 {
                return false;
            }
        }
        true
    }

    pub fn stop_all(&mut self) {
        self.molo.vel = Vec2::ZERO;
        for d in &mut self.discs {
            d.vel = Vec2::ZERO;
        }
    }

    /// Advance simulation for `frame_dt` seconds using up to `MAX_SUBSTEPS_PER_FRAME` fixed steps.
    pub fn step_frame(&mut self, frame_dt: f32) -> StepAudio {
        let mut audio = StepAudio::default();
        self.accum += frame_dt.min(MAX_SUBSTEPS_PER_FRAME as f32 * DT);
        let mut steps = 0;
        while self.accum >= DT && steps < MAX_SUBSTEPS_PER_FRAME {
            self.accum -= DT;
            steps += 1;
            let step_audio = self.step_dt(DT);
            audio.merge(step_audio);
            if self.is_settled() {
                self.stop_all();
                self.accum = 0.0;
                break;
            }
        }
        audio
    }

    /// Advance a single `dt` fixed step (typically `DT = 1/240 s`).
    pub fn step_dt(&mut self, dt: f32) -> StepAudio {
        let params = self.preset.params();
        let mut audio = StepAudio::default();
        self.report.elapsed += dt;

        // Track which bodies began this substep already flush against a rail (< 2.5 mm gap)
        // so normal angled break shots don't falsely vault flush pieces unless pinched hard.
        let molo_flush_x = self.molo.pos.x.abs() >= HALF_PLAY - R_MOLO - 0.0025;
        let molo_flush_y = self.molo.pos.y.abs() >= HALF_PLAY - R_MOLO - 0.0025;
        let mut disc_flush: Vec<(bool, bool)> = Vec::with_capacity(self.discs.len());
        for d in &self.discs {
            disc_flush.push((
                d.pos.x.abs() >= HALF_PLAY - R_DISC - 0.0025,
                d.pos.y.abs() >= HALF_PLAY - R_DISC - 0.0025,
            ));
        }

        // 1. Sliding kinetic friction + position integration.
        if self.molo.state == BodyState::OnBoard && self.molo.visible {
            integrate_body(&mut self.molo.pos, &mut self.molo.vel, params.mu_g, dt);
        }
        for d in &mut self.discs {
            if d.state == BodyState::OnBoard {
                integrate_body(&mut d.pos, &mut d.vel, params.mu_g, dt);
            }
        }

        // 2. Pre-collision pocket capture check.
        self.check_pockets(&params, &mut audio);

        // 3. Two collision + rail passes per substep so rail-hugged clusters rebound accurately.
        let cutout = pocket_cutout_start();
        for pass in 0..2 {
            self.resolve_body_collisions(&params, &mut audio);
            self.resolve_rail_collisions(
                &params,
                cutout,
                pass == 0,
                (molo_flush_x, molo_flush_y),
                &disc_flush,
                &mut audio,
            );
            self.check_pockets(&params, &mut audio);
        }

        audio
    }

    fn check_pockets(&mut self, params: &PhysicsParams, audio: &mut StepAudio) {
        if self.molo.state == BodyState::OnBoard && self.molo.visible {
            let r_cap = params.capture_radius(R_MOLO);
            let r_cap_sq = r_cap * r_cap;
            for (idx, p) in POCKETS.iter().enumerate() {
                if self.molo.pos.distance_squared(*p) <= r_cap_sq {
                    self.molo.state = BodyState::Pocketed { pocket_idx: idx };
                    self.molo.vel = Vec2::ZERO;
                    self.molo.visible = false;
                    self.report.molo_pocketed = true;
                    self.report.recent_drops.push(PocketDropEvent {
                        pocket_idx: idx,
                        color_id: 255,
                        is_molo: true,
                    });
                    audio.pocket_drops += 1;
                    break;
                }
            }
        }

        let r_cap = params.capture_radius(R_DISC);
        let r_cap_sq = r_cap * r_cap;
        for d in &mut self.discs {
            if d.state != BodyState::OnBoard {
                continue;
            }
            for (idx, p) in POCKETS.iter().enumerate() {
                if d.pos.distance_squared(*p) <= r_cap_sq {
                    d.state = BodyState::Pocketed { pocket_idx: idx };
                    d.vel = Vec2::ZERO;
                    self.report.pocketed_discs.push((d.id, d.side, idx));
                    self.report.recent_drops.push(PocketDropEvent {
                        pocket_idx: idx,
                        color_id: d.color_id,
                        is_molo: false,
                    });
                    audio.pocket_drops += 1;
                    break;
                }
            }
        }
    }

    fn resolve_body_collisions(&mut self, params: &PhysicsParams, audio: &mut StepAudio) {
        // Molo vs Discs
        if self.molo.state == BodyState::OnBoard && self.molo.visible {
            for d in &mut self.discs {
                if d.state != BodyState::OnBoard {
                    continue;
                }
                if let Some(impulse) = collide_pair(
                    &mut self.molo.pos,
                    &mut self.molo.vel,
                    R_MOLO,
                    params.m_molo,
                    &mut d.pos,
                    &mut d.vel,
                    R_DISC,
                    params.m_disc,
                    params.e_disc,
                ) {
                    self.report.molo_hit_any_disc = true;
                    self.report.record_hit(d.id);
                    audio.max_disc_impulse = audio.max_disc_impulse.max(impulse);
                }
            }
        }

        // Disc vs Disc
        let n = self.discs.len();
        for i in 0..n {
            if self.discs[i].state != BodyState::OnBoard {
                continue;
            }
            for j in (i + 1)..n {
                if self.discs[j].state != BodyState::OnBoard {
                    continue;
                }
                let (left, right) = self.discs.split_at_mut(j);
                let a = &mut left[i];
                let b = &mut right[0];
                if let Some(impulse) = collide_pair(
                    &mut a.pos,
                    &mut a.vel,
                    R_DISC,
                    params.m_disc,
                    &mut b.pos,
                    &mut b.vel,
                    R_DISC,
                    params.m_disc,
                    params.e_disc,
                ) {
                    self.report.record_hit(a.id);
                    self.report.record_hit(b.id);
                    audio.max_disc_impulse = audio.max_disc_impulse.max(impulse);
                }
            }
        }
    }

    fn resolve_rail_collisions(
        &mut self,
        params: &PhysicsParams,
        cutout: f32,
        allow_hop: bool,
        molo_flush: (bool, bool),
        disc_flush: &[(bool, bool)],
        audio: &mut StepAudio,
    ) {
        if self.molo.state == BodyState::OnBoard && self.molo.visible {
            let outcome = collide_rails(
                &mut self.molo.pos,
                &mut self.molo.vel,
                R_MOLO,
                params,
                cutout,
                allow_hop,
                molo_flush,
            );
            for (i, hit) in outcome.rails_hit.iter().enumerate() {
                if *hit {
                    self.report.molo_rails_hit[i] = true;
                }
            }
            audio.max_rail_speed = audio.max_rail_speed.max(outcome.max_normal_speed);
            if outcome.hopped {
                self.molo.state = BodyState::LeftBoard;
                self.molo.vel = Vec2::ZERO;
                self.molo.visible = false;
                self.report.molo_left_board = true;
            } else if let Some(pocket_idx) = outcome.forced_pocket {
                self.molo.state = BodyState::Pocketed { pocket_idx };
                self.molo.vel = Vec2::ZERO;
                self.molo.visible = false;
                self.report.molo_pocketed = true;
                self.report.recent_drops.push(PocketDropEvent {
                    pocket_idx,
                    color_id: 255,
                    is_molo: true,
                });
                audio.pocket_drops += 1;
            }
        }

        for (idx, d) in self.discs.iter_mut().enumerate() {
            if d.state != BodyState::OnBoard {
                continue;
            }
            let flush = disc_flush.get(idx).copied().unwrap_or((false, false));
            let outcome = collide_rails(
                &mut d.pos,
                &mut d.vel,
                R_DISC,
                params,
                cutout,
                allow_hop,
                flush,
            );
            audio.max_rail_speed = audio.max_rail_speed.max(outcome.max_normal_speed);
            if outcome.hopped {
                d.state = BodyState::LeftBoard;
                d.vel = Vec2::ZERO;
                self.report.left_board_discs.push((d.id, d.side));
            } else if let Some(pocket_idx) = outcome.forced_pocket {
                d.state = BodyState::Pocketed { pocket_idx };
                d.vel = Vec2::ZERO;
                self.report.pocketed_discs.push((d.id, d.side, pocket_idx));
                self.report.recent_drops.push(PocketDropEvent {
                    pocket_idx,
                    color_id: d.color_id,
                    is_molo: false,
                });
                audio.pocket_drops += 1;
            }
        }
    }
}

fn integrate_body(pos: &mut Vec2, vel: &mut Vec2, mu_g: f32, dt: f32) {
    let speed = vel.length();
    if speed > 0.0 {
        let next_speed = (speed - mu_g * dt).max(0.0);
        if next_speed < STOP_SPEED {
            *vel = Vec2::ZERO;
        } else {
            *vel *= next_speed / speed;
            *pos += *vel * dt;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collide_pair(
    pos_a: &mut Vec2,
    vel_a: &mut Vec2,
    r_a: f32,
    m_a: f32,
    pos_b: &mut Vec2,
    vel_b: &mut Vec2,
    r_b: f32,
    m_b: f32,
    e: f32,
) -> Option<f32> {
    let delta = *pos_b - *pos_a;
    let min_dist = r_a + r_b;
    let dist_sq = delta.length_squared();
    if dist_sq >= min_dist * min_dist {
        return None;
    }

    let dist = dist_sq.sqrt();
    let n = if dist > 1e-6 {
        delta / dist
    } else {
        vec2(1.0, 0.0)
    };

    let inv_a = 1.0 / m_a;
    let inv_b = 1.0 / m_b;
    let inv_sum = inv_a + inv_b;
    let overlap = min_dist - dist;
    *pos_a -= n * (overlap * (inv_a / inv_sum));
    *pos_b += n * (overlap * (inv_b / inv_sum));

    let rel_vel = *vel_b - *vel_a;
    let vn = rel_vel.dot(n);
    if vn < 0.0 {
        let j = -(1.0 + e) * vn / inv_sum;
        *vel_a -= n * (j * inv_a);
        *vel_b += n * (j * inv_b);
        Some(j)
    } else {
        Some(0.0)
    }
}

#[derive(Default)]
struct RailOutcome {
    hopped: bool,
    forced_pocket: Option<usize>,
    rails_hit: [bool; 4],
    max_normal_speed: f32,
}

fn collide_rails(
    pos: &mut Vec2,
    vel: &mut Vec2,
    r: f32,
    params: &PhysicsParams,
    cutout: f32,
    allow_hop: bool,
    was_flush: (bool, bool),
) -> RailOutcome {
    let mut out = RailOutcome::default();
    let limit = HALF_PLAY - r;
    let hop_x = if was_flush.0 {
        params.hop_normal_speed * 1.65
    } else {
        params.hop_normal_speed
    };
    let hop_y = if was_flush.1 {
        params.hop_normal_speed * 1.65
    } else {
        params.hop_normal_speed
    };

    // East / West flat rails (outside corner pocket cutouts).
    if pos.y.abs() <= cutout {
        if pos.x > limit {
            let vn = vel.x.max(0.0);
            out.rails_hit[RailId::East as usize] = true;
            out.max_normal_speed = out.max_normal_speed.max(vn);
            if allow_hop && vn > hop_x {
                out.hopped = true;
                return out;
            }
            pos.x = limit;
            if vel.x > 0.0 {
                vel.x = -vel.x * params.e_rail;
            }
        } else if pos.x < -limit {
            let vn = (-vel.x).max(0.0);
            out.rails_hit[RailId::West as usize] = true;
            out.max_normal_speed = out.max_normal_speed.max(vn);
            if allow_hop && vn > hop_x {
                out.hopped = true;
                return out;
            }
            pos.x = -limit;
            if vel.x < 0.0 {
                vel.x = -vel.x * params.e_rail;
            }
        }
    }

    // North / South flat rails (outside corner pocket cutouts).
    if pos.x.abs() <= cutout {
        if pos.y > limit {
            let vn = vel.y.max(0.0);
            out.rails_hit[RailId::North as usize] = true;
            out.max_normal_speed = out.max_normal_speed.max(vn);
            if allow_hop && vn > hop_y {
                out.hopped = true;
                return out;
            }
            pos.y = limit;
            if vel.y > 0.0 {
                vel.y = -vel.y * params.e_rail;
            }
        } else if pos.y < -limit {
            let vn = (-vel.y).max(0.0);
            out.rails_hit[RailId::South as usize] = true;
            out.max_normal_speed = out.max_normal_speed.max(vn);
            if allow_hop && vn > hop_y {
                out.hopped = true;
                return out;
            }
            pos.y = -limit;
            if vel.y < 0.0 {
                vel.y = -vel.y * params.e_rail;
            }
        }
    }

    // Corner pocket jaw tips & back-wall safety net when entering a corner cutout.
    if pos.x.abs() > cutout || pos.y.abs() > cutout {
        let sx = if pos.x >= 0.0 { 1.0 } else { -1.0 };
        let sy = if pos.y >= 0.0 { 1.0 } else { -1.0 };
        let jaws = [
            vec2(sx * cutout, sy * HALF_PLAY),
            vec2(sx * HALF_PLAY, sy * cutout),
        ];
        for jaw in jaws {
            let delta = *pos - jaw;
            let dist_sq = delta.length_squared();
            if dist_sq < r * r {
                let dist = dist_sq.sqrt();
                let n = if dist > 1e-6 {
                    delta / dist
                } else {
                    vec2(-sx, -sy).normalize()
                };
                *pos = jaw + n * r;
                let vn = vel.dot(n);
                if vn < 0.0 {
                    out.max_normal_speed = out.max_normal_speed.max(-vn);
                    *vel -= n * ((1.0 + params.e_rail) * vn);
                }
            }
        }

        // If a body went deep past the rail corner inside the pocket well, capture it.
        if pos.x.abs() > HALF_PLAY - r * 0.25 && pos.y.abs() > HALF_PLAY - r * 0.25 {
            let pocket_idx = match (sx > 0.0, sy > 0.0) {
                (false, false) => 0,
                (true, false) => 1,
                (true, true) => 2,
                (false, true) => 3,
            };
            if pos.distance(POCKETS[pocket_idx]) <= R_POCKET {
                out.forced_pocket = Some(pocket_idx);
            } else {
                pos.x = pos.x.clamp(-limit, limit);
                pos.y = pos.y.clamp(-limit, limit);
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_power_path(preset: PhysicsPreset, v: f32) -> (f32, bool) {
        let mut world = PhysicsWorld::new(preset);
        world.discs.clear();
        world.molo.visible = true;
        world.molo.state = BodyState::OnBoard;
        world.molo.pos = vec2(0.0, -BASELINE_OFFSET);
        world.molo.vel = vec2(0.0, v);
        let mut dist = 0.0;
        for _ in 0..20000 {
            let p = world.molo.pos;
            world.step_dt(DT);
            if world.molo.state != BodyState::OnBoard { return (dist / PLAY_AREA, false); }
            dist += (world.molo.pos - p).length();
            if world.molo.vel.length_squared() == 0.0 { break; }
        }
        (dist / PLAY_AREA, true)
    }

    #[test]
    fn full_power_travels_two_to_two_and_half_boards() {
        for preset in [PhysicsPreset::Realistic, PhysicsPreset::Forgiving] {
            let v = preset.params().v_max;
            let (boards, on_board) = full_power_path(preset, v);
            println!("FULL {:?} v_max={v} boards={boards:.3}", preset);
            assert!(on_board, "{preset:?}: straight full-power molo must stay on the board");
            assert!((2.0..=2.5).contains(&boards), "{preset:?}: {boards:.3} board lengths");
        }
    }

    #[test]
    fn disc_disc_elastic_collision_conserves_momentum() {
        let mut world = PhysicsWorld::new(PhysicsPreset::Realistic);
        let params = world.preset.params();
        world.molo.visible = false;
        world.molo.state = BodyState::LeftBoard;
        world.discs.push(Disc {
            id: 0,
            side: 0,
            color_id: 0,
            pos: vec2(-0.04, 0.0),
            vel: vec2(2.2, 0.35),
            state: BodyState::OnBoard,
        });
        world.discs.push(Disc {
            id: 1,
            side: 1,
            color_id: 1,
            pos: vec2(0.0, 0.008),
            vel: vec2(-0.4, -0.15),
            state: BodyState::OnBoard,
        });

        // Disable friction for a single collision check by comparing momentum right before and after impact.
        let mut collided = false;
        for _ in 0..20 {
            let v0_pre = world.discs[0].vel;
            let v1_pre = world.discs[1].vel;
            let p_before = (v0_pre + v1_pre) * params.m_disc;
            world.step_dt(DT);
            if world.report.hit_disc_ids.contains(&0) {
                let p_after = (world.discs[0].vel + world.discs[1].vel) * params.m_disc;
                // Only one DT of sliding friction (`2 * mu_g * DT ≈ 0.011`) occurred during the impact step.
                assert!(
                    (p_after - p_before).length() < 0.02,
                    "momentum mismatch: before={p_before:?}, after={p_after:?}"
                );
                collided = true;
                break;
            }
        }
        assert!(collided, "expected discs to collide");
    }

    #[test]
    fn molo_disc_collision_conserves_momentum() {
        let mut molo_pos = vec2(0.0, 0.0);
        let mut molo_vel = vec2(0.0, 2.5);
        let mut disc_pos = vec2(0.005, R_MOLO + R_DISC - 0.001);
        let mut disc_vel = Vec2::ZERO;
        let params = PhysicsParams::REALISTIC;

        let p_initial = molo_vel * params.m_molo + disc_vel * params.m_disc;
        let imp = collide_pair(
            &mut molo_pos,
            &mut molo_vel,
            R_MOLO,
            params.m_molo,
            &mut disc_pos,
            &mut disc_vel,
            R_DISC,
            params.m_disc,
            params.e_disc,
        );
        assert!(imp.is_some());
        let p_final = molo_vel * params.m_molo + disc_vel * params.m_disc;
        assert!((p_final - p_initial).length() < 1e-5);
        assert!(molo_pos.distance(disc_pos) >= R_MOLO + R_DISC - 1e-5);
    }

    #[test]
    fn disc_rail_rebound_stays_inside_bounds() {
        let mut world = PhysicsWorld::new(PhysicsPreset::Realistic);
        world.molo.pos = vec2(0.0, 0.25);
        world.begin_shot(vec2(0.53, 1.85));

        for _ in 0..400 {
            world.step_dt(DT);
            assert_eq!(world.molo.state, BodyState::OnBoard);
            assert!(world.molo.pos.x.abs() <= HALF_PLAY - R_MOLO + 1e-5);
            assert!(world.molo.pos.y.abs() <= HALF_PLAY - R_MOLO + 1e-5);
        }
        assert!(world.report.molo_rails_hit[RailId::North as usize]);
        assert!(world.molo.vel.y <= 0.0);
    }

    #[test]
    fn corner_pocket_capture_triggers() {
        let mut world = PhysicsWorld::new(PhysicsPreset::Realistic);
        world.molo.visible = false;
        world.molo.state = BodyState::LeftBoard;
        world.discs.push(Disc {
            id: 7,
            side: 0,
            color_id: 0,
            pos: vec2(0.25, 0.25),
            vel: (POCKETS[2] - vec2(0.25, 0.25)).normalize() * 1.9,
            state: BodyState::OnBoard,
        });

        for _ in 0..240 {
            world.step_dt(DT);
            if world.discs[0].state != BodyState::OnBoard {
                break;
            }
        }
        assert_eq!(world.discs[0].state, BodyState::Pocketed { pocket_idx: 2 });
        assert_eq!(world.report.pocketed_discs, vec![(7, 0, 2)]);
    }

    #[test]
    fn high_speed_rail_hit_triggers_lintu_and_kotka_in_realistic() {
        // Disc hitting North rail at 3.1 m/s (> 2.65 m/s Realistic, < 3.55 m/s Forgiving)
        let mut realistic = PhysicsWorld::new(PhysicsPreset::Realistic);
        realistic.molo.pos = vec2(-0.15, 0.30);
        realistic.discs.push(Disc {
            id: 1,
            side: 0,
            color_id: 0,
            pos: vec2(0.15, 0.32),
            vel: vec2(0.0, 3.2),
            state: BodyState::OnBoard,
        });
        realistic.molo.vel = vec2(0.0, 3.2);
        for _ in 0..80 {
            realistic.step_dt(DT);
        }
        assert_eq!(realistic.discs[0].state, BodyState::LeftBoard);
        assert!(realistic.report.molo_left_board);

        // Same speed in Forgiving mode stays on the board!
        let mut forgiving = PhysicsWorld::new(PhysicsPreset::Forgiving);
        forgiving.molo.pos = vec2(-0.15, 0.30);
        forgiving.discs.push(Disc {
            id: 1,
            side: 0,
            color_id: 0,
            pos: vec2(0.15, 0.32),
            vel: vec2(0.0, 3.2),
            state: BodyState::OnBoard,
        });
        forgiving.molo.vel = vec2(0.0, 3.2);
        for _ in 0..80 {
            forgiving.step_dt(DT);
        }
        assert_eq!(forgiving.discs[0].state, BodyState::OnBoard);
        assert!(!forgiving.report.molo_left_board);
    }

    #[test]
    fn forgiving_has_lower_friction_and_higher_restitution_than_realistic() {
        assert!((BOARD_OUTER - (PLAY_AREA + 2.0 * RAIL_THICKNESS)).abs() < 1e-5);
        let r = PhysicsPreset::Realistic.params();
        let f = PhysicsPreset::Forgiving.params();
        assert!(f.mu_g < r.mu_g);
        assert!(f.e_disc > r.e_disc);
        assert!(f.e_rail > r.e_rail);
        assert!(f.hop_normal_speed > r.hop_normal_speed);
        assert!(f.capture_radius(R_DISC) > r.capture_radius(R_DISC));
    }

    #[test]
    fn rail_break_scatters_cluster_without_tunneling() {
        let mut world = PhysicsWorld::new(PhysicsPreset::Realistic);
        let step = 2.0 * R_DISC + 0.0005;
        for i in 0..8 {
            let offset = (i as f32 - 3.5) * step;
            world.discs.push(Disc {
                id: i,
                side: 0,
                color_id: 0,
                pos: vec2(offset, HALF_PLAY - R_DISC),
                vel: Vec2::ZERO,
                state: BodyState::OnBoard,
            });
        }
        world.molo.pos = vec2(-0.18, -BASELINE_OFFSET);
        let dir = (vec2(-0.04, HALF_PLAY - R_DISC) - world.molo.pos).normalize();
        world.begin_shot(dir * 3.0);

        while !world.is_settled() {
            world.step_dt(DT);
        }
        let moved_count = world
            .discs
            .iter()
            .filter(|d| world.report.disc_was_moved_or_hit(d.id, &world.discs))
            .count();
        assert!(moved_count >= 3, "expected cluster break to move multiple discs");
    }
}
