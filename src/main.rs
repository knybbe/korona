//! Korona (v0.1.0 Preview) — Finnish wooden disc table game in Rust + macroquad 0.4.16.

mod ai;
mod audio;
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
use macroquad::window::{next_frame, Conf};
use physics::{PhysicsPreset, BASELINE_HALF_SPAN, BASELINE_OFFSET, MOLO_HEIGHT};
use platform::{push_json_str, DebugCmd};
use render::{AimVisual, BoardCamera, BoardRenderer};
use rules::{AiDifficulty, GameMode, MatchConfig, MatchPhase, MatchState, PieceColor, Rng};
use ui::{Overlay, UiAction, UiContext, UiSystem};

const PREFS_KEY: &str = "korona-prefs-v1";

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
    NearMolo {
        start_screen: Vec2,
        start_local: Vec2,
        start_norm_x: f32,
        samples: Vec<(f64, Vec2)>,
    },
    SlideBaseline {
        grab_offset_x: f32,
    },
    ForwardSwipe {
        start_local: Vec2,
        samples: Vec<(f64, Vec2)>,
        live_power: f32,
        cancelled: bool,
    },
    PullBack {
        live_power: f32,
        cancelled: bool,
    },
}

#[derive(Clone, Copy, Debug)]
enum PointerEv {
    Down(Vec2),
    Move(Vec2),
    Up(Vec2),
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
    gesture: Gesture,
    input_sub: usize,
    collector: InputCollector,
    keyboard_aim_visible: bool,
    strike_flash_t: f32,
    pending_ai: Option<PendingAi>,
    last_published_state: String,
    debug_enabled: bool,
}

impl App {
    fn new() -> Self {
        simulate_mouse_with_touch(false);
        let input_sub = register_input_subscriber();
        let (draft_config, muted) = load_prefs();
        let state = MatchState::new(draft_config.clone());
        let seed_init = ((get_time() * 1_000_000.0) as u64) ^ 0xA5A5_5A5A_F0F0_0F0F;
        let debug_enabled = platform::query_int("debug") == Some(1);

        let mut cam = BoardCamera::default();
        cam.snap_to_seat(state.active_seat);

        Self {
            state,
            draft_config,
            overlay: Overlay::Setup,
            rules_from_setup: true,
            match_started: false,
            rng: Rng::new(seed_init),
            cam,
            renderer: BoardRenderer::new(),
            ui: UiSystem::new(),
            audio: AudioSystem::new(muted),
            gesture: Gesture::Idle,
            input_sub,
            collector: InputCollector::default(),
            keyboard_aim_visible: false,
            strike_flash_t: 0.0,
            pending_ai: None,
            last_published_state: String::new(),
            debug_enabled,
        }
    }

    fn apply_action(&mut self, action: UiAction, reduced_motion: bool) {
        match action {
            UiAction::SetMode(m) => {
                if self.draft_config.mode != m {
                    self.draft_config.mode = m;
                    self.draft_config.seat_human = m.default_human_seats();
                    save_prefs(&self.draft_config, self.audio.muted);
                    // Preview the selected mode's rack live on the 3D board behind Setup!
                    if !self.match_started {
                        self.state = MatchState::new(self.draft_config.clone());
                        self.cam.snap_to_seat(self.state.active_seat);
                    }
                }
            }
            UiAction::ToggleSeat(seat) => {
                let idx = seat as usize;
                self.draft_config.seat_human[idx] = !self.draft_config.seat_human[idx];
                save_prefs(&self.draft_config, self.audio.muted);
            }
            UiAction::SetAi(diff) => {
                self.draft_config.ai_difficulty = diff;
                save_prefs(&self.draft_config, self.audio.muted);
            }
            UiAction::SetPhysics(preset) => {
                self.draft_config.physics_preset = preset;
                save_prefs(&self.draft_config, self.audio.muted);
            }
            UiAction::StartMatch => {
                save_prefs(&self.draft_config, self.audio.muted);
                self.state = MatchState::new(self.draft_config.clone());
                self.match_started = true;
                self.overlay = Overlay::None;
                self.pending_ai = None;
                self.keyboard_aim_visible = false;
                if reduced_motion {
                    self.cam.snap_to_seat(self.state.active_seat);
                }
            }
            UiAction::PlayAgain => {
                self.state = MatchState::new(self.state.config.clone());
                self.match_started = true;
                self.overlay = Overlay::None;
                self.pending_ai = None;
                self.keyboard_aim_visible = false;
                if reduced_motion {
                    self.cam.snap_to_seat(self.state.active_seat);
                }
            }
            UiAction::OpenRules => {
                self.rules_from_setup = self.overlay == Overlay::Setup;
                self.overlay = Overlay::Rules;
                self.ui.rules_scroll = 0.0;
                self.gesture = Gesture::Idle;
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
                self.gesture = Gesture::Idle;
            }
            UiAction::ToggleMute => {
                self.audio.muted = !self.audio.muted;
                save_prefs(&self.draft_config, self.audio.muted);
            }
            UiAction::OpenSetup => {
                self.draft_config = self.state.config.clone();
                self.overlay = Overlay::Setup;
                self.gesture = Gesture::Idle;
            }
            UiAction::SkipTeikkaus => {
                self.pending_ai = None;
                self.state.skip_teikkaus();
                if reduced_motion {
                    self.cam.snap_to_seat(self.state.active_seat);
                }
            }
            UiAction::KeyboardShoot => {
                if self.overlay == Overlay::None && self.can_human_shoot() {
                    self.fire_shot(self.state.aim_angle_deg, self.state.aim_power);
                }
            }
        }
    }

    fn process_debug_cmds(&mut self, reduced_motion: bool) {
        for cmd in platform::take_debug_cmds() {
            match cmd {
                DebugCmd::SetSeed { seed } => {
                    self.rng.reseed(seed);
                }
                DebugCmd::SkipTeikkaus => {
                    if self.overlay == Overlay::Setup {
                        self.state = MatchState::new(self.draft_config.clone());
                        self.match_started = true;
                        self.overlay = Overlay::None;
                    }
                    self.pending_ai = None;
                    self.state.skip_teikkaus();
                    self.cam.snap_to_seat(self.state.active_seat);
                }
                DebugCmd::MoveMolo { norm_x } => {
                    self.pending_ai = None;
                    self.state.place_molo_norm(norm_x);
                }
                DebugCmd::Shoot { angle_deg, power01 } => {
                    if self.overlay == Overlay::Rules {
                        self.overlay = Overlay::None;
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
            }
        }
    }

    fn can_human_shoot(&self) -> bool {
        (self.state.phase == MatchPhase::Aim || self.state.phase == MatchPhase::Teikkaus)
            && self.state.is_active_human()
    }

    fn fire_shot(&mut self, angle_deg: f32, power01: f32) {
        let p = power01.clamp(0.06, 1.0);
        if self.state.execute_shot_polar(angle_deg, p).is_ok() {
            self.audio.play_cue_strike(p);
            self.strike_flash_t = 0.11;
            self.keyboard_aim_visible = false;
            self.gesture = Gesture::Idle;
        }
    }

    fn handle_keyboard(&mut self, dt: f32, reduced_motion: bool) {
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
            } else if !matches!(self.gesture, Gesture::Idle) {
                self.gesture = Gesture::Idle;
            }
            return;
        }

        match self.overlay {
            Overlay::Rules => {
                let speed = 260.0 * dt;
                if is_key_down(KeyCode::Down) || is_key_down(KeyCode::S) {
                    self.ui.scroll_rules(speed);
                }
                if is_key_down(KeyCode::Up) || is_key_down(KeyCode::W) {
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
                if platform::focused().is_none()
                    && (is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space))
                {
                    self.apply_action(UiAction::StartMatch, reduced_motion);
                }
            }
            Overlay::None => {
                if self.state.phase == MatchPhase::GameOver {
                    if platform::focused().is_none()
                        && (is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space))
                    {
                        self.apply_action(UiAction::PlayAgain, reduced_motion);
                    }
                    return;
                }

                if !self.can_human_shoot() {
                    return;
                }

                let fine = if is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift) {
                    0.26
                } else {
                    1.0
                };

                // Baseline molo slide: A / D or Left / Right
                let mut slide = 0.0_f32;
                if is_key_down(KeyCode::A) || is_key_down(KeyCode::Left) {
                    slide -= 1.0;
                }
                if is_key_down(KeyCode::D) || is_key_down(KeyCode::Right) {
                    slide += 1.0;
                }
                if slide != 0.0 {
                    let next_norm = self.state.molo_norm_x + slide * 1.15 * fine * dt;
                    self.state.place_molo_norm(next_norm);
                    self.keyboard_aim_visible = true;
                }

                // Aim angle: Q / E or [ / ]
                let mut turn = 0.0_f32;
                if is_key_down(KeyCode::Q) || is_key_down(KeyCode::LeftBracket) {
                    turn -= 1.0;
                }
                if is_key_down(KeyCode::E) || is_key_down(KeyCode::RightBracket) {
                    turn += 1.0;
                }
                if turn != 0.0 {
                    self.state.aim_angle_deg =
                        (self.state.aim_angle_deg + turn * 58.0 * fine * dt).clamp(-84.0, 84.0);
                    self.keyboard_aim_visible = true;
                }

                // Power: W / S or Up / Down
                let mut pow_delta = 0.0_f32;
                if is_key_down(KeyCode::W) || is_key_down(KeyCode::Up) {
                    pow_delta += 1.0;
                }
                if is_key_down(KeyCode::S) || is_key_down(KeyCode::Down) {
                    pow_delta -= 1.0;
                }
                if pow_delta != 0.0 {
                    self.state.aim_power =
                        (self.state.aim_power + pow_delta * 0.68 * fine * dt).clamp(0.08, 1.0);
                    self.keyboard_aim_visible = true;
                }

                // Strike: Space or Enter (when no DOM a11y button is focused, avoiding double trigger)
                if platform::focused().is_none()
                    && (is_key_pressed(KeyCode::Space) || is_key_pressed(KeyCode::Enter))
                {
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
        let events: Vec<PointerEv> = self.collector.events.drain(..).collect();
        let base_now = get_time();

        for (ev_idx, ev) in events.iter().copied().enumerate() {
            // Monotonic micro-offset so multi-event bursts within one frame still compute velocity.
            let now = base_now + (ev_idx as f64) * 0.008;
            match ev {
                PointerEv::Cancel => {
                    self.gesture = Gesture::Idle;
                }
                PointerEv::Down(p_screen) => {
                    self.on_pointer_down(p_screen, now, reduced_motion);
                }
                PointerEv::Move(p_screen) => {
                    self.on_pointer_move(p_screen, now);
                }
                PointerEv::Up(p_screen) => {
                    self.on_pointer_move(p_screen, now);
                    self.on_pointer_up();
                }
            }
        }
    }

    fn on_pointer_down(&mut self, p_screen: Vec2, now: f64, reduced_motion: bool) {
        // 1. Check UI hit zones first.
        if let Some(action) = self.ui.hit_test(p_screen) {
            self.apply_action(action, reduced_motion);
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

        // 3. Board molo slide & swipe-to-shoot gestures on human turn.
        if self.overlay == Overlay::None
            && self.can_human_shoot()
            && !self
                .ui
                .point_in_any_chrome(p_screen, self.overlay, self.state.phase)
        {
            if let Some(b_world) = self.cam.screen_to_board(p_screen, MOLO_HEIGHT * 0.5) {
                let seat = self.state.active_seat;
                let b_local = seat.world_to_local(b_world);
                let molo_local = seat.world_to_local(self.state.world.molo.pos);
                let molo_screen = self
                    .cam
                    .board_to_screen(self.state.world.molo.pos, MOLO_HEIGHT * 0.5);

                let near_molo = p_screen.distance(molo_screen) <= 72.0
                    || ((b_local.x - molo_local.x).abs() <= 0.095
                        && b_local.y <= -BASELINE_OFFSET + 0.075
                        && b_local.y >= -0.66);

                if near_molo {
                    self.gesture = Gesture::NearMolo {
                        start_screen: p_screen,
                        start_local: b_local,
                        start_norm_x: self.state.molo_norm_x,
                        samples: vec![(now, b_local)],
                    };
                } else if (b_local.y - (-BASELINE_OFFSET)).abs() <= 0.080
                    && b_local.x.abs() <= BASELINE_HALF_SPAN + 0.09
                {
                    self.state.place_molo_norm(b_local.x / BASELINE_HALF_SPAN);
                    self.gesture = Gesture::SlideBaseline { grab_offset_x: 0.0 };
                }
            }
        }
    }

    fn on_pointer_move(&mut self, p_screen: Vec2, now: f64) {
        match &mut self.gesture {
            Gesture::Idle | Gesture::ConsumedUi => {}
            Gesture::RulesDrag { last_y } => {
                let dy = *last_y - p_screen.y;
                *last_y = p_screen.y;
                self.ui.scroll_rules(dy);
            }
            Gesture::SlideBaseline { grab_offset_x } => {
                if let Some(b_world) = self.cam.screen_to_board(p_screen, MOLO_HEIGHT * 0.5) {
                    let b_local = self.state.active_seat.world_to_local(b_world);
                    let target_x = b_local.x + *grab_offset_x;
                    self.state.place_molo_norm(target_x / BASELINE_HALF_SPAN);
                }
            }
            Gesture::NearMolo {
                start_screen,
                start_local,
                start_norm_x,
                samples,
            } => {
                if let Some(b_world) = self.cam.screen_to_board(p_screen, MOLO_HEIGHT * 0.5) {
                    let curr_local = self.state.active_seat.world_to_local(b_world);
                    push_swipe_sample(samples, now, curr_local);
                    let d_px = p_screen - *start_screen;
                    let d_loc = curr_local - *start_local;

                    if d_px.length() >= 7.0 {
                        if d_loc.y > 0.015 && d_loc.y > d_loc.x.abs() * 0.40 {
                            let s_loc = *start_local;
                            let cloned = samples.clone();
                            let (pow, canc, ang) = compute_forward_swipe(
                                &self.state,
                                s_loc,
                                curr_local,
                                &cloned,
                            );
                            self.state.aim_angle_deg = ang;
                            if !canc {
                                self.state.aim_power = pow;
                            }
                            self.gesture = Gesture::ForwardSwipe {
                                start_local: s_loc,
                                samples: cloned,
                                live_power: pow,
                                cancelled: canc,
                            };
                        } else if d_loc.y < -0.022 && d_px.y > 25.0 {
                            let (pow, canc, ang) = compute_pull_back(&self.state, curr_local);
                            self.state.aim_angle_deg = ang;
                            if !canc {
                                self.state.aim_power = pow;
                            }
                            self.gesture = Gesture::PullBack {
                                live_power: pow,
                                cancelled: canc,
                            };
                        } else if d_loc.x.abs() > 0.010 && curr_local.y < -BASELINE_OFFSET + 0.055 {
                            let grab = *start_norm_x * BASELINE_HALF_SPAN - start_local.x;
                            self.state
                                .place_molo_norm((curr_local.x + grab) / BASELINE_HALF_SPAN);
                            self.gesture = Gesture::SlideBaseline {
                                grab_offset_x: grab,
                            };
                        }
                    }
                }
            }
            Gesture::ForwardSwipe {
                start_local,
                samples,
                live_power,
                cancelled,
            } => {
                if let Some(b_world) = self.cam.screen_to_board(p_screen, MOLO_HEIGHT * 0.5) {
                    let curr_local = self.state.active_seat.world_to_local(b_world);
                    push_swipe_sample(samples, now, curr_local);
                    let (pow, canc, ang) =
                        compute_forward_swipe(&self.state, *start_local, curr_local, samples);
                    *live_power = pow;
                    *cancelled = canc;
                    if !canc {
                        self.state.aim_angle_deg = ang;
                        self.state.aim_power = pow;
                    }
                }
            }
            Gesture::PullBack {
                live_power,
                cancelled,
            } => {
                if let Some(b_world) = self.cam.screen_to_board(p_screen, MOLO_HEIGHT * 0.5) {
                    let curr_local = self.state.active_seat.world_to_local(b_world);
                    let (pow, canc, ang) = compute_pull_back(&self.state, curr_local);
                    *live_power = pow;
                    *cancelled = canc;
                    if !canc {
                        self.state.aim_angle_deg = ang;
                        self.state.aim_power = pow;
                    }
                }
            }
        }
    }

    fn on_pointer_up(&mut self) {
        let finished = std::mem::replace(&mut self.gesture, Gesture::Idle);
        match finished {
            Gesture::ForwardSwipe {
                live_power,
                cancelled,
                ..
            }
            | Gesture::PullBack {
                live_power,
                cancelled,
            } => {
                if !cancelled && live_power >= 0.06 && self.can_human_shoot() {
                    self.fire_shot(self.state.aim_angle_deg, live_power);
                }
            }
            _ => {}
        }
    }

    fn update_ai(&mut self, dt: f32, reduced_motion: bool) {
        if self.overlay != Overlay::None {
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
            let total = if reduced_motion { 0.10 } else { 0.46 };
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
            let nx = ai_state.start_norm_x + (ai_state.plan.norm_x - ai_state.start_norm_x) * progress;
            self.state.place_molo_norm(nx);
            self.state.aim_angle_deg = ai_state.plan.angle_deg;
            self.state.aim_power = ai_state.plan.power01 * progress;

            if ai_state.timer <= 0.0 {
                self.state.place_molo_norm(ai_state.plan.norm_x);
                self.fire_shot(ai_state.plan.angle_deg, ai_state.plan.power01);
            } else {
                self.pending_ai = Some(ai_state);
            }
        }
    }

    fn publish_debug_state(&mut self, dark_mode: bool) {
        let screen = match self.overlay {
            Overlay::Setup => "setup",
            Overlay::Rules => "rules",
            Overlay::None => {
                if self.state.phase == MatchPhase::GameOver {
                    "gameover"
                } else {
                    "game"
                }
            }
        };
        let phase = if self.overlay == Overlay::Setup && !self.match_started {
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

        let mut s = String::with_capacity(512);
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
            ",\"cameraAngle\":{cam_deg:.1},\"shotCount\":{},\"moloNormX\":{:.4},\"moloPos\":[{:.4},{:.4}]",
            self.state.shot_count, self.state.molo_norm_x, mpos.x, mpos.y
        ));
        s.push_str(&format!(
            ",\"debt\":[{},{},{},{}],\"mummoCount\":{},\"muted\":{},\"darkMode\":{}",
            self.state.debt[0],
            self.state.debt[1],
            self.state.debt[2],
            self.state.debt[3],
            self.state.mummos.len(),
            self.audio.muted,
            dark_mode
        ));
        if let Some(w) = self.state.winner_side {
            s.push_str(&format!(",\"winnerSide\":{w}"));
        } else {
            s.push_str(",\"winnerSide\":null");
        }
        s.push_str(",\"status\":");
        push_json_str(&mut s, &self.state.status_text);
        s.push('}');

        if self.debug_enabled || s != self.last_published_state {
            platform::publish_state(&s);
            self.last_published_state = s;
        }
    }
}

fn push_swipe_sample(samples: &mut Vec<(f64, Vec2)>, now: f64, pos: Vec2) {
    samples.push((now, pos));
    while samples.len() > 2 && (now - samples[0].0) > 0.095 {
        samples.remove(0);
    }
}

fn compute_forward_swipe(
    state: &MatchState,
    start_local: Vec2,
    curr_local: Vec2,
    samples: &[(f64, Vec2)],
) -> (f32, bool, f32) {
    // Gentle cancel when dragged back behind the shooter's baseline before release.
    if curr_local.y < -BASELINE_OFFSET - 0.012 {
        return (0.0, true, state.aim_angle_deg);
    }

    let molo_local = vec2(state.molo_norm_x * BASELINE_HALF_SPAN, -BASELINE_OFFSET);
    let aim_vec = if curr_local.y > -BASELINE_OFFSET + 0.022 {
        curr_local - molo_local
    } else {
        curr_local - start_local
    };

    if aim_vec.y <= 0.004 {
        return (0.0, true, state.aim_angle_deg);
    }

    let angle_deg = aim_vec.x.atan2(aim_vec.y).to_degrees().clamp(-84.0, 84.0);
    let swipe_dist = (curr_local - start_local).length();
    let dist_power = ((swipe_dist - 0.020) / 0.30).clamp(0.0, 1.0);

    let mut vel_mps = 0.0_f32;
    if let (Some(first), Some(last)) = (samples.first(), samples.last()) {
        let dt = (last.0 - first.0) as f32;
        if dt > 0.004 {
            let fwd = (last.1.y - first.1.y).max(0.0);
            vel_mps = (last.1 - first.1).length() / dt * (0.5 + 0.5 * (fwd / (swipe_dist + 1e-4)));
        }
    }
    let vel_power = ((vel_mps - 0.35) / 2.6).clamp(0.0, 1.0);
    let power = (dist_power * 0.72 + vel_power * 0.45).clamp(0.08, 1.0);
    (power, false, angle_deg)
}

fn compute_pull_back(state: &MatchState, curr_local: Vec2) -> (f32, bool, f32) {
    let molo_local = vec2(state.molo_norm_x * BASELINE_HALF_SPAN, -BASELINE_OFFSET);
    let pull = molo_local - curr_local;
    if pull.y <= 0.010 || pull.length() < 0.016 {
        return (0.0, true, state.aim_angle_deg);
    }
    let angle_deg = pull.x.atan2(pull.y).to_degrees().clamp(-84.0, 84.0);
    let power = ((pull.length() - 0.016) / 0.21).clamp(0.08, 1.0);
    (power, false, angle_deg)
}

fn load_prefs() -> (MatchConfig, bool) {
    let mut cfg = MatchConfig::default();
    let mut muted = false;
    if let Some(raw) = platform::store_get(PREFS_KEY) {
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
                    cfg.seat_human = cfg.mode.default_human_seats();
                }
                "ai" => {
                    cfg.ai_difficulty = match v.trim() {
                        "Easy" => AiDifficulty::Easy,
                        "Hard" => AiDifficulty::Hard,
                        _ => AiDifficulty::Normal,
                    };
                }
                "physics" => {
                    cfg.physics_preset = if v.trim() == "forgiving" {
                        PhysicsPreset::Forgiving
                    } else {
                        PhysicsPreset::Realistic
                    };
                }
                "muted" => {
                    muted = v.trim() == "1";
                }
                _ => {}
            }
        }
    }
    (cfg, muted)
}

fn save_prefs(cfg: &MatchConfig, muted: bool) {
    let data = format!(
        "mode={}\nai={}\nphysics={}\nmuted={}\n",
        cfg.mode.id_str(),
        cfg.ai_difficulty.label(),
        cfg.physics_preset.id_str(),
        if muted { 1 } else { 0 }
    );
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

        // 1. Drain accessibility DOM actions & `?debug=1` commands.
        for (code, arg) in platform::take_actions() {
            if let Some(act) = UiAction::from_code(code, arg) {
                app.apply_action(act, reduced_motion);
            }
        }
        app.process_debug_cmds(reduced_motion);

        // 2. Handle keyboard, touch/mouse gestures, AI turns, and 240 Hz physics steps.
        app.handle_keyboard(dt, reduced_motion);
        app.handle_pointer(reduced_motion);
        app.update_ai(dt, reduced_motion);

        let step_audio = app.state.step_frame(dt);
        app.renderer
            .ingest_drops(&mut app.state.world.report.recent_drops, reduced_motion);
        app.renderer.tick(dt);
        app.audio.tick(dt, step_audio);

        if app.strike_flash_t > 0.0 {
            app.strike_flash_t = (app.strike_flash_t - dt).max(0.0);
        }

        // 3. Smoothly rotate 3D camera to face the active shooter's side.
        app.cam
            .update(app.state.active_seat, reduced_motion, dt);

        // 4. Render 3D birch board, discs, molo, aim guide, and tapered cue stick.
        let (live_power, shot_cancelled, actively_aiming) = match &app.gesture {
            Gesture::ForwardSwipe {
                live_power,
                cancelled,
                ..
            }
            | Gesture::PullBack {
                live_power,
                cancelled,
            } => (Some(*live_power), *cancelled, true),
            _ => (None, false, false),
        };

        let show_cue = app.overlay == Overlay::None
            && (app.state.phase == MatchPhase::Aim || app.state.phase == MatchPhase::Teikkaus)
            && (actively_aiming || app.keyboard_aim_visible || app.pending_ai.is_some());

        let show_slide_arrows = app.overlay == Overlay::None
            && app.can_human_shoot()
            && matches!(app.gesture, Gesture::Idle | Gesture::SlideBaseline { .. });

        let aim_vis = AimVisual {
            show_cue,
            aim_angle_deg: app.state.aim_angle_deg,
            power01: live_power.unwrap_or(app.state.aim_power),
            cancelled: shot_cancelled,
            show_slide_arrows,
            strike_flash_t: app.strike_flash_t,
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
        let ui_ctx = UiContext {
            state: &app.state,
            draft_config: &app.draft_config,
            overlay: app.overlay,
            muted: app.audio.muted,
            dark_mode,
            live_power,
            show_power_bar: show_cue,
            shot_cancelled,
            hover_pos,
            focused_action: platform::focused(),
        };
        app.ui.draw(&ui_ctx);
        app.ui.sync_a11y(&ui_ctx);
        app.publish_debug_state(dark_mode);

        // Signal `korona_ready()` right as the first full 3D + UI frame renders, then decode WebAudio buffers.
        if !signaled_ready {
            signaled_ready = true;
            platform::ready();
        }

        next_frame().await;
        app.audio.ensure_loaded().await;
    }
}
