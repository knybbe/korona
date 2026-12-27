//! Korona (v0.2.0) — Finnish wooden disc table game in Rust + macroquad 0.4.16.

mod ai;
mod audio;
mod online;
mod physics;
mod platform;
mod render;
mod rules;
mod ui;

use ai::AiPlan;
use audio::AudioSystem;
use macroquad::input::{
    is_key_down, is_key_pressed, mouse_position, mouse_wheel, simulate_mouse_with_touch, touches,
    utils::{register_input_subscriber, repeat_all_miniquad_input},
    KeyCode, MouseButton,
};
use macroquad::math::{vec2, Vec2};
use macroquad::miniquad;
use macroquad::time::{get_frame_time, get_time};
use macroquad::window::{next_frame, screen_height, screen_width, Conf};
use online::{AimThrottle, OnlineConfig};
use physics::{
    PhysicsPreset, BASELINE_HALF_SPAN, BASELINE_OFFSET, BOARD_OUTER, MOLO_HEIGHT, POCKETS,
};
use platform::{push_json_str, DebugCmd, OnlineCmd};
use render::{aim_guide_extent, cue_stick_world_endpoints, AimVisual, BoardCamera, BoardRenderer};
#[cfg(test)]
#[allow(unused_imports)]
use rules::power_from_pullback_px;
use rules::{
    clamp_aim_from_pull_local, power_from_span, push_cancel_state, room_along, AiDifficulty,
    GameMode, MatchConfig, MatchPhase, MatchState, PieceColor, PlayerLevel, PushCancel, Rng,
    AI_AIM_DURATION_S, FULL_PULL_SCREEN_FRAC, MAX_AIM_ANGLE_DEG, MIN_SHOT_POWER,
};
use std::collections::VecDeque;
use ui::{CoachStep, Overlay, UiAction, UiContext, UiSystem};

const PREFS_KEY: &str = "korona-prefs-v1";
const TIPS_DONE_KEY: &str = "korona-tips-done";

const HINT_TEIKKAUS_STEP1: &str = "Opening shot decides who starts: bank the molo off the far rail so it stops as close as possible to your own line, without touching pieces. Drag the molo along your line.";
const HINT_REAL_STEP1: &str = "Drag the molo along your line. Pieces start tight against the rail, so the opening break needs a firm shot.";
const HINT_STEP2: &str = "Grab the stick behind the molo";
const HINT_STEP3: &str = "Pull back to set power, release to shoot";
/// Screen hit radius for grabbing and sliding the molo (`>= 22 px` per spec, `< 44 px` stick zone).
const MOLO_HIT_RADIUS_PX: f32 = 28.0;
/// Screen hit tolerance around the rendered cue stick shaft segment.
const STICK_HIT_RADIUS_PX: f32 = 26.0;

fn window_conf() -> Conf {
    Conf {
        window_title: "Korona".to_owned(),
        window_width: 1100,
        window_height: 780,
        high_dpi: true,
        sample_count: 4,
        ..Default::default()
    }
}

#[derive(Clone, Debug)]
enum Gesture {
    Idle,
    ConsumedUi,
    RulesDrag {
        last_y: f32,
    },
    DragMolo {
        grab_offset_x: f32,
    },
    AimStick {
        power: f32,
        clamped: bool,
        over_cancel: bool,
        cancel_zone: bool,
    },
}

#[derive(Clone, Copy, Debug)]
enum PointerEv {
    Down(Vec2),
    Move(Vec2),
    Up(Vec2),
    SecondaryDown(Vec2),
    Cancel,
}

#[derive(Default)]
struct InputCollector {
    events: Vec<PointerEv>,
    active_touch_id: Option<u64>,
    mouse_is_down: bool,
}

impl InputCollector {
    fn to_logical(x: f32, y: f32) -> Vec2 {
        let dpi = miniquad::window::dpi_scale().max(1.0);
        vec2(x / dpi, y / dpi)
    }
}

impl miniquad::EventHandler for InputCollector {
    fn update(&mut self) {}
    fn draw(&mut self) {}

    fn mouse_button_down_event(&mut self, button: MouseButton, x: f32, y: f32) {
        if button == MouseButton::Left {
            self.mouse_is_down = true;
            self.events.push(PointerEv::Down(Self::to_logical(x, y)));
        }
    }

    fn mouse_motion_event(&mut self, x: f32, y: f32) {
        if self.mouse_is_down {
            self.events.push(PointerEv::Move(Self::to_logical(x, y)));
        }
    }

    fn mouse_button_up_event(&mut self, button: MouseButton, x: f32, y: f32) {
        if button == MouseButton::Left {
            self.mouse_is_down = false;
            self.events.push(PointerEv::Up(Self::to_logical(x, y)));
        }
    }

    fn touch_event(&mut self, phase: miniquad::TouchPhase, id: u64, x: f32, y: f32) {
        let pos = Self::to_logical(x, y);
        match phase {
            miniquad::TouchPhase::Started => {
                if self.active_touch_id.is_none() {
                    self.active_touch_id = Some(id);
                    self.events.push(PointerEv::Down(pos));
                } else {
                    self.events.push(PointerEv::SecondaryDown(pos));
                }
            }
            miniquad::TouchPhase::Moved => {
                if self.active_touch_id == Some(id) {
                    self.events.push(PointerEv::Move(pos));
                }
            }
            miniquad::TouchPhase::Ended => {
                if self.active_touch_id == Some(id) {
                    self.active_touch_id = None;
                    self.events.push(PointerEv::Up(pos));
                }
            }
            miniquad::TouchPhase::Cancelled => {
                if self.active_touch_id == Some(id) {
                    self.active_touch_id = None;
                    self.events.push(PointerEv::Cancel);
                }
            }
        }
    }
}

/// Inbound online events, applied strictly in order once the local simulation allows.
enum Inbound {
    Shot {
        seat: rules::Seat,
        molo_x: f32,
        angle_deg: f32,
        power01: f32,
    },
    Snapshot {
        raw: String,
        waited: f32,
    },
}

/// After simulating a remote shot, local control waits for its authority's settled snapshot.
struct SnapWait {
    shot_count: u32,
    settled_for: f32,
}

/// Safety timeouts (seconds) so a lost snapshot or a dropped peer never freezes a match.
const SNAPSHOT_SETTLE_TIMEOUT_S: f32 = 5.0;
const SNAPSHOT_MOVING_TIMEOUT_S: f32 = 15.0;

struct PendingAi {
    plan: AiPlan,
    timer: f32,
    total: f32,
    start_norm_x: f32,
}

struct App {
    state: MatchState,
    draft_config: MatchConfig,
    overlay: Overlay,
    rules_from_setup: bool,
    match_started: bool,
    rng: Rng,
    cam: BoardCamera,
    renderer: BoardRenderer,
    ui: UiSystem,
    audio: AudioSystem,
    theme_mode: i32,
    gesture: Gesture,
    input_sub: usize,
    collector: InputCollector,
    keyboard_aim_visible: bool,
    keyboard_aim_clamped: bool,
    /// Screen point where the stick was grabbed; power is measured from here (v0.1.4).
    aim_grab: Vec2,
    /// Push-forward cancel classification of the current stick drag (v0.1.10).
    push_cancel: PushCancel,
    shift_turn_repeat_t: f32,
    prev_ext_bits: u32,
    strike_flash_t: f32,
    pending_ai: Option<PendingAi>,
    tips_done: bool,
    human_teikkaus_done: bool,
    coach_step: CoachStep,
    molo_placed_this_turn: bool,
    observed_turn_sig: (MatchPhase, rules::Seat, u32, u32),
    last_published_state: String,
    debug_enabled: bool,
    online: OnlineConfig,
    online_inbox: VecDeque<Inbound>,
    online_wait: Option<SnapWait>,
    online_emit_settle: bool,
    online_aim: AimThrottle,
    remote_aim_power: f32,
    online_syncs: u32,
    online_drift: u32,
    online_rejected: u32,
}

impl App {
    fn new() -> Self {
        simulate_mouse_with_touch(false);
        let input_sub = register_input_subscriber();
        let (draft_config, muted, volume, theme_mode) = load_prefs();
        let tips_done = load_tips_done();
        let state = MatchState::new(draft_config.clone());
        let seed_init = ((get_time() * 1_000_000.0) as u64) ^ 0xA5A5_5A5A_F0F0_0F0F;
        let debug_enabled = platform::query_int("debug") == Some(1);

        let mut audio = AudioSystem::new(muted);
        audio.set_volume(volume);

        let mut cam = BoardCamera::default();
        cam.set_ortho(state.config.ortho_view);
        cam.snap_to_seat_with_tilt(state.camera_target_seat(), state.camera_tilt_sign());

        let initial_overlay = if platform::is_web() {
            Overlay::None
        } else {
            Overlay::Setup
        };

        Self {
            state,
            draft_config,
            overlay: initial_overlay,
            rules_from_setup: true,
            match_started: false,
            rng: Rng::new(seed_init),
            cam,
            renderer: BoardRenderer::new(),
            ui: UiSystem::new(),
            audio,
            theme_mode,
            gesture: Gesture::Idle,
            input_sub,
            collector: InputCollector::default(),
            keyboard_aim_visible: false,
            keyboard_aim_clamped: false,
            aim_grab: Vec2::ZERO,
            push_cancel: PushCancel::None,
            shift_turn_repeat_t: 0.0,
            prev_ext_bits: 0,
            strike_flash_t: 0.0,
            pending_ai: None,
            tips_done,
            human_teikkaus_done: false,
            coach_step: CoachStep::DragMolo,
            molo_placed_this_turn: false,
            observed_turn_sig: (MatchPhase::Moving, rules::Seat::South, u32::MAX, u32::MAX),
            last_published_state: String::new(),
            debug_enabled,
            online: OnlineConfig::default(),
            online_inbox: VecDeque::new(),
            online_wait: None,
            online_emit_settle: false,
            online_aim: AimThrottle::default(),
            remote_aim_power: 0.0,
            online_syncs: 0,
            online_drift: 0,
            online_rejected: 0,
        }
    }

    fn cancel_aim(&mut self) {
        self.gesture = Gesture::Idle;
        self.state.reset_aim();
        self.keyboard_aim_visible = false;
        self.keyboard_aim_clamped = false;
        self.collector.active_touch_id = None;
        self.collector.mouse_is_down = false;
        if self.coach_step == CoachStep::PullPower {
            self.coach_step = CoachStep::GrabStick;
        }
    }

    /// Push past -100% toward the board: abort the shot and go back to placing the molo.
    /// The rest of this gesture is swallowed (ConsumedUi) so it neither fires nor drags the
    /// molo; lift and touch again to move it.
    fn cancel_pull_to_molo(&mut self) {
        self.gesture = Gesture::ConsumedUi;
        self.keyboard_aim_visible = false;
        self.keyboard_aim_clamped = false;
        self.push_cancel = PushCancel::None;
        self.state.reset_aim();
        self.molo_placed_this_turn = false;
        self.coach_step = CoachStep::DragMolo;
    }

    fn mark_tips_done(&mut self) {
        if !self.tips_done {
            self.tips_done = true;
            platform::store_set(TIPS_DONE_KEY, "1");
        }
    }

    fn reset_tips(&mut self) {
        self.tips_done = false;
        self.human_teikkaus_done = false;
        self.coach_step = CoachStep::DragMolo;
        self.molo_placed_this_turn = false;
        platform::store_remove(TIPS_DONE_KEY);
    }

    fn on_human_molo_moved(&mut self) {
        self.molo_placed_this_turn = true;
        if self.coach_step == CoachStep::DragMolo {
            self.coach_step = CoachStep::GrabStick;
        }
    }

    fn on_human_stick_grabbed(&mut self) {
        self.molo_placed_this_turn = true;
        self.coach_step = CoachStep::PullPower;
    }

    fn sync_turn_coach_state(&mut self) {
        if !self.can_human_shoot() {
            return;
        }
        let sig = (
            self.state.phase,
            self.state.active_seat,
            self.state.total_turns,
            self.state.shot_count,
        );
        if sig != self.observed_turn_sig {
            self.observed_turn_sig = sig;
            self.molo_placed_this_turn = false;
            self.coach_step = CoachStep::DragMolo;
        }
    }

    fn active_coach_hint(&self) -> Option<(CoachStep, &'static str)> {
        if self.overlay != Overlay::None || self.tips_done || !self.can_human_shoot() {
            return None;
        }
        if self.state.phase == MatchPhase::Teikkaus && self.human_teikkaus_done {
            return None;
        }
        let text = match self.coach_step {
            CoachStep::DragMolo => {
                if self.state.phase == MatchPhase::Teikkaus {
                    HINT_TEIKKAUS_STEP1
                } else {
                    HINT_REAL_STEP1
                }
            }
            CoachStep::GrabStick => HINT_STEP2,
            CoachStep::PullPower => HINT_STEP3,
        };
        Some((self.coach_step, text))
    }

    fn status_strip_info(
        &self,
        human_aiming: bool,
        aim_clamped: bool,
        over_cancel: bool,
    ) -> (&'static str, bool) {
        if self.state.phase == MatchPhase::Moving || self.state.is_post_shot_busy() {
            ("Pieces moving…", false)
        } else if (self.state.phase == MatchPhase::Aim || self.state.phase == MatchPhase::Teikkaus)
            && !self.state.is_active_human()
        {
            ("AI is aiming…", false)
        } else if human_aiming {
            let in_cancel_zone = matches!(
                self.gesture,
                Gesture::AimStick {
                    cancel_zone: true,
                    ..
                }
            );
            if over_cancel {
                ("Release to cancel shot", true)
            } else if in_cancel_zone {
                ("Keep sliding up to cancel and move the molo", true)
            } else if aim_clamped {
                ("Forward shots only", true)
            } else {
                ("Your turn: pull the stick back", false)
            }
        } else if self.can_human_shoot() {
            let dragging_molo = matches!(self.gesture, Gesture::DragMolo { .. });
            if self.molo_placed_this_turn && !dragging_molo {
                ("Your turn: pull the stick back", false)
            } else {
                ("Your turn: place the molo", false)
            }
        } else {
            ("Match finished", false)
        }
    }

    fn prefs_cfg(&self) -> &MatchConfig {
        if self.match_started && !self.online.enabled {
            &self.state.config
        } else {
            &self.draft_config
        }
    }

    fn persist_current_prefs(&self) {
        save_prefs(
            self.prefs_cfg(),
            self.audio.muted,
            self.audio.volume,
            self.theme_mode,
        );
    }

    fn camera_should_rotate(&self) -> bool {
        if self.online.enabled {
            return false;
        }
        let cfg = if !self.match_started {
            &self.draft_config
        } else {
            &self.state.config
        };
        cfg.tabletop_active() || (cfg.humans_on_multiple_sides() && cfg.rotate_to_shooter)
    }

    fn active_camera_seat(&self) -> rules::Seat {
        if self.online.enabled {
            self.online.camera_seat()
        } else if !self.match_started {
            self.draft_config.camera_target_seat(self.state.active_seat)
        } else {
            self.state.camera_target_seat()
        }
    }

    fn active_camera_tilt(&self) -> f32 {
        if self.online.enabled {
            if self.state.config.ortho_view {
                0.0
            } else {
                1.0
            }
        } else if !self.match_started {
            self.draft_config.camera_tilt_sign(self.state.active_seat)
        } else {
            self.state.camera_tilt_sign()
        }
    }

    fn active_camera_ortho(&self) -> bool {
        if !self.match_started {
            self.draft_config.ortho_view
        } else {
            self.state.config.ortho_view
        }
    }

    fn apply_action(&mut self, action: UiAction, reduced_motion: bool) {
        if self.online.enabled {
            match action {
                // Online matches are started / rematched from the Online tab only.
                UiAction::StartMatch | UiAction::SkipTeikkaus => return,
                UiAction::PlayAgain => {
                    self.cancel_aim();
                    platform::open_settings_tab(5);
                    return;
                }
                UiAction::SetAi(diff) => {
                    self.draft_config.ai_difficulty = diff;
                    self.persist_current_prefs();
                    return;
                }
                _ => {}
            }
        }
        match action {
            UiAction::SetMode(m) => {
                if self.draft_config.mode != m {
                    self.draft_config.mode = m;
                    self.draft_config.seat_human = m.default_human_seats();
                    // Preview the selected mode's rack live on the 3D board before match starts.
                    if !self.match_started {
                        self.persist_current_prefs();
                        self.state = MatchState::new(self.draft_config.clone());
                        self.cam.snap_to_seat_with_tilt(
                            self.state.camera_target_seat(),
                            self.state.camera_tilt_sign(),
                        );
                    }
                }
            }
            UiAction::ToggleSeat(seat) => {
                let idx = seat as usize;
                self.draft_config.seat_human[idx] = !self.draft_config.seat_human[idx];
                if !self.match_started {
                    self.persist_current_prefs();
                    self.state.config = self.draft_config.clone();
                    self.cam.snap_to_seat_with_tilt(
                        self.state.camera_target_seat(),
                        self.state.camera_tilt_sign(),
                    );
                }
            }
            UiAction::SetRotateToShooter(on) => {
                self.draft_config.rotate_to_shooter = on;
                self.draft_config.tabletop_tilt = false;
                self.state.config.rotate_to_shooter = on;
                self.state.config.tabletop_tilt = false;
                self.persist_current_prefs();
                if reduced_motion || !self.camera_should_rotate() {
                    self.cam.snap_to_seat_with_tilt(
                        self.active_camera_seat(),
                        self.active_camera_tilt(),
                    );
                }
            }
            UiAction::SetTabletopTilt(on) => {
                self.draft_config.tabletop_tilt = on;
                self.state.config.tabletop_tilt = on;
                if on {
                    self.draft_config.rotate_to_shooter = false;
                    self.state.config.rotate_to_shooter = false;
                }
                self.persist_current_prefs();
                if reduced_motion || !self.camera_should_rotate() {
                    self.cam.snap_to_seat_with_tilt(
                        self.active_camera_seat(),
                        self.active_camera_tilt(),
                    );
                }
            }
            UiAction::SetOrthoView(on) => {
                self.draft_config.ortho_view = on;
                self.state.config.ortho_view = on;
                self.persist_current_prefs();
                self.cam.set_ortho(on);
                self.cam
                    .snap_to_seat_with_tilt(self.active_camera_seat(), self.active_camera_tilt());
            }
            UiAction::SetAi(diff) => {
                self.draft_config.ai_difficulty = diff;
                self.state.config.ai_difficulty = diff;
                self.persist_current_prefs();
            }
            UiAction::SetPlayerLevel(level) => {
                self.draft_config.player_level = level;
                self.state.config.player_level = level;
                self.persist_current_prefs();
            }
            UiAction::SetPhysics(preset) => {
                self.draft_config.physics_preset = preset;
                if !self.match_started {
                    self.state.config.physics_preset = preset;
                    self.persist_current_prefs();
                }
            }
            UiAction::StartMatch => {
                save_prefs(
                    &self.draft_config,
                    self.audio.muted,
                    self.audio.volume,
                    self.theme_mode,
                );
                self.state = MatchState::new(self.draft_config.clone());
                self.match_started = true;
                self.overlay = Overlay::None;
                self.pending_ai = None;
                self.human_teikkaus_done = false;
                self.observed_turn_sig =
                    (MatchPhase::Moving, rules::Seat::South, u32::MAX, u32::MAX);
                self.cancel_aim();
                self.cam.snap_to_seat_with_tilt(
                    self.state.camera_target_seat(),
                    self.state.camera_tilt_sign(),
                );
            }
            UiAction::PlayAgain => {
                save_prefs(
                    &self.state.config,
                    self.audio.muted,
                    self.audio.volume,
                    self.theme_mode,
                );
                self.state = MatchState::new(self.state.config.clone());
                self.match_started = true;
                self.overlay = Overlay::None;
                self.pending_ai = None;
                self.human_teikkaus_done = false;
                self.observed_turn_sig =
                    (MatchPhase::Moving, rules::Seat::South, u32::MAX, u32::MAX);
                self.cancel_aim();
                self.cam.snap_to_seat_with_tilt(
                    self.state.camera_target_seat(),
                    self.state.camera_tilt_sign(),
                );
            }
            UiAction::OpenRules => {
                self.rules_from_setup = self.overlay == Overlay::Setup;
                self.cancel_aim();
                if !platform::open_settings_tab(1) {
                    self.overlay = Overlay::Rules;
                    self.ui.rules_scroll = 0.0;
                }
            }
            UiAction::CloseOverlay => {
                match self.overlay {
                    Overlay::Rules => {
                        self.overlay = if self.rules_from_setup {
                            Overlay::Setup
                        } else {
                            Overlay::None
                        };
                    }
                    Overlay::Setup => {
                        if self.match_started {
                            self.overlay = Overlay::None;
                        }
                    }
                    Overlay::None => {}
                }
                self.cancel_aim();
            }
            UiAction::ToggleMute => {
                self.audio.muted = !self.audio.muted;
                self.persist_current_prefs();
                platform::notify_muted(self.audio.muted);
            }
            UiAction::OpenSetup => {
                if self.match_started && !self.online.enabled {
                    self.draft_config = self.state.config.clone();
                }
                self.cancel_aim();
                if !platform::open_settings_tab(0) {
                    self.overlay = Overlay::Setup;
                }
            }
            UiAction::SkipTeikkaus => {
                self.pending_ai = None;
                self.cancel_aim();
                self.state.skip_teikkaus();
                if reduced_motion || !self.camera_should_rotate() {
                    self.cam.snap_to_seat_with_tilt(
                        self.state.camera_target_seat(),
                        self.state.camera_tilt_sign(),
                    );
                }
            }
            UiAction::KeyboardShoot => {
                if self.overlay == Overlay::None && self.can_human_shoot() {
                    self.fire_shot(self.state.aim_angle_deg, self.state.aim_power);
                }
            }
            UiAction::CancelAim => {
                self.cancel_aim();
            }
            UiAction::ResetTips => {
                self.reset_tips();
            }
            UiAction::SetTipsDone(done) => {
                if done {
                    self.mark_tips_done();
                } else {
                    self.reset_tips();
                }
            }
            UiAction::DismissBanner => {
                self.state.dismiss_banner();
            }
        }
    }

    fn process_debug_cmds(&mut self, reduced_motion: bool) {
        for cmd in platform::take_debug_cmds() {
            match cmd {
                DebugCmd::SetSeed { seed } => {
                    self.rng.reseed(seed);
                }
                DebugCmd::SkipTeikkaus if self.online.enabled => {}
                DebugCmd::SkipTeikkaus => {
                    if !self.match_started {
                        self.state = MatchState::new(self.draft_config.clone());
                        self.match_started = true;
                        self.overlay = Overlay::None;
                    }
                    self.pending_ai = None;
                    self.cancel_aim();
                    self.state.skip_teikkaus();
                    self.cam.snap_to_seat_with_tilt(
                        self.state.camera_target_seat(),
                        self.state.camera_tilt_sign(),
                    );
                }
                DebugCmd::MoveMolo { .. } if self.online.enabled && !self.can_human_shoot() => {}
                DebugCmd::Shoot { .. } if self.online.enabled && !self.can_human_shoot() => {}
                DebugCmd::MoveMolo { norm_x } => {
                    if self.state.has_active_banner() {
                        self.state.dismiss_banner();
                    }
                    self.pending_ai = None;
                    let prev = self.state.molo_norm_x;
                    self.state.place_molo_norm(norm_x);
                    if self.can_human_shoot() && (self.state.molo_norm_x - prev).abs() > 0.004 {
                        self.on_human_molo_moved();
                    }
                }
                DebugCmd::Shoot { angle_deg, power01 } => {
                    if self.overlay == Overlay::Rules {
                        self.overlay = Overlay::None;
                    }
                    if self.state.has_active_banner() {
                        self.state.dismiss_banner();
                    }
                    self.pending_ai = None;
                    self.fire_shot(angle_deg, power01);
                }
                DebugCmd::OpenRules => {
                    self.apply_action(UiAction::OpenRules, reduced_motion);
                }
                DebugCmd::OpenSetup => {
                    self.apply_action(UiAction::OpenSetup, reduced_motion);
                }
                DebugCmd::ResetTips => {
                    self.reset_tips();
                }
            }
        }
    }

    fn can_human_shoot(&self) -> bool {
        self.match_started
            && (self.state.phase == MatchPhase::Aim || self.state.phase == MatchPhase::Teikkaus)
            && !self.state.is_post_shot_busy()
            && self.state.is_active_human()
            && (!self.online.enabled
                || (self.online.local_controls(self.state.active_seat)
                    && self.online_wait.is_none()
                    && self.online_inbox.is_empty()))
    }

    fn fire_shot(&mut self, angle_deg: f32, power01: f32) {
        let was_phase = self.state.phase;
        let was_human = self.state.is_active_human();
        let p = power01.clamp(MIN_SHOT_POWER, 1.0);
        let online_x = self.online_pre_shot();
        if self.state.execute_shot_polar(angle_deg, p).is_ok() {
            self.online_post_shot(online_x);
            self.audio.play_cue_strike(p);
            self.strike_flash_t = 0.11;
            self.keyboard_aim_visible = false;
            self.keyboard_aim_clamped = false;
            self.gesture = Gesture::Idle;
            if was_human {
                if was_phase == MatchPhase::Aim {
                    self.mark_tips_done();
                } else if was_phase == MatchPhase::Teikkaus {
                    self.human_teikkaus_done = true;
                }
            }
        }
    }

    fn handle_keyboard(&mut self, dt: f32, reduced_motion: bool) {
        let ext_bits = platform::input_bits();
        let ext_press = ext_bits & !self.prev_ext_bits;
        self.prev_ext_bits = ext_bits;
        let ext_shoot = platform::take_shoot_trigger();
        let shoot_pressed =
            is_key_pressed(KeyCode::Space) || is_key_pressed(KeyCode::Enter) || ext_shoot;

        if is_key_pressed(KeyCode::M) {
            self.apply_action(UiAction::ToggleMute, reduced_motion);
        }
        if is_key_pressed(KeyCode::H) {
            if self.overlay == Overlay::Rules {
                self.apply_action(UiAction::CloseOverlay, reduced_motion);
            } else {
                self.apply_action(UiAction::OpenRules, reduced_motion);
            }
            return;
        }
        if is_key_pressed(KeyCode::N) && self.overlay != Overlay::Setup {
            self.apply_action(UiAction::OpenSetup, reduced_motion);
            return;
        }
        if is_key_pressed(KeyCode::Escape) {
            if self.overlay != Overlay::None {
                self.apply_action(UiAction::CloseOverlay, reduced_motion);
            } else if !matches!(self.gesture, Gesture::Idle) || self.keyboard_aim_visible {
                self.cancel_aim();
            }
            return;
        }

        match self.overlay {
            Overlay::Rules => {
                let speed = 260.0 * dt;
                if is_key_down(KeyCode::Down)
                    || is_key_down(KeyCode::S)
                    || (ext_bits & platform::INPUT_POWER_DOWN) != 0
                {
                    self.ui.scroll_rules(speed);
                }
                if is_key_down(KeyCode::Up)
                    || is_key_down(KeyCode::W)
                    || (ext_bits & platform::INPUT_POWER_UP) != 0
                {
                    self.ui.scroll_rules(-speed);
                }
                if is_key_pressed(KeyCode::PageDown) {
                    self.ui.scroll_rules(220.0);
                }
                if is_key_pressed(KeyCode::PageUp) {
                    self.ui.scroll_rules(-220.0);
                }
            }
            Overlay::Setup => {
                if platform::focused().is_none() && shoot_pressed {
                    self.apply_action(UiAction::StartMatch, reduced_motion);
                }
            }
            Overlay::None => {
                if self.state.phase == MatchPhase::GameOver {
                    if platform::focused().is_none() && shoot_pressed {
                        self.apply_action(UiAction::PlayAgain, reduced_motion);
                    }
                    return;
                }

                if self.state.has_active_banner() {
                    if platform::focused().is_none() && shoot_pressed {
                        self.state.dismiss_banner();
                    }
                    return;
                }

                if !self.can_human_shoot() {
                    return;
                }

                let shift_down = is_key_down(KeyCode::LeftShift)
                    || is_key_down(KeyCode::RightShift)
                    || (ext_bits & platform::INPUT_FINE_AIM) != 0;
                let fine = if shift_down { 0.25 } else { 1.0 };

                // Baseline molo slide: A / D or Left / Right (when not intercepted by settings JS)
                let mut slide = 0.0_f32;
                if is_key_down(KeyCode::A) || is_key_down(KeyCode::Left) {
                    slide -= 1.0;
                }
                if is_key_down(KeyCode::D) || is_key_down(KeyCode::Right) {
                    slide += 1.0;
                }
                if slide != 0.0 {
                    let prev = self.state.molo_norm_x;
                    let next_norm = self.state.molo_norm_x + slide * 1.15 * fine * dt;
                    self.state.place_molo_norm(next_norm);
                    if (self.state.molo_norm_x - prev).abs() > 0.002 {
                        self.on_human_molo_moved();
                    }
                }

                // Aim angle: configurable aimLeft/aimRight or Q / E / [ / ] (Shift = fine 0.25 deg steps)
                let left_down = is_key_down(KeyCode::Q)
                    || is_key_down(KeyCode::LeftBracket)
                    || (ext_bits & platform::INPUT_AIM_LEFT) != 0;
                let right_down = is_key_down(KeyCode::E)
                    || is_key_down(KeyCode::RightBracket)
                    || (ext_bits & platform::INPUT_AIM_RIGHT) != 0;
                let left_press = is_key_pressed(KeyCode::Q)
                    || is_key_pressed(KeyCode::LeftBracket)
                    || (ext_press & platform::INPUT_AIM_LEFT) != 0;
                let right_press = is_key_pressed(KeyCode::E)
                    || is_key_pressed(KeyCode::RightBracket)
                    || (ext_press & platform::INPUT_AIM_RIGHT) != 0;
                let mut turn = 0.0_f32;
                if left_down {
                    turn -= 1.0;
                }
                if right_down {
                    turn += 1.0;
                }
                if turn != 0.0 {
                    let next_deg = if shift_down {
                        if left_press || right_press {
                            self.shift_turn_repeat_t = 0.28;
                            self.state.aim_angle_deg + turn * 0.25
                        } else {
                            self.shift_turn_repeat_t -= dt;
                            if self.shift_turn_repeat_t <= 0.0 {
                                self.shift_turn_repeat_t = 0.07;
                                self.state.aim_angle_deg + turn * 0.25
                            } else {
                                self.state.aim_angle_deg
                            }
                        }
                    } else {
                        self.state.aim_angle_deg + turn * 58.0 * dt
                    };
                    self.keyboard_aim_clamped = next_deg.abs() > MAX_AIM_ANGLE_DEG;
                    self.state.aim_angle_deg =
                        next_deg.clamp(-MAX_AIM_ANGLE_DEG, MAX_AIM_ANGLE_DEG);
                    self.keyboard_aim_visible = true;
                    self.on_human_stick_grabbed();
                } else {
                    self.shift_turn_repeat_t = 0.0;
                }

                // Power: configurable powerUp/powerDown or W / S / Up / Down
                let mut pow_delta = 0.0_f32;
                if is_key_down(KeyCode::W)
                    || is_key_down(KeyCode::Up)
                    || (ext_bits & platform::INPUT_POWER_UP) != 0
                {
                    pow_delta += 1.0;
                }
                if is_key_down(KeyCode::S)
                    || is_key_down(KeyCode::Down)
                    || (ext_bits & platform::INPUT_POWER_DOWN) != 0
                {
                    pow_delta -= 1.0;
                }
                if pow_delta != 0.0 {
                    self.state.aim_power = (self.state.aim_power + pow_delta * 0.40 * fine * dt)
                        .clamp(MIN_SHOT_POWER, 1.0);
                    self.keyboard_aim_visible = true;
                    self.on_human_stick_grabbed();
                }

                // Strike: configurable shoot or Space / Enter (when no DOM a11y button is focused)
                if platform::focused().is_none() && shoot_pressed {
                    self.fire_shot(self.state.aim_angle_deg, self.state.aim_power);
                }
            }
        }
    }

    fn handle_pointer(&mut self, reduced_motion: bool) {
        // Rules modal wheel scrolling:
        if self.overlay == Overlay::Rules {
            let (_wx, wy) = mouse_wheel();
            if wy.abs() > 0.01 {
                let step = if wy.abs() > 12.0 {
                    -wy * 0.85
                } else {
                    -wy * 26.0
                };
                self.ui.scroll_rules(step);
            }
        }

        self.collector.events.clear();
        repeat_all_miniquad_input(&mut self.collector, self.input_sub);
        let events: Vec<PointerEv> = std::mem::take(&mut self.collector.events);

        for ev in events {
            match ev {
                PointerEv::Cancel => {
                    self.gesture = Gesture::Idle;
                    if self.coach_step == CoachStep::PullPower {
                        self.coach_step = CoachStep::GrabStick;
                    }
                }
                PointerEv::SecondaryDown(p_screen) => {
                    if self.ui.hit_test(p_screen) == Some(UiAction::CancelAim)
                        || self.ui.is_over_cancel(p_screen)
                    {
                        self.cancel_aim();
                    }
                }
                PointerEv::Down(p_screen) => {
                    self.on_pointer_down(p_screen, reduced_motion);
                }
                PointerEv::Move(p_screen) => {
                    self.on_pointer_move(p_screen);
                }
                PointerEv::Up(p_screen) => {
                    self.on_pointer_move(p_screen);
                    self.on_pointer_up();
                }
            }
        }
    }

    fn on_pointer_down(&mut self, p_screen: Vec2, reduced_motion: bool) {
        // 1. Check UI hit zones first.
        if let Some(action) = self.ui.hit_test(p_screen) {
            self.apply_action(action, reduced_motion);
            self.gesture = Gesture::ConsumedUi;
            return;
        }

        // 1b. Tap anywhere on the board to dismiss an active post-shot result banner.
        if self.overlay == Overlay::None && self.state.dismiss_banner() {
            self.gesture = Gesture::ConsumedUi;
            return;
        }

        // 2. Touch drag-scrolling inside the Rules modal body.
        if self.overlay == Overlay::Rules {
            if let Some(body_r) = self.ui.rules_body_rect {
                if body_r.contains(p_screen) {
                    self.gesture = Gesture::RulesDrag { last_y: p_screen.y };
                    return;
                }
            }
        }

        // 3. Board molo placement & grab-the-stick pull-back aiming on human turn.
        if self.overlay == Overlay::None
            && self.can_human_shoot()
            && !self
                .ui
                .point_in_any_chrome(p_screen, self.overlay, self.state.phase)
        {
            let seat = self.state.active_seat;
            let molo_screen = self
                .cam
                .board_to_screen(self.state.world.molo.pos, MOLO_HEIGHT * 0.5);
            let b_local = self
                .cam
                .screen_to_board(p_screen, MOLO_HEIGHT * 0.5)
                .map(|bw| seat.world_to_local(bw));

            // 1. Place molo: drag molo (`hit radius >= 22 px` screen) along active baseline.
            if p_screen.distance(molo_screen) <= MOLO_HIT_RADIUS_PX {
                let local_x = b_local
                    .map(|bl| bl.x)
                    .unwrap_or(self.state.molo_norm_x * BASELINE_HALF_SPAN);
                let grab_offset_x = self.state.molo_norm_x * BASELINE_HALF_SPAN - local_x;
                self.keyboard_aim_visible = false;
                self.keyboard_aim_clamped = false;
                self.gesture = Gesture::DragMolo { grab_offset_x };
                return;
            }

            // 2. Grab stick: touch cue stick or anywhere behind the molo (shooter's rail half-plane).
            let (tip3, butt3) = cue_stick_world_endpoints(
                &self.state,
                self.state.aim_angle_deg,
                self.state.aim_power,
                self.keyboard_aim_visible,
                0.0,
            );
            let tip_s = self.cam.world3_to_screen(tip3);
            let butt_s = self.cam.world3_to_screen(butt3);
            let on_stick = point_to_segment_dist(p_screen, tip_s, butt_s) <= STICK_HIT_RADIUS_PX;
            let behind_molo = b_local
                .map(|bl| bl.y <= -BASELINE_OFFSET + 0.004)
                .unwrap_or(false);

            if on_stick || behind_molo {
                self.keyboard_aim_visible = false;
                self.keyboard_aim_clamped = false;
                self.aim_grab = p_screen;
                self.on_human_stick_grabbed();
                let (power, clamped, over_cancel) = self.compute_stick_pull(p_screen);
                self.gesture = Gesture::AimStick {
                    power,
                    clamped,
                    over_cancel,
                    cancel_zone: false,
                };
            }
        }
    }

    fn compute_stick_pull(&mut self, p_screen: Vec2) -> (f32, bool, bool) {
        let over_cancel = self.ui.is_over_cancel(p_screen);
        // Power = drag distance from the grab point (any direction), unclamped by board/viewport.
        // If the screen edge limits the room in this drag direction, the full-power span shrinks
        // to the room available so 100% is always reachable.
        let (sw, sh) = (screen_width(), screen_height());
        let delta = p_screen - self.aim_grab;
        let dist_px = delta.length();
        let base_span = sw.min(sh) * FULL_PULL_SCREEN_FRAC;
        let span = if dist_px > 1.0 {
            let d = delta / dist_px;
            let g = self.aim_grab;
            let tx = if d.x > 1e-4 {
                (sw - 2.0 - g.x) / d.x
            } else if d.x < -1e-4 {
                (g.x - 2.0) / -d.x
            } else {
                f32::INFINITY
            };
            let ty = if d.y > 1e-4 {
                (sh - 2.0 - g.y) / d.y
            } else if d.y < -1e-4 {
                (g.y - 2.0) / -d.y
            } else {
                f32::INFINITY
            };
            base_span.min(tx.min(ty).max(24.0))
        } else {
            base_span
        };
        let mut power = power_from_span(dist_px, span);

        // Push-forward cancel: forward = shooter's board-local +Y projected to screen.
        let seat = self.state.active_seat;
        let molo_w = self.state.world.molo.pos;
        let ahead_w = seat.local_to_world(seat.world_to_local(molo_w) + vec2(0.0, 0.1));
        let a_s = self
            .cam
            .world3_to_screen(render::board_to_world3(molo_w, MOLO_HEIGHT * 0.5));
        let b_s = self
            .cam
            .world3_to_screen(render::board_to_world3(ahead_w, MOLO_HEIGHT * 0.5));
        let fwd = (b_s - a_s).try_normalize().unwrap_or(vec2(0.0, -1.0));
        let cancel_span = base_span.min(room_along(self.aim_grab, fwd, sw, sh).max(24.0));
        self.push_cancel = push_cancel_state(delta, fwd, cancel_span);
        if self.push_cancel != PushCancel::None {
            power = 0.0;
        }

        let mut clamped = false;
        if let Some(b_world) = self.cam.screen_to_board(p_screen, MOLO_HEIGHT * 0.5) {
            let seat = self.state.active_seat;
            let finger_local = seat.world_to_local(b_world);
            let molo_local = seat.world_to_local(self.state.world.molo.pos);
            let pull_local = molo_local - finger_local;
            let (ang, was_clamped) =
                clamp_aim_from_pull_local(pull_local, self.state.aim_angle_deg);
            self.state.aim_angle_deg = ang;
            clamped = was_clamped;
        }
        self.state.aim_power = power;
        (power, clamped, over_cancel)
    }

    fn on_pointer_move(&mut self, p_screen: Vec2) {
        match &mut self.gesture {
            Gesture::Idle | Gesture::ConsumedUi => {}
            Gesture::RulesDrag { last_y } => {
                let dy = *last_y - p_screen.y;
                *last_y = p_screen.y;
                self.ui.scroll_rules(dy);
            }
            Gesture::DragMolo { grab_offset_x } => {
                let offset = *grab_offset_x;
                if let Some(b_world) = self.cam.screen_to_board(p_screen, MOLO_HEIGHT * 0.5) {
                    let prev = self.state.molo_norm_x;
                    let b_local = self.state.active_seat.world_to_local(b_world);
                    let target_x = b_local.x + offset;
                    self.state.place_molo_norm(target_x / BASELINE_HALF_SPAN);
                    if (self.state.molo_norm_x - prev).abs() > 0.004 {
                        self.on_human_molo_moved();
                    }
                }
            }
            Gesture::AimStick { .. } => {
                let (power, clamped, over_cancel) = self.compute_stick_pull(p_screen);
                if self.push_cancel == PushCancel::Reset {
                    self.cancel_pull_to_molo();
                    return;
                }
                self.gesture = Gesture::AimStick {
                    power,
                    clamped,
                    over_cancel,
                    cancel_zone: self.push_cancel == PushCancel::Warn,
                };
            }
        }
    }

    fn on_pointer_up(&mut self) {
        let finished = std::mem::replace(&mut self.gesture, Gesture::Idle);
        if let Gesture::AimStick {
            power,
            over_cancel,
            cancel_zone,
            ..
        } = finished
        {
            let was_phase = self.state.phase;
            let can_fire = !over_cancel
                && !cancel_zone
                && self.can_human_shoot()
                && !rules::is_release_cancelled(power);
            let online_x = if can_fire {
                self.online_pre_shot()
            } else {
                None
            };
            let fired = can_fire
                && self
                    .state
                    .release_aimed_shot(self.state.aim_angle_deg, power);
            if fired {
                self.online_post_shot(online_x);
                self.audio.play_cue_strike(power);
                self.strike_flash_t = 0.11;
                if was_phase == MatchPhase::Aim {
                    self.mark_tips_done();
                } else if was_phase == MatchPhase::Teikkaus {
                    self.human_teikkaus_done = true;
                }
            } else {
                if over_cancel || cancel_zone {
                    self.state.reset_aim();
                }
                if self.coach_step == CoachStep::PullPower {
                    self.coach_step = CoachStep::GrabStick;
                }
            }
            self.keyboard_aim_visible = false;
            self.keyboard_aim_clamped = false;
        }
    }

    fn update_ai(&mut self, dt: f32) {
        if self.online.enabled
            && (!self.online.is_authority_for(self.state.active_seat)
                || self.online_wait.is_some()
                || !self.online_inbox.is_empty())
        {
            self.pending_ai = None;
            return;
        }
        // Online AI turns keep running on the host even while its settings sheet is open.
        let overlay_blocks = self.overlay != Overlay::None && !self.online.enabled;
        if overlay_blocks || self.state.is_post_shot_busy() {
            self.pending_ai = None;
            return;
        }
        let is_ai_turn = (self.state.phase == MatchPhase::Aim
            || self.state.phase == MatchPhase::Teikkaus)
            && !self.state.is_active_human();

        if !is_ai_turn {
            self.pending_ai = None;
            return;
        }

        if self.pending_ai.is_none() {
            let plan = ai::choose_shot(&self.state, &mut self.rng);
            let total = AI_AIM_DURATION_S;
            self.pending_ai = Some(PendingAi {
                plan,
                timer: total,
                total,
                start_norm_x: self.state.molo_norm_x,
            });
        }

        if let Some(mut ai_state) = self.pending_ai.take() {
            ai_state.timer -= dt;
            let progress = (1.0 - (ai_state.timer / ai_state.total.max(0.01))).clamp(0.0, 1.0);
            let slide_t = (progress / 0.25).clamp(0.0, 1.0);
            let pull_t = (0.20 + 0.80 * progress).clamp(0.20, 1.0);
            let nx =
                ai_state.start_norm_x + (ai_state.plan.norm_x - ai_state.start_norm_x) * slide_t;
            self.state.place_molo_norm(nx);
            self.state.aim_angle_deg = ai_state.plan.angle_deg;
            self.state.aim_power = (ai_state.plan.power01 * pull_t).max(MIN_SHOT_POWER);

            if ai_state.timer <= 0.0 {
                self.state.place_molo_norm(ai_state.plan.norm_x);
                self.fire_shot(ai_state.plan.angle_deg, ai_state.plan.power01);
            } else {
                self.pending_ai = Some(ai_state);
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Online multiplayer (v0.2.0)
    // ---------------------------------------------------------------------------------------

    /// Canonicalize the molo placement right before an authoritative online shot so every
    /// client reproduces the identical `place_molo_norm(x)` computation. Returns the wire x.
    fn online_pre_shot(&mut self) -> Option<f32> {
        if !self.online.enabled || !self.online.is_authority_for(self.state.active_seat) {
            return None;
        }
        let x = self.state.molo_norm_x;
        self.state.place_molo_norm(x);
        Some(x)
    }

    fn online_post_shot(&mut self, online_x: Option<f32>) {
        if let Some(x) = online_x {
            platform::online_emit(
                online::EMIT_SHOT,
                x,
                self.state.aim_angle_deg,
                self.state.aim_power,
                "",
            );
            self.online_emit_settle = true;
            self.online_aim.reset();
        }
    }

    fn start_online(&mut self, cmd: OnlineCmd) {
        let OnlineCmd::Start {
            local_room_seat,
            mode,
            physics,
            ai_level,
            is_host,
            ai_mask,
            seed,
        } = cmd
        else {
            return;
        };
        let mode = online::mode_from_index(mode);
        let local_seat =
            online::room_to_game_seat(mode, local_room_seat).unwrap_or(rules::Seat::South);
        let seat_is_ai = online::ai_mask_to_seats(mode, ai_mask);
        let mut seat_human = [false; 4];
        for &seat in mode.active_seats() {
            seat_human[seat as usize] = !seat_is_ai[seat as usize];
        }
        let cfg = MatchConfig {
            mode,
            seat_human,
            ai_difficulty: AiDifficulty::from_index(ai_level),
            player_level: self.draft_config.player_level,
            physics_preset: if physics == 1 {
                PhysicsPreset::Forgiving
            } else {
                PhysicsPreset::Realistic
            },
            rotate_to_shooter: false,
            tabletop_tilt: false,
            ortho_view: self.draft_config.ortho_view,
        };
        let names = if self.online.enabled && self.online.mode == mode {
            std::mem::take(&mut self.online.names)
        } else {
            Default::default()
        };
        self.online = OnlineConfig {
            enabled: true,
            mode,
            local_seat,
            seat_is_ai,
            is_host,
            names,
        };
        self.state = MatchState::new(cfg);
        // Online matches skip Teikkaus: Seat 0 (South) breaks.
        self.state.skip_teikkaus();
        self.state.last_result = format!(
            "Online match · {} breaks",
            self.online.seat_name(rules::Seat::South)
        );
        self.match_started = true;
        self.overlay = Overlay::None;
        self.pending_ai = None;
        self.rng.reseed((seed as u64) ^ 0x6B6F_726F_6E61_0200);
        self.online_inbox.clear();
        self.online_wait = None;
        self.online_emit_settle = false;
        self.online_aim.reset();
        self.remote_aim_power = 0.0;
        self.online_syncs = 0;
        self.online_drift = 0;
        self.online_rejected = 0;
        self.observed_turn_sig = (MatchPhase::Moving, rules::Seat::South, u32::MAX, u32::MAX);
        self.cancel_aim();
        self.cam.set_ortho(self.state.config.ortho_view);
        self.cam
            .snap_to_seat_with_tilt(self.active_camera_seat(), self.active_camera_tilt());
    }

    fn stop_online(&mut self) {
        if !self.online.enabled {
            return;
        }
        self.online = OnlineConfig::default();
        self.online_inbox.clear();
        self.online_wait = None;
        self.online_emit_settle = false;
        self.pending_ai = None;
        self.cancel_aim();
        self.state = MatchState::new(self.draft_config.clone());
        self.match_started = false;
        self.cam.set_ortho(self.draft_config.ortho_view);
        self.cam
            .snap_to_seat_with_tilt(self.active_camera_seat(), self.active_camera_tilt());
    }

    fn process_online_cmds(&mut self) {
        for cmd in platform::take_online_cmds() {
            match cmd {
                OnlineCmd::Start { .. } => self.start_online(cmd),
                OnlineCmd::Stop => self.stop_online(),
                OnlineCmd::SetNames(raw) => {
                    self.online.set_names_from_room_list(&raw);
                }
                OnlineCmd::SetAiMask { ai_mask, is_host } => {
                    if !self.online.enabled {
                        continue;
                    }
                    let mode = self.online.mode;
                    self.online.seat_is_ai = online::ai_mask_to_seats(mode, ai_mask);
                    self.online.is_host = is_host;
                    for &seat in mode.active_seats() {
                        self.state.config.seat_human[seat as usize] =
                            !self.online.seat_is_ai[seat as usize];
                    }
                    self.pending_ai = None;
                }
                OnlineCmd::RemoteAim {
                    room_seat,
                    molo_x,
                    angle_deg,
                    power01,
                } => self.apply_remote_aim(room_seat, molo_x, angle_deg, power01),
                OnlineCmd::RemoteShot {
                    room_seat,
                    molo_x,
                    angle_deg,
                    power01,
                } => {
                    if !self.online.enabled {
                        continue;
                    }
                    match online::room_to_game_seat(self.online.mode, room_seat) {
                        Some(seat) => self.online_inbox.push_back(Inbound::Shot {
                            seat,
                            molo_x,
                            angle_deg,
                            power01,
                        }),
                        None => self.online_rejected += 1,
                    }
                }
                OnlineCmd::ApplySnapshot(raw) => {
                    if self.online.enabled && self.online_inbox.len() < 64 {
                        self.online_inbox
                            .push_back(Inbound::Snapshot { raw, waited: 0.0 });
                    }
                }
            }
        }
    }

    fn apply_remote_aim(&mut self, room_seat: usize, molo_x: f32, angle_deg: f32, power01: f32) {
        if !self.online.enabled
            || !self.online_inbox.is_empty()
            || self.online_wait.is_some()
            || self.state.is_post_shot_busy()
            || !(self.state.phase == MatchPhase::Aim || self.state.phase == MatchPhase::Teikkaus)
        {
            return;
        }
        let Some(seat) = online::room_to_game_seat(self.online.mode, room_seat) else {
            return;
        };
        if !self.online.accepts_remote(seat, self.state.active_seat) {
            return;
        }
        if let Some((x, a, p)) = online::sanitize_aim(molo_x, angle_deg, power01) {
            self.state.place_molo_norm(x);
            self.state.aim_angle_deg = a;
            self.state.aim_power = p;
            self.remote_aim_power = p;
        }
    }

    /// Apply queued remote shots / snapshots in order once the local simulation allows it.
    fn pump_online_inbox(&mut self, dt: f32) {
        if !self.online.enabled {
            return;
        }
        if let Some(w) = &mut self.online_wait {
            if self.state.phase != MatchPhase::Moving {
                w.settled_for += dt;
                if w.settled_for > SNAPSHOT_SETTLE_TIMEOUT_S {
                    platform::log("korona-online: snapshot timeout, continuing with local result");
                    self.online_wait = None;
                }
            }
        }
        let moving = self.state.phase == MatchPhase::Moving || self.state.is_post_shot_busy();
        while let Some(front) = self.online_inbox.front_mut() {
            match front {
                Inbound::Snapshot { waited, .. } => {
                    *waited += dt;
                    if moving && *waited < SNAPSHOT_MOVING_TIMEOUT_S {
                        break;
                    }
                    let Some(Inbound::Snapshot { raw, .. }) = self.online_inbox.pop_front() else {
                        break;
                    };
                    self.apply_online_snapshot(&raw);
                    if self.state.phase == MatchPhase::Moving {
                        break;
                    }
                }
                Inbound::Shot { .. } => {
                    if self.state.phase == MatchPhase::Moving
                        || self.state.is_post_shot_busy()
                        || self.online_wait.is_some()
                    {
                        break;
                    }
                    let Some(Inbound::Shot {
                        seat,
                        molo_x,
                        angle_deg,
                        power01,
                    }) = self.online_inbox.pop_front()
                    else {
                        break;
                    };
                    self.execute_remote_shot(seat, molo_x, angle_deg, power01);
                    break;
                }
            }
        }
    }

    fn apply_online_snapshot(&mut self, raw: &str) {
        let Some(snap_shots) = online::snapshot_shot_count(raw) else {
            self.online_rejected += 1;
            return;
        };
        if snap_shots < self.state.shot_count {
            // Stale (an older shot already superseded locally).
            return;
        }
        // Drift is only meaningful for a shot this client simulated itself (not a rejoin).
        let simulated_here = self
            .online_wait
            .as_ref()
            .map(|w| w.shot_count == snap_shots)
            .unwrap_or(false);
        let local_matches = !simulated_here
            || (self.state.phase != MatchPhase::Moving
                && snap_shots == self.state.shot_count
                && online::encode_snapshot(&self.state) == raw);
        match online::apply_snapshot(&mut self.state, raw) {
            Ok(()) => {
                self.online_syncs += 1;
                if !local_matches {
                    self.online_drift += 1;
                }
                if self
                    .online_wait
                    .as_ref()
                    .map(|w| snap_shots >= w.shot_count)
                    .unwrap_or(true)
                {
                    self.online_wait = None;
                }
                self.pending_ai = None;
                self.remote_aim_power = 0.0;
                self.online_aim.reset();
                if !matches!(self.gesture, Gesture::Idle) || self.keyboard_aim_visible {
                    self.cancel_aim();
                }
            }
            Err(e) => {
                self.online_rejected += 1;
                platform::log(&format!("korona-online: snapshot rejected ({e})"));
            }
        }
    }

    fn execute_remote_shot(
        &mut self,
        seat: rules::Seat,
        molo_x: f32,
        angle_deg: f32,
        power01: f32,
    ) {
        if !(self.state.phase == MatchPhase::Aim || self.state.phase == MatchPhase::Teikkaus)
            || !self.online.accepts_remote(seat, self.state.active_seat)
        {
            self.online_rejected += 1;
            return;
        }
        let Some((x, a, p)) = online::sanitize_shot(molo_x, angle_deg, power01) else {
            self.online_rejected += 1;
            return;
        };
        self.cancel_aim();
        self.state.place_molo_norm(x);
        if self.state.execute_shot_polar(a, p).is_ok() {
            self.audio.play_cue_strike(p);
            self.strike_flash_t = 0.11;
            self.remote_aim_power = 0.0;
            self.online_wait = Some(SnapWait {
                shot_count: self.state.shot_count,
                settled_for: 0.0,
            });
        } else {
            self.online_rejected += 1;
        }
    }

    /// Per-frame outbound traffic: settled snapshot after own shots, and throttled aim previews.
    fn emit_online_frame(&mut self, preview_power: f32) {
        if !self.online.enabled {
            return;
        }
        let settled = self.state.phase != MatchPhase::Moving && !self.state.is_post_shot_busy();
        if self.online_emit_settle && settled {
            self.online_emit_settle = false;
            let snap = online::encode_snapshot(&self.state);
            if snap.len() < online::MAX_SNAPSHOT_BYTES {
                platform::online_emit(online::EMIT_SETTLED, 0.0, 0.0, 0.0, &snap);
            }
        }
        let aiming_phase =
            self.state.phase == MatchPhase::Aim || self.state.phase == MatchPhase::Teikkaus;
        if settled
            && aiming_phase
            && self.online_wait.is_none()
            && self.online_inbox.is_empty()
            && self.online.is_authority_for(self.state.active_seat)
        {
            let x = self.state.molo_norm_x;
            let a = self.state.aim_angle_deg;
            if self.online_aim.should_send(get_time(), x, a, preview_power) {
                platform::online_emit(online::EMIT_AIM, x, a, preview_power, "");
            }
        }
    }

    fn online_wait_text(&self) -> Option<String> {
        if !self.online.enabled || !self.match_started || self.overlay != Overlay::None {
            return None;
        }
        let aiming_phase =
            self.state.phase == MatchPhase::Aim || self.state.phase == MatchPhase::Teikkaus;
        if !aiming_phase || self.state.is_post_shot_busy() {
            return None;
        }
        if self.online_wait.is_some() || !self.online_inbox.is_empty() {
            return Some("Syncing shot…".to_owned());
        }
        let active = self.state.active_seat;
        if self.online.is_authority_for(active) {
            return None;
        }
        Some(format!("Waiting for {}…", self.online.seat_name(active)))
    }

    fn online_board_hash(&self) -> u32 {
        let snap = online::encode_snapshot(&self.state);
        let mut h: u32 = 0x811C_9DC5;
        for b in snap.bytes() {
            h ^= b as u32;
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    }

    fn publish_debug_state(&mut self, dark_mode: bool, status_strip_text: &str) {
        let screen = match self.overlay {
            Overlay::Setup => "setup",
            Overlay::Rules => "rules",
            Overlay::None => {
                if !self.match_started {
                    "setup"
                } else if self.state.phase == MatchPhase::GameOver {
                    "gameover"
                } else {
                    "game"
                }
            }
        };
        let phase = if !self.match_started {
            "setup"
        } else {
            self.state.phase.id_str()
        };

        let r_red = self.state.remaining_by_color(PieceColor::Red);
        let r_blk = self.state.remaining_by_color(PieceColor::Black);
        let r_gld = self.state.remaining_by_color(PieceColor::Gold);
        let r_grn = self.state.remaining_by_color(PieceColor::Green);
        let mpos = self.state.world.molo.pos;
        let cam_deg = (self.cam.angle_deg() * 10.0).round() / 10.0;

        let human_aiming = self.overlay == Overlay::None
            && self.can_human_shoot()
            && (matches!(self.gesture, Gesture::AimStick { .. }) || self.keyboard_aim_visible);
        let debug_power = match &self.gesture {
            Gesture::AimStick { power, .. } => *power,
            _ if self.keyboard_aim_visible || self.pending_ai.is_some() => self.state.aim_power,
            _ if self.online.enabled && self.remote_aim_power > 0.0 => self.remote_aim_power,
            _ => 0.0,
        };

        let mut s = String::with_capacity(576);
        s.push_str("{\"screen\":");
        push_json_str(&mut s, screen);
        s.push_str(",\"phase\":");
        push_json_str(&mut s, phase);
        s.push_str(&format!(
            ",\"activeSeat\":{},\"activeSeatName\":",
            self.state.active_seat as usize
        ));
        push_json_str(&mut s, self.state.active_seat.name());
        s.push_str(&format!(
            ",\"isHuman\":{},\"remaining\":{{\"red\":{r_red},\"black\":{r_blk},\"gold\":{r_gld},\"green\":{r_grn}}}",
            self.state.is_active_human()
        ));
        s.push_str(",\"physics\":");
        push_json_str(&mut s, self.state.config.physics_preset.id_str());
        s.push_str(",\"mode\":");
        push_json_str(&mut s, self.state.config.mode.id_str());
        s.push_str(",\"aiDifficulty\":");
        push_json_str(&mut s, self.state.config.ai_difficulty.label());
        s.push_str(&format!(
            ",\"playerLevel\":{},\"playerLevelLabel\":",
            self.state.config.player_level.number()
        ));
        push_json_str(&mut s, self.state.config.player_level.label());
        let (b_top_w, b_bot_w, b_left_h, b_right_h, b_min_y, b_max_y) = self
            .cam
            .board_screen_edges_for_viewport(screen_width(), screen_height());
        let b_mid_y = 0.5 * (b_min_y + b_max_y);
        let live_cam_mode = camera_mode_id(&self.state.config);
        let draft_cam_mode = camera_mode_id(&self.draft_config);
        let theme_id = theme_mode_id(self.theme_mode);
        s.push_str(&format!(
            ",\"matchStarted\":{},\"tipsDone\":{},\"themeMode\":",
            self.match_started, self.tips_done
        ));
        push_json_str(&mut s, theme_id);
        s.push_str(",\"cameraMode\":");
        push_json_str(&mut s, live_cam_mode);
        s.push_str(&format!(
            ",\"seats\":[{},{},{},{}]",
            self.state.config.seat_human[0],
            self.state.config.seat_human[1],
            self.state.config.seat_human[2],
            self.state.config.seat_human[3]
        ));
        s.push_str(&format!(
            ",\"rotateToShooter\":{},\"tabletopTilt\":{},\"tabletopActive\":{},\"orthoView\":{},\"cameraAngle\":{cam_deg:.1},\"cameraTilt\":{:.3},\"boardBounds\":{{\"topWidth\":{b_top_w:.1},\"bottomWidth\":{b_bot_w:.1},\"leftHeight\":{b_left_h:.1},\"rightHeight\":{b_right_h:.1},\"minY\":{b_min_y:.1},\"maxY\":{b_max_y:.1},\"centerY\":{b_mid_y:.1},\"screenH\":{:.1}}},\"shotCount\":{},\"moloNormX\":{:.4},\"moloPos\":[{:.4},{:.4}]",
            self.state.config.rotate_to_shooter,
            self.state.config.tabletop_tilt,
            self.state.is_tabletop_active(),
            self.state.config.ortho_view,
            self.cam.tilt_sign(),
            screen_height(),
            self.state.shot_count,
            self.state.molo_norm_x,
            mpos.x,
            mpos.y
        ));
        let ms = self
            .cam
            .board_to_screen(self.state.world.molo.pos, MOLO_HEIGHT * 0.5);
        s.push_str(&format!(",\"moloScreen\":[{:.1},{:.1}]", ms.x, ms.y));
        let corner = BOARD_OUTER * 0.5;
        let pts: Vec<String> = POCKETS
            .iter()
            .map(|p| {
                let c = self.cam.board_to_screen(*p, 0.0);
                let o = self.cam.board_to_screen(p.signum() * corner, 0.0);
                format!("[{:.1},{:.1},{:.1},{:.1}]", c.x, c.y, o.x, o.y)
            })
            .collect();
        s.push_str(&format!(",\"pocketScreen\":[{}]", pts.join(",")));
        s.push_str(&format!(
            ",\"pocketRailClearMm\":{:.2}",
            self.cam.pocket_rail_clearance() * 1000.0
        ));
        s.push_str(&format!(
            ",\"aiming\":{},\"aimPower\":{:.4},\"aimAngleDeg\":{:.2}",
            human_aiming, debug_power, self.state.aim_angle_deg
        ));
        let (guide_end, max_trace, ring) = aim_guide_extent(&self.state, self.state.aim_angle_deg);
        s.push_str(&format!(
            ",\"aimGuideEnd\":{guide_end:.4},\"aimMaxTrace\":{max_trace:.4},\"aimTargetRing\":{ring}"
        ));
        s.push_str(&format!(
            ",\"debt\":[{},{},{},{}],\"mummoCount\":{},\"muted\":{},\"volume\":{:.2},\"darkMode\":{}",
            self.state.debt[0],
            self.state.debt[1],
            self.state.debt[2],
            self.state.debt[3],
            self.state.mummos.len(),
            self.audio.muted,
            self.audio.volume,
            dark_mode
        ));
        s.push_str(",\"draft\":{\"mode\":");
        push_json_str(&mut s, self.draft_config.mode.id_str());
        s.push_str(",\"physics\":");
        push_json_str(&mut s, self.draft_config.physics_preset.id_str());
        s.push_str(",\"ai\":");
        push_json_str(&mut s, self.draft_config.ai_difficulty.label());
        s.push_str(&format!(
            ",\"playerLevel\":{},\"playerLevelLabel\":",
            self.draft_config.player_level.number()
        ));
        push_json_str(&mut s, self.draft_config.player_level.label());
        s.push_str(",\"cameraMode\":");
        push_json_str(&mut s, draft_cam_mode);
        s.push_str(&format!(
            ",\"rotate\":{},\"tabletop\":{},\"ortho\":{},\"seats\":[{},{},{},{}]}}",
            self.draft_config.rotate_to_shooter,
            self.draft_config.tabletop_tilt,
            self.draft_config.ortho_view,
            self.draft_config.seat_human[0],
            self.draft_config.seat_human[1],
            self.draft_config.seat_human[2],
            self.draft_config.seat_human[3]
        ));
        if let Some(w) = self.state.winner_side {
            s.push_str(&format!(",\"winnerSide\":{w}"));
        } else {
            s.push_str(",\"winnerSide\":null");
        }
        s.push_str(",\"hint\":");
        if let Some((_, h)) = self.active_coach_hint() {
            push_json_str(&mut s, h);
        } else {
            s.push_str("null");
        }
        s.push_str(",\"banner\":");
        if self.state.last_result.is_empty() {
            s.push_str("null");
        } else {
            push_json_str(&mut s, &self.state.last_result);
        }
        s.push_str(",\"popupBanner\":");
        if let Some((b, _, _)) = self.state.active_banner() {
            push_json_str(&mut s, b);
        } else {
            s.push_str("null");
        }
        s.push_str(&format!(
            ",\"postShotBlocking\":{},\"aiDelayS\":{}",
            self.state.is_post_shot_busy(),
            AI_AIM_DURATION_S
        ));
        s.push_str(",\"status\":");
        push_json_str(&mut s, status_strip_text);
        if self.online.enabled {
            let active = self.state.active_seat;
            s.push_str(&format!(
                ",\"online\":{{\"enabled\":true,\"localSeat\":{},\"isHost\":{},\"authority\":{},\"localTurn\":{},\"waiting\":{},\"inbox\":{},\"syncs\":{},\"drift\":{},\"rejected\":{},\"aiSeats\":[{},{},{},{}],\"boardHash\":{}}}",
                self.online.local_seat as usize,
                self.online.is_host,
                self.online.is_authority_for(active),
                self.can_human_shoot(),
                self.online_wait.is_some(),
                self.online_inbox.len(),
                self.online_syncs,
                self.online_drift,
                self.online_rejected,
                self.online.seat_is_ai[0],
                self.online.seat_is_ai[1],
                self.online.seat_is_ai[2],
                self.online.seat_is_ai[3],
                self.online_board_hash()
            ));
        } else {
            s.push_str(",\"online\":null");
        }
        s.push('}');

        if self.debug_enabled || s != self.last_published_state {
            platform::publish_state(&s);
            self.last_published_state = s;
        }
    }
}

fn point_to_segment_dist(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-5 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn load_tips_done() -> bool {
    platform::store_get(TIPS_DONE_KEY)
        .map(|v| {
            let t = v.trim();
            !t.is_empty() && t != "0" && t != "false"
        })
        .unwrap_or(false)
}

fn camera_mode_id(cfg: &MatchConfig) -> &'static str {
    if cfg.tabletop_tilt {
        "tabletop"
    } else if cfg.rotate_to_shooter {
        "rotate"
    } else {
        "fixed"
    }
}

fn theme_mode_id(mode: i32) -> &'static str {
    match mode {
        1 => "light",
        2 => "dark",
        _ => "system",
    }
}

fn theme_mode_from_str(s: &str) -> i32 {
    match s.trim() {
        "light" => 1,
        "dark" => 2,
        _ => 0,
    }
}

fn parse_seats(raw: &str) -> Option<[bool; 4]> {
    let trimmed = raw.trim();
    if trimmed.len() == 4 && trimmed.bytes().all(|b| b == b'0' || b == b'1') {
        let mut out = [false; 4];
        for (i, b) in trimmed.bytes().enumerate() {
            out[i] = b == b'1';
        }
        return Some(out);
    }
    None
}

fn parse_prefs(raw: &str) -> (MatchConfig, bool, f32, i32) {
    let mut cfg = MatchConfig::default();
    let mut saved_seats: Option<[bool; 4]> = None;
    let mut muted = false;
    let mut volume = 0.8_f32;
    let mut theme_mode = 0_i32;

    for line in raw.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "mode" => {
                cfg.mode = match v.trim() {
                    "4p_partners" => GameMode::FourPartners,
                    "4p_ffa" => GameMode::FourFfa,
                    _ => GameMode::TwoPlayer,
                };
            }
            "seats" => {
                saved_seats = parse_seats(v);
            }
            "ai" => {
                cfg.ai_difficulty = AiDifficulty::from_label(v.trim());
            }
            "playerLevel" => {
                cfg.player_level = PlayerLevel::from_pref(v);
            }
            "physics" => {
                cfg.physics_preset = if v.trim() == "forgiving" {
                    PhysicsPreset::Forgiving
                } else {
                    PhysicsPreset::Realistic
                };
            }
            "rotate" => {
                cfg.rotate_to_shooter = v.trim() != "0";
            }
            "tabletop" => {
                cfg.tabletop_tilt = v.trim() == "1";
            }
            "ortho" => {
                cfg.ortho_view = v.trim() == "1";
            }
            "muted" => {
                muted = v.trim() == "1";
            }
            "volume" => {
                if let Ok(n) = v.trim().parse::<f32>() {
                    volume = if n > 1.0 {
                        (n / 100.0).clamp(0.0, 1.0)
                    } else {
                        n.clamp(0.0, 1.0)
                    };
                }
            }
            "theme" => {
                theme_mode = theme_mode_from_str(v);
            }
            _ => {}
        }
    }
    cfg.seat_human = saved_seats.unwrap_or_else(|| cfg.mode.default_human_seats());
    (cfg, muted, volume, theme_mode)
}

fn format_prefs(cfg: &MatchConfig, muted: bool, volume: f32, theme_mode: i32) -> String {
    let seats: String = cfg
        .seat_human
        .iter()
        .map(|&h| if h { '1' } else { '0' })
        .collect();
    let vol_pct = (volume.clamp(0.0, 1.0) * 100.0).round() as i32;
    format!(
        "mode={}\nseats={seats}\nai={}\nplayerLevel={}\nphysics={}\nrotate={}\ntabletop={}\northo={}\nmuted={}\nvolume={vol_pct}\ntheme={}\n",
        cfg.mode.id_str(),
        cfg.ai_difficulty.label(),
        cfg.player_level.number(),
        cfg.physics_preset.id_str(),
        if cfg.rotate_to_shooter { 1 } else { 0 },
        if cfg.tabletop_tilt { 1 } else { 0 },
        if cfg.ortho_view { 1 } else { 0 },
        if muted { 1 } else { 0 },
        theme_mode_id(theme_mode)
    )
}

fn load_prefs() -> (MatchConfig, bool, f32, i32) {
    if let Some(raw) = platform::store_get(PREFS_KEY) {
        parse_prefs(&raw)
    } else {
        (MatchConfig::default(), false, 0.8, 0)
    }
}

fn save_prefs(cfg: &MatchConfig, muted: bool, volume: f32, theme_mode: i32) {
    let data = format_prefs(cfg, muted, volume, theme_mode);
    platform::store_set(PREFS_KEY, &data);
}

#[macroquad::main(window_conf)]
async fn main() {
    let mut app = App::new();
    let mut signaled_ready = false;

    loop {
        let dt = get_frame_time().clamp(0.001, 0.05);
        let dark_mode = platform::dark_mode();
        let reduced_motion = platform::reduced_motion();

        // 1. Drain accessibility DOM actions, audio/theme updates, & `?debug=1` commands.
        if let Some((muted, volume)) = platform::take_audio_update() {
            let changed = app.audio.muted != muted || (app.audio.volume - volume).abs() > 0.005;
            app.audio.muted = muted;
            app.audio.set_volume(volume);
            if changed {
                app.persist_current_prefs();
            }
        }
        if let Some(theme_mode) = platform::take_theme_update() {
            if app.theme_mode != theme_mode {
                app.theme_mode = theme_mode;
                app.persist_current_prefs();
            }
        }
        app.process_online_cmds();
        app.pump_online_inbox(dt);
        for (code, arg) in platform::take_actions() {
            if let Some(act) = UiAction::from_code(code, arg) {
                app.apply_action(act, reduced_motion);
            }
        }
        app.process_debug_cmds(reduced_motion);

        // 2. Handle keyboard, touch/mouse gestures, AI turns, and 240 Hz physics steps.
        app.sync_turn_coach_state();
        app.handle_keyboard(dt, reduced_motion);
        app.handle_pointer(reduced_motion);
        app.update_ai(dt);

        let step_audio = app.state.step_frame(dt);
        if app.state.is_in_teikkaus() {
            app.state.world.report.recent_drops.retain(|ev| ev.is_molo);
        }
        app.renderer
            .ingest_drops(&mut app.state.world.report.recent_drops, reduced_motion);
        app.renderer.tick(dt);
        app.audio.tick(dt, step_audio);
        app.sync_turn_coach_state();
        let preview_power = match &app.gesture {
            Gesture::AimStick { power, .. } => *power,
            _ if app.keyboard_aim_visible || app.pending_ai.is_some() => app.state.aim_power,
            _ => 0.0,
        };
        app.emit_online_frame(preview_power);

        if app.strike_flash_t > 0.0 {
            app.strike_flash_t = (app.strike_flash_t - dt).max(0.0);
        }

        // 3. Update 3D camera: fixed on human's side unless multi-side pass-and-play with Rotate On.
        let snap_cam = reduced_motion || !app.camera_should_rotate();
        app.cam.set_ortho(app.active_camera_ortho());
        app.cam.update_with_tilt(
            app.active_camera_seat(),
            app.active_camera_tilt(),
            snap_cam,
            dt,
        );

        // 4. Render 3D birch board, discs, molo, aim guide, and tapered cue stick.
        let (stick_power, stick_clamped, over_cancel, pointer_aiming) = match &app.gesture {
            Gesture::AimStick {
                power,
                clamped,
                over_cancel,
                ..
            } => (Some(*power), *clamped, *over_cancel, true),
            _ => (None, false, false, false),
        };

        let in_play_aim = app.overlay == Overlay::None
            && !app.state.is_post_shot_busy()
            && (app.state.phase == MatchPhase::Aim || app.state.phase == MatchPhase::Teikkaus);
        let human_aiming =
            in_play_aim && app.can_human_shoot() && (pointer_aiming || app.keyboard_aim_visible);
        let remote_turn = app.online.enabled
            && app.match_started
            && app.online_wait.is_none()
            && app.online_inbox.is_empty()
            && !app.online.is_authority_for(app.state.active_seat);
        let show_stick =
            in_play_aim && (app.can_human_shoot() || app.pending_ai.is_some() || remote_turn);
        let show_aim = in_play_aim
            && (human_aiming
                || app.pending_ai.is_some()
                || (remote_turn && app.remote_aim_power > 0.02));
        let aim_clamped = (pointer_aiming && stick_clamped)
            || (app.keyboard_aim_visible && app.keyboard_aim_clamped);
        let eff_power = stick_power.unwrap_or(app.state.aim_power);

        let show_slide_arrows = app.overlay == Overlay::None
            && app.can_human_shoot()
            && matches!(app.gesture, Gesture::Idle | Gesture::DragMolo { .. })
            && !app.keyboard_aim_visible;

        let aim_vis = AimVisual {
            show_stick,
            show_aim,
            aim_clamped,
            aim_angle_deg: app.state.aim_angle_deg,
            power01: eff_power,
            show_slide_arrows,
            strike_flash_t: app.strike_flash_t,
            reduced_motion,
            state: &app.state,
        };
        app.renderer.draw(&app.cam, dark_mode, aim_vis);

        // 5. Render 2D phone-first HUD & active modal overlay, then sync `#a11y-controls` & debug state.
        let (mx, my) = mouse_position();
        let hover_pos = if touches().is_empty() {
            Some(vec2(mx, my))
        } else {
            None
        };
        let molo_screen = if app.state.world.molo.visible {
            Some(
                app.cam
                    .board_to_screen(app.state.world.molo.pos, MOLO_HEIGHT * 0.5),
            )
        } else {
            None
        };
        let stick_screen = if show_stick && app.state.world.molo.visible {
            let (tip3, butt3) = cue_stick_world_endpoints(
                &app.state,
                app.state.aim_angle_deg,
                eff_power,
                show_aim,
                app.strike_flash_t,
            );
            let tip_s = app.cam.world3_to_screen(tip3);
            let butt_s = app.cam.world3_to_screen(butt3);
            Some(tip_s.lerp(butt_s, 0.42))
        } else {
            None
        };
        let coach_hint = app.active_coach_hint();
        let (local_status_text, status_strip_warn) =
            app.status_strip_info(human_aiming, aim_clamped, over_cancel);
        let online_status = app.online_wait_text();
        let status_strip_text: &str = online_status.as_deref().unwrap_or(local_status_text);

        let ui_ctx = UiContext {
            state: &app.state,
            draft_config: &app.draft_config,
            overlay: app.overlay,
            muted: app.audio.muted,
            dark_mode,
            tips_done: app.tips_done,
            aiming: human_aiming,
            aim_power: eff_power,
            show_power_bar: show_aim,
            over_cancel,
            molo_screen,
            stick_screen,
            coach_hint,
            status_strip_text,
            status_strip_warn,
            seat_names: if app.online.enabled {
                Some(&app.online.names)
            } else {
                None
            },
            hover_pos,
            focused_action: platform::focused(),
        };
        app.ui.draw(&ui_ctx);
        app.ui.sync_a11y(&ui_ctx);
        app.publish_debug_state(dark_mode, status_strip_text);

        // Signal `korona_ready()` right as the first full 3D + UI frame renders, then decode WebAudio buffers.
        if !signaled_ready {
            signaled_ready = true;
            platform::ready();
        }

        next_frame().await;
        app.audio.ensure_loaded().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_roundtrip_all_settings_and_seat_order() {
        let mut cfg = MatchConfig {
            mode: GameMode::FourPartners,
            seat_human: [true, true, false, true],
            ai_difficulty: AiDifficulty::Expert,
            player_level: PlayerLevel::Club,
            physics_preset: PhysicsPreset::Forgiving,
            rotate_to_shooter: false,
            tabletop_tilt: false,
            ortho_view: true,
        };
        let raw = format_prefs(&cfg, true, 0.35, 2);
        let (loaded, muted, vol, theme) = parse_prefs(&raw);
        assert_eq!(loaded.mode, GameMode::FourPartners);
        assert_eq!(loaded.seat_human, [true, true, false, true]);
        assert_eq!(loaded.ai_difficulty, AiDifficulty::Expert);
        assert_eq!(loaded.player_level, PlayerLevel::Club);
        assert_eq!(loaded.physics_preset, PhysicsPreset::Forgiving);
        assert!(!loaded.rotate_to_shooter);
        assert!(!loaded.tabletop_tilt);
        assert!(loaded.ortho_view);
        assert!(muted);
        assert!((vol - 0.35).abs() < 0.01);
        assert_eq!(theme, 2);

        // Order independence: seats before mode must still be preserved.
        let reversed = "seats=1010\nmode=2p\nplayerLevel=5\ntabletop=1\nrotate=0\n";
        let (loaded2, muted2, vol2, theme2) = parse_prefs(reversed);
        assert_eq!(loaded2.mode, GameMode::TwoPlayer);
        assert_eq!(loaded2.seat_human, [true, false, true, false]);
        assert_eq!(loaded2.player_level, PlayerLevel::Expert);
        assert!(loaded2.tabletop_tilt);
        assert!(loaded2.tabletop_active());
        assert!(!muted2);
        assert!((vol2 - 0.8).abs() < 0.01);
        assert_eq!(theme2, 0);

        // Legacy v0.1.16/v0.1.17 prefs without playerLevel/seats/volume/theme stay backward compatible.
        let legacy =
            "mode=4p_ffa\nai=Hard\nphysics=forgiving\nrotate=0\ntabletop=0\northo=1\nmuted=1\n";
        let (loaded3, muted3, vol3, theme3) = parse_prefs(legacy);
        assert_eq!(loaded3.mode, GameMode::FourFfa);
        assert_eq!(loaded3.seat_human, [true, false, false, false]);
        assert_eq!(loaded3.ai_difficulty, AiDifficulty::Hard);
        assert_eq!(loaded3.player_level, PlayerLevel::Rookie);
        assert_eq!(loaded3.physics_preset, PhysicsPreset::Forgiving);
        assert!(!loaded3.rotate_to_shooter);
        assert!(loaded3.ortho_view);
        assert!(muted3);
        assert!((vol3 - 0.8).abs() < 0.01);
        assert_eq!(theme3, 0);

        // Invalid playerLevel values fall back safely to Rookie (1).
        for bad in [
            "playerLevel=0\n",
            "playerLevel=6\n",
            "playerLevel=bogus\n",
            "playerLevel=\n",
        ] {
            let (cfg_bad, _, _, _) = parse_prefs(bad);
            assert_eq!(cfg_bad.player_level, PlayerLevel::Rookie, "bad={bad:?}");
        }

        cfg.tabletop_tilt = true;
        assert_eq!(camera_mode_id(&cfg), "tabletop");
        cfg.tabletop_tilt = false;
        cfg.rotate_to_shooter = true;
        assert_eq!(camera_mode_id(&cfg), "rotate");
        cfg.rotate_to_shooter = false;
        assert_eq!(camera_mode_id(&cfg), "fixed");
    }
}
