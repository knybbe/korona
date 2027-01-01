//! Phone-first retro 1970s Finnish board-game UI overlays, minimal HUD, scrollable
//! Kemistikilta rules card, match-end summary, light/dark palettes, and `#a11y-controls` sync.

use crate::physics::PhysicsPreset;
use crate::platform::push_json_str;
use crate::rules::{
    AiDifficulty, BannerTone, GameMode, MatchConfig, MatchPhase, MatchState, PieceColor,
    PlayerLevel, Seat, BANNER_DURATION_S,
};
use macroquad::color::Color;
use macroquad::math::{vec2, Rect, Vec2};
use macroquad::shapes::{draw_circle, draw_circle_lines, draw_line, draw_rectangle, draw_triangle};
use macroquad::text::{
    draw_text_ex, load_ttf_font_from_bytes, measure_text, wrap_text, Font, TextParams,
};
use macroquad::texture::FilterMode;
use macroquad::window::{screen_height, screen_width};
use std::f32::consts::PI;

pub const UI_FONT_BYTES: &[u8] = include_bytes!("fonts/ui-regular.ttf");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Setup,
    Rules,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoachStep {
    DragMolo,
    GrabStick,
    PullPower,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiAction {
    SetMode(GameMode),
    ToggleSeat(Seat),
    SetAi(AiDifficulty),
    SetPhysics(PhysicsPreset),
    StartMatch,
    OpenRules,
    CloseOverlay,
    ToggleMute,
    OpenSetup,
    SkipTeikkaus,
    PlayAgain,
    KeyboardShoot,
    SetRotateToShooter(bool),
    CancelAim,
    ResetTips,
    DismissBanner,
    SetTabletopTilt(bool),
    SetOrthoView(bool),
    SetTipsDone(bool),
    SetPlayerLevel(PlayerLevel),
}

impl UiAction {
    pub fn to_code(self) -> (i32, i32) {
        match self {
            UiAction::SetMode(m) => (
                1,
                match m {
                    GameMode::TwoPlayer => 0,
                    GameMode::FourPartners => 1,
                    GameMode::FourFfa => 2,
                },
            ),
            UiAction::ToggleSeat(s) => (2, s as i32),
            UiAction::SetAi(d) => (3, d.index()),
            UiAction::SetPhysics(p) => (
                4,
                match p {
                    PhysicsPreset::Realistic => 0,
                    PhysicsPreset::Forgiving => 1,
                },
            ),
            UiAction::StartMatch => (5, 0),
            UiAction::OpenRules => (6, 0),
            UiAction::CloseOverlay => (7, 0),
            UiAction::ToggleMute => (8, 0),
            UiAction::OpenSetup => (9, 0),
            UiAction::SkipTeikkaus => (10, 0),
            UiAction::PlayAgain => (11, 0),
            UiAction::KeyboardShoot => (12, 0),
            UiAction::SetRotateToShooter(on) => (13, if on { 1 } else { 0 }),
            UiAction::CancelAim => (14, 0),
            UiAction::ResetTips => (15, 0),
            UiAction::DismissBanner => (16, 0),
            UiAction::SetTabletopTilt(on) => (17, if on { 1 } else { 0 }),
            UiAction::SetOrthoView(on) => (18, if on { 1 } else { 0 }),
            UiAction::SetTipsDone(done) => (19, if done { 1 } else { 0 }),
            UiAction::SetPlayerLevel(level) => (20, level.number() as i32),
        }
    }

    pub fn from_code(code: i32, arg: i32) -> Option<Self> {
        match code {
            1 => Some(UiAction::SetMode(match arg {
                1 => GameMode::FourPartners,
                2 => GameMode::FourFfa,
                _ => GameMode::TwoPlayer,
            })),
            2 => Some(UiAction::ToggleSeat(Seat::from_index(arg.max(0) as usize))),
            3 => Some(UiAction::SetAi(AiDifficulty::from_index(arg))),
            4 => Some(UiAction::SetPhysics(if arg == 1 {
                PhysicsPreset::Forgiving
            } else {
                PhysicsPreset::Realistic
            })),
            5 => Some(UiAction::StartMatch),
            6 => Some(UiAction::OpenRules),
            7 => Some(UiAction::CloseOverlay),
            8 => Some(UiAction::ToggleMute),
            9 => Some(UiAction::OpenSetup),
            10 => Some(UiAction::SkipTeikkaus),
            11 => Some(UiAction::PlayAgain),
            12 => Some(UiAction::KeyboardShoot),
            13 => Some(UiAction::SetRotateToShooter(arg != 0)),
            14 => Some(UiAction::CancelAim),
            15 => Some(UiAction::ResetTips),
            16 => Some(UiAction::DismissBanner),
            17 => Some(UiAction::SetTabletopTilt(arg != 0)),
            18 => Some(UiAction::SetOrthoView(arg != 0)),
            19 => Some(UiAction::SetTipsDone(arg != 0)),
            20 => Some(UiAction::SetPlayerLevel(PlayerLevel::from_number(arg))),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct HitZone {
    pub rect: Rect,
    pub action: UiAction,
    pub id: &'static str,
    pub a11y_label: String,
    pub pressed: Option<bool>,
    pub disabled: bool,
}

#[derive(Clone, Copy)]
struct Palette {
    backdrop: Color,
    card_bg: Color,
    card_border: Color,
    hud_bg: Color,
    track_bg: Color,
    btn_bg: Color,
    btn_hover: Color,
    primary: Color,
    primary_hover: Color,
    primary_fg: Color,
    text: Color,
    muted: Color,
    amber: Color,
    #[allow(dead_code)]
    good: Color,
    focus: Color,
}

impl Palette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                backdrop: Color::from_rgba(8, 11, 15, 96),
                card_bg: Color::from_rgba(30, 36, 45, 240),
                card_border: Color::from_rgba(116, 92, 62, 230),
                hud_bg: Color::from_rgba(24, 30, 38, 228),
                track_bg: Color::from_rgba(18, 22, 29, 245),
                btn_bg: Color::from_rgba(44, 53, 66, 255),
                btn_hover: Color::from_rgba(58, 69, 85, 255),
                primary: Color::from_rgba(210, 52, 44, 255),
                primary_hover: Color::from_rgba(228, 70, 62, 255),
                primary_fg: Color::from_rgba(255, 250, 240, 255),
                text: Color::from_rgba(246, 237, 217, 255),
                muted: Color::from_rgba(206, 196, 178, 255),
                amber: Color::from_rgba(245, 165, 36, 255),
                good: Color::from_rgba(82, 196, 126, 255),
                focus: Color::from_rgba(86, 194, 255, 255),
            }
        } else {
            Self {
                backdrop: Color::from_rgba(36, 23, 12, 68),
                card_bg: Color::from_rgba(251, 245, 232, 240),
                card_border: Color::from_rgba(186, 146, 92, 240),
                hud_bg: Color::from_rgba(251, 244, 228, 232),
                track_bg: Color::from_rgba(234, 220, 192, 255),
                btn_bg: Color::from_rgba(228, 210, 176, 255),
                btn_hover: Color::from_rgba(216, 195, 156, 255),
                primary: Color::from_rgba(198, 40, 40, 255),
                primary_hover: Color::from_rgba(174, 31, 31, 255),
                primary_fg: Color::from_rgba(255, 249, 239, 255),
                text: Color::from_rgba(38, 24, 14, 255),
                muted: Color::from_rgba(78, 57, 35, 255),
                amber: Color::from_rgba(194, 104, 8, 255),
                good: Color::from_rgba(31, 118, 68, 255),
                focus: Color::from_rgba(12, 112, 184, 255),
            }
        }
    }
}

const RULES_SECTIONS: &[(&str, &str)] = &[
    (
        "Objective",
        "Pocket all 8 of your wooden discs (16 per team in 4P Partners) into any of the four corner pockets using the larger ivory striker (molo) and birch cue stick.",
    ),
    (
        "Teikkaus (Opening Order)",
        "Each side strikes the molo from their baseline to bank off the far rail and stop as close as possible to their own baseline without touching any piece or pocketing. Closest valid shot starts first.",
    ),
    (
        "Baseline & Forward Stroke",
        "Place the molo anywhere along your baseline between the two end-crosses (ristikko) without overlapping a piece. Every shot must travel forward away from your own rail.",
    ),
    (
        "Continuing Your Turn",
        "Pocketing one or more of your own (or team's) pieces continues your turn, unless you committed a foul on that stroke. Turn order in 4-player rotates clockwise (South -> West -> North -> East).",
    ),
    (
        "Fouls & Debt (Velka)",
        "Molo pocketed or Kotka (molo hops off the board): turn ends and 1 own pocketed piece returns to your opposite rail (or adds 1 debt / velka if you have 0 pocketed). Lintu (a game piece hops off the board): turn ends and the piece returns to the centre circle. Hitting only opponent pieces (except when clearing a mummo) also ends your turn.",
    ),
    (
        "Mummo Rule (2-Player Only)",
        "Knocking an opponent's piece behind their baseline (into their pimeä) creates a Mummo. You must knock it out or pocket it within 3 of your turns, and you cannot win while owing an uncleared Mummo (pocketing your last piece returns it to the rail). After 3 failed turns, the Mummo is pocketed for your opponent.",
    ),
    (
        "Catch-Up Turn & Uusinta",
        "When a side clears their last piece, any side that has taken one fewer turn gets a catch-up turn (tasoittava vuoro). If tied, play enters Uusinta sudden-death tiebreakers (4 -> 2 -> 1 -> Molo-Uusinta), started by the player who tied it.",
    ),
    (
        "Controls",
        "Touch / Mouse: Drag the molo sideways on your baseline to place it, then touch the cue stick (or anywhere behind the molo) and pull back to aim and set power. Release to shoot; pull under 5% power or tap Cancel to abort. Aim is clamped to +/-80 deg forward. Keyboard: A/D or Left/Right move molo, Q/E aim (Shift = fine 0.25 deg), W/S power, Space/Enter shoot, Esc cancel/close, H rules, M mute, N setup.",
    ),
];

pub struct UiContext<'a> {
    pub state: &'a MatchState,
    pub draft_config: &'a MatchConfig,
    pub overlay: Overlay,
    pub muted: bool,
    pub dark_mode: bool,
    pub tips_done: bool,
    pub aiming: bool,
    pub aim_power: f32,
    pub show_power_bar: bool,
    pub over_cancel: bool,
    pub molo_screen: Option<Vec2>,
    pub stick_screen: Option<Vec2>,
    pub coach_hint: Option<(CoachStep, &'a str)>,
    pub status_strip_text: &'a str,
    pub status_strip_warn: bool,
    /// Online match player names per game seat (`None` offline).
    pub seat_names: Option<&'a [String; 4]>,
    pub hover_pos: Option<Vec2>,
    pub focused_action: Option<(i32, i32)>,
}

pub struct UiSystem {
    font: Font,
    pub hit_zones: Vec<HitZone>,
    pub rules_scroll: f32,
    pub rules_max_scroll: f32,
    pub rules_body_rect: Option<Rect>,
    pub cancel_btn_rect: Option<Rect>,
    power_readout_anchor: Option<Vec2>,
    last_sync_sig: String,
    last_announced: String,
}

impl UiSystem {
    pub fn new() -> Self {
        let mut font =
            load_ttf_font_from_bytes(UI_FONT_BYTES).expect("embedded ui-regular.ttf must be valid");
        font.set_filter(FilterMode::Linear);

        // Pre-warm all 109 supported glyphs at our 2 fixed HiDPI master sizes (`28` and `52`)
        // and immediately flush the font atlas texture so `Atlas` never reallocates or deletes
        // a texture ID mid-frame during gameplay!
        let mut all_chars: Vec<char> = (32u8..=126u8).map(|b| b as char).collect();
        all_chars.extend_from_slice(&[
            '·', 'Ä', 'Å', 'Ö', '×', 'ä', 'å', 'ö', '–', '—', '…', '‹', '›', '−',
        ]);
        font.populate_font_cache(&all_chars, 28);
        font.populate_font_cache(&all_chars, 52);
        draw_text_ex(
            ".",
            -500.0,
            -500.0,
            TextParams {
                font: Some(&font),
                font_size: 28,
                font_scale: 0.5,
                color: Color::new(0.0, 0.0, 0.0, 0.0),
                ..Default::default()
            },
        );
        macroquad::camera::set_default_camera();

        Self {
            font,
            hit_zones: Vec::with_capacity(24),
            rules_scroll: 0.0,
            rules_max_scroll: 0.0,
            rules_body_rect: None,
            cancel_btn_rect: None,
            power_readout_anchor: None,
            last_sync_sig: String::new(),
            last_announced: String::new(),
        }
    }

    pub fn is_over_cancel(&self, pt: Vec2) -> bool {
        self.cancel_btn_rect
            .map(|r| r.contains(pt))
            .unwrap_or(false)
    }

    pub fn hit_test(&self, pt: Vec2) -> Option<UiAction> {
        // Iterate in reverse so topmost modal buttons take precedence.
        for z in self.hit_zones.iter().rev() {
            if !z.disabled && z.rect.contains(pt) {
                return Some(z.action);
            }
        }
        None
    }

    pub fn point_in_any_chrome(&self, pt: Vec2, overlay: Overlay, phase: MatchPhase) -> bool {
        if overlay != Overlay::None || phase == MatchPhase::GameOver {
            return true;
        }
        self.hit_zones.iter().any(|z| z.rect.contains(pt))
    }

    pub fn scroll_rules(&mut self, delta_px: f32) {
        self.rules_scroll = (self.rules_scroll + delta_px).clamp(0.0, self.rules_max_scroll);
    }

    pub fn draw(&mut self, ctx: &UiContext<'_>) {
        self.hit_zones.clear();
        self.rules_body_rect = None;
        self.cancel_btn_rect = None;
        self.power_readout_anchor = None;
        let pal = Palette::for_theme(ctx.dark_mode);
        let modal_open = ctx.overlay != Overlay::None || ctx.state.phase == MatchPhase::GameOver;

        if !modal_open {
            self.draw_top_hud(ctx, &pal, false);
            self.draw_bottom_or_side_strip(ctx, &pal);
            self.draw_coach_callout(ctx, &pal);
        }

        match ctx.overlay {
            Overlay::Setup => self.draw_setup_modal(ctx, &pal),
            Overlay::Rules => self.draw_rules_modal(ctx, &pal),
            Overlay::None => {
                if ctx.state.phase == MatchPhase::GameOver {
                    self.draw_gameover_modal(ctx, &pal);
                }
            }
        }
    }

    fn draw_top_hud(&mut self, ctx: &UiContext<'_>, pal: &Palette, modal_open: bool) {
        let sw = screen_width();
        let pad = 6.0;
        let h = 44.0;
        let btn_w = 44.0;
        let gap = 4.0;
        let right_total = btn_w * 3.0 + gap * 2.0;

        // Right icon buttons: Rules (`?`), Mute (speaker), Settings (gear).
        let bx0 = sw - pad - right_total;
        let r_rules = Rect::new(bx0, pad, btn_w, h);
        let r_mute = Rect::new(bx0 + btn_w + gap, pad, btn_w, h);
        let r_settings = Rect::new(bx0 + (btn_w + gap) * 2.0, pad, btn_w, h);

        self.draw_icon_button(
            r_rules,
            IconKind::Question,
            modal_open,
            ctx,
            pal,
            UiAction::OpenRules,
            "hud-rules",
            "Rules (H)",
            None,
        );
        self.draw_icon_button(
            r_mute,
            IconKind::Speaker { muted: ctx.muted },
            modal_open,
            ctx,
            pal,
            UiAction::ToggleMute,
            "hud-mute",
            if ctx.muted {
                "Unmute sound (M)"
            } else {
                "Mute sound (M)"
            },
            Some(ctx.muted),
        );
        self.draw_icon_button(
            r_settings,
            IconKind::Settings,
            modal_open,
            ctx,
            pal,
            UiAction::OpenSetup,
            "hud-settings",
            "Settings (N or Esc)",
            None,
        );

        let state = ctx.state;
        let sh = screen_height();
        let compact_landscape = sh <= 450.0 && (sw / sh.max(1.0)) > 1.35;

        if state.is_tabletop_active() {
            let side_w = ((sw - 420.0) * 0.5).clamp(176.0, 228.0);
            let north_w = if compact_landscape {
                side_w.min((bx0 - pad - 6.0).max(150.0))
            } else {
                (bx0 - pad - 6.0).clamp(160.0, 460.0)
            };
            let south_w = if compact_landscape {
                side_w
            } else {
                (sw - pad * 2.0).clamp(160.0, 460.0)
            };
            // North stats pill at top (rotated 180 deg so North reads it right-side up across the tablet).
            let north_pill = Rect::new(pad, pad, north_w, h);
            self.draw_tabletop_stats_pill(
                north_pill,
                Seat::North,
                state.active_seat == Seat::North,
                true,
                state,
                pal,
            );
            // South stats pill at bottom (right-side up for South).
            let south_pill = Rect::new(pad, sh - pad - h, south_w, h);
            self.draw_tabletop_stats_pill(
                south_pill,
                Seat::South,
                state.active_seat == Seat::South,
                false,
                state,
                pal,
            );
            return;
        }

        // Left active turn & remaining counts pill (compact width, zero overlap with right buttons).
        let avail_w = (bx0 - pad - 6.0).clamp(160.0, 460.0);
        let pill = Rect::new(pad, pad, avail_w, h);
        draw_rounded_box(pill, 12.0, pal.hud_bg, Some(pal.card_border));
        let active_side = state.active_side();
        let active_color = state.config.mode.side_color(active_side);

        // Active shooter holed disc badge on the left of the pill:
        let disc_cx = pill.x + 17.0;
        let disc_cy = pill.y + h * 0.5;
        draw_mini_holed_disc(vec2(disc_cx, disc_cy), 9.5, active_color, pal.hud_bg);

        // Top line inside pill: Seat name + coloured piece counts.
        let text_x = pill.x + 33.0;
        let max_text_w = (pill.w - 40.0).max(80.0);
        let online_name = ctx
            .seat_names
            .map(|n| n[state.active_seat as usize].as_str())
            .filter(|n| !n.is_empty());
        let seat_tag = if let Some(n) = online_name {
            if avail_w < 235.0 && n.chars().count() > 10 {
                n.chars().take(9).collect::<String>() + "…"
            } else {
                n.to_owned()
            }
        } else if state.is_active_human() {
            state.active_seat.name().to_owned()
        } else if avail_w < 235.0 {
            format!("{} AI", state.active_seat.short())
        } else {
            format!("{} (AI)", state.active_seat.name())
        };

        let counts_str = match state.config.mode {
            GameMode::TwoPlayer | GameMode::FourPartners => {
                let r = state.remaining_by_color(PieceColor::Red);
                let b = state.remaining_by_color(PieceColor::Black);
                if avail_w < 250.0 {
                    format!("{seat_tag} · R:{r} B:{b}")
                } else {
                    format!("{seat_tag} · Red {r} · Black {b}")
                }
            }
            GameMode::FourFfa => {
                let r = state.remaining_by_color(PieceColor::Red);
                let g = state.remaining_by_color(PieceColor::Gold);
                let b = state.remaining_by_color(PieceColor::Black);
                let e = state.remaining_by_color(PieceColor::Green);
                format!("{seat_tag} · R:{r} G:{g} B:{b} P:{e}")
            }
        };

        self.draw_clamped_text(
            &counts_str,
            text_x,
            pill.y + 17.0,
            13.0,
            max_text_w,
            pal.text,
        );

        // Second sub-line: highest-priority penalty/phase badge or preset/mode summary.
        let (sub_text, sub_col) = self.build_hud_subline(state, pal);
        self.draw_clamped_text(&sub_text, text_x, pill.y + 34.0, 11.0, max_text_w, sub_col);
    }

    fn draw_tabletop_stats_pill(
        &self,
        pill: Rect,
        seat: Seat,
        is_active: bool,
        rotated_180: bool,
        state: &MatchState,
        pal: &Palette,
    ) {
        draw_rounded_box(
            pill,
            12.0,
            pal.hud_bg,
            Some(if is_active {
                pal.primary
            } else {
                pal.card_border
            }),
        );
        if is_active {
            draw_rounded_border(pill, 12.0, 1.8, pal.primary);
        }

        let side = state.config.mode.seat_side(seat);
        let seat_color = state.config.mode.side_color(side);
        let r = state.remaining_by_color(PieceColor::Red);
        let b = state.remaining_by_color(PieceColor::Black);
        let counts_str = if seat == Seat::North {
            if pill.w < 250.0 {
                format!("North · B:{b} R:{r}")
            } else {
                format!("North · Black {b} · Red {r}")
            }
        } else if pill.w < 250.0 {
            format!("South · R:{r} B:{b}")
        } else {
            format!("South · Red {r} · Black {b}")
        };

        let (sub_text, sub_col) = self.build_tabletop_subline(state, seat, is_active, pal);
        let max_text_w = (pill.w - 40.0).max(80.0);

        if rotated_180 {
            let disc_cx = pill.x + pill.w - 17.0;
            let disc_cy = pill.y + pill.h * 0.5;
            draw_mini_holed_disc(vec2(disc_cx, disc_cy), 9.5, seat_color, pal.hud_bg);
            let text_rx = pill.x + pill.w - 33.0;
            self.draw_clamped_text_180(
                &counts_str,
                text_rx,
                pill.y + pill.h - 17.0,
                13.0,
                max_text_w,
                pal.text,
            );
            self.draw_clamped_text_180(
                &sub_text,
                text_rx,
                pill.y + pill.h - 34.0,
                11.0,
                max_text_w,
                sub_col,
            );
        } else {
            let disc_cx = pill.x + 17.0;
            let disc_cy = pill.y + pill.h * 0.5;
            draw_mini_holed_disc(vec2(disc_cx, disc_cy), 9.5, seat_color, pal.hud_bg);
            let text_x = pill.x + 33.0;
            self.draw_clamped_text(
                &counts_str,
                text_x,
                pill.y + 17.0,
                13.0,
                max_text_w,
                pal.text,
            );
            self.draw_clamped_text(&sub_text, text_x, pill.y + 34.0, 11.0, max_text_w, sub_col);
        }
    }

    fn build_tabletop_subline(
        &self,
        state: &MatchState,
        seat: Seat,
        is_active: bool,
        pal: &Palette,
    ) -> (String, Color) {
        let side = state.config.mode.seat_side(seat) as usize;
        let mut parts: Vec<String> = Vec::new();
        let mut urgent = false;

        if let Some(u_label) = state.uusinta.badge_label() {
            parts.push(u_label.to_owned());
            urgent = true;
        }
        if is_active && state.catch_up_target_turns.is_some() && state.phase != MatchPhase::GameOver
        {
            parts.push("Catch-up turn".to_owned());
            urgent = true;
        }
        if state.debt[side] > 0 {
            parts.push(format!("Debt: {}", state.debt[side]));
            urgent = true;
        }
        if state.is_in_teikkaus() {
            parts.push("Teikkaus".to_owned());
        }
        parts.push(if is_active { "Your turn" } else { "Waiting" }.to_owned());

        let col = if urgent {
            pal.amber
        } else if is_active {
            pal.primary
        } else {
            pal.muted
        };
        (parts.join(" · "), col)
    }

    fn build_hud_subline(&self, state: &MatchState, pal: &Palette) -> (String, Color) {
        let side = state.active_side() as usize;
        let mut parts: Vec<String> = Vec::new();
        let mut urgent = false;

        if let Some(u_label) = state.uusinta.badge_label() {
            parts.push(u_label.to_owned());
            urgent = true;
        }
        if state.catch_up_target_turns.is_some() && state.phase != MatchPhase::GameOver {
            parts.push("Catch-up turn".to_owned());
            urgent = true;
        }
        if let Some(turns) = state.active_side_mummo_min_turns() {
            let unit = if turns == 1 { "turn" } else { "turns" };
            parts.push(format!("Mummo: {turns} {unit} left"));
            urgent = true;
        }
        if state.debt[side] > 0 {
            parts.push(format!("Debt: {}", state.debt[side]));
            urgent = true;
        }

        if parts.is_empty() {
            let phase_str = if state.is_in_teikkaus() {
                "Teikkaus"
            } else {
                state.config.physics_preset.label()
            };
            (
                format!("{phase_str} · {}", state.config.mode.label()),
                pal.muted,
            )
        } else {
            (
                parts.join(" · "),
                if urgent { pal.amber } else { pal.muted },
            )
        }
    }

    fn strip_message<'a>(&self, ctx: &'a UiContext<'a>, pal: &Palette) -> (&'a str, Color) {
        let col = if ctx.status_strip_warn {
            pal.amber
        } else {
            pal.text
        };
        (ctx.status_strip_text, col)
    }

    fn draw_bottom_or_side_strip(&mut self, ctx: &UiContext<'_>, pal: &Palette) {
        let sw = screen_width();
        let sh = screen_height();
        let compact_landscape = sh <= 450.0 && (sw / sh.max(1.0)) > 1.35;
        let state = ctx.state;

        let (status_msg, status_col) = self.strip_message(ctx, pal);
        let power = ctx.aim_power.clamp(0.0, 1.0);
        let show_power = ctx.show_power_bar && (ctx.aiming || power > 0.01);

        let tabletop = state.is_tabletop_active();
        let tabletop_north = tabletop && state.active_seat == Seat::North;
        let tabletop_south = tabletop && state.active_seat == Seat::South;

        if compact_landscape {
            let card_w = ((sw - 420.0) * 0.5).clamp(176.0, 228.0);
            let card_h = 64.0;
            let card_y = if tabletop_south {
                sh - 56.0 - card_h
            } else {
                56.0
            };
            let card = Rect::new(6.0, card_y, card_w, card_h);
            draw_rounded_box(card, 12.0, pal.hud_bg, Some(pal.card_border));

            let text_w = card.w - 16.0;
            let row1 = banner_row1(state);
            let msg_col = if ctx.status_strip_warn {
                status_col
            } else {
                pal.muted
            };
            if tabletop_north {
                self.draw_clamped_text_180(
                    &row1,
                    card.x + card.w - 8.0,
                    card.y + card.h - 20.0,
                    12.0,
                    text_w,
                    pal.text,
                );
                self.draw_clamped_text_180(
                    status_msg,
                    card.x + card.w - 8.0,
                    card.y + card.h - 40.0,
                    11.5,
                    text_w,
                    msg_col,
                );
            } else {
                self.draw_clamped_text(&row1, card.x + 8.0, card.y + 20.0, 12.0, text_w, pal.text);
                self.draw_clamped_text(
                    status_msg,
                    card.x + 8.0,
                    card.y + 40.0,
                    11.5,
                    text_w,
                    msg_col,
                );
            }
            if ctx.aiming && self.power_readout_anchor.is_none() {
                self.power_readout_anchor = Some(vec2(card.x + card.w - 24.0, card.y));
            }
            if show_power {
                let py = if tabletop_north {
                    card.y + 5.5
                } else {
                    card.y + card.h - 10.0
                };
                draw_power_bar(Rect::new(card.x + 8.0, py, card.w - 16.0, 4.5), power, pal);
            }

            let btn_y = if tabletop_south {
                card.y - 6.0 - 44.0
            } else {
                card.y + card.h + 6.0
            };
            if ctx.aiming {
                let cancel_w = 92.0;
                let r_cancel = Rect::new(6.0, btn_y, cancel_w, 44.0);
                self.cancel_btn_rect = Some(r_cancel);
                self.draw_pill_button_rotated(
                    r_cancel,
                    "Cancel",
                    ctx.over_cancel,
                    false,
                    tabletop_north,
                    ctx,
                    pal,
                    UiAction::CancelAim,
                    "btn-cancel-aim",
                    "Cancel shot (Esc)",
                    None,
                );
            } else if state.is_in_teikkaus() && !state.is_molo_uusinta {
                let skip_w = 128.0;
                let r_skip = Rect::new(6.0, btn_y, skip_w, 44.0);
                self.draw_pill_button_rotated(
                    r_skip,
                    "Skip Teikkaus",
                    false,
                    false,
                    tabletop_north,
                    ctx,
                    pal,
                    UiAction::SkipTeikkaus,
                    "btn-skip-teikkaus",
                    "Skip Teikkaus",
                    None,
                );
            }
        } else {
            let max_bar_w = (sw - 12.0).min(620.0);
            let bar_x = (sw - max_bar_w) * 0.5;
            let bar_y = if tabletop_south {
                sh - 56.0 - BANNER_H
            } else {
                56.0
            };
            let has_cancel = ctx.aiming;
            let has_skip = !has_cancel && state.is_in_teikkaus() && !state.is_molo_uusinta;
            let right_btn_w = if has_cancel {
                if sw < 400.0 {
                    78.0
                } else {
                    88.0
                }
            } else if sw < 400.0 {
                82.0
            } else {
                124.0
            };

            let pill_w = if has_cancel || has_skip {
                (max_bar_w - right_btn_w - 6.0).max(180.0)
            } else {
                max_bar_w
            };
            let pill_x = if tabletop_north && (has_cancel || has_skip) {
                bar_x + right_btn_w + 6.0
            } else {
                bar_x
            };
            let pill = Rect::new(pill_x, bar_y, pill_w, BANNER_H);
            draw_rounded_box(pill, 12.0, pal.hud_bg, Some(pal.card_border));
            let text_max_w = (pill.w - 20.0).max(96.0);
            let row1 = banner_row1(state);
            let msg_col = if ctx.status_strip_warn {
                status_col
            } else {
                pal.muted
            };
            if tabletop_north {
                self.draw_clamped_text_180(
                    &row1,
                    pill.x + pill.w - 10.0,
                    pill.y + pill.h - 20.0,
                    13.0,
                    text_max_w,
                    pal.text,
                );
                self.draw_clamped_text_180(
                    status_msg,
                    pill.x + pill.w - 10.0,
                    pill.y + pill.h - 39.0,
                    12.0,
                    text_max_w,
                    msg_col,
                );
            } else {
                self.draw_clamped_text(
                    &row1,
                    pill.x + 10.0,
                    pill.y + 20.0,
                    13.0,
                    text_max_w,
                    pal.text,
                );
                self.draw_clamped_text(
                    status_msg,
                    pill.x + 10.0,
                    pill.y + 39.0,
                    12.0,
                    text_max_w,
                    msg_col,
                );
            }

            if ctx.aiming && self.power_readout_anchor.is_none() {
                self.power_readout_anchor = Some(vec2(pill.x + pill.w - 22.0, pill.y));
            }

            if show_power {
                let py = if tabletop_north {
                    pill.y + 3.0
                } else {
                    pill.y + pill.h - 7.0
                };
                draw_power_bar(Rect::new(pill.x + 10.0, py, pill.w - 20.0, 4.0), power, pal);
            }

            let btn_x = if tabletop_north {
                bar_x
            } else {
                pill.x + pill.w + 6.0
            };
            if has_cancel {
                let r_cancel = Rect::new(btn_x, bar_y, right_btn_w, BANNER_H);
                self.cancel_btn_rect = Some(r_cancel);
                self.draw_pill_button_rotated(
                    r_cancel,
                    "Cancel",
                    ctx.over_cancel,
                    false,
                    tabletop_north,
                    ctx,
                    pal,
                    UiAction::CancelAim,
                    "btn-cancel-aim",
                    "Cancel shot (Esc)",
                    None,
                );
            } else if has_skip {
                let r_skip = Rect::new(btn_x, bar_y, right_btn_w, BANNER_H);
                let label = if sw < 400.0 { "Skip" } else { "Skip Teikkaus" };
                self.draw_pill_button_rotated(
                    r_skip,
                    label,
                    false,
                    false,
                    tabletop_north,
                    ctx,
                    pal,
                    UiAction::SkipTeikkaus,
                    "btn-skip-teikkaus",
                    "Skip Teikkaus",
                    None,
                );
            }
        }

        // Hidden keyboard/screen-reader Shoot action synced into `#a11y-controls` when human can shoot.
        if (state.phase == MatchPhase::Aim || state.phase == MatchPhase::Teikkaus)
            && state.is_active_human()
            && !state.is_post_shot_busy()
        {
            self.hit_zones.push(HitZone {
                rect: Rect::new(-100.0, -100.0, 0.0, 0.0),
                action: UiAction::KeyboardShoot,
                id: "a11y-shoot",
                a11y_label: "Shoot (Space or Enter)".to_owned(),
                pressed: None,
                disabled: false,
            });
        }
    }

    #[allow(dead_code)]
    fn draw_result_banner(&mut self, ctx: &UiContext<'_>, pal: &Palette) {
        let Some((text, tone, rem_s)) = ctx.state.active_banner() else {
            return;
        };
        let sw = screen_width();
        let sh = screen_height();
        let compact_landscape = sh <= 450.0 && (sw / sh.max(1.0)) > 1.35;

        let accent = match tone {
            BannerTone::Good | BannerTone::Win => pal.good,
            BannerTone::Warn => pal.amber,
            BannerTone::Neutral => pal.primary,
        };

        let card_w = (sw - 16.0).min(416.0);
        let text_w = (card_w - 30.0).max(120.0);
        let lines = self.wrap_lines(text, 13.5, text_w);
        let line_count = lines.len().max(1);
        let card_h = (line_count as f32 * 18.0 + 30.0).max(52.0);
        let mut cx = (sw - card_w) * 0.5;
        if compact_landscape {
            cx = cx.max(240.0).min(sw - card_w - 8.0);
        }
        // Below the status strip (portrait/tablet/desktop) or beside the side card (landscape).
        let cy = if compact_landscape { 54.0 } else { 108.0 };
        let card = Rect::new(cx, cy, card_w, card_h);

        draw_rounded_box(card, 13.0, pal.card_bg, None);
        draw_rounded_border(card, 13.0, 1.8, accent);

        // Left colour accent bar inside banner card:
        draw_rounded_box(
            Rect::new(cx + 8.0, cy + 8.0, 4.0, card_h - 16.0),
            2.0,
            accent,
            None,
        );

        let tx = cx + 19.0;
        for (i, ln) in lines.iter().enumerate() {
            self.draw_clamped_text(ln, tx, cy + 22.0 + i as f32 * 18.0, 13.5, text_w, pal.text);
        }

        // Subtle tap-to-dismiss caption & timer bar at bottom of banner:
        self.draw_clamped_text(
            "Tap to continue",
            tx,
            cy + card_h - 10.0,
            10.5,
            text_w,
            pal.muted,
        );
        let frac = (rem_s / BANNER_DURATION_S).clamp(0.0, 1.0);
        let bar_w = (card_w - 28.0) * frac;
        if bar_w > 2.0 {
            draw_rounded_box(
                Rect::new(tx, cy + card_h - 5.0, bar_w, 2.5),
                1.2,
                accent,
                None,
            );
        }

        if ctx.focused_action == Some(UiAction::DismissBanner.to_code()) {
            draw_focus_ring(card, pal.focus);
        }
        self.hit_zones.push(HitZone {
            rect: card,
            action: UiAction::DismissBanner,
            id: "result-banner",
            a11y_label: format!("{text} (Tap to continue)"),
            pressed: None,
            disabled: false,
        });
    }

    fn draw_coach_callout(&mut self, ctx: &UiContext<'_>, pal: &Palette) {
        let Some((step, hint_text)) = ctx.coach_hint else {
            return;
        };
        let sw = screen_width();
        let sh = screen_height();

        let target_opt = match step {
            CoachStep::DragMolo => ctx.molo_screen,
            CoachStep::GrabStick => ctx.stick_screen.or(ctx.molo_screen),
            CoachStep::PullPower => ctx.molo_screen.or(self.power_readout_anchor),
        };
        let Some(raw_target) = target_opt else {
            return;
        };

        let max_w = (sw - 16.0).min(340.0);
        let lines = self.wrap_lines(hint_text, 12.5, (max_w - 22.0).max(120.0));
        if lines.is_empty() {
            return;
        }
        let max_line_w = lines
            .iter()
            .map(|l| self.measure(l, 12.5).0)
            .fold(140.0_f32, f32::max);
        let box_w = (max_line_w + 24.0).clamp(176.0, max_w);
        let box_h = 26.0 + lines.len() as f32 * 16.5 + 8.0;

        let molo_y = ctx.molo_screen.map(|m| m.y).unwrap_or(raw_target.y);
        let (box_x, box_y, tip, ax) = match step {
            CoachStep::DragMolo => {
                let tip = vec2(raw_target.x, (raw_target.y - 16.0).max(66.0));
                let by = (tip.y - 20.0 - box_h).clamp(56.0, (sh - 62.0 - box_h).max(56.0));
                let bx = (tip.x - box_w * 0.5).clamp(8.0, (sw - 8.0 - box_w).max(8.0));
                let ax = tip.x.clamp(bx + 18.0, bx + box_w - 18.0);
                (bx, by, tip, ax)
            }
            CoachStep::GrabStick => {
                // Keep callout above the molo and route the arrow past the molo's flank to the stick shaft.
                let side = if raw_target.x > sw * 0.5 { -1.0 } else { 1.0 };
                let tip = vec2(
                    (raw_target.x + side * 8.0).clamp(14.0, sw - 14.0),
                    raw_target.y.clamp(80.0, sh - 60.0),
                );
                let by = (molo_y - 26.0 - box_h).clamp(56.0, (sh - 62.0 - box_h).max(56.0));
                let ideal_bx = if side < 0.0 {
                    raw_target.x - box_w + 16.0
                } else {
                    raw_target.x - 16.0
                };
                let bx = ideal_bx.clamp(8.0, (sw - 8.0 - box_w).max(8.0));
                let ax = (raw_target.x + side * 24.0).clamp(bx + 18.0, bx + box_w - 18.0);
                (bx, by, tip, ax)
            }
            CoachStep::PullPower => {
                let tip = vec2(raw_target.x, (raw_target.y - 3.0).max(66.0));
                let by = (tip.y - 20.0 - box_h).clamp(56.0, (sh - 62.0 - box_h).max(56.0));
                let bx = (tip.x - box_w * 0.5).clamp(8.0, (sw - 8.0 - box_w).max(8.0));
                let ax = tip.x.clamp(bx + 18.0, bx + box_w - 18.0);
                (bx, by, tip, ax)
            }
        };

        let box_r = Rect::new(box_x, box_y, box_w, box_h);
        let anchor = vec2(ax, box_r.y + box_r.h);
        draw_callout_arrow(anchor, tip, pal.card_bg, pal.primary);

        draw_rounded_box(box_r, 12.0, pal.card_bg, None);
        draw_rounded_border(box_r, 12.0, 1.6, pal.primary);

        let step_tag = match step {
            CoachStep::DragMolo => "TIP 1/3",
            CoachStep::GrabStick => "TIP 2/3",
            CoachStep::PullPower => "TIP 3/3",
        };
        self.draw_clamped_text(
            step_tag,
            box_r.x + 11.0,
            box_r.y + 16.0,
            10.0,
            box_r.w - 22.0,
            pal.primary,
        );
        for (i, ln) in lines.iter().enumerate() {
            self.draw_clamped_text(
                ln,
                box_r.x + 11.0,
                box_r.y + 32.0 + i as f32 * 16.5,
                12.5,
                box_r.w - 20.0,
                pal.text,
            );
        }
    }

    fn draw_setup_modal(&mut self, ctx: &UiContext<'_>, pal: &Palette) {
        let sw = screen_width();
        let sh = screen_height();
        draw_rectangle(0.0, 0.0, sw, sh, pal.backdrop);

        let wide_short = sh < 470.0 && sw >= 560.0;
        let cfg = ctx.draft_config;
        let show_rotate = cfg.humans_on_multiple_sides();

        if wide_short {
            // 2-column compact setup card for phone landscape (`844x390`) — zero overflow!
            let card_w = (sw - 28.0).min(604.0);
            let card_h = 300.0;
            let cx = (sw - card_w) * 0.5;
            let cy = ((sh - card_h) * 0.5).max(6.0);
            let card = Rect::new(cx, cy, card_w, card_h);
            draw_rounded_box(card, 16.0, pal.card_bg, Some(pal.card_border));

            // Header row:
            self.draw_clamped_text("KORONA", cx + 16.0, cy + 28.0, 22.0, 140.0, pal.text);
            let pill_r = Rect::new(cx + 118.0, cy + 12.0, 62.0, 20.0);
            draw_rounded_box(pill_r, 10.0, pal.primary, None);
            self.draw_centered_text(concat!("v", env!("CARGO_PKG_VERSION")), pill_r, 10.5, pal.primary_fg);
            self.draw_right_text(
                "Finnish wooden disc game",
                cx + card_w - 16.0,
                cy + 26.0,
                12.5,
                pal.muted,
            );

            let col_gap = 14.0;
            let col_w = (card_w - 32.0 - col_gap) * 0.5;
            let left_x = cx + 16.0;
            let right_x = left_x + col_w + col_gap;

            let (r1_y, r2_y, r3_y, cta_y) = (cy + 40.0, cy + 106.0, cy + 172.0, cy + 244.0);

            // Row 1: Mode (left) | Physics (right)
            self.draw_mode_selector(Rect::new(left_x, r1_y, col_w, 62.0), cfg, ctx, pal);
            self.draw_physics_selector(Rect::new(right_x, r1_y, col_w, 62.0), cfg, ctx, pal);

            // Row 2: AI Difficulty full width (5 tiers)
            self.draw_ai_selector(Rect::new(left_x, r2_y, card_w - 32.0, 62.0), cfg, ctx, pal);

            // Row 3: Seats (left) | Rotate (right, only with humans on several sides)
            self.draw_seats_selector(Rect::new(left_x, r3_y, col_w, 62.0), cfg, ctx, pal);
            if show_rotate {
                self.draw_rotate_selector(Rect::new(right_x, r3_y, col_w, 62.0), cfg, ctx, pal);
            }

            // CTA Row: Play + Rules
            let rules_w = 128.0;
            let play_w = card_w - 32.0 - rules_w - 10.0;
            self.draw_pill_button(
                Rect::new(left_x, cta_y, play_w, 46.0),
                "Play",
                true,
                false,
                ctx,
                pal,
                UiAction::StartMatch,
                "setup-play",
                "Play Korona",
                None,
            );
            self.draw_pill_button(
                Rect::new(left_x + play_w + 10.0, cta_y, rules_w, 46.0),
                "Rules",
                false,
                false,
                ctx,
                pal,
                UiAction::OpenRules,
                "setup-rules",
                "View rules",
                None,
            );
        } else {
            // Portrait / Tablet / Desktop single-column retro 1970s box card.
            let card_w = (sw - 20.0).min(404.0);
            let card_h = if show_rotate { 484.0 } else { 414.0 };
            let cx = (sw - card_w) * 0.5;
            let cy = ((sh - card_h) * 0.5).max(10.0);
            let card = Rect::new(cx, cy, card_w, card_h);
            draw_rounded_box(card, 18.0, pal.card_bg, Some(pal.card_border));

            // Decorative 1970s vermilion top accent stripe inside card:
            draw_rounded_box(
                Rect::new(cx + 16.0, cy + 12.0, 38.0, 4.0),
                2.0,
                pal.primary,
                None,
            );

            // Title + version badge + Subtitle:
            self.draw_clamped_text("KORONA", cx + 16.0, cy + 42.0, 25.0, 180.0, pal.text);
            let pill_r = Rect::new(cx + 134.0, cy + 24.0, 64.0, 21.0);
            draw_rounded_box(pill_r, 10.5, pal.primary, None);
            self.draw_centered_text(concat!("v", env!("CARGO_PKG_VERSION")), pill_r, 10.5, pal.primary_fg);
            self.draw_clamped_text(
                "Finnish wooden disc game",
                cx + 16.0,
                cy + 61.0,
                12.5,
                card_w - 32.0,
                pal.muted,
            );

            let inner_x = cx + 14.0;
            let inner_w = card_w - 28.0;

            self.draw_mode_selector(Rect::new(inner_x, cy + 74.0, inner_w, 62.0), cfg, ctx, pal);
            self.draw_seats_selector(Rect::new(inner_x, cy + 144.0, inner_w, 62.0), cfg, ctx, pal);
            let mut next_y = cy + 214.0;
            if show_rotate {
                self.draw_rotate_selector(Rect::new(inner_x, next_y, inner_w, 62.0), cfg, ctx, pal);
                next_y += 70.0;
            }
            self.draw_ai_selector(Rect::new(inner_x, next_y, inner_w, 62.0), cfg, ctx, pal);
            self.draw_physics_selector(
                Rect::new(inner_x, next_y + 70.0, inner_w, 62.0),
                cfg,
                ctx,
                pal,
            );

            let cta_y = next_y + 140.0;
            let rules_w = (inner_w * 0.33).max(96.0);
            let play_w = inner_w - rules_w - 8.0;
            self.draw_pill_button(
                Rect::new(inner_x, cta_y, play_w, 46.0),
                "Play",
                true,
                false,
                ctx,
                pal,
                UiAction::StartMatch,
                "setup-play",
                "Play Korona",
                None,
            );
            self.draw_pill_button(
                Rect::new(inner_x + play_w + 8.0, cta_y, rules_w, 46.0),
                "Rules",
                false,
                false,
                ctx,
                pal,
                UiAction::OpenRules,
                "setup-rules",
                "View rules",
                None,
            );
        }
    }

    fn draw_mode_selector(
        &mut self,
        area: Rect,
        cfg: &MatchConfig,
        ctx: &UiContext<'_>,
        pal: &Palette,
    ) {
        self.draw_clamped_text("MODE", area.x + 2.0, area.y + 12.0, 10.5, area.w, pal.muted);
        let track = Rect::new(area.x, area.y + 17.0, area.w, 44.0);
        draw_rounded_box(track, 11.0, pal.track_bg, None);
        let gap = 4.0;
        let seg_w = (track.w - gap * 4.0) / 3.0;
        let items = [
            (GameMode::TwoPlayer, "2P", "mode-2p", "Mode: 2 Players"),
            (
                GameMode::FourPartners,
                "4P Partners",
                "mode-4p-team",
                "Mode: 4P Partners",
            ),
            (
                GameMode::FourFfa,
                "4P FFA",
                "mode-4p-ffa",
                "Mode: 4P Free-for-All",
            ),
        ];
        for (i, (m, label, id, a11y)) in items.iter().enumerate() {
            let rx = track.x + gap + i as f32 * (seg_w + gap);
            let r = Rect::new(rx, track.y + 2.0, seg_w, 40.0);
            // Hit target uses full 44 px height for mobile touch comfort!
            let hit_r = Rect::new(rx, track.y, seg_w, 44.0);
            let sel = cfg.mode == *m;
            self.draw_segment_item(
                r,
                hit_r,
                label,
                sel,
                ctx,
                pal,
                UiAction::SetMode(*m),
                id,
                a11y,
            );
        }
    }

    fn draw_seats_selector(
        &mut self,
        area: Rect,
        cfg: &MatchConfig,
        ctx: &UiContext<'_>,
        pal: &Palette,
    ) {
        self.draw_clamped_text(
            "SEATS (TAP HUMAN / AI)",
            area.x + 2.0,
            area.y + 12.0,
            10.5,
            area.w,
            pal.muted,
        );
        let seats = cfg.mode.active_seats();
        let n = seats.len() as f32;
        let gap = 5.0;
        let pill_w = (area.w - gap * (n - 1.0)) / n;
        let y = area.y + 17.0;

        for (i, &seat) in seats.iter().enumerate() {
            let rx = area.x + i as f32 * (pill_w + gap);
            let r = Rect::new(rx, y, pill_w, 44.0);
            let is_hu = cfg.is_human(seat);
            let role = if is_hu { "Human" } else { "AI" };
            let label = if seats.len() == 2 && pill_w >= 120.0 {
                format!("{}: {role}", seat.name())
            } else {
                format!("{}: {role}", seat.short())
            };
            let id = match seat {
                Seat::South => "seat-s",
                Seat::West => "seat-w",
                Seat::North => "seat-n",
                Seat::East => "seat-e",
            };
            let a11y = format!(
                "{} seat: {}",
                seat.name(),
                if is_hu { "Human" } else { "AI" }
            );
            let side = cfg.mode.seat_side(seat);
            let pcol = cfg.mode.side_color(side);

            let hovered = ctx.hover_pos.map(|p| r.contains(p)).unwrap_or(false);
            let bg = if is_hu {
                if hovered {
                    pal.btn_hover
                } else {
                    pal.btn_bg
                }
            } else {
                pal.track_bg
            };
            draw_rounded_box(r, 11.0, bg, Some(pal.card_border));

            // Mini holed colour disc + text label:
            let dot_x = r.x + 12.0;
            draw_mini_holed_disc(vec2(dot_x, r.y + r.h * 0.5), 5.5, pcol, bg);
            let text_area = Rect::new(r.x + 20.0, r.y, (r.w - 24.0).max(20.0), r.h);
            self.draw_centered_text(&label, text_area, 12.0, pal.text);

            let action = UiAction::ToggleSeat(seat);
            if ctx.focused_action == Some(action.to_code()) {
                draw_focus_ring(r, pal.focus);
            }
            self.hit_zones.push(HitZone {
                rect: r,
                action,
                id,
                a11y_label: a11y,
                pressed: Some(is_hu),
                disabled: false,
            });
        }
    }

    fn draw_ai_selector(
        &mut self,
        area: Rect,
        cfg: &MatchConfig,
        ctx: &UiContext<'_>,
        pal: &Palette,
    ) {
        self.draw_clamped_text(
            "AI DIFFICULTY",
            area.x + 2.0,
            area.y + 12.0,
            10.5,
            area.w,
            pal.muted,
        );
        let track = Rect::new(area.x, area.y + 17.0, area.w, 44.0);
        draw_rounded_box(track, 11.0, pal.track_bg, None);
        let gap = 4.0;
        let seg_w = (track.w - gap * 6.0) / 5.0;
        let items = [
            (AiDifficulty::Easy, "Easy", "ai-easy", "AI: Easy"),
            (AiDifficulty::Casual, "Casual", "ai-casual", "AI: Casual"),
            (AiDifficulty::Normal, "Normal", "ai-normal", "AI: Normal"),
            (AiDifficulty::Hard, "Hard", "ai-hard", "AI: Hard"),
            (AiDifficulty::Expert, "Expert", "ai-expert", "AI: Expert"),
        ];
        for (i, (d, label, id, a11y)) in items.iter().enumerate() {
            let rx = track.x + gap + i as f32 * (seg_w + gap);
            let r = Rect::new(rx, track.y + 2.0, seg_w, 40.0);
            let hit_r = Rect::new(rx, track.y, seg_w, 44.0);
            self.draw_segment_item(
                r,
                hit_r,
                label,
                cfg.ai_difficulty == *d,
                ctx,
                pal,
                UiAction::SetAi(*d),
                id,
                a11y,
            );
        }
    }

    fn draw_physics_selector(
        &mut self,
        area: Rect,
        cfg: &MatchConfig,
        ctx: &UiContext<'_>,
        pal: &Palette,
    ) {
        self.draw_clamped_text(
            "PHYSICS FEEL",
            area.x + 2.0,
            area.y + 12.0,
            10.5,
            area.w,
            pal.muted,
        );
        let track = Rect::new(area.x, area.y + 17.0, area.w, 44.0);
        draw_rounded_box(track, 11.0, pal.track_bg, None);
        let gap = 4.0;
        let seg_w = (track.w - gap * 3.0) / 2.0;
        let items = [
            (
                PhysicsPreset::Realistic,
                "Realistic",
                "phys-realistic",
                "Physics: Realistic",
            ),
            (
                PhysicsPreset::Forgiving,
                "Forgiving",
                "phys-forgiving",
                "Physics: Forgiving",
            ),
        ];
        for (i, (p, label, id, a11y)) in items.iter().enumerate() {
            let rx = track.x + gap + i as f32 * (seg_w + gap);
            let r = Rect::new(rx, track.y + 2.0, seg_w, 40.0);
            let hit_r = Rect::new(rx, track.y, seg_w, 44.0);
            self.draw_segment_item(
                r,
                hit_r,
                label,
                cfg.physics_preset == *p,
                ctx,
                pal,
                UiAction::SetPhysics(*p),
                id,
                a11y,
            );
        }
    }

    fn draw_rotate_selector(
        &mut self,
        area: Rect,
        cfg: &MatchConfig,
        ctx: &UiContext<'_>,
        pal: &Palette,
    ) {
        let two_human_2p = cfg.is_two_human_2p();
        self.draw_clamped_text(
            if two_human_2p {
                "2P TABLE VIEW"
            } else {
                "ROTATE TO SHOOTER"
            },
            area.x + 2.0,
            area.y + 12.0,
            10.5,
            area.w,
            pal.muted,
        );
        let track = Rect::new(area.x, area.y + 17.0, area.w, 44.0);
        draw_rounded_box(track, 11.0, pal.track_bg, None);
        let gap = 4.0;
        if two_human_2p {
            let seg_w = (track.w - gap * 4.0) / 3.0;
            let items = [
                (
                    !cfg.tabletop_tilt && cfg.rotate_to_shooter,
                    "Rotate",
                    UiAction::SetRotateToShooter(true),
                    "rotate-on",
                    "2P table view: Rotate",
                ),
                (
                    !cfg.tabletop_tilt && !cfg.rotate_to_shooter,
                    "Fixed",
                    UiAction::SetRotateToShooter(false),
                    "rotate-off",
                    "2P table view: Fixed",
                ),
                (
                    cfg.tabletop_tilt,
                    "Tabletop",
                    UiAction::SetTabletopTilt(true),
                    "tabletop-on",
                    "2P table view: Tabletop tilt",
                ),
            ];
            for (i, (selected, label, action, id, a11y)) in items.iter().enumerate() {
                let rx = track.x + gap + i as f32 * (seg_w + gap);
                let r = Rect::new(rx, track.y + 2.0, seg_w, 40.0);
                let hit_r = Rect::new(rx, track.y, seg_w, 44.0);
                self.draw_segment_item(r, hit_r, label, *selected, ctx, pal, *action, id, a11y);
            }
        } else {
            let seg_w = (track.w - gap * 3.0) / 2.0;
            let items = [
                (true, "On", "rotate-on", "Rotate to shooter: On"),
                (false, "Off", "rotate-off", "Rotate to shooter: Off"),
            ];
            for (i, (on, label, id, a11y)) in items.iter().enumerate() {
                let rx = track.x + gap + i as f32 * (seg_w + gap);
                let r = Rect::new(rx, track.y + 2.0, seg_w, 40.0);
                let hit_r = Rect::new(rx, track.y, seg_w, 44.0);
                self.draw_segment_item(
                    r,
                    hit_r,
                    label,
                    cfg.rotate_to_shooter == *on,
                    ctx,
                    pal,
                    UiAction::SetRotateToShooter(*on),
                    id,
                    a11y,
                );
            }
        }
    }

    fn draw_rules_modal(&mut self, ctx: &UiContext<'_>, pal: &Palette) {
        let sw = screen_width();
        let sh = screen_height();
        draw_rectangle(0.0, 0.0, sw, sh, pal.backdrop);

        let card_w = (sw - 20.0).min(510.0);
        let card_h = (sh - 20.0).clamp(260.0, 580.0);
        let cx = (sw - card_w) * 0.5;
        let cy = (sh - card_h) * 0.5;
        let card = Rect::new(cx, cy, card_w, card_h);
        draw_rounded_box(card, 18.0, pal.card_bg, Some(pal.card_border));

        // Header + 44x44 `×` close button:
        self.draw_clamped_text(
            "Korona — Tournament Rules",
            cx + 16.0,
            cy + 31.0,
            18.0,
            card_w - 74.0,
            pal.text,
        );
        let close_r = Rect::new(cx + card_w - 52.0, cy + 6.0, 44.0, 44.0);
        self.draw_pill_button(
            close_r,
            "×",
            false,
            false,
            ctx,
            pal,
            UiAction::CloseOverlay,
            "rules-close-x",
            "Close rules",
            None,
        );

        let body_top = cy + 54.0;
        let body_bot = cy + card_h - 60.0;
        let body_h = (body_bot - body_top).max(80.0);
        let body_rect = Rect::new(cx + 12.0, body_top, card_w - 24.0, body_h);
        self.rules_body_rect = Some(body_rect);
        draw_rounded_box(body_rect, 12.0, pal.track_bg, None);

        // Measure and render scrollable sections strictly clipped inside `[body_top .. body_bot]`.
        let content_x = body_rect.x + 12.0;
        let content_w = (body_rect.w - 28.0).max(120.0);
        let mut cursor_y = 12.0_f32;
        let mut draw_items: Vec<(f32, String, f32, Color)> = Vec::with_capacity(64);

        for &(heading, paragraph) in RULES_SECTIONS {
            draw_items.push((cursor_y, heading.to_owned(), 13.5, pal.primary));
            cursor_y += 18.0;
            for line in self.wrap_lines(paragraph, 12.0, content_w) {
                draw_items.push((cursor_y, line, 12.0, pal.text));
                cursor_y += 16.0;
            }
            cursor_y += 9.0;
        }

        let total_content_h = cursor_y + 6.0;
        self.rules_max_scroll = (total_content_h - body_h).max(0.0);
        self.rules_scroll = self.rules_scroll.clamp(0.0, self.rules_max_scroll);

        for (rel_y, line, px, col) in draw_items {
            let baseline_y = body_top + rel_y - self.rules_scroll + px;
            if baseline_y >= body_top + 13.0 && baseline_y <= body_bot - 6.0 {
                self.draw_clamped_text(&line, content_x, baseline_y, px, content_w + 4.0, col);
            }
        }

        // Scrollbar indicator on the right edge of `body_rect`:
        if self.rules_max_scroll > 1.0 {
            let track_x = body_rect.x + body_rect.w - 8.0;
            let track_y = body_top + 8.0;
            let track_h = (body_h - 16.0).max(20.0);
            let thumb_h = ((body_h / total_content_h) * track_h).clamp(22.0, track_h);
            let thumb_y =
                track_y + (self.rules_scroll / self.rules_max_scroll) * (track_h - thumb_h);
            draw_rounded_box(
                Rect::new(track_x, thumb_y, 4.0, thumb_h),
                2.0,
                pal.muted,
                None,
            );
        }

        // Footer `Show tips` + `Got it` buttons (both `>= 44 px` tall):
        let fx = cx + 14.0;
        let fw = (card_w - 28.0).max(200.0);
        let fy = cy + card_h - 52.0;
        let gap = 10.0;
        let tips_w = (fw * 0.46).clamp(116.0, 176.0);
        let got_w = (fw - tips_w - gap).max(116.0);
        let tips_r = Rect::new(fx, fy, tips_w, 44.0);
        let got_r = Rect::new(fx + tips_w + gap, fy, got_w, 44.0);
        self.draw_pill_button(
            tips_r,
            "Show tips",
            false,
            false,
            ctx,
            pal,
            UiAction::ResetTips,
            "rules-show-tips",
            "Show tips",
            Some(!ctx.tips_done),
        );
        self.draw_pill_button(
            got_r,
            "Got it",
            true,
            false,
            ctx,
            pal,
            UiAction::CloseOverlay,
            "rules-got-it",
            "Got it",
            None,
        );
    }

    fn draw_gameover_modal(&mut self, ctx: &UiContext<'_>, pal: &Palette) {
        let sw = screen_width();
        let sh = screen_height();
        draw_rectangle(0.0, 0.0, sw, sh, pal.backdrop);

        let card_w = (sw - 24.0).min(392.0);
        let card_h = 266.0;
        let cx = (sw - card_w) * 0.5;
        let cy = ((sh - card_h) * 0.5).max(10.0);
        let card = Rect::new(cx, cy, card_w, card_h);
        draw_rounded_box(card, 18.0, pal.card_bg, Some(pal.card_border));

        let state = ctx.state;
        let win_side = state.winner_side.unwrap_or(0);
        let win_color = state.config.mode.side_color(win_side);
        let win_name = state.config.mode.side_name(win_side);

        draw_mini_holed_disc(vec2(cx + 28.0, cy + 32.0), 12.0, win_color, pal.card_bg);
        self.draw_clamped_text(
            &format!("{win_name} Wins!"),
            cx + 48.0,
            cy + 38.0,
            19.0,
            card_w - 64.0,
            pal.text,
        );

        let stats_box = Rect::new(cx + 14.0, cy + 58.0, card_w - 28.0, 134.0);
        draw_rounded_box(stats_box, 12.0, pal.track_bg, None);

        let num_sides = state.config.mode.num_sides();
        let mut pocket_summary = String::new();
        for s in 0..num_sides {
            if s > 0 {
                pocket_summary.push_str(" · ");
            }
            let cname = state.config.mode.side_color(s).name();
            pocket_summary.push_str(&format!(
                "{cname}: {}",
                state.pocketed_total_by_side[s as usize]
            ));
        }
        let total_fouls: u32 = state.fouls_by_side.iter().sum();

        let rows = [
            ("Turns taken", format!("{}", state.total_turns)),
            ("Strokes fired", format!("{}", state.shot_count)),
            ("Pocketed", pocket_summary),
            (
                "Fouls / Uusinta",
                format!("{total_fouls} fouls · {} tiebreaks", state.uusinta_rounds),
            ),
        ];

        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = stats_box.y + 26.0 + i as f32 * 28.0;
            self.draw_clamped_text(k, stats_box.x + 12.0, ry, 12.0, 115.0, pal.muted);
            self.draw_right_clamped_text(
                v,
                stats_box.x + stats_box.w - 12.0,
                ry,
                12.5,
                stats_box.w - 130.0,
                pal.text,
            );
        }

        let btn_y = cy + card_h - 58.0;
        let setup_w = 112.0;
        let again_w = card_w - 28.0 - setup_w - 8.0;
        self.draw_pill_button(
            Rect::new(cx + 14.0, btn_y, again_w, 44.0),
            "Play Again",
            true,
            false,
            ctx,
            pal,
            UiAction::PlayAgain,
            "end-play-again",
            "Play again",
            None,
        );
        self.draw_pill_button(
            Rect::new(cx + 14.0 + again_w + 8.0, btn_y, setup_w, 44.0),
            "Setup",
            false,
            false,
            ctx,
            pal,
            UiAction::OpenSetup,
            "end-setup",
            "Open setup",
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_segment_item(
        &mut self,
        visual_r: Rect,
        hit_r: Rect,
        label: &str,
        selected: bool,
        ctx: &UiContext<'_>,
        pal: &Palette,
        action: UiAction,
        id: &'static str,
        a11y_label: &str,
    ) {
        let hovered = ctx.hover_pos.map(|p| hit_r.contains(p)).unwrap_or(false);
        let (bg, fg) = if selected {
            (
                if hovered {
                    pal.primary_hover
                } else {
                    pal.primary
                },
                pal.primary_fg,
            )
        } else if hovered {
            (pal.btn_hover, pal.text)
        } else {
            (Color::new(0.0, 0.0, 0.0, 0.0), pal.text)
        };
        if bg.a > 0.01 {
            draw_rounded_box(visual_r, 9.0, bg, None);
        }
        self.draw_centered_text(label, visual_r, 12.5, fg);
        if ctx.focused_action == Some(action.to_code()) {
            draw_focus_ring(visual_r, pal.focus);
        }
        self.hit_zones.push(HitZone {
            rect: hit_r,
            action,
            id,
            a11y_label: a11y_label.to_owned(),
            pressed: Some(selected),
            disabled: false,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill_button(
        &mut self,
        rect: Rect,
        label: &str,
        primary: bool,
        disabled: bool,
        ctx: &UiContext<'_>,
        pal: &Palette,
        action: UiAction,
        id: &'static str,
        a11y_label: &str,
        pressed: Option<bool>,
    ) {
        self.draw_pill_button_rotated(
            rect, label, primary, disabled, false, ctx, pal, action, id, a11y_label, pressed,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill_button_rotated(
        &mut self,
        rect: Rect,
        label: &str,
        primary: bool,
        disabled: bool,
        rotated_180: bool,
        ctx: &UiContext<'_>,
        pal: &Palette,
        action: UiAction,
        id: &'static str,
        a11y_label: &str,
        pressed: Option<bool>,
    ) {
        let hovered = !disabled && ctx.hover_pos.map(|p| rect.contains(p)).unwrap_or(false);
        let (bg, fg, border) = if primary {
            (
                if hovered {
                    pal.primary_hover
                } else {
                    pal.primary
                },
                pal.primary_fg,
                None,
            )
        } else {
            (
                if hovered { pal.btn_hover } else { pal.btn_bg },
                pal.text,
                Some(pal.card_border),
            )
        };
        draw_rounded_box(rect, 12.0, bg, border);
        let px = if primary { 15.0 } else { 13.5 };
        if rotated_180 {
            self.draw_centered_text_180(label, rect, px, fg);
        } else {
            self.draw_centered_text(label, rect, px, fg);
        }
        if ctx.focused_action == Some(action.to_code()) {
            draw_focus_ring(rect, pal.focus);
        }
        self.hit_zones.push(HitZone {
            rect,
            action,
            id,
            a11y_label: a11y_label.to_owned(),
            pressed,
            disabled,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_icon_button(
        &mut self,
        rect: Rect,
        icon: IconKind,
        disabled: bool,
        ctx: &UiContext<'_>,
        pal: &Palette,
        action: UiAction,
        id: &'static str,
        a11y_label: &str,
        pressed: Option<bool>,
    ) {
        let hovered = !disabled && ctx.hover_pos.map(|p| rect.contains(p)).unwrap_or(false);
        let bg = if hovered { pal.btn_hover } else { pal.hud_bg };
        draw_rounded_box(rect, 12.0, bg, Some(pal.card_border));

        let c = vec2(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
        match icon {
            IconKind::Question => self.draw_centered_text("?", rect, 16.0, pal.text),
            IconKind::Speaker { muted } => draw_speaker_icon(c, muted, pal.text, pal.amber),
            IconKind::Settings => draw_settings_icon(c, pal.text, bg),
        }

        if ctx.focused_action == Some(action.to_code()) {
            draw_focus_ring(rect, pal.focus);
        }
        self.hit_zones.push(HitZone {
            rect,
            action,
            id,
            a11y_label: a11y_label.to_owned(),
            pressed,
            disabled,
        });
    }

    /// Synchronize `#a11y-controls`, `#help-text`, and `#live` when UI state changes.
    pub fn sync_a11y(&mut self, ctx: &UiContext<'_>) {
        let screen_name = match ctx.overlay {
            Overlay::Setup => "setup",
            Overlay::Rules => "rules",
            Overlay::None => {
                if ctx.state.phase == MatchPhase::GameOver {
                    "gameover"
                } else {
                    "game"
                }
            }
        };

        let pal = Palette::for_theme(ctx.dark_mode);
        let (help_msg, _) = self.strip_message(ctx, &pal);
        let banner_str = ctx.state.active_banner().map(|(t, _, _)| t).unwrap_or("");
        let hint_str = ctx.coach_hint.map(|(_, t)| t).unwrap_or("");

        let mut sig = format!("{screen_name}|{help_msg}|{banner_str}|{hint_str}|");
        for z in &self.hit_zones {
            sig.push_str(&format!(
                "{}:{}:{:?}:{}|",
                z.id, z.a11y_label, z.pressed, z.disabled
            ));
        }
        if sig == self.last_sync_sig {
            return;
        }
        self.last_sync_sig = sig;

        let live_candidate = if !banner_str.is_empty() {
            banner_str
        } else if !hint_str.is_empty() {
            hint_str
        } else {
            ctx.state.status_text.as_str()
        };
        let announce = if !live_candidate.is_empty() && live_candidate != self.last_announced {
            self.last_announced = live_candidate.to_owned();
            Some(self.last_announced.as_str())
        } else {
            None
        };

        let mut json = String::with_capacity(1024);
        json.push_str("{\"screen\":");
        push_json_str(&mut json, screen_name);
        json.push_str(",\"help_text\":");
        push_json_str(&mut json, help_msg);
        if let Some(ann) = announce {
            json.push_str(",\"announce\":");
            push_json_str(&mut json, ann);
        }
        json.push_str(",\"buttons\":[");
        for (i, z) in self.hit_zones.iter().enumerate() {
            if i > 0 {
                json.push(',');
            }
            let (code, arg) = z.action.to_code();
            json.push_str("{\"id\":");
            push_json_str(&mut json, z.id);
            json.push_str(",\"label\":");
            push_json_str(&mut json, &z.a11y_label);
            json.push_str(&format!(",\"code\":{code},\"arg\":{arg}"));
            if let Some(p) = z.pressed {
                json.push_str(if p {
                    ",\"pressed\":true"
                } else {
                    ",\"pressed\":false"
                });
            }
            if z.disabled {
                json.push_str(",\"disabled\":true");
            }
            json.push('}');
        }
        json.push_str("]}");

        crate::platform::sync(&json);
    }

    fn text_metrics(&self, px: f32) -> (u16, f32) {
        let master: u16 = if px > 15.5 { 52 } else { 28 };
        (master, px / (master as f32))
    }

    fn measure(&self, text: &str, px: f32) -> (f32, f32) {
        let (fs, sc) = self.text_metrics(px);
        let dim = measure_text(text, Some(&self.font), fs, sc);
        (dim.width, dim.offset_y)
    }

    fn wrap_lines(&self, text: &str, px: f32, max_w: f32) -> Vec<String> {
        let (fs, sc) = self.text_metrics(px);
        wrap_text(text, Some(&self.font), fs, sc, max_w.max(40.0))
            .lines()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn fit_string(&self, text: &str, mut px: f32, min_px: f32, max_w: f32) -> (String, f32) {
        while px > min_px {
            let (w, _) = self.measure(text, px);
            if w <= max_w {
                return (text.to_owned(), px);
            }
            px -= 0.75;
        }
        let (w, _) = self.measure(text, px);
        if w <= max_w {
            return (text.to_owned(), px);
        }
        let mut chars: Vec<char> = text.chars().collect();
        while !chars.is_empty() {
            chars.pop();
            let cand: String = chars.iter().collect::<String>() + "…";
            if self.measure(&cand, px).0 <= max_w {
                return (cand, px);
            }
        }
        ("…".to_owned(), px)
    }

    fn draw_raw_text(&self, text: &str, x: f32, y: f32, px: f32, color: Color) {
        self.draw_raw_text_rotated(text, x, y, px, color, 0.0);
    }

    fn draw_raw_text_rotated(
        &self,
        text: &str,
        x: f32,
        y: f32,
        px: f32,
        color: Color,
        rotation: f32,
    ) {
        let (font_size, font_scale) = self.text_metrics(px);
        let params = TextParams {
            font: Some(&self.font),
            font_size,
            font_scale,
            font_scale_aspect: 1.0,
            rotation,
            color,
        };
        // The UI font has a single thin weight; extra passes one device pixel apart along the
        // baseline embolden it, more for small text.
        let nudge = 1.0 / macroquad::miniquad::window::dpi_scale().clamp(1.0, 3.0);
        let passes = if px < 14.0 { 2 } else { 1 };
        let (x, y) = (x.round(), y.round());
        for i in (1..=passes).rev() {
            let d = nudge * i as f32;
            draw_text_ex(text, x + d * rotation.cos(), y + d * rotation.sin(), params.clone());
        }
        draw_text_ex(text, x, y, params);
    }

    fn draw_clamped_text(
        &self,
        text: &str,
        x: f32,
        baseline_y: f32,
        px: f32,
        max_w: f32,
        color: Color,
    ) {
        let (s, final_px) = self.fit_string(text, px, (px - 2.5).max(9.5), max_w);
        self.draw_raw_text(&s, x, baseline_y, final_px, color);
    }

    fn draw_clamped_text_180(
        &self,
        text: &str,
        right_x: f32,
        baseline_y: f32,
        px: f32,
        max_w: f32,
        color: Color,
    ) {
        let (s, final_px) = self.fit_string(text, px, (px - 2.5).max(9.5), max_w);
        self.draw_raw_text_rotated(&s, right_x, baseline_y, final_px, color, PI);
    }

    fn draw_centered_text_180(&self, text: &str, rect: Rect, px: f32, color: Color) {
        let max_w = (rect.w - 8.0).max(12.0);
        let (s, final_px) = self.fit_string(text, px, (px - 3.0).max(9.5), max_w);
        let (w, ascent) = self.measure(&s, final_px);
        let x = rect.x + (rect.w + w) * 0.5;
        let y = rect.y + (rect.h - ascent) * 0.5;
        self.draw_raw_text_rotated(&s, x, y, final_px, color, PI);
    }

    fn draw_right_text(&self, text: &str, right_x: f32, baseline_y: f32, px: f32, color: Color) {
        let (w, _) = self.measure(text, px);
        self.draw_raw_text(text, right_x - w, baseline_y, px, color);
    }

    fn draw_right_clamped_text(
        &self,
        text: &str,
        right_x: f32,
        baseline_y: f32,
        px: f32,
        max_w: f32,
        color: Color,
    ) {
        let (s, final_px) = self.fit_string(text, px, (px - 2.5).max(9.5), max_w);
        let (w, _) = self.measure(&s, final_px);
        self.draw_raw_text(&s, right_x - w, baseline_y, final_px, color);
    }

    fn draw_centered_text(&self, text: &str, rect: Rect, px: f32, color: Color) {
        let max_w = (rect.w - 8.0).max(12.0);
        let (s, final_px) = self.fit_string(text, px, (px - 3.0).max(9.5), max_w);
        let (w, ascent) = self.measure(&s, final_px);
        let x = rect.x + (rect.w - w) * 0.5;
        let y = rect.y + (rect.h + ascent * 0.78) * 0.5;
        self.draw_raw_text(&s, x, y, final_px, color);
    }
}

#[derive(Clone, Copy)]
enum IconKind {
    Question,
    Speaker { muted: bool },
    Settings,
}

fn draw_speaker_icon(c: Vec2, muted: bool, fg: Color, warn: Color) {
    // Speaker body + cone:
    draw_rectangle(c.x - 8.0, c.y - 3.5, 4.0, 7.0, fg);
    draw_triangle(
        vec2(c.x - 5.0, c.y - 3.5),
        vec2(c.x + 1.5, c.y - 8.0),
        vec2(c.x + 1.5, c.y + 8.0),
        fg,
    );
    draw_triangle(
        vec2(c.x - 5.0, c.y - 3.5),
        vec2(c.x + 1.5, c.y + 8.0),
        vec2(c.x - 5.0, c.y + 3.5),
        fg,
    );

    if muted {
        draw_line(c.x + 4.0, c.y - 4.5, c.x + 10.0, c.y + 4.5, 2.0, warn);
        draw_line(c.x + 10.0, c.y - 4.5, c.x + 4.0, c.y + 4.5, 2.0, warn);
    } else {
        draw_line(c.x + 4.5, c.y - 3.5, c.x + 6.0, c.y, 1.8, fg);
        draw_line(c.x + 6.0, c.y, c.x + 4.5, c.y + 3.5, 1.8, fg);
        draw_line(c.x + 7.5, c.y - 6.0, c.x + 9.5, c.y, 1.8, fg);
        draw_line(c.x + 9.5, c.y, c.x + 7.5, c.y + 6.0, 1.8, fg);
    }
}

fn draw_settings_icon(c: Vec2, fg: Color, hole_bg: Color) {
    // Crisp 8-tooth vector gear icon matching speaker and `?` stroke weight.
    let tooth_count = 8usize;
    let outer_r = 9.2_f32;
    let base_r = 6.6_f32;
    let half_w = 1.9_f32;
    for i in 0..tooth_count {
        let a = (i as f32) * (PI * 2.0 / tooth_count as f32);
        let dir = vec2(a.cos(), a.sin());
        let perp = vec2(-dir.y, dir.x) * half_w;
        let p0 = c + dir * (base_r - 1.2) + perp;
        let p1 = c + dir * (base_r - 1.2) - perp;
        let p2 = c + dir * outer_r - perp * 0.78;
        let p3 = c + dir * outer_r + perp * 0.78;
        draw_triangle(p0, p1, p2, fg);
        draw_triangle(p0, p2, p3, fg);
    }
    draw_circle(c.x, c.y, base_r, fg);
    draw_circle(c.x, c.y, 2.9, hole_bg);
}

fn draw_mini_holed_disc(center: Vec2, r: f32, color: PieceColor, hole_bg: Color) {
    let fill = match color {
        PieceColor::Red => Color::from_rgba(198, 40, 40, 255),
        PieceColor::Black => Color::from_rgba(38, 38, 42, 255),
        PieceColor::Gold => Color::from_rgba(201, 138, 24, 255),
        PieceColor::Green => Color::from_rgba(35, 107, 67, 255),
    };
    let rim = match color {
        PieceColor::Black => Color::from_rgba(155, 146, 132, 220),
        _ => Color::from_rgba(255, 240, 215, 160),
    };
    draw_circle(center.x, center.y, r, fill);
    draw_circle_lines(center.x, center.y, r, 1.2, rim);
    draw_circle(center.x, center.y, (r * 0.30).max(1.8), hole_bg);
}

fn draw_power_bar(rect: Rect, power01: f32, pal: &Palette) {
    draw_rounded_box(rect, rect.h * 0.5, pal.track_bg, None);
    let fill_w = (rect.w * power01.clamp(0.0, 1.0)).max(rect.h);
    let col = if power01 > 0.82 {
        pal.primary
    } else {
        pal.amber
    };
    draw_rounded_box(
        Rect::new(rect.x, rect.y, fill_w.min(rect.w), rect.h),
        rect.h * 0.5,
        col,
        None,
    );
}

fn draw_callout_arrow(anchor: Vec2, tip: Vec2, halo: Color, accent: Color) {
    let delta = tip - anchor;
    let len = delta.length();
    if len < 6.0 {
        return;
    }
    let u = delta / len;
    let n = vec2(-u.y, u.x);
    let head_len = 10.5_f32.min(len * 0.55);
    let head_w = 5.6_f32;
    let shaft_end = tip - u * (head_len * 0.72);

    draw_line(anchor.x, anchor.y, shaft_end.x, shaft_end.y, 4.4, halo);
    draw_line(anchor.x, anchor.y, shaft_end.x, shaft_end.y, 2.4, accent);
    draw_circle(anchor.x, anchor.y, 3.0, accent);
    draw_triangle(
        tip,
        tip - u * head_len + n * head_w,
        tip - u * head_len - n * head_w,
        accent,
    );
}

fn draw_focus_ring(rect: Rect, color: Color) {
    let pad = 2.0;
    let r = Rect::new(
        rect.x - pad,
        rect.y - pad,
        rect.w + pad * 2.0,
        rect.h + pad * 2.0,
    );
    draw_rounded_border(r, 12.0, 2.4, color);
}

fn draw_rounded_box(rect: Rect, radius: f32, fill: Color, border: Option<Color>) {
    let r = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
    if r <= 0.5 {
        draw_rectangle(rect.x, rect.y, rect.w, rect.h, fill);
    } else {
        draw_rectangle(rect.x + r, rect.y, rect.w - 2.0 * r, rect.h, fill);
        draw_rectangle(rect.x, rect.y + r, r, rect.h - 2.0 * r, fill);
        draw_rectangle(rect.x + rect.w - r, rect.y + r, r, rect.h - 2.0 * r, fill);
        for &(cx, cy) in &[
            (rect.x + r, rect.y + r),
            (rect.x + rect.w - r, rect.y + r),
            (rect.x + r, rect.y + rect.h - r),
            (rect.x + rect.w - r, rect.y + rect.h - r),
        ] {
            draw_circle(cx, cy, r, fill);
        }
    }

    if let Some(b_col) = border {
        draw_rounded_border(rect, r, 1.2, b_col);
    }
}

fn draw_rounded_border(rect: Rect, r: f32, thickness: f32, color: Color) {
    let r = r.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
    draw_line(
        rect.x + r,
        rect.y,
        rect.x + rect.w - r,
        rect.y,
        thickness,
        color,
    );
    draw_line(
        rect.x + r,
        rect.y + rect.h,
        rect.x + rect.w - r,
        rect.y + rect.h,
        thickness,
        color,
    );
    draw_line(
        rect.x,
        rect.y + r,
        rect.x,
        rect.y + rect.h - r,
        thickness,
        color,
    );
    draw_line(
        rect.x + rect.w,
        rect.y + r,
        rect.x + rect.w,
        rect.y + rect.h - r,
        thickness,
        color,
    );

    let corners = [
        (
            rect.x + r,
            rect.y + r,
            std::f32::consts::PI,
            1.5 * std::f32::consts::PI,
        ),
        (
            rect.x + rect.w - r,
            rect.y + r,
            1.5 * std::f32::consts::PI,
            2.0 * std::f32::consts::PI,
        ),
        (
            rect.x + rect.w - r,
            rect.y + rect.h - r,
            0.0,
            0.5 * std::f32::consts::PI,
        ),
        (
            rect.x + r,
            rect.y + rect.h - r,
            0.5 * std::f32::consts::PI,
            std::f32::consts::PI,
        ),
    ];
    for (cx, cy, a0, a1) in corners {
        let segs = 5usize;
        for i in 0..segs {
            let t0 = a0 + (a1 - a0) * (i as f32 / segs as f32);
            let t1 = a0 + (a1 - a0) * ((i + 1) as f32 / segs as f32);
            draw_line(
                cx + r * t0.cos(),
                cy + r * t0.sin(),
                cx + r * t1.cos(),
                cy + r * t1.sin(),
                thickness,
                color,
            );
        }
    }
}

/// Height of the single static two-row status banner (v0.1.8).
pub const BANNER_H: f32 = 52.0;

/// Row 1 of the static banner: latest shot result, or opening info before the first shot.
pub fn banner_row1(state: &crate::rules::MatchState) -> String {
    if !state.last_result.is_empty() {
        state.last_result.clone()
    } else {
        "Opening break: hit the pack firmly".to_owned()
    }
}
