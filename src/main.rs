//! Korona (v0.1.2 Preview) — Finnish wooden disc table game in Rust + macroquad 0.4.16.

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
use macroquad::window::{next_frame, screen_height, screen_width, Conf};
use physics::{PhysicsPreset, BASELINE_HALF_SPAN, BASELINE_OFFSET, MOLO_HEIGHT};
use platform::{push_json_str, DebugCmd};
use render::{cue_stick_world_endpoints, AimVisual, BoardCamera, BoardRenderer};
use rules::{
    clamp_aim_from_pull_local, power_from_pullback_px, power_from_span, FULL_PULL_SCREEN_FRAC, AiDifficulty, GameMode, MatchConfig,
    MatchPhase, MatchState, PieceColor, Rng, MAX_AIM_ANGLE_DEG, MIN_SHOT_POWER,
};
use ui::{Overlay, UiAction, UiContext, UiSystem};

const PREFS_KEY: &str = "korona-prefs-v1";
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
    keyboard_aim_clamped: bool,
    /// Screen point where the stick was grabbed; power is measured from here (v0.1.4).
    aim_grab: Vec2,
    shift_turn_repeat_t: f32,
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
        cam.snap_to_seat(state.camera_target_seat());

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
            keyboard_aim_clamped: false,
            aim_grab: Vec2::ZERO,
            shift_turn_repeat_t: 0.0,
            strike_flash_t: 0.0,
            pending_ai: None,
            last_published_state: String::new(),
            debug_enabled,
        }
    }

    fn cancel_aim(&mut self) {
        self.gesture = Gesture::Idle;
        self.keyboard_aim_visible = false;
        self.keyboard_aim_clamped = false;
        self.collector.active_touch_id = None;
        self.collector.mouse_is_down = false;
    }

    fn camera_should_rotate(&self) -> bool {
        let cfg = if !self.match_started && self.overlay == Overlay::Setup {
            &self.draft_config
        } else {
            &self.state.config
        };
        cfg.humans_on_multiple_sides() && cfg.rotate_to_shooter
    }

    fn active_camera_seat(&self) -> rules::Seat {
        if !self.match_started && self.overlay == Overlay::Setup {
            self.draft_config.camera_target_seat(self.state.active_seat)
        } else {
            self.state.camera_target_seat()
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
                        self.cam.snap_to_seat(self.state.camera_target_seat());
                    }
                }
            }
            UiAction::ToggleSeat(seat) => {
                let idx = seat as usize;
                self.draft_config.seat_human[idx] = !self.draft_config.seat_human[idx];
                save_prefs(&self.draft_config, self.audio.muted);
                if !self.match_started {
                    self.state.config = self.draft_config.clone();
                    self.cam.snap_to_seat(self.state.camera_target_seat());
                }
            }
            UiAction::SetRotateToShooter(on) => {
                self.draft_config.rotate_to_shooter = on;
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
                self.cancel_aim();
                self.cam.snap_to_seat(self.state.camera_target_seat());
            }
            UiAction::PlayAgain => {
                self.state = MatchState::new(self.state.config.clone());
                self.match_started = true;
                self.overlay = Overlay::None;
                self.pending_ai = None;
                self.cancel_aim();
                self.cam.snap_to_seat(self.state.camera_target_seat());
            }
            UiAction::OpenRules => {
                self.rules_from_setup = self.overlay == Overlay::Setup;
                self.overlay = Overlay::Rules;
                self.ui.rules_scroll = 0.0;
                self.cancel_aim();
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
                save_prefs(&self.draft_config, self.audio.muted);
            }
            UiAction::OpenSetup => {
                self.draft_config = self.state.config.clone();
                self.overlay = Overlay::Setup;
                self.cancel_aim();
            }
            UiAction::SkipTeikkaus => {
                self.pending_ai = None;
                self.cancel_aim();
                self.state.skip_teikkaus();
                if reduced_motion || !self.camera_should_rotate() {
                    self.cam.snap_to_seat(self.state.camera_target_seat());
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
                    self.cancel_aim();
                    self.state.skip_teikkaus();
                    self.cam.snap_to_seat(self.state.camera_target_seat());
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
        let p = power01.clamp(MIN_SHOT_POWER, 1.0);
        if self.state.execute_shot_polar(angle_deg, p).is_ok() {
            self.audio.play_cue_strike(p);
            self.strike_flash_t = 0.11;
            self.keyboard_aim_visible = false;
            self.keyboard_aim_clamped = false;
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
            } else if !matches!(self.gesture, Gesture::Idle) || self.keyboard_aim_visible {
                self.cancel_aim();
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

                let shift_down =
                    is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift);
                let fine = if shift_down { 0.25 } else { 1.0 };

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
                }

                // Aim angle: Q / E or [ / ] (Shift = fine 0.25 deg steps)
                let left_down = is_key_down(KeyCode::Q) || is_key_down(KeyCode::LeftBracket);
                let right_down = is_key_down(KeyCode::E) || is_key_down(KeyCode::RightBracket);
                let left_press =
                    is_key_pressed(KeyCode::Q) || is_key_pressed(KeyCode::LeftBracket);
                let right_press =
                    is_key_pressed(KeyCode::E) || is_key_pressed(KeyCode::RightBracket);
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
                } else {
                    self.shift_turn_repeat_t = 0.0;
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
                    self.state.aim_power = (self.state.aim_power + pow_delta * 0.40 * fine * dt)
                        .clamp(MIN_SHOT_POWER, 1.0);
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

        for ev in events {
            match ev {
                PointerEv::Cancel => {
                    self.gesture = Gesture::Idle;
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
                let (power, clamped, over_cancel) = self.compute_stick_pull(p_screen);
                self.gesture = Gesture::AimStick {
                    power,
                    clamped,
                    over_cancel,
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
            let tx = if d.x > 1e-4 { (sw - 2.0 - g.x) / d.x } else if d.x < -1e-4 { (g.x - 2.0) / -d.x } else { f32::INFINITY };
            let ty = if d.y > 1e-4 { (sh - 2.0 - g.y) / d.y } else if d.y < -1e-4 { (g.y - 2.0) / -d.y } else { f32::INFINITY };
            base_span.min(tx.min(ty).max(24.0))
        } else {
            base_span
        };
        let power = power_from_span(dist_px, span);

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
                    let b_local = self.state.active_seat.world_to_local(b_world);
                    let target_x = b_local.x + offset;
                    self.state.place_molo_norm(target_x / BASELINE_HALF_SPAN);
                }
            }
            Gesture::AimStick { .. } => {
                let (power, clamped, over_cancel) = self.compute_stick_pull(p_screen);
                self.gesture = Gesture::AimStick {
                    power,
                    clamped,
                    over_cancel,
                };
            }
        }
    }

    fn on_pointer_up(&mut self) {
        let finished = std::mem::replace(&mut self.gesture, Gesture::Idle);
        if let Gesture::AimStick {
            power, over_cancel, ..
        } = finished
        {
            if !over_cancel
                && self.can_human_shoot()
                && self.state.release_aimed_shot(self.state.aim_angle_deg, power)
            {
                self.audio.play_cue_strike(power);
                self.strike_flash_t = 0.11;
            }
            self.keyboard_aim_visible = false;
            self.keyboard_aim_clamped = false;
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

        let human_aiming = self.overlay == Overlay::None
            && self.can_human_shoot()
            && (matches!(self.gesture, Gesture::AimStick { .. }) || self.keyboard_aim_visible);
        let debug_power = match &self.gesture {
            Gesture::AimStick { power, .. } => *power,
            _ if self.keyboard_aim_visible || self.pending_ai.is_some() => self.state.aim_power,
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
            ",\"rotateToShooter\":{},\"cameraAngle\":{cam_deg:.1},\"shotCount\":{},\"moloNormX\":{:.4},\"moloPos\":[{:.4},{:.4}]",
            self.state.config.rotate_to_shooter,
            self.state.shot_count,
            self.state.molo_norm_x,
            mpos.x,
            mpos.y
        ));
        s.push_str(&format!(
            ",\"aiming\":{},\"aimPower\":{:.4},\"aimAngleDeg\":{:.2}",
            human_aiming, debug_power, self.state.aim_angle_deg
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

fn point_to_segment_dist(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-5 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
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
                "rotate" => {
                    cfg.rotate_to_shooter = v.trim() != "0";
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
        "mode={}\nai={}\nphysics={}\nrotate={}\nmuted={}\n",
        cfg.mode.id_str(),
        cfg.ai_difficulty.label(),
        cfg.physics_preset.id_str(),
        if cfg.rotate_to_shooter { 1 } else { 0 },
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

        // 3. Update 3D camera: fixed on human's side unless multi-side pass-and-play with Rotate On.
        let snap_cam = reduced_motion || !app.camera_should_rotate();
        app.cam.update(app.active_camera_seat(), snap_cam, dt);

        // 4. Render 3D birch board, discs, molo, aim guide, and tapered cue stick.
        let (stick_power, stick_clamped, over_cancel, pointer_aiming) = match &app.gesture {
            Gesture::AimStick {
                power,
                clamped,
                over_cancel,
            } => (Some(*power), *clamped, *over_cancel, true),
            _ => (None, false, false, false),
        };

        let in_play_aim = app.overlay == Overlay::None
            && (app.state.phase == MatchPhase::Aim || app.state.phase == MatchPhase::Teikkaus);
        let human_aiming =
            in_play_aim && app.can_human_shoot() && (pointer_aiming || app.keyboard_aim_visible);
        let show_stick = in_play_aim && (app.can_human_shoot() || app.pending_ai.is_some());
        let show_aim = in_play_aim && (human_aiming || app.pending_ai.is_some());
        let aim_clamped =
            (pointer_aiming && stick_clamped) || (app.keyboard_aim_visible && app.keyboard_aim_clamped);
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
        let ui_ctx = UiContext {
            state: &app.state,
            draft_config: &app.draft_config,
            overlay: app.overlay,
            muted: app.audio.muted,
            dark_mode,
            aiming: human_aiming,
            aim_clamped,
            aim_power: eff_power,
            show_power_bar: show_aim,
            over_cancel,
            molo_screen,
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
