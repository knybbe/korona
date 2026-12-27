//! Online multiplayer core (v0.2.0): zero-dependency wire helpers shared by every client.
//!
//! - All WebSocket / auth / lobby / JSON handling lives in `web/korona-online.js`.
//! - Every client runs the full 240 Hz shot simulation locally; only the tiny shot payload
//!   `(molo_x, aim_angle_deg, power01)` is sent when a player fires.
//! - When a shot settles, its authority (the shooter, or the host for AI seats) broadcasts a
//!   compact, bit-exact settled-state snapshot (`K1;...`) so every client stays in sync.
//! - Live aim previews are throttled to <= 5 Hz and delta-gated (zero idle traffic).

use crate::physics::{BodyState, Disc, ShotReport};
use crate::rules::{
    GameMode, MatchPhase, MatchState, MummoObligation, Seat, TeikkausDisq, TeikkausEntry,
    UusintaTier, MAX_AIM_ANGLE_DEG, MIN_SHOT_POWER,
};
use macroquad::math::{vec2, Vec2};

/// Snapshot format tag; bump on any incompatible layout change.
pub const SNAPSHOT_TAG: &str = "K1";
/// Hard cap mirrored by the worker (`settled` messages must stay below 16 KB).
pub const MAX_SNAPSHOT_BYTES: usize = 16 * 1024;
/// Minimum interval between emitted aim previews (5 Hz).
pub const AIM_MIN_INTERVAL_S: f64 = 0.2;
pub const AIM_DELTA_MOLO: f32 = 0.005;
pub const AIM_DELTA_DEG: f32 = 0.5;
pub const AIM_DELTA_POWER: f32 = 0.02;

/// Emission kinds passed to the `korona_online_emit` JS import.
pub const EMIT_AIM: u32 = 1;
pub const EMIT_SHOT: u32 = 2;
pub const EMIT_SETTLED: u32 = 3;

/// Online session configuration pushed from JS via `korona_online_start`.
#[derive(Clone, Debug)]
pub struct OnlineConfig {
    pub enabled: bool,
    pub mode: GameMode,
    /// Local player's game seat.
    pub local_seat: Seat,
    /// AI-controlled game seats (only the host simulates their decisions).
    pub seat_is_ai: [bool; 4],
    pub is_host: bool,
    /// Display names per game seat (index = `Seat as usize`).
    pub names: [String; 4],
}

impl Default for OnlineConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: GameMode::TwoPlayer,
            local_seat: Seat::South,
            seat_is_ai: [false; 4],
            is_host: false,
            names: Default::default(),
        }
    }
}

/// Map a room seat index (0..N) to the game seat (2P: 0 -> South, 1 -> North).
pub fn room_to_game_seat(mode: GameMode, room_idx: usize) -> Option<Seat> {
    mode.active_seats().get(room_idx).copied()
}

/// Inverse of [`room_to_game_seat`].
#[cfg(test)]
pub fn game_to_room_seat(mode: GameMode, seat: Seat) -> Option<usize> {
    mode.active_seats().iter().position(|&s| s == seat)
}

/// Decode a room-indexed AI bitmask into per-game-seat flags.
pub fn ai_mask_to_seats(mode: GameMode, mask: u32) -> [bool; 4] {
    let mut out = [false; 4];
    for (i, &seat) in mode.active_seats().iter().enumerate() {
        out[seat as usize] = mask & (1 << i) != 0;
    }
    out
}

pub fn mode_from_index(i: i32) -> GameMode {
    match i {
        1 => GameMode::FourPartners,
        2 => GameMode::FourFfa,
        _ => GameMode::TwoPlayer,
    }
}

impl OnlineConfig {
    /// True when the local player may aim and shoot for `active`.
    pub fn local_controls(&self, active: Seat) -> bool {
        self.enabled && active == self.local_seat && !self.seat_is_ai[active as usize]
    }

    /// True when this client is the authority for `active`'s shot (local human or host-run AI),
    /// i.e. it emits aim previews, the shot payload, and the settled snapshot.
    pub fn is_authority_for(&self, active: Seat) -> bool {
        self.local_controls(active)
            || (self.enabled && self.is_host && self.seat_is_ai[active as usize])
    }

    /// True when remote input from `sender` (game seat) may drive the `active` seat.
    pub fn accepts_remote(&self, sender: Seat, active: Seat) -> bool {
        self.enabled && sender == active && !self.is_authority_for(active)
    }

    /// Camera perspective is locked to the local seat in online matches.
    pub fn camera_seat(&self) -> Seat {
        self.local_seat
    }

    pub fn seat_name(&self, seat: Seat) -> &str {
        let n = self.names[seat as usize].as_str();
        if n.is_empty() {
            seat.name()
        } else {
            n
        }
    }

    /// Parse newline-separated room-seat names into game-seat order.
    pub fn set_names_from_room_list(&mut self, raw: &str) {
        let mut names: [String; 4] = Default::default();
        for (i, line) in raw.split('\n').enumerate() {
            if let Some(seat) = room_to_game_seat(self.mode, i) {
                let clean: String = line.chars().filter(|c| !c.is_control()).take(24).collect();
                names[seat as usize] = clean.trim().to_owned();
            }
        }
        self.names = names;
    }
}

/// Validate and clamp a remote shot / aim payload. Rejects non-finite input.
pub fn sanitize_shot(molo_x: f32, angle_deg: f32, power01: f32) -> Option<(f32, f32, f32)> {
    if !molo_x.is_finite() || !angle_deg.is_finite() || !power01.is_finite() {
        return None;
    }
    Some((
        molo_x.clamp(-1.0, 1.0),
        angle_deg.clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG),
        power01.clamp(MIN_SHOT_POWER, 1.0),
    ))
}

/// Same as [`sanitize_shot`] but allows a zero-power preview (stick at rest).
pub fn sanitize_aim(molo_x: f32, angle_deg: f32, power01: f32) -> Option<(f32, f32, f32)> {
    if !molo_x.is_finite() || !angle_deg.is_finite() || !power01.is_finite() {
        return None;
    }
    Some((
        molo_x.clamp(-1.0, 1.0),
        angle_deg.clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG),
        power01.clamp(0.0, 1.0),
    ))
}

/// <= 5 Hz, delta-gated aim preview throttle. Emits nothing while idle.
#[derive(Clone, Debug, Default)]
pub struct AimThrottle {
    last_sent: Option<(f32, f32, f32)>,
    last_t: f64,
}

impl AimThrottle {
    pub fn reset(&mut self) {
        self.last_sent = None;
        self.last_t = f64::NEG_INFINITY;
    }

    /// Returns true when `(molo_x, deg, power)` should be emitted at time `now` (seconds).
    pub fn should_send(&mut self, now: f64, molo_x: f32, deg: f32, power: f32) -> bool {
        if now - self.last_t < AIM_MIN_INTERVAL_S {
            return false;
        }
        let changed = match self.last_sent {
            None => true,
            Some((x0, d0, p0)) => {
                (molo_x - x0).abs() > AIM_DELTA_MOLO
                    || (deg - d0).abs() > AIM_DELTA_DEG
                    || (power - p0).abs() > AIM_DELTA_POWER
            }
        };
        if changed {
            self.last_sent = Some((molo_x, deg, power));
            self.last_t = now;
        }
        changed
    }
}

// ---------------------------------------------------------------------------------------------
// Settled-state snapshot: `K1;` + 22 `;`-separated fields, floats as exact f32 bit hex.
// ---------------------------------------------------------------------------------------------

fn fx(out: &mut String, v: f32) {
    out.push_str(&format!("{:x}", v.to_bits()));
}

fn parse_f(s: &str) -> Result<f32, &'static str> {
    let bits = u32::from_str_radix(s, 16).map_err(|_| "bad float")?;
    let v = f32::from_bits(bits);
    if v.is_finite() {
        Ok(v)
    } else {
        Err("non-finite float")
    }
}

fn parse_u<T: std::str::FromStr>(s: &str) -> Result<T, &'static str> {
    s.parse::<T>().map_err(|_| "bad int")
}

fn join_u<T: std::fmt::Display>(v: &[T]) -> String {
    v.iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_arr4<T: std::str::FromStr + Copy + Default>(s: &str) -> Result<[T; 4], &'static str> {
    let mut out = [T::default(); 4];
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 4 {
        return Err("bad array");
    }
    for (i, p) in parts.iter().enumerate() {
        out[i] = parse_u(p)?;
    }
    Ok(out)
}

fn state_code(st: BodyState) -> u8 {
    match st {
        BodyState::OnBoard => 0,
        BodyState::Pocketed { pocket_idx } => 1 + (pocket_idx.min(3) as u8),
        BodyState::LeftBoard => 9,
    }
}

fn state_from_code(c: u8) -> Result<BodyState, &'static str> {
    match c {
        0 => Ok(BodyState::OnBoard),
        1..=4 => Ok(BodyState::Pocketed {
            pocket_idx: (c - 1) as usize,
        }),
        9 => Ok(BodyState::LeftBoard),
        _ => Err("bad body state"),
    }
}

fn phase_code(p: MatchPhase) -> u8 {
    match p {
        MatchPhase::Teikkaus => 0,
        MatchPhase::Aim => 1,
        MatchPhase::Moving => 2,
        MatchPhase::GameOver => 3,
    }
}

fn phase_from_code(c: u8) -> Result<MatchPhase, &'static str> {
    match c {
        0 => Ok(MatchPhase::Teikkaus),
        1 => Ok(MatchPhase::Aim),
        2 => Ok(MatchPhase::Moving),
        3 => Ok(MatchPhase::GameOver),
        _ => Err("bad phase"),
    }
}

fn tier_code(t: UusintaTier) -> u8 {
    match t {
        UusintaTier::None => 0,
        UusintaTier::Four => 1,
        UusintaTier::Two => 2,
        UusintaTier::One => 3,
        UusintaTier::Molo => 4,
    }
}

fn tier_from_code(c: u8) -> Result<UusintaTier, &'static str> {
    match c {
        0 => Ok(UusintaTier::None),
        1 => Ok(UusintaTier::Four),
        2 => Ok(UusintaTier::Two),
        3 => Ok(UusintaTier::One),
        4 => Ok(UusintaTier::Molo),
        _ => Err("bad tier"),
    }
}

fn disq_code(d: Option<TeikkausDisq>) -> u8 {
    match d {
        None => 0,
        Some(TeikkausDisq::TouchedPieces) => 1,
        Some(TeikkausDisq::MoloPocketed) => 2,
        Some(TeikkausDisq::LeftBoard) => 3,
        Some(TeikkausDisq::MissedFarRail) => 4,
    }
}

fn disq_from_code(c: u8) -> Result<Option<TeikkausDisq>, &'static str> {
    match c {
        0 => Ok(None),
        1 => Ok(Some(TeikkausDisq::TouchedPieces)),
        2 => Ok(Some(TeikkausDisq::MoloPocketed)),
        3 => Ok(Some(TeikkausDisq::LeftBoard)),
        4 => Ok(Some(TeikkausDisq::MissedFarRail)),
        _ => Err("bad disq"),
    }
}

fn digits(v: &[u8]) -> String {
    v.iter().map(|d| char::from(b'0' + (*d).min(9))).collect()
}

fn parse_digits(s: &str) -> Result<Vec<u8>, &'static str> {
    s.bytes()
        .map(|b| {
            if b.is_ascii_digit() && b - b'0' < 4 {
                Ok(b - b'0')
            } else {
                Err("bad digit")
            }
        })
        .collect()
}

fn opt_str<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "-".to_owned())
}

fn parse_opt<T: std::str::FromStr>(s: &str) -> Result<Option<T>, &'static str> {
    if s == "-" {
        Ok(None)
    } else {
        parse_u(s).map(Some)
    }
}

fn items(s: &str) -> impl Iterator<Item = &str> {
    s.split('|').filter(|x| !x.is_empty())
}

/// Encode the full deterministic rules + board state of a settled `MatchState`.
pub fn encode_snapshot(st: &MatchState) -> String {
    let mut s = String::with_capacity(1024);
    s.push_str(SNAPSHOT_TAG);
    s.push(';');
    s.push_str(&format!(
        "{};{};",
        phase_code(st.phase),
        st.active_seat as usize
    ));
    fx(&mut s, st.molo_norm_x);
    s.push(';');
    let m = &st.world.molo;
    fx(&mut s, m.pos.x);
    s.push(',');
    fx(&mut s, m.pos.y);
    s.push_str(&format!(
        ",{},{};",
        state_code(m.state),
        if m.visible { 1 } else { 0 }
    ));
    s.push_str(&join_u(&st.debt));
    s.push(';');
    let mummos: Vec<String> = st
        .mummos
        .iter()
        .map(|o| {
            format!(
                "{}:{}:{}:{}:{}",
                o.disc_id,
                o.owed_by_side,
                o.victim_seat as usize,
                o.turns_left,
                if o.created_this_turn { 1 } else { 0 }
            )
        })
        .collect();
    s.push_str(&mummos.join("|"));
    s.push_str(&format!(
        ";{};{};{};{};{};{},{};",
        st.starting_side,
        digits(&st.active_sides),
        join_u(&st.turns_started),
        opt_str(st.catch_up_target_turns),
        digits(&st.cleared_sides),
        tier_code(st.uusinta),
        st.uusinta_rounds
    ));
    let tq: Vec<String> = st
        .teikkaus_queue
        .iter()
        .map(|(side, seat)| format!("{}:{}", side, *seat as usize))
        .collect();
    s.push_str(&tq.join("|"));
    s.push(';');
    let tr: Vec<String> = st
        .teikkaus_results
        .iter()
        .map(|e| {
            let mut d = String::new();
            match e.dist_to_baseline {
                Some(v) => fx(&mut d, v),
                None => d.push('-'),
            }
            format!("{}:{}:{}:{}", e.side, e.seat as usize, d, disq_code(e.disq))
        })
        .collect();
    s.push_str(&tr.join("|"));
    s.push_str(&format!(
        ";{};{},{};{};{};{};{};",
        if st.is_molo_uusinta { 1 } else { 0 },
        st.shot_count,
        st.total_turns,
        join_u(&st.fouls_by_side),
        join_u(&st.pocketed_total_by_side),
        opt_str(st.winner_side),
        st.next_disc_id
    ));
    let discs: Vec<String> = st
        .world
        .discs
        .iter()
        .map(|d| {
            let mut t = format!("{}:{}:{}:", d.id, d.side, d.color_id);
            fx(&mut t, d.pos.x);
            t.push(':');
            fx(&mut t, d.pos.y);
            t.push_str(&format!(":{}", state_code(d.state)));
            t
        })
        .collect();
    s.push_str(&discs.join("|"));
    s.push(';');
    // Free text last (may contain ';'); control chars stripped.
    s.extend(st.last_result.chars().filter(|c| !c.is_control()).take(240));
    s
}

/// Decoded snapshot (validated before touching the live `MatchState`).
struct Decoded {
    phase: MatchPhase,
    active_seat: Seat,
    molo_norm_x: f32,
    molo_pos: Vec2,
    molo_state: BodyState,
    molo_visible: bool,
    debt: [u8; 4],
    mummos: Vec<MummoObligation>,
    starting_side: u8,
    active_sides: Vec<u8>,
    turns_started: [u32; 4],
    catch_up: Option<u32>,
    cleared_sides: Vec<u8>,
    uusinta: UusintaTier,
    uusinta_rounds: u32,
    teikkaus_queue: Vec<(u8, Seat)>,
    teikkaus_results: Vec<TeikkausEntry>,
    is_molo_uusinta: bool,
    shot_count: u32,
    total_turns: u32,
    fouls: [u32; 4],
    pocketed: [u32; 4],
    winner: Option<u8>,
    next_disc_id: usize,
    discs: Vec<Disc>,
    last_result: String,
}

fn decode(raw: &str) -> Result<Decoded, &'static str> {
    if raw.len() > MAX_SNAPSHOT_BYTES {
        return Err("snapshot too large");
    }
    let f: Vec<&str> = raw.splitn(23, ';').collect();
    if f.len() != 23 || f[0] != SNAPSHOT_TAG {
        return Err("bad snapshot header");
    }
    let seat_of = |s: &str| -> Result<Seat, &'static str> {
        let i: usize = parse_u(s)?;
        if i < 4 {
            Ok(Seat::from_index(i))
        } else {
            Err("bad seat")
        }
    };
    let molo: Vec<&str> = f[4].split(',').collect();
    if molo.len() != 4 {
        return Err("bad molo");
    }
    let mut mummos = Vec::new();
    for it in items(f[6]) {
        let p: Vec<&str> = it.split(':').collect();
        if p.len() != 5 {
            return Err("bad mummo");
        }
        mummos.push(MummoObligation {
            disc_id: parse_u(p[0])?,
            owed_by_side: parse_u(p[1])?,
            victim_seat: seat_of(p[2])?,
            turns_left: parse_u(p[3])?,
            created_this_turn: p[4] == "1",
        });
    }
    let ur: Vec<&str> = f[12].split(',').collect();
    if ur.len() != 2 {
        return Err("bad uusinta");
    }
    let mut tq = Vec::new();
    for it in items(f[13]) {
        let p: Vec<&str> = it.split(':').collect();
        if p.len() != 2 {
            return Err("bad teikkaus queue");
        }
        tq.push((parse_u(p[0])?, seat_of(p[1])?));
    }
    let mut tr = Vec::new();
    for it in items(f[14]) {
        let p: Vec<&str> = it.split(':').collect();
        if p.len() != 4 {
            return Err("bad teikkaus result");
        }
        tr.push(TeikkausEntry {
            side: parse_u(p[0])?,
            seat: seat_of(p[1])?,
            dist_to_baseline: if p[2] == "-" {
                None
            } else {
                Some(parse_f(p[2])?)
            },
            disq: disq_from_code(parse_u(p[3])?)?,
        });
    }
    let sc: Vec<&str> = f[16].split(',').collect();
    if sc.len() != 2 {
        return Err("bad counters");
    }
    let mut discs = Vec::new();
    for it in items(f[21]) {
        let p: Vec<&str> = it.split(':').collect();
        if p.len() != 6 {
            return Err("bad disc");
        }
        let side: u8 = parse_u(p[1])?;
        if side > 3 || discs.len() >= 64 {
            return Err("bad disc side");
        }
        discs.push(Disc {
            id: parse_u(p[0])?,
            side,
            color_id: parse_u(p[2])?,
            pos: vec2(parse_f(p[3])?, parse_f(p[4])?),
            vel: Vec2::ZERO,
            state: state_from_code(parse_u(p[5])?)?,
        });
    }
    let winner: Option<u8> = parse_opt(f[19])?;
    Ok(Decoded {
        phase: phase_from_code(parse_u(f[1])?)?,
        active_seat: seat_of(f[2])?,
        molo_norm_x: parse_f(f[3])?.clamp(-1.0, 1.0),
        molo_pos: vec2(parse_f(molo[0])?, parse_f(molo[1])?),
        molo_state: state_from_code(parse_u(molo[2])?)?,
        molo_visible: molo[3] == "1",
        debt: parse_arr4(f[5])?,
        mummos,
        starting_side: parse_u(f[7])?,
        active_sides: parse_digits(f[8])?,
        turns_started: parse_arr4(f[9])?,
        catch_up: parse_opt(f[10])?,
        cleared_sides: parse_digits(f[11])?,
        uusinta: tier_from_code(parse_u(ur[0])?)?,
        uusinta_rounds: parse_u(ur[1])?,
        teikkaus_queue: tq,
        teikkaus_results: tr,
        is_molo_uusinta: f[15] == "1",
        shot_count: parse_u(sc[0])?,
        total_turns: parse_u(sc[1])?,
        fouls: parse_arr4(f[17])?,
        pocketed: parse_arr4(f[18])?,
        winner,
        next_disc_id: parse_u(f[20])?,
        discs,
        last_result: f[22]
            .chars()
            .filter(|c| !c.is_control())
            .take(240)
            .collect(),
    })
}

/// Returns the `shot_count` recorded in a snapshot without applying it.
pub fn snapshot_shot_count(raw: &str) -> Option<u32> {
    let f: Vec<&str> = raw.splitn(18, ';').collect();
    if f.len() < 17 || f[0] != SNAPSHOT_TAG {
        return None;
    }
    f[16].split(',').next()?.parse().ok()
}

/// Validate and apply a settled snapshot to `st` atomically (no change on error).
pub fn apply_snapshot(st: &mut MatchState, raw: &str) -> Result<(), &'static str> {
    let d = decode(raw)?;
    st.phase = d.phase;
    st.active_seat = d.active_seat;
    st.molo_norm_x = d.molo_norm_x;
    st.world.molo.pos = d.molo_pos;
    st.world.molo.vel = Vec2::ZERO;
    st.world.molo.state = d.molo_state;
    st.world.molo.visible = d.molo_visible;
    st.debt = d.debt;
    st.mummos = d.mummos;
    st.starting_side = d.starting_side;
    st.active_sides = d.active_sides;
    st.turns_started = d.turns_started;
    st.catch_up_target_turns = d.catch_up;
    st.cleared_sides = d.cleared_sides;
    st.uusinta = d.uusinta;
    st.uusinta_rounds = d.uusinta_rounds;
    st.teikkaus_queue = d.teikkaus_queue;
    st.teikkaus_results = d.teikkaus_results;
    st.is_molo_uusinta = d.is_molo_uusinta;
    st.shot_count = d.shot_count;
    st.total_turns = d.total_turns;
    st.fouls_by_side = d.fouls;
    st.pocketed_total_by_side = d.pocketed;
    st.winner_side = d.winner;
    st.next_disc_id = d.next_disc_id;
    st.world.discs = d.discs;
    st.world.accum = 0.0;
    st.world.report = ShotReport::default();
    st.last_result = d.last_result;
    st.post_shot = None;
    st.pre_shot_opp_pimea.clear();
    st.teikkaus_was_moving = false;
    st.pre_teikkaus_discs.clear();
    st.teikkaus_touched_pieces = false;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{AiDifficulty, MatchConfig};

    fn online_2p_state() -> MatchState {
        let cfg = MatchConfig {
            mode: GameMode::TwoPlayer,
            seat_human: [true, false, true, false],
            ai_difficulty: AiDifficulty::Normal,
            ..MatchConfig::default()
        };
        let mut st = MatchState::new(cfg);
        st.skip_teikkaus();
        st
    }

    fn assert_same(a: &MatchState, b: &MatchState) {
        assert_eq!(a.phase, b.phase);
        assert_eq!(a.active_seat, b.active_seat);
        assert_eq!(a.molo_norm_x.to_bits(), b.molo_norm_x.to_bits());
        assert_eq!(a.world.molo.pos.x.to_bits(), b.world.molo.pos.x.to_bits());
        assert_eq!(a.world.molo.pos.y.to_bits(), b.world.molo.pos.y.to_bits());
        assert_eq!(a.debt, b.debt);
        assert_eq!(a.shot_count, b.shot_count);
        assert_eq!(a.total_turns, b.total_turns);
        assert_eq!(a.turns_started, b.turns_started);
        assert_eq!(a.active_sides, b.active_sides);
        assert_eq!(a.winner_side, b.winner_side);
        assert_eq!(a.next_disc_id, b.next_disc_id);
        assert_eq!(a.last_result, b.last_result);
        assert_eq!(a.mummos.len(), b.mummos.len());
        assert_eq!(a.world.discs.len(), b.world.discs.len());
        for (x, y) in a.world.discs.iter().zip(b.world.discs.iter()) {
            assert_eq!(x.id, y.id);
            assert_eq!(x.side, y.side);
            assert_eq!(x.color_id, y.color_id);
            assert_eq!(x.state, y.state);
            assert_eq!(x.pos.x.to_bits(), y.pos.x.to_bits());
            assert_eq!(x.pos.y.to_bits(), y.pos.y.to_bits());
        }
    }

    #[test]
    fn snapshot_roundtrip_is_bit_exact_after_real_shots() {
        let mut a = online_2p_state();
        for (i, (x, ang, p)) in [
            (0.1_f32, 3.0_f32, 0.9_f32),
            (-0.4, -12.5, 0.7),
            (0.3, 7.25, 1.0),
        ]
        .iter()
        .enumerate()
        {
            if a.phase != MatchPhase::Aim {
                break;
            }
            a.place_molo_norm(*x);
            a.execute_shot_polar(*ang, *p).expect("shot fires");
            a.settle_immediately();
            let snap = encode_snapshot(&a);
            assert!(snap.starts_with("K1;"), "shot {i}");
            assert!(snap.len() < MAX_SNAPSHOT_BYTES);
            let mut b = online_2p_state();
            apply_snapshot(&mut b, &snap).expect("snapshot applies");
            assert_same(&a, &b);
            // Re-encoding the applied state yields the identical wire string.
            assert_eq!(encode_snapshot(&b), snap);
        }
    }

    #[test]
    fn snapshot_roundtrip_preserves_mummos_uusinta_and_text_with_semicolons() {
        let mut a = online_2p_state();
        a.mummos.push(MummoObligation {
            disc_id: 3,
            owed_by_side: 1,
            victim_seat: Seat::South,
            turns_left: 2,
            created_this_turn: true,
        });
        a.uusinta = UusintaTier::Two;
        a.uusinta_rounds = 2;
        a.catch_up_target_turns = Some(7);
        a.cleared_sides = vec![1];
        a.winner_side = Some(0);
        a.debt = [1, 0, 2, 0];
        a.teikkaus_queue = vec![(0, Seat::South), (1, Seat::North)];
        a.teikkaus_results.push(TeikkausEntry {
            side: 1,
            seat: Seat::North,
            dist_to_baseline: Some(0.0123),
            disq: Some(TeikkausDisq::MissedFarRail),
        });
        a.world.discs[2].state = BodyState::Pocketed { pocket_idx: 3 };
        a.world.discs[4].state = BodyState::LeftBoard;
        a.last_result = "Red pockets; turn continues | ok".to_owned();
        let snap = encode_snapshot(&a);
        let mut b = online_2p_state();
        apply_snapshot(&mut b, &snap).unwrap();
        assert_same(&a, &b);
        assert_eq!(b.uusinta, UusintaTier::Two);
        assert_eq!(b.uusinta_rounds, 2);
        assert_eq!(b.catch_up_target_turns, Some(7));
        assert_eq!(b.cleared_sides, vec![1]);
        let m = b.mummos[0];
        assert_eq!((m.disc_id, m.owed_by_side, m.turns_left), (3, 1, 2));
        assert_eq!(m.victim_seat, Seat::South);
        assert!(m.created_this_turn);
        assert_eq!(b.teikkaus_queue.len(), 2);
        let e = b.teikkaus_results[0];
        assert_eq!(e.disq, Some(TeikkausDisq::MissedFarRail));
        assert_eq!(e.dist_to_baseline.unwrap().to_bits(), 0.0123_f32.to_bits());
        assert_eq!(snapshot_shot_count(&snap), Some(a.shot_count));
    }

    #[test]
    fn corrupt_snapshots_are_rejected_without_mutation() {
        let a = online_2p_state();
        let good = encode_snapshot(&a);
        let mut b = online_2p_state();
        b.place_molo_norm(0.5);
        let before = encode_snapshot(&b);
        let too_big = "K1;".to_owned() + &"x".repeat(MAX_SNAPSHOT_BYTES);
        let bad_inputs = [
            "".to_owned(),
            "K9;1;0".to_owned(),
            good.replacen("K1;1;", "K1;7;", 1),
            good.replacen("K1;1;0;", "K1;1;9;", 1),
            good[..good.len() / 2].to_owned(),
            too_big,
            // NaN bits must never reach the physics world.
            good.replacen(&format!("{:x}", a.molo_norm_x.to_bits()), "7fc00000", 1),
        ];
        for bad in bad_inputs.iter() {
            assert!(apply_snapshot(&mut b, bad).is_err(), "accepted {bad:.40}");
            assert_eq!(encode_snapshot(&b), before);
        }
    }

    #[test]
    fn seat_ownership_and_authority() {
        let mut cfg = OnlineConfig {
            enabled: true,
            mode: GameMode::TwoPlayer,
            local_seat: Seat::North,
            ..OnlineConfig::default()
        };
        assert!(cfg.local_controls(Seat::North));
        assert!(!cfg.local_controls(Seat::South));
        assert!(cfg.accepts_remote(Seat::South, Seat::South));
        // Remote may not drive a seat that is not active, nor our own seat (no echo).
        assert!(!cfg.accepts_remote(Seat::South, Seat::North));
        assert!(!cfg.accepts_remote(Seat::North, Seat::North));

        // 4P: host runs AI seats; non-host never does.
        cfg.mode = GameMode::FourFfa;
        cfg.local_seat = Seat::South;
        cfg.seat_is_ai = ai_mask_to_seats(GameMode::FourFfa, 0b1010);
        assert_eq!(cfg.seat_is_ai, [false, true, false, true]);
        cfg.is_host = true;
        assert!(cfg.is_authority_for(Seat::West));
        assert!(!cfg.local_controls(Seat::West));
        assert!(!cfg.accepts_remote(Seat::West, Seat::West));
        cfg.is_host = false;
        assert!(!cfg.is_authority_for(Seat::West));
        assert!(cfg.accepts_remote(Seat::West, Seat::West));

        // A local seat converted to AI is no longer locally controllable.
        cfg.seat_is_ai[0] = true;
        assert!(!cfg.local_controls(Seat::South));

        // Disabled config never controls or accepts anything.
        let off = OnlineConfig::default();
        assert!(!off.local_controls(Seat::South));
        assert!(!off.accepts_remote(Seat::North, Seat::North));
    }

    #[test]
    fn room_seat_mapping_and_names() {
        assert_eq!(room_to_game_seat(GameMode::TwoPlayer, 0), Some(Seat::South));
        assert_eq!(room_to_game_seat(GameMode::TwoPlayer, 1), Some(Seat::North));
        assert_eq!(room_to_game_seat(GameMode::TwoPlayer, 2), None);
        for i in 0..4 {
            let s = room_to_game_seat(GameMode::FourPartners, i).unwrap();
            assert_eq!(game_to_room_seat(GameMode::FourPartners, s), Some(i));
        }
        assert_eq!(
            ai_mask_to_seats(GameMode::TwoPlayer, 0b10),
            [false, false, true, false]
        );
        let mut cfg = OnlineConfig {
            enabled: true,
            mode: GameMode::TwoPlayer,
            ..OnlineConfig::default()
        };
        cfg.set_names_from_room_list("Aino\nBo\u{7}ris\nextra");
        assert_eq!(cfg.seat_name(Seat::South), "Aino");
        assert_eq!(cfg.seat_name(Seat::North), "Boris");
        assert_eq!(cfg.seat_name(Seat::West), "West");
    }

    #[test]
    fn remote_shot_clamping_and_validation() {
        assert_eq!(sanitize_shot(f32::NAN, 0.0, 0.5), None);
        assert_eq!(sanitize_shot(0.0, f32::INFINITY, 0.5), None);
        assert_eq!(sanitize_shot(0.0, 0.0, f32::NEG_INFINITY), None);
        let (x, a, p) = sanitize_shot(4.0, -200.0, 7.0).unwrap();
        assert_eq!((x, a, p), (1.0, -MAX_AIM_ANGLE_DEG, 1.0));
        let (_, _, p_low) = sanitize_shot(0.0, 0.0, 0.0).unwrap();
        assert_eq!(p_low, MIN_SHOT_POWER);
        let (_, _, p_aim) = sanitize_aim(0.0, 0.0, 0.0).unwrap();
        assert_eq!(p_aim, 0.0);

        // A clamped remote shot drives an identical simulation to the local one.
        let mut local = online_2p_state();
        let mut remote = local.clone();
        local.place_molo_norm(0.25);
        let (lx, la, lp) = (local.molo_norm_x, 9.5_f32, 0.8_f32);
        local.place_molo_norm(lx);
        local.execute_shot_polar(la, lp).unwrap();
        let (rx, ra, rp) = sanitize_shot(lx, local.aim_angle_deg, local.aim_power).unwrap();
        remote.place_molo_norm(rx);
        remote.execute_shot_polar(ra, rp).unwrap();
        local.settle_immediately();
        remote.settle_immediately();
        assert_same(&local, &remote);
    }

    #[test]
    fn aim_throttle_is_5hz_delta_gated_and_idle_silent() {
        let mut t = AimThrottle::default();
        t.reset();
        assert!(t.should_send(0.0, 0.0, 0.0, 0.0));
        // Within 200 ms: never.
        assert!(!t.should_send(0.1, 0.5, 30.0, 1.0));
        // After 200 ms but below every threshold: idle, nothing sent.
        assert!(!t.should_send(0.25, 0.004, 0.4, 0.019));
        assert!(!t.should_send(5.0, 0.004, 0.4, 0.019));
        // Each threshold individually triggers.
        assert!(t.should_send(5.21, 0.006, 0.0, 0.0));
        assert!(t.should_send(5.42, 0.006, 0.6, 0.0));
        assert!(t.should_send(5.63, 0.006, 0.6, 0.03));
        // A continuously changing aim over 2 s emits at most 10 updates.
        let mut t2 = AimThrottle::default();
        t2.reset();
        let mut sent = 0;
        for i in 0..120 {
            let now = i as f64 / 60.0;
            if t2.should_send(now, (i as f32) * 0.01, i as f32, 0.5) {
                sent += 1;
            }
        }
        assert!(sent <= 10, "sent {sent}");
        assert!(sent >= 9);
    }

    #[test]
    fn online_perspective_locks_to_local_seat() {
        for (mode, room_idx, expect) in [
            (GameMode::TwoPlayer, 0, Seat::South),
            (GameMode::TwoPlayer, 1, Seat::North),
            (GameMode::FourFfa, 1, Seat::West),
            (GameMode::FourPartners, 3, Seat::East),
        ] {
            let cfg = OnlineConfig {
                enabled: true,
                mode,
                local_seat: room_to_game_seat(mode, room_idx).unwrap(),
                ..OnlineConfig::default()
            };
            assert_eq!(cfg.camera_seat(), expect);
        }
        assert_eq!(mode_from_index(0), GameMode::TwoPlayer);
        assert_eq!(mode_from_index(1), GameMode::FourPartners);
        assert_eq!(mode_from_index(2), GameMode::FourFfa);
    }
}
