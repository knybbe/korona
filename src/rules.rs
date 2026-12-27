//! Kemistikilta tournament rules for Korona:
//! - 2P, 4P Partners (opposite seats share pieces, clockwise turn order), and 4P Free-for-All.
//! - Teikkaus opening bank-shot round (with Skip Teikkaus option).
//! - Baseline molo placement (`[-0.255, +0.255]`) and strict forward stroke enforcement.
//! - Turn continuation on pocketing own piece without foul.
//! - Fouls & penalties: Molo/Kotka piece return & debt (`velka`), Lintu return to centre circle,
//!   and wrong-piece-only hit.
//! - 2-Player Mummo rule (knocking opponent piece into opponent's `pimeä`, 3-turn obligation,
//!   automatic pocket on expiry, and win prevention).
//! - Catch-up turn (`tasoittava vuoro`), simultaneous last piece, and Uusinta tiebreakers (`4 -> 2 -> 1 -> molo`).

use crate::physics::{
    BodyState, Disc, PhysicsPreset, PhysicsWorld, RailId, ShotReport, StepAudio,
    BASELINE_HALF_SPAN, BASELINE_OFFSET, CENTER_CIRCLE_R, HALF_PLAY, R_DISC, R_MOLO,
};
use macroquad::math::{vec2, Vec2};

/// Deterministic SplitMix64 pseudo-random generator (zero external dependencies).
#[derive(Clone, Copy, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    pub fn reseed(&mut self, seed: u64) {
        *self = Self::new(seed);
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as u32) as f32 / ((1u32 << 24) as f32)
    }

    pub fn range_f32(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * self.next_f32()
    }
}

/// Match player / team mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameMode {
    TwoPlayer,
    FourPartners,
    FourFfa,
}

impl GameMode {
    pub fn id_str(self) -> &'static str {
        match self {
            GameMode::TwoPlayer => "2p",
            GameMode::FourPartners => "4p_partners",
            GameMode::FourFfa => "4p_ffa",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GameMode::TwoPlayer => "2P",
            GameMode::FourPartners => "4P Partners",
            GameMode::FourFfa => "4P FFA",
        }
    }

    pub fn active_seats(self) -> &'static [Seat] {
        match self {
            GameMode::TwoPlayer => &[Seat::South, Seat::North],
            GameMode::FourPartners | GameMode::FourFfa => &Seat::ALL,
        }
    }

    pub fn num_sides(self) -> u8 {
        match self {
            GameMode::TwoPlayer | GameMode::FourPartners => 2,
            GameMode::FourFfa => 4,
        }
    }

    pub fn seat_side(self, seat: Seat) -> u8 {
        match self {
            GameMode::TwoPlayer => match seat {
                Seat::South => 0,
                Seat::North => 1,
                Seat::West => 0,
                Seat::East => 1,
            },
            GameMode::FourPartners => match seat {
                Seat::South | Seat::North => 0,
                Seat::West | Seat::East => 1,
            },
            GameMode::FourFfa => seat as u8,
        }
    }

    pub fn side_color(self, side: u8) -> PieceColor {
        match self {
            GameMode::TwoPlayer | GameMode::FourPartners => {
                if side == 0 {
                    PieceColor::Red
                } else {
                    PieceColor::Black
                }
            }
            GameMode::FourFfa => match side {
                0 => PieceColor::Red,
                1 => PieceColor::Gold,
                2 => PieceColor::Black,
                _ => PieceColor::Green,
            },
        }
    }

    pub fn side_name(self, side: u8) -> &'static str {
        match self {
            GameMode::TwoPlayer => {
                if side == 0 {
                    "Red (South)"
                } else {
                    "Black (North)"
                }
            }
            GameMode::FourPartners => {
                if side == 0 {
                    "Team Red (S+N)"
                } else {
                    "Team Black (W+E)"
                }
            }
            GameMode::FourFfa => match side {
                0 => "Red (South)",
                1 => "Gold (West)",
                2 => "Black (North)",
                _ => "Green (East)",
            },
        }
    }

    pub fn default_human_seats(self) -> [bool; 4] {
        match self {
            // South human, others AI by default per SPEC §4.
            GameMode::TwoPlayer | GameMode::FourPartners | GameMode::FourFfa => {
                [true, false, false, false]
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiDifficulty {
    Easy,
    Casual,
    Normal,
    Hard,
    Expert,
}

impl AiDifficulty {
    /// All five tiers, weakest first (index order 0..=4).
    pub const ALL: [AiDifficulty; 5] = [
        AiDifficulty::Easy,
        AiDifficulty::Casual,
        AiDifficulty::Normal,
        AiDifficulty::Hard,
        AiDifficulty::Expert,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AiDifficulty::Easy => "Easy",
            AiDifficulty::Casual => "Casual",
            AiDifficulty::Normal => "Normal",
            AiDifficulty::Hard => "Hard",
            AiDifficulty::Expert => "Expert",
        }
    }

    pub fn index(self) -> i32 {
        match self {
            AiDifficulty::Easy => 0,
            AiDifficulty::Casual => 1,
            AiDifficulty::Normal => 2,
            AiDifficulty::Hard => 3,
            AiDifficulty::Expert => 4,
        }
    }

    /// Unknown indices fall back to Normal.
    pub fn from_index(i: i32) -> AiDifficulty {
        match i {
            0 => AiDifficulty::Easy,
            1 => AiDifficulty::Casual,
            3 => AiDifficulty::Hard,
            4 => AiDifficulty::Expert,
            _ => AiDifficulty::Normal,
        }
    }

    /// Unknown labels fall back to Normal.
    pub fn from_label(s: &str) -> AiDifficulty {
        AiDifficulty::ALL
            .into_iter()
            .find(|d| d.label().eq_ignore_ascii_case(s))
            .unwrap_or(AiDifficulty::Normal)
    }

    /// Regular-shot jitter: (angle deg, power fraction).
    pub fn shot_jitter(self) -> (f32, f32) {
        match self {
            AiDifficulty::Easy => (4.2, 0.13),
            AiDifficulty::Casual => (1.5, 0.055),
            AiDifficulty::Normal => (1.0, 0.040),
            AiDifficulty::Hard => (0.68, 0.027),
            AiDifficulty::Expert => (0.42, 0.018),
        }
    }

    /// Opening (teikkaus) shot jitter: (angle deg, power fraction).
    pub fn teikkaus_jitter(self) -> (f32, f32) {
        match self {
            AiDifficulty::Easy => (3.0, 0.14),
            AiDifficulty::Casual => (1.4, 0.065),
            AiDifficulty::Normal => (1.0, 0.047),
            AiDifficulty::Hard => (0.72, 0.032),
            AiDifficulty::Expert => (0.5, 0.02),
        }
    }

    /// Number of candidate molo positions evaluated.
    pub fn candidates(self) -> usize {
        match self {
            AiDifficulty::Easy => 5,
            AiDifficulty::Casual => 9,
            AiDifficulty::Normal => 11,
            AiDifficulty::Hard => 13,
            AiDifficulty::Expert => 15,
        }
    }

    /// Bank-shot aim noise half-range (deg).
    pub fn bank_noise(self) -> f32 {
        match self {
            AiDifficulty::Easy => 14.0,
            AiDifficulty::Casual => 5.0,
            AiDifficulty::Normal => 3.5,
            AiDifficulty::Hard => 2.2,
            AiDifficulty::Expert => 1.2,
        }
    }
}

/// Table seats in clockwise tournament order: South -> West -> North -> East.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    South = 0,
    West = 1,
    North = 2,
    East = 3,
}

impl Seat {
    pub const ALL: [Seat; 4] = [Seat::South, Seat::West, Seat::North, Seat::East];

    pub fn from_index(i: usize) -> Self {
        match i & 3 {
            0 => Seat::South,
            1 => Seat::West,
            2 => Seat::North,
            _ => Seat::East,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Seat::South => "South",
            Seat::West => "West",
            Seat::North => "North",
            Seat::East => "East",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Seat::South => "S",
            Seat::West => "W",
            Seat::North => "N",
            Seat::East => "E",
        }
    }

    /// Unit vector pointing across the board away from the shooter's own rail.
    pub fn forward(self) -> Vec2 {
        match self {
            Seat::South => vec2(0.0, 1.0),
            Seat::West => vec2(1.0, 0.0),
            Seat::North => vec2(0.0, -1.0),
            Seat::East => vec2(-1.0, 0.0),
        }
    }

    /// Unit vector pointing to the shooter's right along their baseline.
    pub fn right(self) -> Vec2 {
        match self {
            Seat::South => vec2(1.0, 0.0),
            Seat::West => vec2(0.0, -1.0),
            Seat::North => vec2(-1.0, 0.0),
            Seat::East => vec2(0.0, 1.0),
        }
    }

    pub fn local_to_world(self, local: Vec2) -> Vec2 {
        self.right() * local.x + self.forward() * local.y
    }

    pub fn world_to_local(self, world: Vec2) -> Vec2 {
        vec2(world.dot(self.right()), world.dot(self.forward()))
    }

    pub fn opposite_rail(self) -> RailId {
        match self {
            Seat::South => RailId::North,
            Seat::West => RailId::East,
            Seat::North => RailId::South,
            Seat::East => RailId::West,
        }
    }

    pub fn camera_angle_deg(self) -> f32 {
        match self {
            Seat::South => 0.0,
            Seat::West => 90.0,
            Seat::North => 180.0,
            Seat::East => 270.0,
        }
    }

    pub fn next_in_mode(self, mode: GameMode) -> Seat {
        match mode {
            GameMode::TwoPlayer => match self {
                Seat::South => Seat::North,
                _ => Seat::South,
            },
            GameMode::FourPartners | GameMode::FourFfa => Seat::from_index(self as usize + 1),
        }
    }
}

/// Turned wooden disc lacquer colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceColor {
    Red = 0,
    Black = 1,
    Gold = 2,
    Green = 3,
}

impl PieceColor {
    pub fn from_id(id: u8) -> Self {
        match id {
            0 => PieceColor::Red,
            1 => PieceColor::Black,
            2 => PieceColor::Gold,
            _ => PieceColor::Green,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PieceColor::Red => "Red",
            PieceColor::Black => "Black",
            PieceColor::Gold => "Gold",
            PieceColor::Green => "Green",
        }
    }
}

pub const MAX_AIM_ANGLE_DEG: f32 = 80.0;
pub const MIN_SHOT_POWER: f32 = 0.05;
pub const FULL_PULL_SCREEN_FRAC: f32 = 0.25;
/// Power curve exponent: power = t^1.1.
pub const POWER_CURVE_EXP: f32 = 1.1;

/// Seconds to pause with all bodies at rest before showing the post-shot result banner.
pub const POST_STOP_DELAY_S: f32 = 0.0;
/// Seconds to show the post-shot result banner (tappable to dismiss) before switching turns.
pub const BANNER_DURATION_S: f32 = 0.0;
/// Seconds to pulse pocket rings and glow returned/restored pieces.
pub const HIGHLIGHT_DURATION_S: f32 = 1.5;
/// Seconds AI shows its stick and aim line before firing.
pub const AI_AIM_DURATION_S: f32 = 1.0;

/// Compute forward-clamped aim angle (`[-80°, +80°]`) and whether clamping occurred
/// from a local-space pull vector (`molo_local - finger_local`, where `+Y` is straight forward).
pub fn clamp_aim_from_pull_local(pull_local: Vec2, fallback_deg: f32) -> (f32, bool) {
    if pull_local.length_squared() < 1e-8 {
        let clamped = fallback_deg.clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
        return (clamped, fallback_deg.abs() > MAX_AIM_ANGLE_DEG);
    }
    let raw_deg = pull_local.x.atan2(pull_local.y).to_degrees();
    let clamped = raw_deg.clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
    (clamped, raw_deg.abs() > MAX_AIM_ANGLE_DEG)
}

/// Map screen pull-back distance (`finger -> molo` in logical px) to `0.0..=1.0` over `25%` of `min(w, h)`.
#[allow(dead_code)]
pub fn power_from_pullback_px(pull_dist_px: f32, screen_w: f32, screen_h: f32) -> f32 {
    let full_span = (screen_w.min(screen_h) * FULL_PULL_SCREEN_FRAC).max(1.0);
    power_from_span(pull_dist_px, full_span)
}

/// Map a drag distance to power over an explicit full-power span (px), curve t^1.1.
pub fn power_from_span(pull_dist_px: f32, full_span: f32) -> f32 {
    (pull_dist_px.max(0.0) / full_span.max(1.0))
        .clamp(0.0, 1.0)
        .powf(POWER_CURVE_EXP)
}

/// Push-forward cancel (v0.1.10): pushing the finger from the grab point toward the board
/// (away from the shooter) warns, then past -100% resets to placing the molo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushCancel {
    None,
    Warn,
    Reset,
}

/// Fraction of `cancel_span` of forward push where the cancel warning starts.
pub const PUSH_WARN_FRAC: f32 = 0.4;
/// Forward push must exceed this times the sideways movement to count as a warning,
/// so steep side shots with slight upward drift are not disrupted.
pub const PUSH_WARN_LATERAL_RATIO: f32 = 0.7;

/// Classify a drag `delta` (screen px from the grab point) against the shooter's screen-space
/// `forward_dir` (unit vector toward the board) and the -100% `cancel_span` in px.
pub fn push_cancel_state(delta: Vec2, forward_dir: Vec2, cancel_span: f32) -> PushCancel {
    let fwd = delta.dot(forward_dir);
    let lateral = delta.perp_dot(forward_dir).abs();
    let span = cancel_span.max(1.0);
    if fwd >= span {
        PushCancel::Reset
    } else if fwd >= span * PUSH_WARN_FRAC && fwd >= lateral * PUSH_WARN_LATERAL_RATIO {
        PushCancel::Warn
    } else {
        PushCancel::None
    }
}

/// Room (px) from `grab` to the screen edge along unit `dir`, minus a 2 px margin.
pub fn room_along(grab: Vec2, dir: Vec2, sw: f32, sh: f32) -> f32 {
    let tx = if dir.x > 1e-4 {
        (sw - 2.0 - grab.x) / dir.x
    } else if dir.x < -1e-4 {
        (grab.x - 2.0) / -dir.x
    } else {
        f32::INFINITY
    };
    let ty = if dir.y > 1e-4 {
        (sh - 2.0 - grab.y) / dir.y
    } else if dir.y < -1e-4 {
        (grab.y - 2.0) / -dir.y
    } else {
        f32::INFINITY
    };
    tx.min(ty)
}

/// Releases below 5% power abort the shot instead of firing.
pub fn is_release_cancelled(power01: f32) -> bool {
    power01 < MIN_SHOT_POWER
}

/// Player aim-guide level controlling the forward dotted line and target ring.
/// The power arc behind the molo stays visible on all five levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerLevel {
    Rookie = 1,
    Casual = 2,
    Club = 3,
    Pro = 4,
    Expert = 5,
}

impl PlayerLevel {
    pub fn number(self) -> u8 {
        self as u8
    }

    /// Unknown numbers fall back to Rookie (1).
    pub fn from_number(n: i32) -> PlayerLevel {
        match n {
            2 => PlayerLevel::Casual,
            3 => PlayerLevel::Club,
            4 => PlayerLevel::Pro,
            5 => PlayerLevel::Expert,
            _ => PlayerLevel::Rookie,
        }
    }

    pub fn from_pref(raw: &str) -> PlayerLevel {
        match raw.trim() {
            "2" => PlayerLevel::Casual,
            "3" => PlayerLevel::Club,
            "4" => PlayerLevel::Pro,
            "5" => PlayerLevel::Expert,
            _ => PlayerLevel::Rookie,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PlayerLevel::Rookie => "Rookie",
            PlayerLevel::Casual => "Casual",
            PlayerLevel::Club => "Club",
            PlayerLevel::Pro => "Pro",
            PlayerLevel::Expert => "Expert",
        }
    }

    /// Fraction of `max_trace` drawn as the forward dotted aim line.
    pub fn guide_fraction(self) -> f32 {
        match self {
            PlayerLevel::Rookie => 1.0,
            PlayerLevel::Casual => 0.60,
            PlayerLevel::Club => 0.35,
            PlayerLevel::Pro => 0.15,
            PlayerLevel::Expert => 0.0,
        }
    }

    pub fn show_target_ring(self) -> bool {
        matches!(self, PlayerLevel::Rookie)
    }

    pub fn aim_guide_end(self, max_trace: f32) -> f32 {
        max_trace.max(0.0) * self.guide_fraction()
    }
}

#[derive(Clone, Debug)]
pub struct MatchConfig {
    pub mode: GameMode,
    pub seat_human: [bool; 4],
    pub ai_difficulty: AiDifficulty,
    pub player_level: PlayerLevel,
    pub physics_preset: PhysicsPreset,
    pub rotate_to_shooter: bool,
    pub tabletop_tilt: bool,
    pub ortho_view: bool,
}

impl Default for MatchConfig {
    fn default() -> Self {
        let mode = GameMode::TwoPlayer;
        Self {
            mode,
            seat_human: mode.default_human_seats(),
            ai_difficulty: AiDifficulty::Normal,
            player_level: PlayerLevel::Rookie,
            physics_preset: PhysicsPreset::Realistic,
            rotate_to_shooter: true,
            tabletop_tilt: false,
            ortho_view: false,
        }
    }
}

impl MatchConfig {
    pub fn is_human(&self, seat: Seat) -> bool {
        self.seat_human[seat as usize]
    }

    pub fn first_human_seat(&self) -> Option<Seat> {
        self.mode
            .active_seats()
            .iter()
            .copied()
            .find(|&s| self.is_human(s))
    }

    /// Returns `Some(seat)` when there is exactly one active human seat in the match,
    /// allowing result banners to address the player directly as `"You"`.
    pub fn single_human_seat(&self) -> Option<Seat> {
        let mut found = None;
        for &s in self.mode.active_seats() {
            if self.is_human(s) {
                if found.is_some() {
                    return None;
                }
                found = Some(s);
            }
        }
        found
    }

    /// True when human players sit on two or more distinct competing sides/teams (pass-and-play).
    pub fn humans_on_multiple_sides(&self) -> bool {
        let mut side_mask = 0u8;
        for &s in self.mode.active_seats() {
            if self.is_human(s) {
                side_mask |= 1 << self.mode.seat_side(s);
            }
        }
        side_mask.count_ones() >= 2
    }

    /// True when 2-Player mode has two human players (South and North).
    pub fn is_two_human_2p(&self) -> bool {
        self.mode == GameMode::TwoPlayer && self.is_human(Seat::South) && self.is_human(Seat::North)
    }

    /// True when opposite-side Tabletop 2P tilt and dual-side stats are active.
    pub fn tabletop_active(&self) -> bool {
        self.tabletop_tilt && self.is_two_human_2p()
    }

    /// Perspective tilt sign: `+1.0` tilts toward the bottom (South),
    /// `-1.0` tilts toward the top (North) in Tabletop 2P mode on North's turn,
    /// `0.0` in strict top-down orthographic mode.
    pub fn camera_tilt_sign(&self, active_seat: Seat) -> f32 {
        if self.ortho_view {
            0.0
        } else if self.tabletop_active() && active_seat == Seat::North {
            -1.0
        } else {
            1.0
        }
    }

    /// Determine which seat the 3D camera should face.
    /// - In Tabletop 2P mode, keeps South at the bottom and North at the top (no 180-deg yaw)
    ///   while flipping the perspective tilt via `camera_tilt_sign`.
    /// - Fixed on the human's side whenever all humans are on one side/team (including AI turns).
    /// - In multi-side pass-and-play, eases to `active_seat` when `rotate_to_shooter` is On,
    ///   or stays fixed on the first human's seat when Off.
    pub fn camera_target_seat(&self, active_seat: Seat) -> Seat {
        if self.tabletop_active() {
            Seat::South
        } else if self.humans_on_multiple_sides() && self.rotate_to_shooter {
            active_seat
        } else {
            self.first_human_seat().unwrap_or(Seat::South)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchPhase {
    Teikkaus,
    Aim,
    Moving,
    GameOver,
}

impl MatchPhase {
    pub fn id_str(self) -> &'static str {
        match self {
            MatchPhase::Teikkaus => "teikkaus",
            MatchPhase::Aim => "aim",
            MatchPhase::Moving => "moving",
            MatchPhase::GameOver => "gameover",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UusintaTier {
    None,
    Four,
    Two,
    One,
    Molo,
}

impl UusintaTier {
    pub fn pieces_per_side(self) -> usize {
        match self {
            UusintaTier::None => 8,
            UusintaTier::Four => 4,
            UusintaTier::Two => 2,
            UusintaTier::One => 1,
            UusintaTier::Molo => 0,
        }
    }

    pub fn next(self) -> Self {
        match self {
            UusintaTier::None => UusintaTier::Four,
            UusintaTier::Four => UusintaTier::Two,
            UusintaTier::Two => UusintaTier::One,
            UusintaTier::One | UusintaTier::Molo => UusintaTier::Molo,
        }
    }

    pub fn badge_label(self) -> Option<&'static str> {
        match self {
            UusintaTier::None => None,
            UusintaTier::Four => Some("Uusinta (4)"),
            UusintaTier::Two => Some("Uusinta (2)"),
            UusintaTier::One => Some("Uusinta (1)"),
            UusintaTier::Molo => Some("Molo-Uusinta"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    Neutral,
    Good,
    Warn,
    Win,
}

/// Active 2-Player Mummo obligation on a disc sitting in the opponent's `pimeä`.
#[derive(Clone, Copy, Debug)]
pub struct MummoObligation {
    pub disc_id: usize,
    pub owed_by_side: u8,
    pub victim_seat: Seat,
    pub turns_left: u8,
    pub created_this_turn: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeikkausDisq {
    TouchedPieces,
    MoloPocketed,
    LeftBoard,
    MissedFarRail,
}

impl TeikkausDisq {
    pub fn reason(self) -> &'static str {
        match self {
            TeikkausDisq::TouchedPieces => "touched pieces",
            TeikkausDisq::MoloPocketed => "molo pocketed",
            TeikkausDisq::LeftBoard => "molo left board",
            TeikkausDisq::MissedFarRail => "missed far rail",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TeikkausEntry {
    pub side: u8,
    pub seat: Seat,
    pub dist_to_baseline: Option<f32>,
    pub disq: Option<TeikkausDisq>,
}

#[derive(Clone, Debug)]
pub enum PendingTransition {
    NextTeikkausShooter,
    StartRoundFromTeikkaus {
        win_side: u8,
        win_seat: Seat,
        announcement: String,
    },
    ContinueTurn {
        seat: Seat,
        keep_norm_x: f32,
    },
    SwitchTurn {
        next_seat: Seat,
    },
    StartUusinta {
        tied_sides: Vec<u8>,
        starter_side: u8,
    },
}

#[derive(Clone, Debug)]
pub enum PostShotState {
    Pause {
        #[allow(dead_code)]
        timer: f32,
    },
    Banner {
        timer: f32,
        text: String,
        tone: BannerTone,
        transition: PendingTransition,
    },
}

/// Returns whether `world_pos` lies inside `seat`'s `pimeä` (between own rail and own baseline).
pub fn is_in_pimea(world_pos: Vec2, seat: Seat) -> bool {
    let local = seat.world_to_local(world_pos);
    local.y < -BASELINE_OFFSET && local.y > -HALF_PLAY && local.x.abs() < HALF_PLAY
}

/// Full tournament match state.
#[derive(Clone, Debug)]
pub struct MatchState {
    pub config: MatchConfig,
    pub world: PhysicsWorld,
    pub phase: MatchPhase,
    pub active_seat: Seat,
    pub molo_norm_x: f32,
    pub aim_angle_deg: f32,
    pub aim_power: f32,
    pub status_text: String,
    pub banner_tone: BannerTone,

    pub debt: [u8; 4],
    pub mummos: Vec<MummoObligation>,
    pub(crate) pre_shot_opp_pimea: Vec<(usize, bool)>,

    pub starting_side: u8,
    pub active_sides: Vec<u8>,
    pub turns_started: [u32; 4],
    pub catch_up_target_turns: Option<u32>,
    pub cleared_sides: Vec<u8>,
    pub uusinta: UusintaTier,
    pub uusinta_rounds: u32,

    pub teikkaus_queue: Vec<(u8, Seat)>,
    pub teikkaus_results: Vec<TeikkausEntry>,
    pub is_molo_uusinta: bool,
    pub(crate) teikkaus_was_moving: bool,
    pub(crate) pre_teikkaus_discs: Vec<Disc>,
    pub(crate) teikkaus_touched_pieces: bool,

    pub post_shot: Option<PostShotState>,
    /// Latest shot result / event text shown in row 1 of the static banner.
    pub last_result: String,
    pub pocket_highlights: [f32; 4],
    pub returned_highlights: Vec<(usize, f32)>,

    pub shot_count: u32,
    pub total_turns: u32,
    pub fouls_by_side: [u32; 4],
    pub pocketed_total_by_side: [u32; 4],
    pub winner_side: Option<u8>,
    pub(crate) next_disc_id: usize,
}

impl MatchState {
    /// Reset the stick to straight ahead (local 0 deg, drawn straight down behind the molo
    /// for the shooter) with no pull-back. Used by every cancel path (v0.1.12).
    pub fn reset_aim(&mut self) {
        self.aim_angle_deg = 0.0;
        self.aim_power = 0.0;
    }

    pub fn new(config: MatchConfig) -> Self {
        let mut state = Self {
            world: PhysicsWorld::new(config.physics_preset),
            config,
            phase: MatchPhase::Teikkaus,
            active_seat: Seat::South,
            molo_norm_x: 0.0,
            aim_angle_deg: 0.0,
            aim_power: 0.65,
            status_text: String::new(),
            banner_tone: BannerTone::Neutral,
            debt: [0; 4],
            mummos: Vec::new(),
            pre_shot_opp_pimea: Vec::new(),
            starting_side: 0,
            active_sides: Vec::new(),
            turns_started: [0; 4],
            catch_up_target_turns: None,
            cleared_sides: Vec::new(),
            uusinta: UusintaTier::None,
            uusinta_rounds: 0,
            teikkaus_queue: Vec::new(),
            teikkaus_results: Vec::new(),
            is_molo_uusinta: false,
            teikkaus_was_moving: false,
            pre_teikkaus_discs: Vec::new(),
            teikkaus_touched_pieces: false,
            post_shot: None,
            last_result: String::new(),
            pocket_highlights: [0.0; 4],
            returned_highlights: Vec::new(),
            shot_count: 0,
            total_turns: 0,
            fouls_by_side: [0; 4],
            pocketed_total_by_side: [0; 4],
            winner_side: None,
            next_disc_id: 0,
        };
        state.start_match_with_teikkaus();
        state
    }

    /// Initialize starting rack and start the Teikkaus opening round.
    pub fn start_match_with_teikkaus(&mut self) {
        self.world = PhysicsWorld::new(self.config.physics_preset);
        self.debt = [0; 4];
        self.mummos.clear();
        self.turns_started = [0; 4];
        self.catch_up_target_turns = None;
        self.cleared_sides.clear();
        self.uusinta = UusintaTier::None;
        self.uusinta_rounds = 0;
        self.shot_count = 0;
        self.total_turns = 0;
        self.fouls_by_side = [0; 4];
        self.pocketed_total_by_side = [0; 4];
        self.winner_side = None;
        self.is_molo_uusinta = false;
        self.pre_teikkaus_discs.clear();
        self.teikkaus_touched_pieces = false;
        self.post_shot = None;
        self.last_result.clear();
        self.pocket_highlights = [0.0; 4];
        self.returned_highlights.clear();

        let num_sides = self.config.mode.num_sides();
        self.active_sides = (0..num_sides).collect();
        self.setup_rack_for_tier(UusintaTier::None, &self.active_sides.clone());

        self.teikkaus_queue.clear();
        self.teikkaus_results.clear();
        for side in 0..num_sides {
            let rep_seat = self.representative_seat_for_side(side);
            self.teikkaus_queue.push((side, rep_seat));
        }

        self.phase = MatchPhase::Teikkaus;
        self.teikkaus_was_moving = false;
        self.prepare_next_teikkaus_shooter();
    }

    /// Skip Teikkaus and immediately begin regular play with Seat::South starting.
    pub fn skip_teikkaus(&mut self) {
        if self.phase != MatchPhase::Teikkaus && self.is_molo_uusinta {
            return;
        }
        let num_sides = self.config.mode.num_sides();
        self.active_sides = (0..num_sides).collect();
        self.is_molo_uusinta = false;
        self.teikkaus_was_moving = false;
        self.teikkaus_touched_pieces = false;
        self.post_shot = None;
        self.last_result.clear();
        self.pocket_highlights = [0.0; 4];
        self.returned_highlights.clear();
        self.teikkaus_queue.clear();
        self.teikkaus_results.clear();
        if !self.pre_teikkaus_discs.is_empty() {
            self.world.discs = std::mem::take(&mut self.pre_teikkaus_discs);
            self.world.stop_all();
        } else {
            self.setup_rack_for_tier(UusintaTier::None, &self.active_sides.clone());
        }
        self.begin_round_play(0, Seat::South, "Teikkaus skipped - South starts");
    }

    fn representative_seat_for_side(&self, side: u8) -> Seat {
        let candidates: &[Seat] = match self.config.mode {
            GameMode::TwoPlayer => {
                if side == 0 {
                    &[Seat::South]
                } else {
                    &[Seat::North]
                }
            }
            GameMode::FourPartners => {
                if side == 0 {
                    &[Seat::South, Seat::North]
                } else {
                    &[Seat::West, Seat::East]
                }
            }
            GameMode::FourFfa => match side {
                0 => &[Seat::South],
                1 => &[Seat::West],
                2 => &[Seat::North],
                _ => &[Seat::East],
            },
        };
        for &seat in candidates {
            if self.config.is_human(seat) {
                return seat;
            }
        }
        candidates[0]
    }

    fn prepare_next_teikkaus_shooter(&mut self) {
        if let Some(&(_side, seat)) = self.teikkaus_queue.first() {
            self.world.stop_all();
            self.active_seat = seat;
            self.phase = MatchPhase::Teikkaus;
            self.aim_angle_deg = 0.0;
            self.aim_power = match self.config.physics_preset {
                PhysicsPreset::Realistic => 0.63,
                PhysicsPreset::Forgiving => 0.44,
            };
            // Default to an open-rail lane (`norm_x = 0.75 -> +0.191 m`) clear of the centre rack.
            self.place_molo_norm(0.75);
            let title = if self.is_molo_uusinta {
                "Molo-Uusinta"
            } else {
                "Teikkaus"
            };
            self.status_text = format!("{title}: {}", self.seat_turn_phrase(seat));
            self.banner_tone = BannerTone::Neutral;
        } else {
            let (win_side, win_seat, msg, _) = self.compute_teikkaus_summary();
            if self.is_molo_uusinta {
                self.declare_winner(
                    win_side,
                    &format!(
                        "{} wins Molo-Uusinta!",
                        self.config.mode.side_name(win_side)
                    ),
                );
            } else {
                self.begin_round_play(win_side, win_seat, &msg);
            }
        }
    }

    fn seat_subject_cap(&self, seat: Seat) -> &'static str {
        if self.config.single_human_seat() == Some(seat) {
            "You"
        } else {
            seat.name()
        }
    }

    fn seat_starts_phrase(&self, seat: Seat) -> String {
        if self.config.single_human_seat() == Some(seat) {
            "you start".to_owned()
        } else {
            format!("{} starts", seat.name())
        }
    }

    fn seat_turn_phrase(&self, seat: Seat) -> String {
        if self.config.single_human_seat() == Some(seat) {
            "your turn".to_owned()
        } else {
            format!("{}'s turn", seat.name())
        }
    }

    fn seat_shot_phrase(&self, seat: Seat) -> String {
        if self.config.single_human_seat() == Some(seat) {
            "your shot".to_owned()
        } else {
            format!("{}'s shot", seat.name())
        }
    }

    fn seat_shoot_again_phrase(&self, seat: Seat) -> String {
        if self.config.single_human_seat() == Some(seat) {
            "shoot again".to_owned()
        } else {
            format!("{} shoots again", seat.name())
        }
    }

    fn compute_teikkaus_summary(&self) -> (u8, Seat, String, BannerTone) {
        let mut best: Option<TeikkausEntry> = None;
        for entry in &self.teikkaus_results {
            if let Some(d) = entry.dist_to_baseline {
                let is_better = match best.and_then(|b| b.dist_to_baseline) {
                    None => true,
                    Some(prev) => d < prev,
                };
                if is_better {
                    best = Some(*entry);
                }
            }
        }

        let (win_side, win_seat) = if let Some(b) = best {
            (b.side, b.seat)
        } else {
            let s0 = self.active_sides.first().copied().unwrap_or(0);
            (s0, self.representative_seat_for_side(s0))
        };

        let compact_dq = self.teikkaus_results.len() > 2;
        let parts: Vec<String> = self
            .teikkaus_results
            .iter()
            .map(|e| {
                let who = self.seat_subject_cap(e.seat);
                if let Some(d) = e.dist_to_baseline {
                    let cm = (d * 100.0).round() as i32;
                    format!("{who}: {cm} cm")
                } else {
                    let why = e.disq.unwrap_or(TeikkausDisq::MissedFarRail).reason();
                    if compact_dq {
                        format!("{who}: DQ ({why})")
                    } else {
                        format!("{who}: disqualified ({why})")
                    }
                }
            })
            .collect();

        let starter = self.seat_starts_phrase(win_seat);
        let msg = format!("{} - {starter}", parts.join(", "));
        let tone = if self.config.single_human_seat() == Some(win_seat) && best.is_some() {
            BannerTone::Good
        } else if best.is_none() {
            BannerTone::Warn
        } else {
            BannerTone::Neutral
        };
        (win_side, win_seat, msg, tone)
    }

    fn begin_round_play(&mut self, starter_side: u8, starter_seat: Seat, announcement: &str) {
        self.starting_side = starter_side;
        self.turns_started = [0; 4];
        self.catch_up_target_turns = None;
        self.cleared_sides.clear();
        self.mummos.clear();
        self.debt = [0; 4];

        self.active_seat = starter_seat;
        self.turns_started[starter_side as usize] = 1;
        self.total_turns += 1;
        self.phase = MatchPhase::Aim;
        self.aim_angle_deg = 0.0;
        self.aim_power = 0.72;
        self.place_molo_norm(0.0);
        self.status_text = announcement.to_owned();
        self.banner_tone = BannerTone::Good;
    }

    /// Populate board discs for regular play (`UusintaTier::None`) or Uusinta (`4 -> 2 -> 1`).
    pub fn setup_rack_for_tier(&mut self, tier: UusintaTier, participating_sides: &[u8]) {
        self.world.discs.clear();
        self.world.stop_all();
        self.next_disc_id = 0;

        if tier == UusintaTier::Molo {
            return;
        }

        let step = 2.0 * R_DISC + 0.0005;
        match self.config.mode {
            GameMode::TwoPlayer | GameMode::FourFfa => {
                let count = match tier {
                    UusintaTier::None => 8,
                    t => t.pieces_per_side(),
                };
                for &seat in self.config.mode.active_seats() {
                    let side = self.config.mode.seat_side(seat);
                    if !participating_sides.contains(&side) {
                        continue;
                    }
                    let color_id = self.config.mode.side_color(side) as u8;
                    self.spawn_rail_row(seat, side, color_id, count, step);
                }
            }
            GameMode::FourPartners => {
                // In regular 4P Partners, each of the 4 seats has 8 pieces on their opposite rail (16 per team).
                // In Uusinta, `tier.pieces_per_side()` is total pieces per team (`4 -> 2 -> 1`).
                for &side in participating_sides {
                    let color_id = self.config.mode.side_color(side) as u8;
                    let seats = if side == 0 {
                        [Seat::South, Seat::North]
                    } else {
                        [Seat::West, Seat::East]
                    };
                    match tier {
                        UusintaTier::None => {
                            self.spawn_rail_row(seats[0], side, color_id, 8, step);
                            self.spawn_rail_row(seats[1], side, color_id, 8, step);
                        }
                        UusintaTier::Four => {
                            self.spawn_rail_row(seats[0], side, color_id, 2, step);
                            self.spawn_rail_row(seats[1], side, color_id, 2, step);
                        }
                        UusintaTier::Two => {
                            self.spawn_rail_row(seats[0], side, color_id, 1, step);
                            self.spawn_rail_row(seats[1], side, color_id, 1, step);
                        }
                        UusintaTier::One => {
                            self.spawn_rail_row(seats[0], side, color_id, 1, step);
                        }
                        UusintaTier::Molo => {}
                    }
                }
            }
        }
    }

    fn spawn_rail_row(&mut self, seat: Seat, side: u8, color_id: u8, count: usize, step: f32) {
        let local_y = HALF_PLAY - R_DISC;
        let half = (count as f32 - 1.0) * 0.5;
        for i in 0..count {
            let local_x = (i as f32 - half) * step;
            let pos = seat.local_to_world(vec2(local_x, local_y));
            let id = self.next_disc_id;
            self.next_disc_id += 1;
            self.world.discs.push(Disc {
                id,
                side,
                color_id,
                pos,
                vel: Vec2::ZERO,
                state: BodyState::OnBoard,
            });
        }
    }

    /// Place the molo along the active shooter's baseline (`norm_x` in `-1.0..=1.0`),
    /// shifting automatically to the nearest non-overlapping baseline position if blocked.
    pub fn place_molo_norm(&mut self, requested_norm_x: f32) {
        let clamped_norm = requested_norm_x.clamp(-1.0, 1.0);
        let target_x = clamped_norm * BASELINE_HALF_SPAN;
        let resolved_x = self.find_valid_baseline_x(self.active_seat, target_x);
        self.molo_norm_x = (resolved_x / BASELINE_HALF_SPAN).clamp(-1.0, 1.0);
        self.world.molo.pos = self
            .active_seat
            .local_to_world(vec2(resolved_x, -BASELINE_OFFSET));
        self.world.molo.vel = Vec2::ZERO;
        self.world.molo.state = BodyState::OnBoard;
        self.world.molo.visible = true;
    }

    pub fn find_valid_baseline_x(&self, seat: Seat, target_x: f32) -> f32 {
        let target_x = target_x.clamp(-BASELINE_HALF_SPAN, BASELINE_HALF_SPAN);
        let min_sep = R_MOLO + R_DISC + 0.0005;
        let min_sep_sq = min_sep * min_sep;

        let is_clear =
            |lx: f32| -> bool {
                let p = seat.local_to_world(vec2(lx, -BASELINE_OFFSET));
                !self.world.discs.iter().any(|d| {
                    d.state == BodyState::OnBoard && d.pos.distance_squared(p) < min_sep_sq
                })
            };

        if is_clear(target_x) {
            return target_x;
        }

        let mut step = 0.002;
        while step <= BASELINE_HALF_SPAN * 2.0 {
            for sign in [-1.0_f32, 1.0_f32] {
                let cand = target_x + sign * step;
                if (-BASELINE_HALF_SPAN..=BASELINE_HALF_SPAN).contains(&cand) && is_clear(cand) {
                    return cand;
                }
            }
            step += 0.002;
        }

        // Extreme fallback if all 51 cm of the baseline are covered by discs: pick maximum clearance.
        let mut best_x = target_x;
        let mut best_clear = -1.0_f32;
        let mut i = -128;
        while i <= 128 {
            let lx = (i as f32 / 128.0) * BASELINE_HALF_SPAN;
            let p = seat.local_to_world(vec2(lx, -BASELINE_OFFSET));
            let min_d = self
                .world
                .discs
                .iter()
                .filter(|d| d.state == BodyState::OnBoard)
                .map(|d| d.pos.distance_squared(p))
                .fold(f32::MAX, f32::min);
            if min_d > best_clear {
                best_clear = min_d;
                best_x = lx;
            }
            i += 1;
        }
        best_x
    }

    /// Returns world-space unit aim direction for `angle_deg` (`0°` = straight forward, `+` = right).
    /// Strictly clamps angle to `[-80°, +80°]` so forward velocity component is always `> 0`.
    pub fn aim_direction_for(&self, angle_deg: f32) -> Vec2 {
        let clamped_deg = angle_deg.clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
        let rad = clamped_deg.to_radians();
        let local_dir = vec2(rad.sin(), rad.cos());
        self.active_seat.local_to_world(local_dir).normalize()
    }

    /// Attempt a forward stroke using a world-space velocity vector.
    /// Returns `Err` without firing if the stroke does not have a positive forward component.
    pub fn execute_shot_world(&mut self, vel: Vec2) -> Result<(), &'static str> {
        if (self.phase != MatchPhase::Aim && self.phase != MatchPhase::Teikkaus)
            || self.post_shot.is_some()
        {
            return Err("Cannot shoot right now");
        }
        let local_vel = self.active_seat.world_to_local(vel);
        if local_vel.y <= 0.005 {
            self.status_text = "Forward shots only".to_owned();
            self.banner_tone = BannerTone::Warn;
            return Err("Forward shots only");
        }

        let v_max = self.config.physics_preset.params().v_max;
        let speed = vel.length().clamp(0.05 * v_max, v_max);
        let final_vel = vel.normalize() * speed;

        self.post_shot = None;
        self.last_result.clear();
        if self.phase == MatchPhase::Teikkaus {
            self.teikkaus_was_moving = true;
            self.teikkaus_touched_pieces = false;
            self.pre_teikkaus_discs = self.world.discs.clone();
        } else {
            self.snapshot_pre_shot_pimea();
        }
        self.world.begin_shot(final_vel);
        self.shot_count += 1;
        self.phase = MatchPhase::Moving;
        Ok(())
    }

    /// Execute a stroke parameterized by `angle_deg` (`-80..+80`) and `power01` (`0..1`).
    pub fn execute_shot_polar(&mut self, angle_deg: f32, power01: f32) -> Result<(), &'static str> {
        self.aim_angle_deg = angle_deg.clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
        self.aim_power = power01.clamp(MIN_SHOT_POWER, 1.0);
        let dir = self.aim_direction_for(self.aim_angle_deg);
        let speed = self.aim_power * self.config.physics_preset.params().v_max;
        self.execute_shot_world(dir * speed)
    }

    /// Release an aimed pull-back shot: cancels without firing if `power01 < 0.05`.
    pub fn release_aimed_shot(&mut self, angle_deg: f32, power01: f32) -> bool {
        if is_release_cancelled(power01) {
            return false;
        }
        self.execute_shot_polar(angle_deg, power01).is_ok()
    }

    pub fn camera_target_seat(&self) -> Seat {
        self.config.camera_target_seat(self.active_seat)
    }

    pub fn camera_tilt_sign(&self) -> f32 {
        self.config.camera_tilt_sign(self.active_seat)
    }

    pub fn is_tabletop_active(&self) -> bool {
        self.config.tabletop_active()
    }

    fn snapshot_pre_shot_pimea(&mut self) {
        self.pre_shot_opp_pimea.clear();
        if self.config.mode != GameMode::TwoPlayer {
            return;
        }
        let shooter_side = self.active_side();
        let opp_seat = self.active_seat.next_in_mode(GameMode::TwoPlayer);
        for d in &self.world.discs {
            if d.state == BodyState::OnBoard && d.side != shooter_side {
                self.pre_shot_opp_pimea
                    .push((d.id, is_in_pimea(d.pos, opp_seat)));
            }
        }
    }

    /// Advance moving discs, post-shot timers, and visual highlights by `frame_dt`.
    pub fn step_frame(&mut self, frame_dt: f32) -> StepAudio {
        self.tick_highlights(frame_dt);

        if self.post_shot.is_some() {
            self.resolve_post_shot_now();
            return StepAudio::default();
        }

        if self.phase != MatchPhase::Moving {
            return StepAudio::default();
        }
        let audio = self.world.step_frame(frame_dt);
        if self.world.is_settled() {
            self.world.stop_all();
            self.begin_post_shot_pause();
            // v0.1.8: no settle pause, no blocking banner; resolve immediately.
            self.resolve_post_shot_now();
        }
        audio
    }

    /// v0.1.8: resolve the shot outcome at once. The result text stays in last_result
    /// (row 1 of the static banner) while the next turn starts immediately.
    fn resolve_post_shot_now(&mut self) {
        for _ in 0..4 {
            match self.post_shot.take() {
                Some(PostShotState::Pause { .. }) => self.enter_post_shot_banner(),
                Some(PostShotState::Banner {
                    text, transition, ..
                }) => {
                    self.commit_transition(transition);
                    self.last_result = text;
                }
                None => break,
            }
        }
    }

    fn tick_highlights(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        for h in &mut self.pocket_highlights {
            *h = (*h - dt).max(0.0);
        }
        for (_, t) in &mut self.returned_highlights {
            *t -= dt;
        }
        self.returned_highlights.retain(|(_, t)| *t > 0.0);
    }

    fn mark_returned_highlight(&mut self, disc_id: usize) {
        if let Some((_, t)) = self
            .returned_highlights
            .iter_mut()
            .find(|(id, _)| *id == disc_id)
        {
            *t = HIGHLIGHT_DURATION_S;
        } else {
            self.returned_highlights
                .push((disc_id, HIGHLIGHT_DURATION_S));
        }
    }

    pub fn returned_disc_glow(&self, disc_id: usize) -> f32 {
        self.returned_highlights
            .iter()
            .find(|(id, _)| *id == disc_id)
            .map(|(_, t)| *t)
            .unwrap_or(0.0)
    }

    pub fn active_banner(&self) -> Option<(&str, BannerTone, f32)> {
        match &self.post_shot {
            Some(PostShotState::Banner {
                timer, text, tone, ..
            }) => Some((text.as_str(), *tone, *timer)),
            _ => None,
        }
    }

    pub fn has_active_banner(&self) -> bool {
        matches!(self.post_shot, Some(PostShotState::Banner { .. }))
    }

    pub fn is_post_shot_busy(&self) -> bool {
        self.post_shot.is_some()
    }

    pub fn is_in_teikkaus(&self) -> bool {
        self.phase == MatchPhase::Teikkaus || self.teikkaus_was_moving
    }

    /// Dismiss an active post-shot result banner early (e.g. on tap) and commit the turn switch.
    pub fn dismiss_banner(&mut self) -> bool {
        if let Some(PostShotState::Banner { transition, .. }) = self.post_shot.take() {
            self.commit_transition(transition);
            true
        } else {
            false
        }
    }

    /// Run an active shot immediately to completion (useful for deterministic unit tests).
    #[allow(dead_code)]
    pub fn settle_immediately(&mut self) {
        while self.phase == MatchPhase::Moving {
            if self.post_shot.is_some() {
                self.step_frame(POST_STOP_DELAY_S + BANNER_DURATION_S + 0.1);
                break;
            }
            self.world.step_dt(crate::physics::DT);
            if self.world.is_settled() {
                self.world.stop_all();
                self.begin_post_shot_pause();
                self.step_frame(POST_STOP_DELAY_S + BANNER_DURATION_S + 0.1);
                break;
            }
        }
    }

    fn begin_post_shot_pause(&mut self) {
        if self.teikkaus_was_moving {
            // Immediately restore any disturbed/pocketed/off-board pieces to pre-shot positions.
            let mut disturbed_ids = Vec::new();
            for d in &self.world.discs {
                if self
                    .world
                    .report
                    .disc_was_moved_or_hit(d.id, &self.world.discs)
                    || d.state != BodyState::OnBoard
                {
                    disturbed_ids.push(d.id);
                }
            }
            self.teikkaus_touched_pieces =
                self.world.report.molo_hit_any_disc || !disturbed_ids.is_empty();
            if !self.pre_teikkaus_discs.is_empty() && self.teikkaus_touched_pieces {
                self.world.discs = self.pre_teikkaus_discs.clone();
                for id in disturbed_ids {
                    self.mark_returned_highlight(id);
                }
            }
            self.world.report.recent_drops.retain(|ev| ev.is_molo);
        }
        self.post_shot = Some(PostShotState::Pause {
            timer: POST_STOP_DELAY_S,
        });
    }

    fn enter_post_shot_banner(&mut self) {
        if self.teikkaus_was_moving {
            self.teikkaus_was_moving = false;
            self.resolve_teikkaus_shot_into_banner();
        } else {
            self.resolve_play_shot_into_banner();
        }
    }

    fn commit_transition(&mut self, transition: PendingTransition) {
        match transition {
            PendingTransition::NextTeikkausShooter => {
                self.prepare_next_teikkaus_shooter();
            }
            PendingTransition::StartRoundFromTeikkaus {
                win_side,
                win_seat,
                announcement,
            } => {
                self.pre_teikkaus_discs.clear();
                self.begin_round_play(win_side, win_seat, &announcement);
            }
            PendingTransition::ContinueTurn { seat, keep_norm_x } => {
                self.active_seat = seat;
                self.phase = MatchPhase::Aim;
                self.place_molo_norm(keep_norm_x);
            }
            PendingTransition::SwitchTurn { next_seat } => {
                let next_side = self.config.mode.seat_side(next_seat);
                self.active_seat = next_seat;
                self.turns_started[next_side as usize] += 1;
                self.total_turns += 1;
                self.phase = MatchPhase::Aim;
                self.aim_angle_deg = 0.0;
                self.place_molo_norm(0.0);
            }
            PendingTransition::StartUusinta {
                tied_sides,
                starter_side,
            } => {
                self.start_uusinta(&tied_sides, starter_side);
            }
        }
    }

    fn resolve_teikkaus_shot_into_banner(&mut self) {
        let Some((side, seat)) = self.teikkaus_queue.first().copied() else {
            self.prepare_next_teikkaus_shooter();
            return;
        };
        self.teikkaus_queue.remove(0);

        let far_rail = seat.opposite_rail() as usize;
        let hit_far = self.world.report.molo_rails_hit[far_rail];
        let disq = if self.teikkaus_touched_pieces || self.world.report.molo_hit_any_disc {
            Some(TeikkausDisq::TouchedPieces)
        } else if self.world.report.molo_pocketed {
            Some(TeikkausDisq::MoloPocketed)
        } else if self.world.report.molo_left_board {
            Some(TeikkausDisq::LeftBoard)
        } else if !hit_far {
            Some(TeikkausDisq::MissedFarRail)
        } else {
            None
        };

        let dist = if disq.is_some() {
            None
        } else {
            let local_molo = seat.world_to_local(self.world.molo.pos);
            Some((local_molo.y - (-BASELINE_OFFSET)).abs())
        };

        self.teikkaus_results.push(TeikkausEntry {
            side,
            seat,
            dist_to_baseline: dist,
            disq,
        });

        if let Some(&(_next_side, next_seat)) = self.teikkaus_queue.first() {
            let who = self.seat_subject_cap(seat);
            let next_shot = self.seat_shot_phrase(next_seat);
            let (text, tone) = if let Some(d) = dist {
                let cm = (d * 100.0).round() as i32;
                (format!("{who}: {cm} cm - {next_shot}"), BannerTone::Neutral)
            } else {
                let why = disq.unwrap_or(TeikkausDisq::MissedFarRail).reason();
                (
                    format!("{who}: disqualified ({why}) - {next_shot}"),
                    BannerTone::Warn,
                )
            };
            self.status_text = text.clone();
            self.banner_tone = tone;
            self.post_shot = Some(PostShotState::Banner {
                timer: BANNER_DURATION_S,
                text,
                tone,
                transition: PendingTransition::NextTeikkausShooter,
            });
        } else {
            let (win_side, win_seat, summary, tone) = self.compute_teikkaus_summary();
            if self.is_molo_uusinta {
                self.pre_teikkaus_discs.clear();
                self.declare_winner(
                    win_side,
                    &format!(
                        "{} wins Molo-Uusinta!",
                        self.config.mode.side_name(win_side)
                    ),
                );
                return;
            }
            self.status_text = summary.clone();
            self.banner_tone = tone;
            self.post_shot = Some(PostShotState::Banner {
                timer: BANNER_DURATION_S,
                text: summary.clone(),
                tone,
                transition: PendingTransition::StartRoundFromTeikkaus {
                    win_side,
                    win_seat,
                    announcement: summary,
                },
            });
        }
    }

    fn resolve_play_shot_into_banner(&mut self) {
        let report: ShotReport = self.world.report.clone();
        let shooter_seat = self.active_seat;
        let shooter_side = self.active_side();

        // Count pocketed pieces per side & pulse every pocket that received pieces.
        let mut newly_pocketed_own = 0usize;
        let mut newly_pocketed_opp = 0usize;
        for &(_id, side, pidx) in &report.pocketed_discs {
            self.pocketed_total_by_side[side as usize] += 1;
            self.pocket_highlights[pidx.min(3)] = HIGHLIGHT_DURATION_S;
            if side == shooter_side {
                newly_pocketed_own += 1;
            } else {
                newly_pocketed_opp += 1;
            }
        }
        let raw_own_pocketed = newly_pocketed_own;

        // Determine piece movement & wrong-piece-only hit before mutating board for penalties.
        let mut own_moved = newly_pocketed_own > 0;
        let mut opp_moved = newly_pocketed_opp > 0;
        let mut touched_owed_mummo = false;

        for d in &self.world.discs {
            if report.disc_was_moved_or_hit(d.id, &self.world.discs) {
                if d.side == shooter_side {
                    own_moved = true;
                } else {
                    opp_moved = true;
                    if self
                        .mummos
                        .iter()
                        .any(|m| m.disc_id == d.id && m.owed_by_side == shooter_side)
                    {
                        touched_owed_mummo = true;
                    }
                }
            }
        }

        let molo_foul = report.molo_pocketed || report.molo_left_board;
        let lintu_foul = !report.left_board_discs.is_empty();
        let wrong_piece_foul = opp_moved && !own_moved && !touched_owed_mummo;
        let any_foul = molo_foul || lintu_foul || wrong_piece_foul;

        if any_foul {
            self.fouls_by_side[shooter_side as usize] += 1;
        }

        // 1. Return any Lintu pieces to the clearest spot inside the centre circle.
        if lintu_foul {
            for &(disc_id, _side) in &report.left_board_discs {
                self.return_disc_to_center_circle(disc_id);
            }
        }

        // 2. Pay off existing debt (`velka`) using newly pocketed own pieces.
        let mut debt_paid = 0u8;
        while self.debt[shooter_side as usize] > 0 && newly_pocketed_own > 0 {
            self.debt[shooter_side as usize] -= 1;
            newly_pocketed_own -= 1;
            debt_paid += 1;
            self.return_one_pocketed_piece_to_opposite_rail(shooter_side, shooter_seat);
        }

        // 3. Apply Molo / Kotka penalty (return 1 own pocketed piece or add 1 debt).
        let mut molo_returned = false;
        if molo_foul {
            if self.return_one_pocketed_piece_to_opposite_rail(shooter_side, shooter_seat) {
                molo_returned = true;
            } else {
                self.debt[shooter_side as usize] =
                    self.debt[shooter_side as usize].saturating_add(1);
            }
        }

        // 4. Update 2-Player Mummo state (clear rescued mummos & detect newly created mummos).
        let mut mummo_win_blocked = false;
        let mut mummo_created = false;
        if self.config.mode == GameMode::TwoPlayer {
            mummo_created = self.update_mummos_after_shot(shooter_side, shooter_seat);

            let owes_mummo = self.mummos.iter().any(|m| m.owed_by_side == shooter_side);
            if owes_mummo
                && self.remaining_for_side(shooter_side) == 0
                && self.debt[shooter_side as usize] == 0
            {
                self.return_one_pocketed_piece_to_opposite_rail(shooter_side, shooter_seat);
                mummo_win_blocked = true;
            }
        }

        // 5. Check if any opponent side just reached 0 pieces on this stroke!
        let mut opp_cleared_this_stroke: Vec<u8> = Vec::new();
        for &side in &self.active_sides {
            if side != shooter_side
                && !self.cleared_sides.contains(&side)
                && self.side_is_completely_clear(side)
            {
                opp_cleared_this_stroke.push(side);
            }
        }

        let shooter_clear = self.side_is_completely_clear(shooter_side);

        // Handle simultaneous/opponent last-piece pocketing per Kemistikilta §4.7:
        if !opp_cleared_this_stroke.is_empty() {
            for &opp_side in &opp_cleared_this_stroke {
                let opp_had_fewer_turns = self.turns_started[opp_side as usize]
                    < self.turns_started[shooter_side as usize];
                if opp_had_fewer_turns {
                    let msg = format!(
                        "{} wins! (Opponent pocketed final piece)",
                        self.config.mode.side_name(opp_side)
                    );
                    self.declare_winner(opp_side, &msg);
                    return;
                }
                if !self.cleared_sides.contains(&opp_side) {
                    self.cleared_sides.push(opp_side);
                }
                if self.catch_up_target_turns.is_none() {
                    self.catch_up_target_turns = Some(self.turns_started[shooter_side as usize]);
                }
            }
        }

        // 6. Check if shooter cleared all own pieces!
        if shooter_clear && !self.cleared_sides.contains(&shooter_side) {
            self.cleared_sides.push(shooter_side);
            if self.catch_up_target_turns.is_none() {
                self.catch_up_target_turns = Some(self.turns_started[shooter_side as usize]);
            }
        }

        // 7. Turn continuation: continues iff shooter pocketed >= 1 own piece without foul and still has pieces.
        if !shooter_clear && raw_own_pocketed > 0 && !any_foul && !mummo_win_blocked {
            let own_col = self
                .config
                .mode
                .side_color(shooter_side)
                .name()
                .to_lowercase();
            let again = self.seat_shoot_again_phrase(shooter_seat);
            let text = if debt_paid > 0 {
                format!("Pocketed {raw_own_pocketed} {own_col} (paid debt) - {again}")
            } else if mummo_created {
                format!("Pocketed {raw_own_pocketed} {own_col} (Mummo: 3 turns) - {again}")
            } else {
                format!("Pocketed {raw_own_pocketed} {own_col} - {again}")
            };
            self.banner_tone = BannerTone::Good;
            self.status_text = text.clone();
            self.post_shot = Some(PostShotState::Banner {
                timer: BANNER_DURATION_S,
                text,
                tone: BannerTone::Good,
                transition: PendingTransition::ContinueTurn {
                    seat: shooter_seat,
                    keep_norm_x: self.molo_norm_x,
                },
            });
            return;
        }

        // Otherwise turn ends: tick 2P mummo countdowns and compute next seat / catch-up / winner.
        let mummo_expired = self.tick_mummos_on_turn_end(shooter_side);

        if let Some(target_turns) = self.catch_up_target_turns {
            if let Some(next_seat) = self.find_next_catch_up_seat(target_turns) {
                let catch_who = if self.config.single_human_seat() == Some(next_seat) {
                    "your catch-up turn".to_owned()
                } else {
                    format!("catch-up turn for {}", next_seat.name())
                };
                let text = format!("All pieces cleared - {catch_who}");
                self.banner_tone = BannerTone::Warn;
                self.status_text = text.clone();
                self.post_shot = Some(PostShotState::Banner {
                    timer: BANNER_DURATION_S,
                    text,
                    tone: BannerTone::Warn,
                    transition: PendingTransition::SwitchTurn { next_seat },
                });
                return;
            }

            if self.cleared_sides.len() == 1 {
                let winner = self.cleared_sides[0];
                let msg = format!("{} wins the match!", self.config.mode.side_name(winner));
                self.declare_winner(winner, &msg);
                return;
            } else if self.cleared_sides.len() >= 2 {
                let tied = self.cleared_sides.clone();
                let starter_side = *tied.last().unwrap();
                let next_tier = self.uusinta.next();
                let starter_seat = self.representative_seat_for_side(starter_side);
                let starter_phrase = self.seat_starts_phrase(starter_seat);
                let text = if next_tier == UusintaTier::Molo {
                    format!("Tied! Molo tiebreaker - {starter_phrase}")
                } else {
                    format!(
                        "Tied! Tiebreaker ({} pieces) - {starter_phrase}",
                        next_tier.pieces_per_side()
                    )
                };
                self.banner_tone = BannerTone::Warn;
                self.status_text = text.clone();
                self.post_shot = Some(PostShotState::Banner {
                    timer: BANNER_DURATION_S,
                    text,
                    tone: BannerTone::Warn,
                    transition: PendingTransition::StartUusinta {
                        tied_sides: tied,
                        starter_side,
                    },
                });
                return;
            }
        }

        let next_seat = self.find_next_regular_seat();
        let next_turn = self.seat_turn_phrase(next_seat);
        let (text, tone) = if molo_foul {
            let cause = if report.molo_left_board {
                "molo left board"
            } else {
                "molo pocketed"
            };
            let pen = if molo_returned {
                "1 piece returned"
            } else {
                "+1 debt"
            };
            (format!("Foul: {cause} - {pen}"), BannerTone::Warn)
        } else if lintu_foul {
            (
                "Foul: piece left board - placed in centre".to_owned(),
                BannerTone::Warn,
            )
        } else if mummo_win_blocked {
            (
                "Foul: uncleared mummo - 1 piece returned".to_owned(),
                BannerTone::Warn,
            )
        } else if wrong_piece_foul {
            (
                format!("Foul: hit opponent piece only - {next_turn}"),
                BannerTone::Warn,
            )
        } else if mummo_expired {
            (
                format!("Mummo expired - pocketed for opponent ({next_turn})"),
                BannerTone::Warn,
            )
        } else if mummo_created {
            (
                format!("Mummo! Clear within 3 turns - {next_turn}"),
                BannerTone::Warn,
            )
        } else if newly_pocketed_opp > 0 {
            (
                format!("Pocketed opponent piece - {next_turn}"),
                BannerTone::Warn,
            )
        } else {
            (
                format!("Nothing pocketed - {next_turn}"),
                BannerTone::Neutral,
            )
        };

        self.banner_tone = tone;
        self.status_text = text.clone();
        self.post_shot = Some(PostShotState::Banner {
            timer: BANNER_DURATION_S,
            text,
            tone,
            transition: PendingTransition::SwitchTurn { next_seat },
        });
    }

    fn update_mummos_after_shot(&mut self, shooter_side: u8, shooter_seat: Seat) -> bool {
        // Remove any mummos whose disc left the board/pocketed or moved out of victim's pimeä.
        let discs = &self.world.discs;
        self.mummos.retain(|m| {
            discs
                .iter()
                .find(|d| d.id == m.disc_id && d.state == BodyState::OnBoard)
                .map(|d| is_in_pimea(d.pos, m.victim_seat))
                .unwrap_or(false)
        });

        // Detect newly knocked opponent pieces into opponent's pimeä.
        let mut created = false;
        let opp_seat = shooter_seat.next_in_mode(GameMode::TwoPlayer);
        for &(disc_id, was_in_pimea) in &self.pre_shot_opp_pimea {
            if was_in_pimea {
                continue;
            }
            if let Some(d) = self
                .world
                .discs
                .iter()
                .find(|d| d.id == disc_id && d.state == BodyState::OnBoard)
            {
                if is_in_pimea(d.pos, opp_seat) && !self.mummos.iter().any(|m| m.disc_id == disc_id)
                {
                    self.mummos.push(MummoObligation {
                        disc_id,
                        owed_by_side: shooter_side,
                        victim_seat: opp_seat,
                        turns_left: 3,
                        created_this_turn: true,
                    });
                    created = true;
                }
            }
        }
        created
    }

    fn tick_mummos_on_turn_end(&mut self, ending_side: u8) -> bool {
        if self.config.mode != GameMode::TwoPlayer {
            return false;
        }
        let mut expired_ids: Vec<(usize, Seat)> = Vec::new();
        for m in &mut self.mummos {
            if m.owed_by_side != ending_side {
                continue;
            }
            if m.created_this_turn {
                m.created_this_turn = false;
            } else {
                m.turns_left = m.turns_left.saturating_sub(1);
                if m.turns_left == 0 {
                    expired_ids.push((m.disc_id, m.victim_seat));
                }
            }
        }

        let mut any_expired = false;
        for (disc_id, victim_seat) in expired_ids {
            self.mummos.retain(|m| m.disc_id != disc_id);
            if let Some(d) = self
                .world
                .discs
                .iter_mut()
                .find(|d| d.id == disc_id && d.state == BodyState::OnBoard)
            {
                d.state = BodyState::Pocketed { pocket_idx: 0 };
                d.vel = Vec2::ZERO;
                let victim_side = self.config.mode.seat_side(victim_seat);
                self.pocketed_total_by_side[victim_side as usize] += 1;
                self.pocket_highlights[0] = HIGHLIGHT_DURATION_S;
                any_expired = true;

                if !self.cleared_sides.contains(&victim_side)
                    && self.side_is_completely_clear(victim_side)
                {
                    self.cleared_sides.push(victim_side);
                    if self.catch_up_target_turns.is_none() {
                        self.catch_up_target_turns =
                            Some(self.turns_started[victim_side as usize].max(1));
                    }
                }
            }
        }
        any_expired
    }

    fn find_next_regular_seat(&self) -> Seat {
        let mut cursor = self.active_seat;
        for _ in 0..4 {
            cursor = cursor.next_in_mode(self.config.mode);
            let side = self.config.mode.seat_side(cursor);
            if self.active_sides.contains(&side) {
                return cursor;
            }
        }
        self.active_seat
    }

    fn find_next_catch_up_seat(&self, target_turns: u32) -> Option<Seat> {
        let mut cursor = self.active_seat;
        for _ in 0..4 {
            cursor = cursor.next_in_mode(self.config.mode);
            let side = self.config.mode.seat_side(cursor);
            if self.active_sides.contains(&side)
                && !self.cleared_sides.contains(&side)
                && self.turns_started[side as usize] < target_turns
            {
                return Some(cursor);
            }
        }
        None
    }

    fn start_uusinta(&mut self, tied_sides: &[u8], starter_side: u8) {
        self.uusinta = self.uusinta.next();
        self.uusinta_rounds += 1;
        self.active_sides = tied_sides.to_vec();

        if self.uusinta == UusintaTier::Molo {
            self.is_molo_uusinta = true;
            self.world.discs.clear();
            self.teikkaus_queue.clear();
            self.teikkaus_results.clear();
            // Order starts with `starter_side`.
            let mut ordered = Vec::with_capacity(tied_sides.len());
            if let Some(pos) = tied_sides.iter().position(|&s| s == starter_side) {
                for k in 0..tied_sides.len() {
                    let s = tied_sides[(pos + k) % tied_sides.len()];
                    ordered.push((s, self.representative_seat_for_side(s)));
                }
            }
            self.teikkaus_queue = ordered;
            self.prepare_next_teikkaus_shooter();
            return;
        }

        self.setup_rack_for_tier(self.uusinta, tied_sides);
        let starter_seat = self.representative_seat_for_side(starter_side);
        let n = self.uusinta.pieces_per_side();
        let msg = format!(
            "Tied! Uusinta ({n} pieces) — {} starts",
            starter_seat.name()
        );
        self.begin_round_play(starter_side, starter_seat, &msg);
    }

    fn declare_winner(&mut self, side: u8, message: &str) {
        self.winner_side = Some(side);
        self.phase = MatchPhase::GameOver;
        self.world.molo.visible = false;
        self.status_text = message.to_owned();
        self.banner_tone = BannerTone::Win;
    }

    fn return_disc_to_center_circle(&mut self, disc_id: usize) {
        let spot = self.find_open_center_circle_spot(disc_id);
        if let Some(d) = self.world.discs.iter_mut().find(|d| d.id == disc_id) {
            d.pos = spot;
            d.vel = Vec2::ZERO;
            d.state = BodyState::OnBoard;
        }
        self.mark_returned_highlight(disc_id);
    }

    fn find_open_center_circle_spot(&self, ignore_id: usize) -> Vec2 {
        let min_sep = 2.0 * R_DISC + 0.001;
        let min_sep_sq = min_sep * min_sep;
        let max_r = CENTER_CIRCLE_R - R_DISC;

        let is_free = |cand: Vec2| -> bool {
            !self.world.discs.iter().any(|d| {
                d.id != ignore_id
                    && d.state == BodyState::OnBoard
                    && d.pos.distance_squared(cand) < min_sep_sq
            })
        };

        if is_free(Vec2::ZERO) {
            return Vec2::ZERO;
        }

        let mut r = 0.016;
        while r <= max_r + 0.06 {
            let steps = 16;
            for i in 0..steps {
                let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
                let cand = vec2(r * ang.cos(), r * ang.sin());
                if is_free(cand) {
                    return cand;
                }
            }
            r += 0.016;
        }
        Vec2::ZERO
    }

    fn return_one_pocketed_piece_to_opposite_rail(&mut self, side: u8, shooter_seat: Seat) -> bool {
        let Some(disc_id) = self
            .world
            .discs
            .iter()
            .find(|d| d.side == side && matches!(d.state, BodyState::Pocketed { .. }))
            .map(|d| d.id)
        else {
            return false;
        };

        let spot = self.find_opposite_rail_spot(shooter_seat, disc_id);
        if let Some(d) = self.world.discs.iter_mut().find(|d| d.id == disc_id) {
            d.pos = spot;
            d.vel = Vec2::ZERO;
            d.state = BodyState::OnBoard;
        }
        self.mark_returned_highlight(disc_id);
        true
    }

    fn find_opposite_rail_spot(&self, shooter_seat: Seat, ignore_id: usize) -> Vec2 {
        let min_sep = 2.0 * R_DISC + 0.0005;
        let min_sep_sq = min_sep * min_sep;

        for row in 0..3 {
            let local_y = HALF_PLAY - R_DISC - (row as f32) * (2.0 * R_DISC + 0.001);
            let mut offset = 0.0_f32;
            while offset <= 0.34 {
                for sign in [1.0_f32, -1.0_f32] {
                    let lx = if offset == 0.0 { 0.0 } else { sign * offset };
                    let cand = shooter_seat.local_to_world(vec2(lx, local_y));
                    let blocked = self.world.discs.iter().any(|d| {
                        d.id != ignore_id
                            && d.state == BodyState::OnBoard
                            && d.pos.distance_squared(cand) < min_sep_sq
                    });
                    if !blocked {
                        return cand;
                    }
                    if offset == 0.0 {
                        break;
                    }
                }
                offset += 0.002;
            }
        }
        shooter_seat.local_to_world(vec2(0.0, HALF_PLAY - R_DISC))
    }

    pub fn active_side(&self) -> u8 {
        self.config.mode.seat_side(self.active_seat)
    }

    pub fn is_active_human(&self) -> bool {
        self.config.is_human(self.active_seat)
    }

    pub fn remaining_for_side(&self, side: u8) -> usize {
        if self.is_in_teikkaus() {
            let src = if !self.pre_teikkaus_discs.is_empty() {
                &self.pre_teikkaus_discs
            } else {
                &self.world.discs
            };
            return src.iter().filter(|d| d.side == side).count();
        }
        self.world
            .discs
            .iter()
            .filter(|d| d.side == side && d.state == BodyState::OnBoard)
            .count()
    }

    pub fn remaining_by_color(&self, color: PieceColor) -> usize {
        let cid = color as u8;
        if self.is_in_teikkaus() {
            let src = if !self.pre_teikkaus_discs.is_empty() {
                &self.pre_teikkaus_discs
            } else {
                &self.world.discs
            };
            return src.iter().filter(|d| d.color_id == cid).count();
        }
        self.world
            .discs
            .iter()
            .filter(|d| d.color_id == cid && d.state == BodyState::OnBoard)
            .count()
    }

    pub fn side_is_completely_clear(&self, side: u8) -> bool {
        if self.remaining_for_side(side) > 0 || self.debt[side as usize] > 0 {
            return false;
        }
        if self.config.mode == GameMode::TwoPlayer
            && self.mummos.iter().any(|m| m.owed_by_side == side)
        {
            return false;
        }
        true
    }

    pub fn is_mummo_disc(&self, disc_id: usize) -> bool {
        self.mummos.iter().any(|m| m.disc_id == disc_id)
    }

    pub fn active_side_mummo_min_turns(&self) -> Option<u8> {
        let side = self.active_side();
        self.mummos
            .iter()
            .filter(|m| m.owed_by_side == side)
            .map(|m| m.turns_left)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::POCKETS;

    fn new_2p_play() -> MatchState {
        let cfg = MatchConfig {
            seat_human: [true, true, true, true],
            ..MatchConfig::default()
        };
        let mut m = MatchState::new(cfg);
        m.skip_teikkaus();
        m
    }

    #[test]
    fn initial_eight_piece_placement_on_opposite_rails() {
        let m = new_2p_play();
        assert_eq!(m.world.discs.len(), 16);
        assert_eq!(m.remaining_by_color(PieceColor::Red), 8);
        assert_eq!(m.remaining_by_color(PieceColor::Black), 8);

        // South's 8 Red pieces sit tightly against North rail (+Y), 4 on each side of X=0.
        let reds: Vec<&Disc> = m.world.discs.iter().filter(|d| d.side == 0).collect();
        assert_eq!(reds.iter().filter(|d| d.pos.x < 0.0).count(), 4);
        assert_eq!(reds.iter().filter(|d| d.pos.x > 0.0).count(), 4);
        for d in reds {
            assert!((d.pos.y - (HALF_PLAY - R_DISC)).abs() < 1e-4);
        }

        // North's 8 Black pieces sit against South rail (-Y).
        for d in m.world.discs.iter().filter(|d| d.side == 1) {
            assert!((d.pos.y - (-HALF_PLAY + R_DISC)).abs() < 1e-4);
        }
    }

    #[test]
    fn forward_stroke_enforced_for_every_seat() {
        let mut m = new_2p_play();
        // South (`forward = +Y`) attempting backward shot `-Y` is rejected.
        assert!(m.execute_shot_world(vec2(0.2, -1.0)).is_err());
        assert_eq!(m.phase, MatchPhase::Aim);

        // North (`forward = -Y`) attempting `+Y` is rejected, `-Y` is accepted.
        m.active_seat = Seat::North;
        m.place_molo_norm(0.0);
        assert!(m.execute_shot_world(vec2(0.0, 1.0)).is_err());
        assert!(m.execute_shot_world(vec2(0.0, -1.5)).is_ok());
    }

    #[test]
    fn pocketing_own_piece_continues_turn() {
        let mut m = new_2p_play();
        // Place one Red piece right in front of NE pocket and aim molo straight through it.
        m.world.discs.clear();
        m.world.discs.push(Disc {
            id: 0,
            side: 0,
            color_id: 0,
            pos: vec2(0.32, 0.32),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.world.discs.push(Disc {
            id: 1,
            side: 0,
            color_id: 0,
            pos: vec2(-0.20, 0.10),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.world.discs.push(Disc {
            id: 2,
            side: 1,
            color_id: 1,
            pos: vec2(-0.20, -0.10),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });

        m.place_molo_norm(0.8); // x = 0.204, y = -0.315
        let dir = (vec2(0.32, 0.32) - m.world.molo.pos).normalize();
        // Align disc on line to NE pocket so it drops cleanly without pocketing molo.
        let p_ne = POCKETS[2];
        let to_pocket = (p_ne - m.world.molo.pos).normalize();
        m.world.discs[0].pos = p_ne - to_pocket * 0.25;
        let _ = dir;
        m.execute_shot_world(to_pocket * 1.80).unwrap();
        m.settle_immediately();

        assert_eq!(m.remaining_for_side(0), 1);
        assert_eq!(
            m.active_seat,
            Seat::South,
            "turn should continue on own pocket"
        );
        assert_eq!(m.phase, MatchPhase::Aim);
    }

    #[test]
    fn molo_foul_adds_debt_when_zero_pocketed_and_pays_on_next_pocket_or_returns_piece() {
        let mut m = new_2p_play();
        // Case A: 0 pocketed pieces -> molo foul incurs 1 debt (`velka`).
        m.place_molo_norm(1.0);
        let to_ne = (POCKETS[2] - m.world.molo.pos).normalize();
        m.execute_shot_world(to_ne * 2.3).unwrap();
        m.settle_immediately();

        assert_eq!(m.debt[0], 1, "expected 1 debt when 0 own pieces pocketed");
        assert_eq!(m.active_seat, Seat::North, "turn ends on molo foul");

        // Switch back to South and pocket 1 Red piece -> debt is paid immediately (piece returned to rail).
        m.active_seat = Seat::South;
        m.place_molo_norm(0.0);
        // Set 1 Red disc right at NE pocket mouth and 1 spare Red disc so game doesn't end.
        let target_id = m.world.discs.iter().find(|d| d.side == 0).unwrap().id;
        let line = (POCKETS[2] - m.world.molo.pos).normalize();
        if let Some(d) = m.world.discs.iter_mut().find(|d| d.id == target_id) {
            d.pos = POCKETS[2] - line * 0.25;
        }
        m.execute_shot_world(line * 1.85).unwrap();
        m.settle_immediately();

        assert_eq!(m.debt[0], 0, "debt should be paid off");
        assert_eq!(
            m.remaining_for_side(0),
            8,
            "pocketed piece should be returned to opposite rail to pay debt"
        );

        // Case B: when South already has 1 pocketed piece, molo foul returns that piece to opposite rail.
        m.world.discs[0].state = BodyState::Pocketed { pocket_idx: 2 };
        assert_eq!(m.remaining_for_side(0), 7);
        m.active_seat = Seat::South;
        m.place_molo_norm(1.0);
        let to_ne2 = (POCKETS[2] - m.world.molo.pos).normalize();
        m.execute_shot_world(to_ne2 * 2.3).unwrap();
        m.settle_immediately();
        assert_eq!(
            m.remaining_for_side(0),
            8,
            "1 pocketed piece returned on molo foul"
        );
        assert_eq!(m.debt[0], 0);
    }

    #[test]
    fn lintu_returns_piece_to_centre_circle_and_ends_turn() {
        let mut m = new_2p_play();
        m.world.discs.clear();
        m.world.discs.push(Disc {
            id: 0,
            side: 0,
            color_id: 0,
            pos: vec2(0.0, 0.25),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.world.discs.push(Disc {
            id: 1,
            side: 1,
            color_id: 1,
            pos: vec2(-0.25, -0.10),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        // Slam molo at max speed straight into free disc near North rail to hop it over the rail.
        m.place_molo_norm(0.0);
        m.execute_shot_world(vec2(0.0, 3.8)).unwrap();
        m.settle_immediately();

        let d0 = &m.world.discs[0];
        assert_eq!(d0.state, BodyState::OnBoard);
        assert!(
            d0.pos.length() <= CENTER_CIRCLE_R,
            "lintu piece must be returned inside centre circle, got {:?}",
            d0.pos
        );
        assert_eq!(m.active_seat, Seat::North);
    }

    #[test]
    fn two_player_mummo_detection_three_turn_countdown_and_win_prevention() {
        let mut m = new_2p_play();
        m.world.discs.clear();
        // One Red piece for South, two Black pieces for North (one at y = 0.24 ready to be knocked into North's pimeä y > 0.315).
        m.world.discs.push(Disc {
            id: 0,
            side: 0,
            color_id: 0,
            pos: vec2(0.20, 0.15),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.world.discs.push(Disc {
            id: 1,
            side: 1,
            color_id: 1,
            pos: vec2(0.0, 0.24),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.world.discs.push(Disc {
            id: 2,
            side: 1,
            color_id: 1,
            pos: vec2(-0.25, -0.20),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });

        // South knocks North's disc #1 gently across y = 0.315 into North's pimeä.
        m.place_molo_norm(0.0);
        m.execute_shot_world(vec2(0.0, 1.19)).unwrap();
        m.settle_immediately();

        assert_eq!(m.mummos.len(), 1, "expected mummo to be created");
        assert_eq!(m.mummos[0].turns_left, 3);
        assert_eq!(m.mummos[0].owed_by_side, 0);

        // Win prevention: if South pockets their last Red piece while still owing the mummo,
        // the Red piece is returned to the opposite rail instead of winning!
        m.active_seat = Seat::South;
        m.place_molo_norm(0.5);
        let line = (POCKETS[2] - m.world.molo.pos).normalize();
        m.world.discs[0].pos = POCKETS[2] - line * 0.25;
        m.execute_shot_world(line * 1.85).unwrap();
        m.settle_immediately();

        assert_eq!(
            m.remaining_for_side(0),
            1,
            "last piece must be returned when uncleared mummo remains"
        );
        assert_ne!(m.phase, MatchPhase::GameOver);
        // That ended South's 1st obligated turn -> 2 turns left.
        assert_eq!(m.mummos[0].turns_left, 2);

        // South misses on 2nd obligated turn -> 1 turn left.
        m.active_seat = Seat::South;
        m.place_molo_norm(-0.8);
        m.execute_shot_world(vec2(0.0, 0.8)).unwrap();
        m.settle_immediately();
        assert_eq!(m.mummos[0].turns_left, 1);

        // South misses on 3rd obligated turn -> mummo expires and is automatically pocketed for North!
        m.active_seat = Seat::South;
        m.place_molo_norm(-0.8);
        m.execute_shot_world(vec2(0.0, 0.8)).unwrap();
        m.settle_immediately();
        assert!(m.mummos.is_empty(), "expired mummo should be cleared");
        assert!(matches!(m.world.discs[1].state, BodyState::Pocketed { .. }));
    }

    #[test]
    fn catch_up_turn_and_uusinta_4_2_1_progression_when_tied() {
        let mut m = new_2p_play();
        // Leave 1 Red piece for South (starter) and 1 Black piece for North.
        m.world.discs.clear();
        m.world.discs.push(Disc {
            id: 0,
            side: 0,
            color_id: 0,
            pos: vec2(0.0, 0.0),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.world.discs.push(Disc {
            id: 1,
            side: 1,
            color_id: 1,
            pos: vec2(-0.20, -0.20),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });

        // South (starter) pockets final Red piece -> North must receive catch-up turn (`tasoittava`).
        m.place_molo_norm(0.5);
        let line_s = (POCKETS[2] - m.world.molo.pos).normalize();
        m.world.discs[0].pos = POCKETS[2] - line_s * 0.25;
        m.execute_shot_world(line_s * 1.85).unwrap();
        m.settle_immediately();

        assert_eq!(m.phase, MatchPhase::Aim);
        assert_eq!(m.active_seat, Seat::North, "North gets catch-up turn");
        assert!(m.catch_up_target_turns.is_some());

        // North pockets final Black piece on catch-up turn -> Tied! Enters Uusinta (4 pieces per side).
        m.place_molo_norm(0.5);
        let line_n = (POCKETS[0] - m.world.molo.pos).normalize();
        m.world.discs[1].pos = POCKETS[0] - line_n * 0.25;
        m.execute_shot_world(line_n * 1.85).unwrap();
        m.settle_immediately();

        assert_eq!(m.uusinta, UusintaTier::Four);
        assert_eq!(m.remaining_for_side(0), 4);
        assert_eq!(m.remaining_for_side(1), 4);
        assert_eq!(m.active_seat, Seat::North, "player who tied starts Uusinta");

        // Simulate tying Uusinta(4) -> transitions to Uusinta(2) -> transitions to Uusinta(1).
        for expected_tier in [UusintaTier::Two, UusintaTier::One] {
            let starter = m.active_seat;
            let starter_side = m.active_side();
            let other_seat = starter.next_in_mode(GameMode::TwoPlayer);
            let other_side = m.config.mode.seat_side(other_seat);

            // Clear all but 1 piece per side.
            let mut kept_starter = None;
            let mut kept_other = None;
            for d in &mut m.world.discs {
                if d.side == starter_side && kept_starter.is_none() {
                    kept_starter = Some(d.id);
                } else if d.side == other_side && kept_other.is_none() {
                    kept_other = Some(d.id);
                } else {
                    d.state = BodyState::Pocketed { pocket_idx: 0 };
                }
            }

            // Starter pockets last piece:
            let p_far = if starter == Seat::North {
                POCKETS[0]
            } else {
                POCKETS[2]
            };
            m.place_molo_norm(0.5);
            let l1 = (p_far - m.world.molo.pos).normalize();
            m.world
                .discs
                .iter_mut()
                .find(|d| Some(d.id) == kept_starter)
                .unwrap()
                .pos = p_far - l1 * 0.25;
            m.execute_shot_world(l1 * 1.85).unwrap();
            m.settle_immediately();
            assert_eq!(m.active_seat, other_seat);

            // Catch-up player also pockets last piece:
            let p_far2 = if other_seat == Seat::North {
                POCKETS[0]
            } else {
                POCKETS[2]
            };
            m.place_molo_norm(0.5);
            let l2 = (p_far2 - m.world.molo.pos).normalize();
            m.world
                .discs
                .iter_mut()
                .find(|d| Some(d.id) == kept_other)
                .unwrap()
                .pos = p_far2 - l2 * 0.25;
            m.execute_shot_world(l2 * 1.85).unwrap();
            m.settle_immediately();

            assert_eq!(m.uusinta, expected_tier);
            assert_eq!(m.remaining_for_side(0), expected_tier.pieces_per_side());
            assert_eq!(m.remaining_for_side(1), expected_tier.pieces_per_side());
        }
    }

    #[test]
    fn four_player_partners_shared_pieces_and_clockwise_order() {
        let mut cfg = MatchConfig {
            mode: GameMode::FourPartners,
            seat_human: [true, true, true, true],
            ..MatchConfig::default()
        };
        let mut m = MatchState::new(cfg.clone());
        m.skip_teikkaus();
        assert_eq!(m.world.discs.len(), 32);
        assert_eq!(m.remaining_by_color(PieceColor::Red), 16);
        assert_eq!(m.remaining_by_color(PieceColor::Black), 16);
        assert_eq!(m.active_seat, Seat::South);

        // Clockwise order: South -> West -> North -> East -> South.
        let expected_order = [Seat::West, Seat::North, Seat::East, Seat::South];
        for expected in expected_order {
            let fwd = m.active_seat.forward();
            m.place_molo_norm(-0.9);
            m.execute_shot_world(fwd * 0.6).unwrap();
            m.settle_immediately();
            assert_eq!(m.active_seat, expected);
        }

        // 4P FFA has 4 independent piece colours (8 each).
        cfg.mode = GameMode::FourFfa;
        let mut ffa = MatchState::new(cfg);
        ffa.skip_teikkaus();
        assert_eq!(ffa.remaining_by_color(PieceColor::Red), 8);
        assert_eq!(ffa.remaining_by_color(PieceColor::Gold), 8);
        assert_eq!(ffa.remaining_by_color(PieceColor::Black), 8);
        assert_eq!(ffa.remaining_by_color(PieceColor::Green), 8);
    }

    #[test]
    fn wrong_piece_only_hit_counts_foul_and_ends_turn() {
        let mut m = new_2p_play();
        m.world.discs.clear();
        m.world.discs.push(Disc {
            id: 0,
            side: 0,
            color_id: 0,
            pos: vec2(-0.30, 0.20),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.world.discs.push(Disc {
            id: 1,
            side: 1,
            color_id: 1,
            pos: vec2(0.0, 0.05),
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m.place_molo_norm(0.0);
        m.execute_shot_world(vec2(0.0, 1.5)).unwrap();
        m.settle_immediately();

        assert_eq!(m.fouls_by_side[0], 1);
        assert_eq!(m.active_seat, Seat::North);
    }

    #[test]
    fn teikkaus_disqualifies_piece_hit_and_closest_valid_starts() {
        let cfg = MatchConfig {
            seat_human: [true, false, true, false],
            ..MatchConfig::default()
        };
        let mut m = MatchState::new(cfg);
        assert_eq!(m.phase, MatchPhase::Teikkaus);
        assert_eq!(m.active_seat, Seat::South);

        // South shoots straight up the middle into North's 8-piece rack -> disqualified!
        m.place_molo_norm(0.0);
        m.execute_shot_world(vec2(0.0, 2.5)).unwrap();
        m.settle_immediately();

        assert_eq!(m.phase, MatchPhase::Teikkaus);
        assert_eq!(m.active_seat, Seat::North);

        // North banks cleanly off the open South rail and stops near North's baseline -> North wins Teikkaus!
        m.place_molo_norm(0.75);
        m.execute_shot_world(vec2(0.0, -2.40)).unwrap();
        m.settle_immediately();

        assert_eq!(m.phase, MatchPhase::Aim);
        assert_eq!(m.active_seat, Seat::North);
        assert_eq!(m.starting_side, 1);
    }

    #[test]
    fn simultaneous_last_piece_starter_loses_and_second_player_triggers_uusinta() {
        // 1. Starter (South) pockets both own last piece and opponent's last piece -> Opponent (North) wins!
        let mut m1 = new_2p_play();
        m1.world.discs.clear();
        let p_ne = POCKETS[2];
        m1.place_molo_norm(0.5);
        let dir = (p_ne - m1.world.molo.pos).normalize();
        m1.world.discs.push(Disc {
            id: 0,
            side: 0,
            color_id: 0,
            pos: p_ne - dir * 0.24,
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m1.world.discs.push(Disc {
            id: 1,
            side: 1,
            color_id: 1,
            pos: p_ne - dir * 0.16,
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m1.execute_shot_world(dir * 2.15).unwrap();
        m1.settle_immediately();
        assert_eq!(m1.phase, MatchPhase::GameOver);
        assert_eq!(
            m1.winner_side,
            Some(1),
            "opponent wins when starter pockets both last pieces"
        );

        // 2. Non-starter (North, after South missed Turn 1) pockets both last pieces -> Uusinta!
        let mut m2 = new_2p_play();
        m2.place_molo_norm(-0.9);
        m2.execute_shot_world(vec2(0.0, 0.5)).unwrap();
        m2.settle_immediately();
        assert_eq!(m2.active_seat, Seat::North);

        m2.world.discs.clear();
        let p_sw = POCKETS[0];
        m2.place_molo_norm(0.5);
        let dir2 = (p_sw - m2.world.molo.pos).normalize();
        m2.world.discs.push(Disc {
            id: 0,
            side: 1,
            color_id: 1,
            pos: p_sw - dir2 * 0.24,
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m2.world.discs.push(Disc {
            id: 1,
            side: 0,
            color_id: 0,
            pos: p_sw - dir2 * 0.16,
            vel: Vec2::ZERO,
            state: BodyState::OnBoard,
        });
        m2.execute_shot_world(dir2 * 2.15).unwrap();
        m2.settle_immediately();
        assert_eq!(
            m2.uusinta,
            UusintaTier::Four,
            "expected Uusinta when second player pockets both last pieces"
        );
    }

    #[test]
    fn camera_fixed_when_humans_one_side() {
        // 1. 2P vs AI (South human, North AI): camera stays fixed on South across AI turns.
        let cfg = MatchConfig {
            seat_human: [true, false, false, false],
            rotate_to_shooter: true,
            ..MatchConfig::default()
        };
        assert!(!cfg.humans_on_multiple_sides());

        let mut m = MatchState::new(cfg);
        m.skip_teikkaus();
        assert_eq!(m.active_seat, Seat::South);
        assert_eq!(m.camera_target_seat(), Seat::South);

        // South misses -> turn advances to North (AI): molo moves to North's baseline, camera stays South!
        m.place_molo_norm(-0.85);
        m.execute_shot_world(vec2(0.0, 0.6)).unwrap();
        m.settle_immediately();
        assert_eq!(m.active_seat, Seat::North);
        assert_eq!(m.camera_target_seat(), Seat::South);
        assert!(
            (m.world.molo.pos.y - BASELINE_OFFSET).abs() < 1e-4,
            "molo must sit on active AI shooter's North baseline"
        );

        let mut cam = crate::render::BoardCamera::default();
        cam.rebuild_camera_for_viewport(m.camera_target_seat(), false, 0.25, 360.0, 780.0);
        assert!(cam.angle_deg().abs() < 1e-3);

        // 2. 2P vs AI with human on North: fixed on North all game.
        let cfg_n = MatchConfig {
            mode: GameMode::TwoPlayer,
            seat_human: [false, false, true, false],
            ..MatchConfig::default()
        };
        assert!(!cfg_n.humans_on_multiple_sides());
        assert_eq!(cfg_n.camera_target_seat(Seat::South), Seat::North);
        assert_eq!(cfg_n.camera_target_seat(Seat::North), Seat::North);

        // 3. 4P Partners with humans on one team only (South + North on Team Red): fixed on South.
        let cfg_team = MatchConfig {
            mode: GameMode::FourPartners,
            seat_human: [true, false, true, false],
            ..MatchConfig::default()
        };
        assert!(!cfg_team.humans_on_multiple_sides());
        for seat in Seat::ALL {
            assert_eq!(cfg_team.camera_target_seat(seat), Seat::South);
        }

        // 4. 4P FFA with a single human at East: fixed on East across all seats.
        let cfg_ffa = MatchConfig {
            mode: GameMode::FourFfa,
            seat_human: [false, false, false, true],
            ..MatchConfig::default()
        };
        assert!(!cfg_ffa.humans_on_multiple_sides());
        for seat in Seat::ALL {
            assert_eq!(cfg_ffa.camera_target_seat(seat), Seat::East);
        }
    }

    #[test]
    fn rotate_toggle_respected() {
        let mut cfg = MatchConfig {
            mode: GameMode::TwoPlayer,
            seat_human: [true, false, true, false],
            rotate_to_shooter: true,
            ..MatchConfig::default()
        };
        assert!(cfg.humans_on_multiple_sides());

        // Rotate On: tracks active shooter and eases smoothly.
        assert_eq!(cfg.camera_target_seat(Seat::South), Seat::South);
        assert_eq!(cfg.camera_target_seat(Seat::North), Seat::North);

        let mut cam = crate::render::BoardCamera::default();
        cam.rebuild_camera_for_viewport(
            cfg.camera_target_seat(Seat::South),
            true,
            0.0,
            360.0,
            780.0,
        );
        assert!(cam.angle_deg().abs() < 1e-3);
        cam.rebuild_camera_for_viewport(
            cfg.camera_target_seat(Seat::North),
            false,
            0.1,
            360.0,
            780.0,
        );
        assert!(
            cam.angle_deg() > 5.0 && cam.angle_deg() < 175.0,
            "expected smooth ease toward North"
        );
        cam.rebuild_camera_for_viewport(
            cfg.camera_target_seat(Seat::North),
            true,
            0.0,
            360.0,
            780.0,
        );
        assert!((cam.angle_deg() - 180.0).abs() < 1e-3);

        // Rotate Off: fixed on first human's side regardless of active shooter.
        cfg.rotate_to_shooter = false;
        assert_eq!(cfg.camera_target_seat(Seat::South), Seat::South);
        assert_eq!(cfg.camera_target_seat(Seat::North), Seat::South);

        let cfg_4p = MatchConfig {
            mode: GameMode::FourFfa,
            seat_human: [false, true, false, true],
            rotate_to_shooter: false,
            ..MatchConfig::default()
        };
        assert!(cfg_4p.humans_on_multiple_sides());
        for seat in Seat::ALL {
            assert_eq!(cfg_4p.camera_target_seat(seat), Seat::West);
        }
    }

    #[test]
    fn aim_clamped_forward() {
        let (a0, c0) = clamp_aim_from_pull_local(vec2(0.0, 0.15), 0.0);
        assert!((a0 - 0.0).abs() < 1e-4 && !c0);

        let (a45, c45) = clamp_aim_from_pull_local(vec2(0.12, 0.12), 0.0);
        assert!((a45 - 45.0).abs() < 1e-3 && !c45);

        // Exceeding +/-80 deg clamps to +/-80 deg and sets `clamped = true`.
        let rad86 = 86.0_f32.to_radians();
        let (a_hi, c_hi) = clamp_aim_from_pull_local(vec2(rad86.sin(), rad86.cos()), 0.0);
        assert!((a_hi - 80.0).abs() < 1e-4 && c_hi);

        let (a_lo, c_lo) = clamp_aim_from_pull_local(vec2(-rad86.sin(), rad86.cos()), 0.0);
        assert!((a_lo - (-80.0)).abs() < 1e-4 && c_lo);

        // Backward pull vector (`y < 0`) also clamps cleanly to +/-80 deg forward.
        let (a_back_r, c_back_r) = clamp_aim_from_pull_local(vec2(0.10, -0.15), 0.0);
        assert!((a_back_r - 80.0).abs() < 1e-4 && c_back_r);
        let (a_back_l, c_back_l) = clamp_aim_from_pull_local(vec2(-0.10, -0.15), 0.0);
        assert!((a_back_l - (-80.0)).abs() < 1e-4 && c_back_l);

        // World aim direction always retains strictly positive forward component for every seat.
        let mut m = new_2p_play();
        let min_fwd = 80.0_f32.to_radians().cos() - 1e-4;
        for seat in Seat::ALL {
            m.active_seat = seat;
            for raw in [-160.0_f32, -85.0, -80.0, 0.0, 80.0, 85.0, 160.0] {
                let dir = m.aim_direction_for(raw);
                let local = seat.world_to_local(dir);
                assert!(
                    local.y >= min_fwd,
                    "seat {seat:?} raw {raw} produced local {local:?}"
                );
            }
        }
    }

    #[test]
    fn release_below_threshold_cancels() {
        let mut m = new_2p_play();
        assert!(!m.release_aimed_shot(0.0, 0.0));
        assert!(!m.release_aimed_shot(18.0, 0.049));
        assert_eq!(m.shot_count, 0);
        assert_eq!(m.phase, MatchPhase::Aim);
        assert_eq!(m.world.molo.vel, Vec2::ZERO);

        // Release at >= 5% power executes the shot.
        assert!(m.release_aimed_shot(12.0, 0.05));
        assert_eq!(m.shot_count, 1);
        assert_eq!(m.phase, MatchPhase::Moving);
        assert!(m.world.molo.vel.y > 0.0);
    }

    #[test]
    fn reset_aim_straightens_stick_for_every_seat() {
        let mut m = MatchState::new(MatchConfig::default());
        for seat in [Seat::South, Seat::West, Seat::North, Seat::East] {
            m.active_seat = seat;
            m.aim_angle_deg = 72.0;
            m.aim_power = 0.6;
            m.reset_aim();
            assert_eq!((m.aim_angle_deg, m.aim_power), (0.0, 0.0));
        }
    }

    #[test]
    fn push_cancel_classification() {
        let up = vec2(0.0, -1.0);
        let span = 90.0;
        // Circular power is direction independent, incl. steep side shots.
        assert!((power_from_span(vec2(90.0, 0.0).length(), span) - 1.0).abs() < 1e-6);
        assert!((power_from_span(vec2(0.0, 90.0).length(), span) - 1.0).abs() < 1e-6);
        assert_eq!(
            power_from_span(vec2(-30.0, 40.0).length(), span),
            power_from_span(vec2(50.0, 0.0).length(), span)
        );
        // Pulling back (down) or sideways never warns.
        assert_eq!(
            push_cancel_state(vec2(0.0, 80.0), up, span),
            PushCancel::None
        );
        assert_eq!(
            push_cancel_state(vec2(90.0, 0.0), up, span),
            PushCancel::None
        );
        // Steep side shot with small upward drift: no warn.
        assert_eq!(
            push_cancel_state(vec2(85.0, -40.0), up, span),
            PushCancel::None
        );
        // Clear push up: warn, then reset at -100%.
        assert_eq!(
            push_cancel_state(vec2(10.0, -40.0), up, span),
            PushCancel::Warn
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, -89.0), up, span),
            PushCancel::Warn
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, -90.0), up, span),
            PushCancel::Reset
        );
        assert_eq!(
            push_cancel_state(vec2(40.0, -140.0), up, span),
            PushCancel::Reset
        );
        // Rotated seat (board flipped, forward points down / right on screen).
        let down = vec2(0.0, 1.0);
        assert_eq!(
            push_cancel_state(vec2(0.0, -120.0), down, span),
            PushCancel::None
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, 95.0), down, span),
            PushCancel::Reset
        );
        let right = vec2(1.0, 0.0);
        assert_eq!(
            push_cancel_state(vec2(50.0, 5.0), right, span),
            PushCancel::Warn
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, -95.0), right, span),
            PushCancel::None
        );
        // Room shrinks near the edge.
        assert!((room_along(vec2(100.0, 50.0), up, 360.0, 800.0) - 48.0).abs() < 1e-4);
    }

    #[test]
    fn power_maps_from_pullback() {
        // v0.1.4: full span = 25% of short side (90 px on 360x780), power = t^1.1.
        assert_eq!(power_from_pullback_px(0.0, 360.0, 780.0), 0.0);
        assert!((power_from_pullback_px(45.0, 360.0, 780.0) - 0.5f32.powf(1.1)).abs() < 1e-4);
        assert!((power_from_pullback_px(90.0, 360.0, 780.0) - 1.0).abs() < 1e-4);
        assert_eq!(power_from_pullback_px(300.0, 360.0, 780.0), 1.0);
        assert!((power_from_pullback_px(97.5, 844.0, 390.0) - 1.0).abs() < 1e-4);
        // Edge-limited span still reaches full power.
        assert!((power_from_span(40.0, 40.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn teikkaus_restores_disturbed_and_pocketed_pieces_to_pre_shot_positions() {
        let cfg = MatchConfig {
            // South human vs North AI
            seat_human: [true, false, false, false],
            ..MatchConfig::default()
        };
        let mut m = MatchState::new(cfg);
        assert_eq!(m.phase, MatchPhase::Teikkaus);

        // Place one Red piece right in front of NE pocket at a custom pre-shot position
        // so South's teikkaus shot will knock it into the pocket AND scatter another piece.
        // Place disc 0 directly on the line into NE pocket (so it gets pocketed mid-teikkaus)
        // and disc 1 where the deflected molo strikes and scatters it.
        m.place_molo_norm(0.5);
        let p_ne = POCKETS[2];
        let dir = (p_ne - m.world.molo.pos).normalize();
        m.world.discs[0].pos = p_ne - dir * 0.25;
        m.world.discs[1].pos = p_ne - dir * 0.18 + vec2(-0.055, 0.01);
        let expected_positions: Vec<(usize, Vec2)> =
            m.world.discs.iter().map(|d| (d.id, d.pos)).collect();

        m.execute_shot_world(dir * 2.10).unwrap();

        let mut saw_raw_pocket_mid_shot = false;
        for _ in 0..900 {
            if m.phase != MatchPhase::Moving {
                break;
            }
            m.step_frame(1.0 / 60.0);
            if m.world
                .discs
                .iter()
                .any(|d| matches!(d.state, BodyState::Pocketed { .. }))
            {
                saw_raw_pocket_mid_shot = true;
            }
            assert_eq!(m.remaining_by_color(PieceColor::Red), 8);
            assert_eq!(m.pocketed_total_by_side, [0, 0, 0, 0]);
        }
        assert!(
            saw_raw_pocket_mid_shot,
            "test setup must genuinely pocket a piece mid-teikkaus"
        );
        assert!(m.post_shot.is_none(), "v0.1.8: no blocking post-shot state");
        for (id, pre_pos) in &expected_positions {
            let d = m.world.discs.iter().find(|d| d.id == *id).unwrap();
            assert_eq!(d.state, BodyState::OnBoard);
            assert!(d.pos.distance(*pre_pos) < 1e-5, "disc {id} not restored");
        }
        assert!(
            m.last_result.contains("disqualified (touched pieces)"),
            "row1: {}",
            m.last_result
        );
        assert_eq!(m.pocket_highlights, [0.0; 4]);
        assert_eq!(m.active_seat, Seat::North);
        assert_eq!(m.phase, MatchPhase::Teikkaus);
        m.place_molo_norm(0.75);
        m.execute_shot_world(vec2(0.0, -2.40)).unwrap();
        while m.phase == MatchPhase::Moving {
            m.step_frame(1.0 / 60.0);
        }
        assert!(
            m.last_result.contains("You: disqualified (touched pieces)")
                && m.last_result.contains("cm - North starts"),
            "unexpected summary: {}",
            m.last_result
        );
        assert_eq!(m.phase, MatchPhase::Aim);
        assert_eq!(m.active_seat, Seat::North);
        assert_eq!(m.remaining_by_color(PieceColor::Red), 8);
        assert_eq!(m.pocketed_total_by_side, [0, 0, 0, 0]);
    }

    #[test]
    fn player_level_guide_fractions_and_ring_visibility() {
        assert_eq!(PlayerLevel::Rookie.number(), 1);
        assert_eq!(PlayerLevel::Casual.number(), 2);
        assert_eq!(PlayerLevel::Club.number(), 3);
        assert_eq!(PlayerLevel::Pro.number(), 4);
        assert_eq!(PlayerLevel::Expert.number(), 5);

        let expected = [
            (PlayerLevel::Rookie, 1.0_f32, true),
            (PlayerLevel::Casual, 0.60, false),
            (PlayerLevel::Club, 0.35, false),
            (PlayerLevel::Pro, 0.15, false),
            (PlayerLevel::Expert, 0.0, false),
        ];
        for (lvl, frac, ring) in expected {
            assert!((lvl.guide_fraction() - frac).abs() < 1e-6);
            assert_eq!(lvl.show_target_ring(), ring);
            assert!((lvl.aim_guide_end(0.70) - 0.70 * frac).abs() < 1e-6);
            assert_eq!(PlayerLevel::from_number(lvl.number() as i32), lvl);
            assert_eq!(PlayerLevel::from_pref(&lvl.number().to_string()), lvl);
        }
        assert_eq!(PlayerLevel::from_number(0), PlayerLevel::Rookie);
        assert_eq!(PlayerLevel::from_number(99), PlayerLevel::Rookie);
        assert_eq!(PlayerLevel::from_pref("invalid"), PlayerLevel::Rookie);
        assert_eq!(PlayerLevel::from_pref(""), PlayerLevel::Rookie);
        assert_eq!(MatchConfig::default().player_level, PlayerLevel::Rookie);
    }

    #[test]
    fn shot_result_goes_to_static_banner_without_blocking_next_turn() {
        let cfg = MatchConfig {
            seat_human: [true, false, false, false],
            ..MatchConfig::default()
        };
        let mut m = MatchState::new(cfg);
        m.skip_teikkaus();
        m.place_molo_norm(-0.85);
        m.execute_shot_world(vec2(0.0, 0.75)).unwrap();
        let mut frames = 0;
        while m.phase == MatchPhase::Moving {
            m.step_frame(1.0 / 60.0);
            frames += 1;
            assert!(frames < 2000);
        }
        // The very frame pieces stop, the turn has switched and nothing blocks input.
        assert!(m.post_shot.is_none());
        assert!(m.active_banner().is_none());
        assert_eq!(m.last_result, "Nothing pocketed - North's turn");
        assert_eq!(m.active_seat, Seat::North);
        assert_eq!(m.phase, MatchPhase::Aim);
        assert_eq!(AI_AIM_DURATION_S, 1.0);
        assert_eq!(POST_STOP_DELAY_S + BANNER_DURATION_S, 0.0);
    }
}
