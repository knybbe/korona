//! AI shot planner supporting Easy, Normal, and Hard difficulties:
//! - Closed-form Teikkaus bank shots avoiding the centre rail rack.
//! - Direct ghost-ball pocket cut shots.
//! - Inelastic (`e_rail`-compensated) far-rail bank shots for back-zone (`pimeä`) pieces.
//! - Priority clearing of obligated 2-Player Mummo pieces.
//! - Angled opening/cluster break shots.

use crate::physics::{
    BodyState, BASELINE_HALF_SPAN, BASELINE_OFFSET, HALF_PLAY, POCKETS, R_DISC, R_MOLO,
};
use crate::rules::{AiDifficulty, GameMode, MatchPhase, MatchState, Rng, Seat};
use macroquad::math::{vec2, Vec2};

#[derive(Clone, Copy, Debug)]
pub struct AiPlan {
    pub norm_x: f32,
    pub angle_deg: f32,
    pub power01: f32,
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

    let (ang_jitter, pow_jitter) = match state.config.ai_difficulty {
        d => d.teikkaus_jitter(),
    };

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

    let num_samples: usize = match diff {
        d => d.candidates(),
    };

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
    let all_own_in_back = state
        .world
        .discs
        .iter()
        .filter(|d| d.state == BodyState::OnBoard && d.side == shooter_side)
        .all(|d| seat.world_to_local(d.pos).y < -BASELINE_OFFSET + 0.015);
    let allow_banks = diff != AiDifficulty::Easy || all_own_in_back;

    let mut best_score = f32::NEG_INFINITY;
    let mut best_plan = AiPlan {
        norm_x: 0.0,
        angle_deg: 0.0,
        power01: 0.72,
    };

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
                // Try pocketing the mummo directly or knocking it sharply out of opponent's pimeä.
                for p in POCKETS {
                    let p_aim = p * 0.965;
                    if let Some((ang, pow, q)) =
                        eval_direct_pocket(state, seat, molo_pos, d.pos, d.id, p_aim)
                    {
                        let sc = urgency + q + rng.range_f32(-2.0, 2.0);
                        if sc > best_score {
                            best_score = sc;
                            best_plan = AiPlan {
                                norm_x,
                                angle_deg: ang,
                                power01: pow,
                            };
                        }
                    }
                }
                // Direct hit to knock mummo sideways/out of pimeä.
                let delta = d.pos - molo_pos;
                let local = seat.world_to_local(delta);
                if local.y > 0.04 && path_is_clear(state, molo_pos, d.pos, R_MOLO + R_DISC, Some(d.id))
                {
                    let ang = local.x.atan2(local.y).to_degrees();
                    if ang.abs() <= 80.0 {
                        let sc = urgency + 15.0 + rng.range_f32(-2.0, 2.0);
                        if sc > best_score {
                            best_score = sc;
                            best_plan = AiPlan {
                                norm_x,
                                angle_deg: ang,
                                power01: 0.76,
                            };
                        }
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
                    let noise = match diff {
                        d => rng.range_f32(-d.bank_noise(), d.bank_noise()),
                    };
                    let sc = quality + noise;
                    if sc > best_score {
                        best_score = sc;
                        best_plan = AiPlan {
                            norm_x,
                            angle_deg: ang,
                            power01: pow,
                        };
                    }
                }
            }

            // 2b. Far-rail 1-cushion bank shot (essential when own pieces sit behind baseline!).
            if allow_banks && d_local.y < 0.05 {
                if let Some((ang, pow, quality)) =
                    eval_far_rail_bank(state, seat, lx, molo_pos, d.pos, d.id, params.e_rail)
                {
                    let sc = quality + rng.range_f32(-3.0, 3.0);
                    if sc > best_score {
                        best_score = sc;
                        best_plan = AiPlan {
                            norm_x,
                            angle_deg: ang,
                            power01: pow,
                        };
                    }
                }
            }

            // 2c. Cluster / rail-break shot when pieces sit tight on the rail or open play.
            if d_local.y > -BASELINE_OFFSET + 0.04 {
                let aim_offset = if d_local.x >= 0.0 {
                    -R_DISC * 0.55
                } else {
                    R_DISC * 0.55
                };
                let contact = seat.local_to_world(vec2(d_local.x + aim_offset, d_local.y - R_DISC));
                let delta = contact - molo_pos;
                let l_dir = seat.world_to_local(delta);
                if l_dir.y > 0.05 {
                    let ang = l_dir.x.atan2(l_dir.y).to_degrees();
                    if ang.abs() <= 78.0
                        && !opponent_blocks_path(state, shooter_side, molo_pos, contact)
                    {
                        let angle_bonus = (ang.abs() / 35.0).min(1.0) * 14.0;
                        let rail_bonus = if d_local.y > HALF_PLAY - 0.04 {
                            12.0
                        } else {
                            4.0
                        };
                        let sc = 22.0 + angle_bonus + rail_bonus + rng.range_f32(-3.0, 3.0);
                        if sc > best_score {
                            let safe_pow = (0.82 * params.hop_normal_speed / params.v_max)
                                .clamp(0.62, 0.84);
                            best_score = sc;
                            best_plan = AiPlan {
                                norm_x,
                                angle_deg: ang,
                                power01: safe_pow,
                            };
                        }
                    }
                }
            }
        }
    }

    // Apply execution inaccuracy based on AI difficulty.
    let (ang_err, pow_err) = match diff {
        d => d.shot_jitter(),
    };
    best_plan.angle_deg = (best_plan.angle_deg + rng.range_f32(-ang_err, ang_err)).clamp(
        -crate::rules::MAX_AIM_ANGLE_DEG,
        crate::rules::MAX_AIM_ANGLE_DEG,
    );
    best_plan.power01 =
        (best_plan.power01 * (1.0 + rng.range_f32(-pow_err, pow_err))).clamp(0.18, 0.90);
    best_plan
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
    if angle_deg.abs() > 80.0 {
        return None;
    }

    let cos_cut = dir_mg.dot(dir_dp);
    if cos_cut < 0.32 {
        return None;
    }

    if !path_is_clear(state, molo_pos, ghost, R_MOLO + R_DISC - 0.001, Some(disc_id)) {
        return None;
    }
    if !path_is_clear(state, disc_pos, pocket_aim, 2.0 * R_DISC - 0.001, Some(disc_id)) {
        return None;
    }

    // Check scratch risk: don't follow straight into pocket when cut is nearly straight & close.
    let params = state.config.physics_preset.params();
    let total_dist = dist_mg + dist_dp * 1.35;
    let needed_v = ((2.0 * params.mu_g * total_dist + 0.55) / cos_cut.sqrt()).sqrt();
    let max_safe_v = (params.hop_normal_speed * 0.94).min(params.v_max * 0.88);
    let power01 = (needed_v / params.v_max).clamp(0.32, (max_safe_v / params.v_max).min(0.88));

    let score = 65.0 + cos_cut * 38.0 - dist_dp * 22.0 - dist_mg * 10.0;
    Some((angle_deg, power01, score))
}

fn eval_far_rail_bank(
    state: &MatchState,
    seat: Seat,
    molo_lx: f32,
    molo_pos: Vec2,
    disc_pos: Vec2,
    disc_id: usize,
    e_rail: f32,
) -> Option<(f32, f32, f32)> {
    let disc_local = seat.world_to_local(disc_pos);
    // Aim toward the near pocket on the disc's side if behind baseline, else hit disc centre.
    let near_pocket_local = vec2(
        if disc_local.x >= 0.0 { 0.40 } else { -0.40 },
        -0.40,
    );
    let to_near = (near_pocket_local - disc_local).normalize_or_zero();
    let target_local = if disc_local.y < -0.15 && to_near.length_squared() > 0.5 {
        disc_local - to_near * (R_MOLO + R_DISC) * 0.85
    } else {
        disc_local
    };

    let rail_y = HALF_PLAY - R_MOLO;
    let d1 = rail_y - (-BASELINE_OFFSET);
    let d2 = rail_y - target_local.y;
    if d2 <= 0.05 {
        return None;
    }

    // Account for `e_rail` rebound angle flattening:
    let rail_x = (molo_lx * d2 + target_local.x * e_rail * d1) / (d2 + e_rail * d1);
    if rail_x.abs() > 0.35 {
        return None;
    }

    let bounce_world = seat.local_to_world(vec2(rail_x, rail_y));
    let target_world = seat.local_to_world(target_local);

    if !path_is_clear(state, molo_pos, bounce_world, R_MOLO + R_DISC, Some(disc_id)) {
        return None;
    }
    if !path_is_clear(
        state,
        bounce_world,
        target_world,
        R_MOLO + R_DISC - 0.002,
        Some(disc_id),
    ) {
        return None;
    }

    let local_aim = vec2(rail_x - molo_lx, d1);
    let angle_deg = local_aim.x.atan2(local_aim.y).to_degrees();
    if angle_deg.abs() > 65.0 {
        return None;
    }

    let params = state.config.physics_preset.params();
    let leg1 = (bounce_world - molo_pos).length();
    let leg2 = (target_world - bounce_world).length();
    // Speed before rail needed to arrive at `target_world` with ~1.1 m/s impact speed:
    let v_after_sq = 1.1 * 1.1 + 2.0 * params.mu_g * leg2;
    let v_before_sq = v_after_sq / (e_rail * e_rail);
    let v0 = (v_before_sq + 2.0 * params.mu_g * leg1).sqrt();
    let max_safe = params.hop_normal_speed * 0.90;
    let power01 = (v0.min(max_safe) / params.v_max).clamp(0.55, 0.88);

    let score = 46.0 - (leg1 + leg2) * 8.0;
    Some((angle_deg, power01, score))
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
            assert!(b.teikkaus_jitter().0 < a.teikkaus_jitter().0 && b.teikkaus_jitter().1 < a.teikkaus_jitter().1);
            assert!(b.bank_noise() < a.bank_noise());
            assert!(b.candidates() > a.candidates());
        }
        // Historical tuning preserved: Easy, Casual (old Normal), Expert (old Hard).
        assert_eq!(AiDifficulty::Easy.shot_jitter(), (4.2, 0.13));
        assert_eq!(AiDifficulty::Easy.teikkaus_jitter(), (3.0, 0.14));
        assert_eq!((AiDifficulty::Easy.candidates(), AiDifficulty::Easy.bank_noise()), (5, 14.0));
        assert_eq!(AiDifficulty::Casual.shot_jitter(), (1.5, 0.055));
        assert_eq!(AiDifficulty::Casual.teikkaus_jitter(), (1.4, 0.065));
        assert_eq!((AiDifficulty::Casual.candidates(), AiDifficulty::Casual.bank_noise()), (9, 5.0));
        assert_eq!(AiDifficulty::Expert.shot_jitter(), (0.42, 0.018));
        assert_eq!(AiDifficulty::Expert.teikkaus_jitter(), (0.5, 0.02));
        assert_eq!((AiDifficulty::Expert.candidates(), AiDifficulty::Expert.bank_noise()), (15, 1.2));
    }

    #[test]
    fn ai_executes_valid_teikkaus_bank_shot() {
        let mut cfg = MatchConfig::default();
        cfg.ai_difficulty = AiDifficulty::Expert;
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
        assert!(dist < 0.12, "Expert AI teikkaus stopped {dist} m from baseline");
        assert_eq!(m.phase, MatchPhase::Teikkaus);
    }
}

