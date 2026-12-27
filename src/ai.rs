//! AI shot planner supporting all five difficulty levels (Easy, Casual, Normal, Hard, Expert):
//! - Closed-form Teikkaus bank shots avoiding the centre rail rack.
//! - Direct ghost-ball pocket cut shots.
//! - Inelastic (`e_rail`-compensated) 1-cushion far-rail, 1-cushion side-rail, and 2-cushion
//!   (side+far / far+side) bank shots for own-side and back-zone (`pimeä`) pieces.
//! - Physics-verified bank selection and recovery sweep so no AI level stalls in repeated
//!   un-aimed centre shots.
//! - Priority clearing of obligated 2-Player Mummo pieces.
//! - Angled opening/cluster break shots.

use crate::physics::{
    pocket_cutout_start, BodyState, PhysicsParams, BASELINE_HALF_SPAN, BASELINE_OFFSET, DT,
    HALF_PLAY, POCKETS, R_DISC, R_MOLO,
};
use crate::rules::{
    is_in_pimea, AiDifficulty, GameMode, MatchPhase, MatchState, Rng, Seat, MAX_AIM_ANGLE_DEG,
};
use macroquad::math::{vec2, Vec2};

#[derive(Clone, Copy, Debug)]
pub struct AiPlan {
    pub norm_x: f32,
    pub angle_deg: f32,
    pub power01: f32,
}

#[derive(Clone, Copy, Debug)]
struct ScoredCandidate {
    score: f32,
    plan: AiPlan,
    is_bank: bool,
}

pub fn choose_shot(state: &MatchState, rng: &mut Rng) -> AiPlan {
    if state.phase == MatchPhase::Teikkaus {
        return choose_teikkaus_shot(state, rng);
    }
    choose_play_shot(state, rng)
}

fn choose_teikkaus_shot(state: &MatchState, rng: &mut Rng) -> AiPlan {
    let seat = state.active_seat;
    let params = state.config.physics_preset.params();

    // Find an open vertical lane to the far rail (outside the centre 8-piece rack).
    let candidate_norms = [0.76_f32, -0.76, 0.86, -0.86, 0.64, -0.64, 0.92, -0.92];
    let mut chosen_norm = 0.76_f32;
    for &nx in &candidate_norms {
        let lx = state.find_valid_baseline_x(seat, nx * BASELINE_HALF_SPAN);
        let start = seat.local_to_world(vec2(lx, -BASELINE_OFFSET));
        let end = seat.local_to_world(vec2(lx, HALF_PLAY - R_MOLO));
        if path_is_clear(state, start, end, R_MOLO + R_DISC + 0.008, None) {
            chosen_norm = (lx / BASELINE_HALF_SPAN).clamp(-1.0, 1.0);
            break;
        }
    }

    // Exact speed to travel baseline -> far rail (`d1`), bounce with `e_rail`, and stop on baseline (`d1`):
    // `v0 = sqrt(2 * mu_g * d1 * (1 + 1 / e_rail^2))`.
    let d1 = (HALF_PLAY - R_MOLO) - (-BASELINE_OFFSET);
    let v_ideal = (2.0 * params.mu_g * d1 * (1.0 + 1.0 / (params.e_rail * params.e_rail))).sqrt();
    let base_power = (v_ideal / params.v_max).clamp(0.25, 0.82);

    let (ang_jitter, pow_jitter) = state.config.ai_difficulty.teikkaus_jitter();

    let angle_deg = rng.range_f32(-ang_jitter, ang_jitter);
    let power01 = (base_power * (1.0 + rng.range_f32(-pow_jitter, pow_jitter))).clamp(0.20, 0.85);

    AiPlan {
        norm_x: chosen_norm,
        angle_deg,
        power01,
    }
}

fn choose_play_shot(state: &MatchState, rng: &mut Rng) -> AiPlan {
    let seat = state.active_seat;
    let shooter_side = state.active_side();
    let diff = state.config.ai_difficulty;
    let params = state.config.physics_preset.params();
    let num_samples = diff.candidates();

    // Collect obligated mummo disc IDs owed by this shooter (2P only).
    let owed_mummo_ids: Vec<(usize, u8)> = if state.config.mode == GameMode::TwoPlayer {
        state
            .mummos
            .iter()
            .filter(|m| m.owed_by_side == shooter_side)
            .map(|m| (m.disc_id, m.turns_left))
            .collect()
    } else {
        Vec::new()
    };

    let own_remaining = state.remaining_for_side(shooter_side);
    let mut best_direct: Option<ScoredCandidate> = None;
    let mut bank_candidates: Vec<ScoredCandidate> = Vec::new();
    let mut cluster_best: Option<ScoredCandidate> = None;

    for s_idx in 0..num_samples {
        let frac = if num_samples <= 1 {
            0.0
        } else {
            (s_idx as f32 / (num_samples - 1) as f32) * 1.90 - 0.95
        };
        let lx = state.find_valid_baseline_x(seat, frac * BASELINE_HALF_SPAN);
        let norm_x = (lx / BASELINE_HALF_SPAN).clamp(-1.0, 1.0);
        let molo_pos = seat.local_to_world(vec2(lx, -BASELINE_OFFSET));

        // 1. Evaluate clearing obligated Mummo pieces (2P).
        for &(m_id, turns_left) in &owed_mummo_ids {
            if let Some(d) = state
                .world
                .discs
                .iter()
                .find(|d| d.id == m_id && d.state == BodyState::OnBoard)
            {
                let urgency = if turns_left <= 1 || own_remaining <= 1 {
                    160.0
                } else {
                    115.0
                };
                for p in POCKETS {
                    let p_aim = p * 0.965;
                    if let Some((ang, pow, q)) =
                        eval_direct_pocket(state, seat, molo_pos, d.pos, d.id, p_aim)
                    {
                        let cand = ScoredCandidate {
                            is_bank: false,
                            score: urgency + q + rng.range_f32(-2.0, 2.0),
                            plan: AiPlan {
                                norm_x,
                                angle_deg: ang,
                                power01: pow,
                            },
                        };
                        update_best(&mut best_direct, cand);
                    }
                }
                let delta = d.pos - molo_pos;
                let local = seat.world_to_local(delta);
                if local.y > 0.04
                    && path_is_clear(state, molo_pos, d.pos, R_MOLO + R_DISC, Some(d.id))
                {
                    let ang = local.x.atan2(local.y).to_degrees();
                    if ang.abs() <= MAX_AIM_ANGLE_DEG {
                        let cand = ScoredCandidate {
                            is_bank: false,
                            score: urgency + 15.0 + rng.range_f32(-2.0, 2.0),
                            plan: AiPlan {
                                norm_x,
                                angle_deg: ang,
                                power01: 0.76,
                            },
                        };
                        update_best(&mut best_direct, cand);
                    }
                }
            }
        }

        // 2. Evaluate shots on own pieces.
        for d in &state.world.discs {
            if d.state != BodyState::OnBoard || d.side != shooter_side {
                continue;
            }
            let d_local = seat.world_to_local(d.pos);

            // 2a. Direct cut shots to all 4 pockets.
            for p in POCKETS {
                let p_aim = p * 0.965;
                if let Some((ang, pow, quality)) =
                    eval_direct_pocket(state, seat, molo_pos, d.pos, d.id, p_aim)
                {
                    let noise = rng.range_f32(-diff.bank_noise(), diff.bank_noise());
                    let cand = ScoredCandidate {
                        is_bank: false,
                        score: quality + noise,
                        plan: AiPlan {
                            norm_x,
                            angle_deg: ang,
                            power01: pow,
                        },
                    };
                    update_best(&mut best_direct, cand);
                }
            }

            // 2b. Bank shots for own-side pieces (enabled for ALL 5 AI difficulty levels).
            if d_local.y < 0.08 {
                let targets = bank_targets_for_disc(d_local, diff);
                for &(target_local, target_bonus) in &targets {
                    if let Some((ang, pow, q)) = eval_far_rail_bank(
                        state,
                        seat,
                        shooter_side,
                        lx,
                        molo_pos,
                        target_local,
                        d.id,
                        params,
                    ) {
                        bank_candidates.push(ScoredCandidate {
                            is_bank: true,
                            score: q + target_bonus + rng.range_f32(-2.0, 2.0),
                            plan: AiPlan {
                                norm_x,
                                angle_deg: ang,
                                power01: pow,
                            },
                        });
                    }

                    for rail_sign in [-1.0_f32, 1.0_f32] {
                        if let Some((ang, pow, q)) = eval_side_far_bank(
                            state,
                            seat,
                            shooter_side,
                            lx,
                            molo_pos,
                            target_local,
                            d.id,
                            rail_sign,
                            params,
                        ) {
                            bank_candidates.push(ScoredCandidate {
                                is_bank: true,
                                score: q + target_bonus + rng.range_f32(-2.0, 2.0),
                                plan: AiPlan {
                                    norm_x,
                                    angle_deg: ang,
                                    power01: pow,
                                },
                            });
                        }

                        if let Some((ang, pow, q)) = eval_far_side_bank(
                            state,
                            seat,
                            shooter_side,
                            lx,
                            molo_pos,
                            target_local,
                            d.id,
                            rail_sign,
                            params,
                        ) {
                            bank_candidates.push(ScoredCandidate {
                                is_bank: true,
                                score: q + target_bonus + rng.range_f32(-2.0, 2.0),
                                plan: AiPlan {
                                    norm_x,
                                    angle_deg: ang,
                                    power01: pow,
                                },
                            });
                        }

                        if d_local.y > -BASELINE_OFFSET + 0.015 {
                            if let Some((ang, pow, q)) = eval_side_rail_bank(
                                state,
                                seat,
                                shooter_side,
                                lx,
                                molo_pos,
                                target_local,
                                d.id,
                                rail_sign,
                                params,
                            ) {
                                bank_candidates.push(ScoredCandidate {
                                    is_bank: true,
                                    score: q + target_bonus + rng.range_f32(-2.0, 2.0),
                                    plan: AiPlan {
                                        norm_x,
                                        angle_deg: ang,
                                        power01: pow,
                                    },
                                });
                            }
                        }
                    }
                }
            }

            // 2c. Cluster / rail-break shot when pieces sit in front of baseline.
            if d_local.y > -BASELINE_OFFSET + 0.012 {
                let aim_offset = if d_local.x >= 0.0 {
                    -R_DISC * 0.55
                } else {
                    R_DISC * 0.55
                };
                let contact = seat.local_to_world(vec2(
                    d_local.x + aim_offset,
                    (d_local.y - R_DISC).max(-BASELINE_OFFSET + 0.012),
                ));
                let delta = contact - molo_pos;
                let l_dir = seat.world_to_local(delta);
                if l_dir.y > 0.02 {
                    let ang = l_dir.x.atan2(l_dir.y).to_degrees();
                    if ang.abs() <= MAX_AIM_ANGLE_DEG
                        && !opponent_blocks_path(state, shooter_side, molo_pos, contact)
                    {
                        let angle_bonus = (ang.abs() / 35.0).min(1.0) * 14.0;
                        let rail_bonus = if d_local.y > HALF_PLAY - 0.04 {
                            12.0
                        } else {
                            4.0
                        };
                        let safe_pow =
                            (0.82 * params.hop_normal_speed / params.v_max).clamp(0.62, 0.86);
                        let cand = ScoredCandidate {
                            is_bank: false,
                            score: 22.0 + angle_bonus + rail_bonus + rng.range_f32(-3.0, 3.0),
                            plan: AiPlan {
                                norm_x,
                                angle_deg: ang,
                                power01: safe_pow,
                            },
                        };
                        update_best(&mut cluster_best, cand);
                    }
                }
            }
        }
    }

    // Pick best overall analytical candidate first.
    let best_bank = if best_direct.is_none_or(|d| d.score < 70.0) {
        pick_best_verified_bank(state, shooter_side, &mut bank_candidates, 6)
    } else {
        None
    };
    let mut best_candidate: Option<ScoredCandidate> = None;
    if let Some(c) = best_direct {
        update_best(&mut best_candidate, c);
    }
    if let Some(c) = best_bank {
        update_best(&mut best_candidate, c);
    }
    if let Some(c) = cluster_best {
        update_best(&mut best_candidate, c);
    }

    // If no clean analytical shot succeeded (or only a weak bank failed verification),
    // run a targeted physics-verified recovery sweep toward own-side / remaining own pieces
    // so the AI NEVER falls back to repeating an un-aimed centre shot.
    let (mut best_plan, is_bank_shot) = match best_candidate {
        Some(c) => (c.plan, c.is_bank),
        None => (find_simulated_recovery_shot(state, shooter_side, rng), true),
    };

    // Apply execution inaccuracy based on AI difficulty (bank shots travel ~2x farther,
    // so scale angular jitter to preserve comparable spatial accuracy at the target).
    let (raw_ang_err, raw_pow_err) = diff.shot_jitter();
    let (ang_err, pow_err) = if is_bank_shot {
        (raw_ang_err * 0.48, raw_pow_err * 0.60)
    } else {
        (raw_ang_err, raw_pow_err)
    };
    best_plan.angle_deg = (best_plan.angle_deg + rng.range_f32(-ang_err, ang_err))
        .clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
    best_plan.power01 =
        (best_plan.power01 * (1.0 + rng.range_f32(-pow_err, pow_err))).clamp(0.18, 0.98);
    best_plan
}

fn update_best(slot: &mut Option<ScoredCandidate>, cand: ScoredCandidate) {
    if slot.is_none_or(|cur| cand.score > cur.score) {
        *slot = Some(cand);
    }
}

/// Returns up to two local-space bank aim targets for `d_local`:
/// 1) near-pocket ghost-ball cut (when behind mid-back zone and inside rails)
/// 2) direct disc centre (always available fallback so a blocked cut never drops the piece).
fn bank_targets_for_disc(d_local: Vec2, diff: AiDifficulty) -> Vec<(Vec2, f32)> {
    let mut out = Vec::with_capacity(2);
    let limit = HALF_PLAY - R_MOLO - 0.002;
    let prefers_cut = matches!(diff, AiDifficulty::Hard | AiDifficulty::Expert);
    if d_local.y < -0.10 {
        let near_pocket = vec2(if d_local.x >= 0.0 { 0.40 } else { -0.40 }, -0.40);
        let to_near = (near_pocket - d_local).normalize_or_zero();
        if to_near.length_squared() > 0.5 {
            let cut_frac = if prefers_cut { 0.48 } else { 0.25 };
            let ghost = d_local - to_near * (R_MOLO + R_DISC) * cut_frac;
            if ghost.x.abs() <= limit && ghost.y.abs() <= limit {
                out.push((ghost, if prefers_cut { 4.0 } else { 0.0 }));
            }
        }
    }
    out.push((d_local, if prefers_cut { 0.0 } else { 3.0 }));
    out
}

fn eval_direct_pocket(
    state: &MatchState,
    seat: Seat,
    molo_pos: Vec2,
    disc_pos: Vec2,
    disc_id: usize,
    pocket_aim: Vec2,
) -> Option<(f32, f32, f32)> {
    let to_pocket = pocket_aim - disc_pos;
    let dist_dp = to_pocket.length();
    if dist_dp < 1e-4 {
        return None;
    }
    let dir_dp = to_pocket / dist_dp;
    let ghost = disc_pos - dir_dp * (R_MOLO + R_DISC);

    // Ghost ball must be inside playfield rails.
    if ghost.x.abs() > HALF_PLAY - R_MOLO || ghost.y.abs() > HALF_PLAY - R_MOLO {
        return None;
    }

    let molo_to_ghost = ghost - molo_pos;
    let dist_mg = molo_to_ghost.length();
    if dist_mg < 0.01 {
        return None;
    }
    let dir_mg = molo_to_ghost / dist_mg;
    let local_dir = seat.world_to_local(dir_mg);
    if local_dir.y <= 0.08 {
        return None;
    }
    let angle_deg = local_dir.x.atan2(local_dir.y).to_degrees();
    if angle_deg.abs() > MAX_AIM_ANGLE_DEG {
        return None;
    }

    let cos_cut = dir_mg.dot(dir_dp);
    if cos_cut < 0.32 {
        return None;
    }

    if !path_is_clear(
        state,
        molo_pos,
        ghost,
        R_MOLO + R_DISC - 0.001,
        Some(disc_id),
    ) {
        return None;
    }
    if !path_is_clear(
        state,
        disc_pos,
        pocket_aim,
        2.0 * R_DISC - 0.001,
        Some(disc_id),
    ) {
        return None;
    }

    let params = state.config.physics_preset.params();
    let total_dist = dist_mg + dist_dp * 1.35;
    let needed_v = ((2.0 * params.mu_g * total_dist + 0.55) / cos_cut.sqrt()).sqrt();
    let max_safe_v = (params.hop_normal_speed * 0.94).min(params.v_max * 0.88);
    let power01 = (needed_v / params.v_max).clamp(0.32, (max_safe_v / params.v_max).min(0.88));

    let score = 65.0 + cos_cut * 38.0 - dist_dp * 22.0 - dist_mg * 10.0;
    Some((angle_deg, power01, score))
}

/// Computes initial molo power `0..=0.98` needed for a multi-leg bank path with exact
/// normal-only `e_rail` restitution at each bounce and a hop-speed check at the first rail.
fn bank_power_for_legs(
    legs: &[f32],
    cos_normals: &[f32],
    arrival_speed: f32,
    params: PhysicsParams,
) -> Option<f32> {
    let mut v_sq = arrival_speed * arrival_speed;
    for i in (0..legs.len()).rev() {
        v_sq += 2.0 * params.mu_g * legs[i];
        if i > 0 {
            let c = cos_normals[i - 1].clamp(0.05, 1.0);
            let s_sq = 1.0 - c * c;
            let retain = s_sq + params.e_rail * params.e_rail * c * c;
            v_sq /= retain.max(0.08);
        }
    }
    let v0 = v_sq.sqrt();
    let first_cos = cos_normals[0].clamp(0.05, 1.0);
    let max_v_at_rail = 0.94 * params.hop_normal_speed / first_cos;
    let v0_hop_safe = (max_v_at_rail * max_v_at_rail + 2.0 * params.mu_g * legs[0]).sqrt();
    let v_cap = v0_hop_safe.min(params.v_max * 0.98);
    // Reject only if even full safe power cannot reach the target at all.
    let v_reach_sq = {
        let mut r_sq = 0.15_f32 * 0.15;
        for i in (0..legs.len()).rev() {
            r_sq += 2.0 * params.mu_g * legs[i];
            if i > 0 {
                let c = cos_normals[i - 1].clamp(0.05, 1.0);
                let retain = (1.0 - c * c) + params.e_rail * params.e_rail * c * c;
                r_sq /= retain.max(0.08);
            }
        }
        r_sq
    };
    if v_cap * v_cap < v_reach_sq {
        return None;
    }
    Some((v0.min(v_cap) / params.v_max).clamp(0.55, 0.98))
}

#[allow(clippy::too_many_arguments)]
fn eval_far_rail_bank(
    state: &MatchState,
    seat: Seat,
    shooter_side: u8,
    molo_lx: f32,
    molo_pos: Vec2,
    target_local: Vec2,
    disc_id: usize,
    params: PhysicsParams,
) -> Option<(f32, f32, f32)> {
    let rail_y = HALF_PLAY - R_MOLO;
    let safe_span = pocket_cutout_start() - 0.010;
    let d1 = rail_y - (-BASELINE_OFFSET);
    let d2 = rail_y - target_local.y;
    if d2 <= 0.05 {
        return None;
    }

    let e = params.e_rail;
    let rail_x = (molo_lx * d2 + target_local.x * e * d1) / (d2 + e * d1);
    if rail_x.abs() > safe_span {
        return None;
    }

    let bounce_world = seat.local_to_world(vec2(rail_x, rail_y));
    let target_world = seat.local_to_world(target_local);

    let pen1 = bank_leg_penalty(state, shooter_side, molo_pos, bounce_world, disc_id)?;
    let pen2 = bank_leg_penalty(state, shooter_side, bounce_world, target_world, disc_id)?;

    let local_aim = vec2(rail_x - molo_lx, d1);
    let angle_deg = local_aim.x.atan2(local_aim.y).to_degrees();
    if angle_deg.abs() > 72.0 {
        return None;
    }

    let leg1 = (bounce_world - molo_pos).length();
    let leg2 = (target_world - bounce_world).length();
    let cos_n = (d1 / leg1.max(1e-4)).clamp(0.1, 1.0);
    let power01 = bank_power_for_legs(&[leg1, leg2], &[cos_n], 1.05, params)?;

    let score = 48.0 - (leg1 + leg2) * 8.0 - pen1 - pen2;
    Some((angle_deg, power01, score))
}

/// 2-cushion bank: baseline -> side rail (`x = rail_sign * limit`) -> far rail (`y = +limit`) -> target.
#[allow(clippy::too_many_arguments)]
fn eval_side_far_bank(
    state: &MatchState,
    seat: Seat,
    shooter_side: u8,
    molo_lx: f32,
    molo_pos: Vec2,
    target_local: Vec2,
    disc_id: usize,
    rail_sign: f32,
    params: PhysicsParams,
) -> Option<(f32, f32, f32)> {
    let limit = HALF_PLAY - R_MOLO;
    let safe_span = pocket_cutout_start() - 0.012;
    let sx = rail_sign * limit;
    let y0 = -BASELINE_OFFSET;
    let fy = limit;
    let e = params.e_rail;

    let d1_x = (sx - molo_lx).abs();
    let d_st = (sx - target_local.x).abs();
    let denom = e * (fy - y0) + (fy - target_local.y);
    if denom <= 0.1 || d1_x < 0.04 || d_st < 0.04 {
        return None;
    }
    let k = (e * d1_x + d_st) / denom;
    if k <= 0.05 {
        return None;
    }

    let y1 = y0 + d1_x / k;
    let d3_x = k * (fy - target_local.y);
    let x2 = target_local.x + rail_sign * d3_x;

    if y1.abs() > safe_span || y1 <= y0 + 0.04 || y1 >= fy - 0.04 {
        return None;
    }
    if x2.abs() > safe_span || rail_sign * (sx - x2) <= 0.03 {
        return None;
    }

    let local_aim = vec2(sx - molo_lx, y1 - y0);
    let angle_deg = local_aim.x.atan2(local_aim.y).to_degrees();
    if angle_deg.abs() > MAX_AIM_ANGLE_DEG - 2.0 {
        return None;
    }

    let b1 = seat.local_to_world(vec2(sx, y1));
    let b2 = seat.local_to_world(vec2(x2, fy));
    let tgt = seat.local_to_world(target_local);

    let pen1 = bank_leg_penalty(state, shooter_side, molo_pos, b1, disc_id)?;
    let pen2 = bank_leg_penalty(state, shooter_side, b1, b2, disc_id)?;
    let pen3 = bank_leg_penalty(state, shooter_side, b2, tgt, disc_id)?;

    let leg1 = (b1 - molo_pos).length();
    let leg2 = (b2 - b1).length();
    let leg3 = (tgt - b2).length();
    let cos_side = (d1_x / leg1.max(1e-4)).clamp(0.1, 1.0);
    let cos_far = ((fy - y1) / leg2.max(1e-4)).clamp(0.1, 1.0);
    let power01 = bank_power_for_legs(&[leg1, leg2, leg3], &[cos_side, cos_far], 0.90, params)?;

    let score = 40.0 - (leg1 + leg2 + leg3) * 7.5 - pen1 - pen2 - pen3;
    Some((angle_deg, power01, score))
}

/// 2-cushion bank: baseline -> far rail (`y = +limit`) -> side rail (`x = rail_sign * limit`) -> target.
#[allow(clippy::too_many_arguments)]
fn eval_far_side_bank(
    state: &MatchState,
    seat: Seat,
    shooter_side: u8,
    molo_lx: f32,
    molo_pos: Vec2,
    target_local: Vec2,
    disc_id: usize,
    rail_sign: f32,
    params: PhysicsParams,
) -> Option<(f32, f32, f32)> {
    let limit = HALF_PLAY - R_MOLO;
    let safe_span = pocket_cutout_start() - 0.012;
    let sx = rail_sign * limit;
    let y0 = -BASELINE_OFFSET;
    let fy = limit;
    let e = params.e_rail;

    let d_s0 = (sx - molo_lx).abs();
    let d3_x = (sx - target_local.x).abs();
    let denom = e * (fy - y0) + (fy - target_local.y);
    if denom <= 0.1 || d_s0 < 0.04 || d3_x < 0.02 {
        return None;
    }
    let k = (e * d_s0 + d3_x) / denom;
    if k <= 0.05 {
        return None;
    }

    let x1 = molo_lx + rail_sign * k * (fy - y0);
    let y2 = target_local.y + d3_x / k;

    if x1.abs() > safe_span || rail_sign * (sx - x1) <= 0.03 {
        return None;
    }
    if y2.abs() > safe_span || y2 >= fy - 0.04 || y2 <= target_local.y + 0.02 {
        return None;
    }

    let local_aim = vec2(x1 - molo_lx, fy - y0);
    let angle_deg = local_aim.x.atan2(local_aim.y).to_degrees();
    if angle_deg.abs() > MAX_AIM_ANGLE_DEG - 2.0 {
        return None;
    }

    let b1 = seat.local_to_world(vec2(x1, fy));
    let b2 = seat.local_to_world(vec2(sx, y2));
    let tgt = seat.local_to_world(target_local);

    let pen1 = bank_leg_penalty(state, shooter_side, molo_pos, b1, disc_id)?;
    let pen2 = bank_leg_penalty(state, shooter_side, b1, b2, disc_id)?;
    let pen3 = bank_leg_penalty(state, shooter_side, b2, tgt, disc_id)?;

    let leg1 = (b1 - molo_pos).length();
    let leg2 = (b2 - b1).length();
    let leg3 = (tgt - b2).length();
    let cos_far = ((fy - y0) / leg1.max(1e-4)).clamp(0.1, 1.0);
    let cos_side = ((sx - x1).abs() / leg2.max(1e-4)).clamp(0.1, 1.0);
    let power01 = bank_power_for_legs(&[leg1, leg2, leg3], &[cos_far, cos_side], 0.90, params)?;

    let score = 40.0 - (leg1 + leg2 + leg3) * 7.5 - pen1 - pen2 - pen3;
    Some((angle_deg, power01, score))
}

/// 1-cushion side-rail bank for own-side pieces in front of the baseline.
#[allow(clippy::too_many_arguments)]
fn eval_side_rail_bank(
    state: &MatchState,
    seat: Seat,
    shooter_side: u8,
    molo_lx: f32,
    molo_pos: Vec2,
    target_local: Vec2,
    disc_id: usize,
    rail_sign: f32,
    params: PhysicsParams,
) -> Option<(f32, f32, f32)> {
    let limit = HALF_PLAY - R_MOLO;
    let safe_span = pocket_cutout_start() - 0.012;
    let sx = rail_sign * limit;
    let y0 = -BASELINE_OFFSET;
    let dy = target_local.y - y0;
    if dy <= 0.03 {
        return None;
    }
    let e = params.e_rail;
    let d1_x = (sx - molo_lx).abs();
    let d2_x = (sx - target_local.x).abs();
    let k = (e * d1_x + d2_x) / (e * dy);
    if k <= 0.05 {
        return None;
    }
    let y1 = y0 + d1_x / k;
    if y1.abs() > safe_span || y1 <= y0 + 0.02 || y1 >= target_local.y - 0.01 {
        return None;
    }
    let local_aim = vec2(sx - molo_lx, y1 - y0);
    let angle_deg = local_aim.x.atan2(local_aim.y).to_degrees();
    if angle_deg.abs() > MAX_AIM_ANGLE_DEG - 2.0 {
        return None;
    }

    let b1 = seat.local_to_world(vec2(sx, y1));
    let tgt = seat.local_to_world(target_local);
    let pen1 = bank_leg_penalty(state, shooter_side, molo_pos, b1, disc_id)?;
    let pen2 = bank_leg_penalty(state, shooter_side, b1, tgt, disc_id)?;

    let leg1 = (b1 - molo_pos).length();
    let leg2 = (tgt - b1).length();
    let cos_side = (d1_x / leg1.max(1e-4)).clamp(0.1, 1.0);
    let power01 = bank_power_for_legs(&[leg1, leg2], &[cos_side], 1.0, params)?;

    let score = 44.0 - (leg1 + leg2) * 8.0 - pen1 - pen2;
    Some((angle_deg, power01, score))
}

/// Returns `None` if an opponent piece blocks the bank leg, `Some(0.0)` if completely clear,
/// or `Some(8.0)` if another own piece sits in the corridor (legal hit, lower priority).
fn bank_leg_penalty(
    state: &MatchState,
    shooter_side: u8,
    a: Vec2,
    b: Vec2,
    target_disc: usize,
) -> Option<f32> {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-8 {
        return Some(0.0);
    }
    let opp_clear = R_MOLO + R_DISC + 0.008;
    let opp_clear_sq = opp_clear * opp_clear;
    let own_clear = R_MOLO + R_DISC - 0.002;
    let own_clear_sq = own_clear * own_clear;
    let mut own_in_way = false;
    for d in &state.world.discs {
        if d.state != BodyState::OnBoard || d.id == target_disc {
            continue;
        }
        let t = ((d.pos - a).dot(ab) / len_sq).clamp(0.0, 1.0);
        let closest = a + ab * t;
        let dist_sq = d.pos.distance_squared(closest);
        if d.side != shooter_side {
            if dist_sq < opp_clear_sq {
                return None;
            }
        } else if dist_sq < own_clear_sq {
            own_in_way = true;
        }
    }
    Some(if own_in_way { 8.0 } else { 0.0 })
}

/// Forward-simulates a candidate plan in a cloned `World` and scores its real physics outcome.
fn simulate_plan_score(state: &MatchState, shooter_side: u8, plan: AiPlan) -> (f32, bool) {
    let seat = state.active_seat;
    let params = state.config.physics_preset.params();
    let mut world = state.world.clone();
    let lx = state.find_valid_baseline_x(seat, plan.norm_x * BASELINE_HALF_SPAN);
    world.molo.pos = seat.local_to_world(vec2(lx, -BASELINE_OFFSET));
    let dir = state.aim_direction_for(plan.angle_deg);
    let speed = plan.power01.clamp(0.18, 0.98) * params.v_max;
    world.begin_shot(dir * speed);

    while !world.is_settled() {
        world.step_dt(DT);
    }

    let own_pocketed = world
        .report
        .pocketed_discs
        .iter()
        .filter(|(_, side, _)| *side == shooter_side)
        .count();
    let opp_pocketed = world
        .report
        .pocketed_discs
        .iter()
        .filter(|(_, side, _)| *side != shooter_side)
        .count();

    let mut own_hit = false;
    let mut own_pimea_hit = false;
    let mut own_freed_from_pimea = false;
    let mut opp_hit = false;

    for orig in &state.world.discs {
        if orig.state != BodyState::OnBoard {
            continue;
        }
        if world.report.disc_was_moved_or_hit(orig.id, &world.discs) {
            if orig.side == shooter_side {
                own_hit = true;
                if is_in_pimea(orig.pos, seat) {
                    own_pimea_hit = true;
                    if let Some(curr) = world.discs.iter().find(|d| d.id == orig.id) {
                        if curr.state != BodyState::OnBoard || !is_in_pimea(curr.pos, seat) {
                            own_freed_from_pimea = true;
                        }
                    }
                }
            } else {
                opp_hit = true;
            }
        }
    }

    let mut score = 0.0_f32;
    score += own_pocketed as f32 * 130.0;
    if own_hit {
        score += 56.0;
    }
    if own_pimea_hit {
        score += 10.0;
    }
    if own_freed_from_pimea {
        score += 16.0;
    }
    if world.report.molo_pocketed || world.report.molo_left_board {
        score -= 140.0;
    }
    if opp_pocketed > 0 {
        score -= 55.0 * opp_pocketed as f32;
    }
    if !own_hit && opp_hit {
        score -= 60.0;
    }
    if !own_hit && own_pocketed == 0 {
        score -= 45.0;
    }
    (score, own_hit || own_pocketed > 0)
}

/// Verifies top analytical bank candidates with real physics simulation so the chosen bank
/// actually contacts an own piece and avoids scratches/fouls.
fn pick_best_verified_bank(
    state: &MatchState,
    shooter_side: u8,
    candidates: &mut [ScoredCandidate],
    max_sims: usize,
) -> Option<ScoredCandidate> {
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));

    // Deduplicate near-identical (norm_x, angle_deg) plans before simulating.
    let mut shortlist: Vec<ScoredCandidate> = Vec::with_capacity(max_sims);
    for &c in candidates.iter() {
        let dup = shortlist.iter().any(|s| {
            (s.plan.norm_x - c.plan.norm_x).abs() < 0.14
                && (s.plan.angle_deg - c.plan.angle_deg).abs() < 3.5
        });
        if !dup {
            shortlist.push(c);
            if shortlist.len() >= max_sims {
                break;
            }
        }
    }

    let mut best: Option<ScoredCandidate> = None;
    for c in shortlist {
        let (sim_score, hit_own) = simulate_plan_score(state, shooter_side, c.plan);
        if !hit_own {
            continue;
        }
        let combined = sim_score + c.score * 0.15;
        let verified = ScoredCandidate {
            is_bank: true,
            score: combined,
            plan: c.plan,
        };
        update_best(&mut best, verified);
    }
    best
}

/// Targeted physics-verified bank recovery sweep when clean geometric corridors are blocked.
/// Guarantees every AI level can still reach and hit own-side pieces without stalling.
fn find_simulated_recovery_shot(state: &MatchState, shooter_side: u8, rng: &mut Rng) -> AiPlan {
    let seat = state.active_seat;
    let params = state.config.physics_preset.params();
    let e = params.e_rail;
    let limit = HALF_PLAY - R_MOLO;
    let safe_span = pocket_cutout_start() - 0.010;

    // Prioritize own-side pieces (lowest local.y first).
    let mut own_discs: Vec<Vec2> = state
        .world
        .discs
        .iter()
        .filter(|d| d.state == BodyState::OnBoard && d.side == shooter_side)
        .map(|d| seat.world_to_local(d.pos))
        .collect();
    own_discs.sort_by(|a, b| a.y.total_cmp(&b.y));

    if own_discs.is_empty() {
        return AiPlan {
            norm_x: 0.0,
            angle_deg: 0.0,
            power01: 0.72,
        };
    }

    let lanes = [-0.92_f32, -0.52, 0.0, 0.52, 0.92];
    let mut probes: Vec<AiPlan> = Vec::with_capacity(24);

    for &t_local in own_discs.iter().take(2) {
        let d1 = limit - (-BASELINE_OFFSET);
        let d2 = (limit - t_local.y).max(0.08);
        for &nx in &lanes {
            let lx = state.find_valid_baseline_x(seat, nx * BASELINE_HALF_SPAN);
            let norm_x = (lx / BASELINE_HALF_SPAN).clamp(-1.0, 1.0);

            // 1) Far-rail bank probe (even if geometric path had blockers — caroms/clearances).
            let rail_x =
                ((lx * d2 + t_local.x * e * d1) / (d2 + e * d1)).clamp(-safe_span, safe_span);
            let ang = (rail_x - lx)
                .atan2(d1)
                .to_degrees()
                .clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
            probes.push(AiPlan {
                norm_x,
                angle_deg: ang,
                power01: 0.94,
            });

            // 2) 2-cushion side+far probe toward opposite rail to route around centre blockers.
            let rail_sign = if t_local.x >= 0.0 { -1.0_f32 } else { 1.0_f32 };
            let sx = rail_sign * limit;
            let d1_x = (sx - lx).abs();
            let d_st = (sx - t_local.x).abs();
            let denom = e * d1 + d2;
            if denom > 0.1 && d1_x > 0.04 {
                let k = (e * d1_x + d_st) / denom;
                let y1 = -BASELINE_OFFSET + d1_x / k.max(0.08);
                if y1.abs() <= safe_span && y1 > -BASELINE_OFFSET + 0.04 {
                    let ang2 = (sx - lx)
                        .atan2(y1 - (-BASELINE_OFFSET))
                        .to_degrees()
                        .clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
                    probes.push(AiPlan {
                        norm_x,
                        angle_deg: ang2,
                        power01: 0.96,
                    });
                }
            }

            // 3) If piece is in front of baseline, also try direct knock.
            if t_local.y > -BASELINE_OFFSET + 0.015 {
                let ang_dir = (t_local.x - lx)
                    .atan2(t_local.y - (-BASELINE_OFFSET))
                    .to_degrees()
                    .clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
                probes.push(AiPlan {
                    norm_x,
                    angle_deg: ang_dir,
                    power01: 0.86,
                });
            }
        }
    }

    let mut best_plan: Option<(f32, AiPlan)> = None;
    for plan in probes.into_iter().take(14) {
        let (sc, hit_own) = simulate_plan_score(state, shooter_side, plan);
        let adj = sc + if hit_own { 25.0 } else { 0.0 } + rng.range_f32(-1.5, 1.5);
        if best_plan.is_none_or(|(cur, _)| adj > cur) {
            best_plan = Some((adj, plan));
        }
    }

    if let Some((_, plan)) = best_plan {
        return plan;
    }

    // Ultimate fallback: deliberate full-power far-rail bank toward closest own piece,
    // varying baseline lane by shot_count so it never repeats a static centre shot.
    let target = own_discs[0];
    let lane_idx = (state.shot_count as usize) % lanes.len();
    let lx = state.find_valid_baseline_x(seat, lanes[lane_idx] * BASELINE_HALF_SPAN);
    let d1 = limit - (-BASELINE_OFFSET);
    let d2 = (limit - target.y).max(0.08);
    let rail_x = ((lx * d2 + target.x * e * d1) / (d2 + e * d1)).clamp(-safe_span, safe_span);
    let ang = (rail_x - lx)
        .atan2(d1)
        .to_degrees()
        .clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
    AiPlan {
        norm_x: (lx / BASELINE_HALF_SPAN).clamp(-1.0, 1.0),
        angle_deg: ang,
        power01: 0.94,
    }
}

fn path_is_clear(
    state: &MatchState,
    a: Vec2,
    b: Vec2,
    clearance: f32,
    ignore_disc: Option<usize>,
) -> bool {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-8 {
        return true;
    }
    let clear_sq = clearance * clearance;
    for d in &state.world.discs {
        if d.state != BodyState::OnBoard || Some(d.id) == ignore_disc {
            continue;
        }
        let t = ((d.pos - a).dot(ab) / len_sq).clamp(0.0, 1.0);
        let closest = a + ab * t;
        if d.pos.distance_squared(closest) < clear_sq {
            return false;
        }
    }
    true
}

fn opponent_blocks_path(state: &MatchState, shooter_side: u8, a: Vec2, b: Vec2) -> bool {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-8 {
        return false;
    }
    let clear = R_MOLO + R_DISC + 0.002;
    let clear_sq = clear * clear;
    for d in &state.world.discs {
        if d.state != BodyState::OnBoard || d.side == shooter_side {
            continue;
        }
        let t = ((d.pos - a).dot(ab) / len_sq).clamp(0.0, 0.98);
        let closest = a + ab * t;
        if d.pos.distance_squared(closest) < clear_sq {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{Disc, PhysicsPreset};
    use crate::rules::{MatchConfig, MatchPhase};

    #[test]
    fn five_difficulty_tiers_round_trip_and_progress() {
        let labels = ["Easy", "Casual", "Normal", "Hard", "Expert"];
        for (i, d) in AiDifficulty::ALL.into_iter().enumerate() {
            assert_eq!(d.index(), i as i32);
            assert_eq!(AiDifficulty::from_index(i as i32), d);
            assert_eq!(d.label(), labels[i]);
            assert_eq!(AiDifficulty::from_label(labels[i]), d);
        }
        assert_eq!(AiDifficulty::from_index(9), AiDifficulty::Normal);
        assert_eq!(AiDifficulty::from_label("bogus"), AiDifficulty::Normal);
        assert_eq!(MatchConfig::default().ai_difficulty, AiDifficulty::Normal);
        for w in AiDifficulty::ALL.windows(2) {
            let (a, b) = (w[0], w[1]);
            assert!(b.shot_jitter().0 < a.shot_jitter().0 && b.shot_jitter().1 < a.shot_jitter().1);
            assert!(
                b.teikkaus_jitter().0 < a.teikkaus_jitter().0
                    && b.teikkaus_jitter().1 < a.teikkaus_jitter().1
            );
            assert!(b.bank_noise() < a.bank_noise());
            assert!(b.candidates() > a.candidates());
        }
        // Historical tuning preserved: Easy, Casual (old Normal), Expert (old Hard).
        assert_eq!(AiDifficulty::Easy.shot_jitter(), (4.2, 0.13));
        assert_eq!(AiDifficulty::Easy.teikkaus_jitter(), (3.0, 0.14));
        assert_eq!(
            (
                AiDifficulty::Easy.candidates(),
                AiDifficulty::Easy.bank_noise()
            ),
            (5, 14.0)
        );
        assert_eq!(AiDifficulty::Casual.shot_jitter(), (1.5, 0.055));
        assert_eq!(AiDifficulty::Casual.teikkaus_jitter(), (1.4, 0.065));
        assert_eq!(
            (
                AiDifficulty::Casual.candidates(),
                AiDifficulty::Casual.bank_noise()
            ),
            (9, 5.0)
        );
        assert_eq!(AiDifficulty::Expert.shot_jitter(), (0.42, 0.018));
        assert_eq!(AiDifficulty::Expert.teikkaus_jitter(), (0.5, 0.02));
        assert_eq!(
            (
                AiDifficulty::Expert.candidates(),
                AiDifficulty::Expert.bank_noise()
            ),
            (15, 1.2)
        );
    }

    #[test]
    fn ai_executes_valid_teikkaus_bank_shot() {
        let cfg = MatchConfig {
            ai_difficulty: AiDifficulty::Expert,
            ..MatchConfig::default()
        };
        let mut m = MatchState::new(cfg);
        let mut rng = Rng::new(42);

        let plan = choose_shot(&m, &mut rng);
        m.place_molo_norm(plan.norm_x);
        m.execute_shot_polar(plan.angle_deg, plan.power01).unwrap();
        m.settle_immediately();

        assert_eq!(m.teikkaus_results.len(), 1);
        let dist = m.teikkaus_results[0]
            .dist_to_baseline
            .expect("Expert AI teikkaus shot must be valid");
        assert!(
            dist < 0.12,
            "Expert AI teikkaus stopped {dist} m from baseline"
        );
        assert_eq!(m.phase, MatchPhase::Teikkaus);
    }

    fn setup_board(
        seat: Seat,
        diff: AiDifficulty,
        preset: PhysicsPreset,
        pieces: &[(bool, Vec2)],
    ) -> MatchState {
        let cfg = MatchConfig {
            ai_difficulty: diff,
            physics_preset: preset,
            ..MatchConfig::default()
        };
        let mut m = MatchState::new(cfg);
        m.skip_teikkaus();
        m.active_seat = seat;
        let own = m.active_side();
        let opp = 1 - own;
        m.world.discs.clear();
        for (idx, &(is_own, lpos)) in pieces.iter().enumerate() {
            let side = if is_own { own } else { opp };
            m.world.discs.push(Disc {
                id: idx,
                side,
                color_id: side,
                pos: seat.local_to_world(lpos),
                vel: Vec2::ZERO,
                state: BodyState::OnBoard,
            });
        }
        m
    }

    #[test]
    fn all_ai_levels_hit_own_side_pieces_across_all_seats() {
        let scenarios: [(&str, Vec<(bool, Vec2)>); 6] = [
            ("center_back", vec![(true, vec2(0.0, -0.38))]),
            ("left_rail_back", vec![(true, vec2(-0.37, -0.36))]),
            ("right_rail_back", vec![(true, vec2(0.38, -0.37))]),
            ("baseline_deadzone", vec![(true, vec2(0.35, -0.30))]),
            (
                "blocked_center_back",
                vec![(true, vec2(0.0, -0.38)), (false, vec2(0.0, 0.05))],
            ),
            (
                "cluttered_far_rail_back",
                vec![
                    (true, vec2(0.25, -0.39)),
                    (false, vec2(0.0, 0.25)),
                    (false, vec2(0.15, 0.30)),
                    (false, vec2(-0.15, 0.30)),
                    (false, vec2(0.28, 0.15)),
                    (false, vec2(-0.25, 0.10)),
                ],
            ),
        ];

        for (name, pieces) in &scenarios {
            for &diff in &AiDifficulty::ALL {
                for &seat in &Seat::ALL {
                    // Easy has ±4.2° aim jitter so allow up to 6 attempts; Normal..Expert must hit within 2.
                    let max_tries = match diff {
                        AiDifficulty::Easy => 6,
                        AiDifficulty::Casual => 3,
                        _ => 2,
                    };
                    let mut hit = false;
                    let mut rng = Rng::new(300 + seat as u64 * 17 + diff.index() as u64 * 31);
                    for _ in 0..max_tries {
                        let mut m = setup_board(seat, diff, PhysicsPreset::Realistic, pieces);
                        let plan = choose_shot(&m, &mut rng);
                        m.place_molo_norm(plan.norm_x);
                        m.execute_shot_polar(plan.angle_deg, plan.power01).unwrap();
                        m.settle_immediately();
                        if m.world.report.disc_was_moved_or_hit(0, &m.world.discs) {
                            hit = true;
                            break;
                        }
                    }
                    assert!(
                        hit,
                        "{diff:?} on {seat:?} failed to hit own-side piece in '{name}' within {max_tries} tries"
                    );
                }
            }
        }
    }

    #[test]
    fn easy_can_bank_mixed_board_when_front_piece_blocked() {
        let pieces = vec![
            (true, vec2(0.18, -0.37)),
            (true, vec2(0.0, 0.15)),
            (false, vec2(0.0, 0.05)),
            (false, vec2(-0.07, 0.08)),
            (false, vec2(0.07, 0.08)),
        ];
        let mut hit_back = false;
        let mut rng = Rng::new(901);
        for _ in 0..6 {
            let mut m = setup_board(
                Seat::North,
                AiDifficulty::Easy,
                PhysicsPreset::Realistic,
                &pieces,
            );
            let plan = choose_shot(&m, &mut rng);
            m.place_molo_norm(plan.norm_x);
            m.execute_shot_polar(plan.angle_deg, plan.power01).unwrap();
            m.settle_immediately();
            if m.world.report.disc_was_moved_or_hit(0, &m.world.discs)
                || m.world.report.disc_was_moved_or_hit(1, &m.world.discs)
            {
                hit_back = true;
                break;
            }
        }
        assert!(
            hit_back,
            "Easy AI must be able to bank at own-side piece on mixed board"
        );
    }

    #[test]
    fn ai_vs_ai_playtest_no_center_fallback_stall_and_tier_order() {
        let mut avg_shots: [f32; 5] = [0.0; 5];

        for (d_idx, &diff) in AiDifficulty::ALL.iter().enumerate() {
            let mut total_shots = 0u32;
            let mut games = 0u32;
            let mut max_dead_center_streak = 0u32;
            let mut pimea_hits = 0u32;

            for &preset in &[PhysicsPreset::Realistic, PhysicsPreset::Forgiving] {
                for seed in 1u64..=4 {
                    let cfg = MatchConfig {
                        seat_human: [false, false, false, false],
                        ai_difficulty: diff,
                        physics_preset: preset,
                        ..MatchConfig::default()
                    };
                    let mut m = MatchState::new(cfg);
                    m.skip_teikkaus();
                    let mut rng = Rng::new(seed * 997 + 13);
                    let mut dead_streak = 0u32;

                    for _ in 0..90 {
                        if m.phase == MatchPhase::GameOver {
                            break;
                        }
                        let seat = m.active_seat;
                        let side = m.active_side();
                        let had_pimea: Vec<usize> = m
                            .world
                            .discs
                            .iter()
                            .filter(|d| {
                                d.state == BodyState::OnBoard
                                    && d.side == side
                                    && is_in_pimea(d.pos, seat)
                            })
                            .map(|d| d.id)
                            .collect();

                        let plan = choose_shot(&m, &mut rng);
                        total_shots += 1;

                        m.place_molo_norm(plan.norm_x);
                        let _ = m.execute_shot_polar(plan.angle_deg, plan.power01);
                        m.settle_immediately();

                        let hit_any_own =
                            m.world.report.hit_disc_ids.iter().any(|id| {
                                m.world.discs.iter().any(|d| d.id == *id && d.side == side)
                            });
                        if had_pimea
                            .iter()
                            .any(|id| m.world.report.disc_was_moved_or_hit(*id, &m.world.discs))
                        {
                            pimea_hits += 1;
                        }

                        let is_dead_center = plan.norm_x.abs() < 0.01
                            && plan.angle_deg.abs() < 2.5
                            && (plan.power01 - 0.72).abs() < 0.05
                            && !hit_any_own;
                        if is_dead_center {
                            dead_streak += 1;
                            max_dead_center_streak = max_dead_center_streak.max(dead_streak);
                        } else {
                            dead_streak = 0;
                        }
                    }
                    games += 1;
                }
            }
            avg_shots[d_idx] = total_shots as f32 / games as f32;
            println!(
                "PLAYTEST {diff:?}: games={games} avg_shots={:.1} pimea_hits={pimea_hits} max_dead_center_streak={max_dead_center_streak}",
                avg_shots[d_idx]
            );
            assert!(
                max_dead_center_streak <= 1,
                "{diff:?} stalled in repeated dead centre shots (streak={max_dead_center_streak})"
            );
        }

        // Difficulty ordering: Expert & Hard clear faster than Easy.
        assert!(
            avg_shots[4] < avg_shots[0] && avg_shots[3] < avg_shots[0],
            "Expected Expert ({:.1}) and Hard ({:.1}) to clear faster than Easy ({:.1})",
            avg_shots[4],
            avg_shots[3],
            avg_shots[0]
        );
    }
}
