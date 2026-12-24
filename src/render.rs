//! Tilted 3D macroquad renderer (`Camera3D`) for the retro 1970s Finnish varnished birch
//! Korona board, recessed corner pockets, raised rails, inked markings, holed wooden discs,
//! ivory molo, aim guide, and tapered birch cue stick.

use crate::physics::{
    pocket_cutout_start, BodyState, PocketDropEvent, BASELINE_HALF_SPAN, BASELINE_OFFSET,
    CENTER_CIRCLE_R, CUE_BUTT_R, CUE_TIP_R, DISC_HEIGHT, DISC_HOLE_R, HALF_PLAY, MOLO_HEIGHT,
    MOLO_HOLE_R, POCKETS, POCKET_COORD, RAIL_HEIGHT, RAIL_THICKNESS, R_DISC, R_MOLO, R_POCKET,
};
use crate::rules::{
    MatchPhase, MatchState, PieceColor, Seat, HIGHLIGHT_DURATION_S, MIN_SHOT_POWER,
};

/// Visual length of the rendered birch cue stick (`0.19 m`) so the entire stick at 100% pull
/// fits cleanly inside `360x780` portrait without clipping at baseline ends or +/-80 deg angles.
/// Real-scale cue (98 cm, within 92-110 cm) against the 88 cm play area.
pub const VISUAL_CUE_LEN: f32 = 0.38;
use macroquad::camera::{set_camera, set_default_camera, Camera3D, Projection};
use macroquad::color::Color;
use macroquad::math::{vec2, vec3, vec4, Mat4, Vec2, Vec3};
use macroquad::models::{draw_mesh, Mesh, Vertex};
use macroquad::window::{clear_background, screen_height, screen_width};
use std::f32::consts::{PI, TAU};

#[inline]
pub fn board_to_world3(p: Vec2, h: f32) -> Vec3 {
    vec3(p.x, h, -p.y)
}

#[inline]
fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba(r, g, b, 255)
}

#[inline]
fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba(r, g, b, a)
}

#[inline]
fn scale_rgb(c: Color, k: f32) -> Color {
    Color::new(
        (c.r * k).clamp(0.0, 1.0),
        (c.g * k).clamp(0.0, 1.0),
        (c.b * k).clamp(0.0, 1.0),
        c.a,
    )
}

#[inline]
fn mix_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::new(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

fn light_dir() -> Vec3 {
    vec3(-0.36, 0.84, 0.40).normalize()
}

fn shade_normal(base: Color, normal: Vec3, ambient: f32, diffuse: f32, spec_boost: f32) -> Color {
    let l = light_dir();
    let ndl = normal.normalize_or_zero().dot(l).max(0.0);
    let k = ambient + diffuse * ndl;
    let mut out = scale_rgb(base, k);
    if spec_boost > 0.0 {
        let view = vec3(0.0, 0.82, 0.57);
        let h = (l + view).normalize();
        let spec = normal.normalize_or_zero().dot(h).max(0.0).powi(10) * spec_boost;
        out.r = (out.r + spec * 0.95).min(1.0);
        out.g = (out.g + spec * 0.88).min(1.0);
        out.b = (out.b + spec * 0.76).min(1.0);
    }
    out
}

/// Active shooter-tracking 3D camera with responsive framing across phone portrait,
/// phone landscape, tablet, and desktop aspect ratios.
#[derive(Debug)]
pub struct BoardCamera {
    current_yaw: f32,
    current_tilt: f32,
    ortho: bool,
    pub camera3d: Camera3D,
}

impl Default for BoardCamera {
    fn default() -> Self {
        let mut s = Self {
            current_yaw: 0.0,
            current_tilt: 1.0,
            ortho: false,
            camera3d: Camera3D::default(),
        };
        s.rebuild_camera_for_viewport_with_tilt(Seat::South, 1.0, true, 0.0, 1100.0, 780.0);
        s
    }
}

impl BoardCamera {
    pub fn set_ortho(&mut self, ortho: bool) {
        self.ortho = ortho;
    }

    #[cfg(test)]
    pub fn is_ortho(&self) -> bool {
        self.ortho
    }

    pub fn update_with_tilt(&mut self, target_seat: Seat, target_tilt: f32, snap: bool, dt: f32) {
        self.rebuild_camera_for_viewport_with_tilt(
            target_seat,
            target_tilt,
            snap,
            dt,
            screen_width(),
            screen_height(),
        );
    }

    pub fn snap_to_seat_with_tilt(&mut self, seat: Seat, target_tilt: f32) {
        self.current_yaw = -seat.camera_angle_deg().to_radians();
        self.current_tilt = target_tilt.clamp(-1.0, 1.0);
        self.rebuild_camera_for_viewport_with_tilt(
            seat,
            self.current_tilt,
            true,
            0.0,
            screen_width(),
            screen_height(),
        );
    }

    pub fn angle_deg(&self) -> f32 {
        (-self.current_yaw.to_degrees()).rem_euclid(360.0)
    }

    pub fn tilt_sign(&self) -> f32 {
        self.current_tilt
    }

    #[cfg(test)]
    pub fn rebuild_camera_for_viewport(
        &mut self,
        target_seat: Seat,
        snap: bool,
        dt: f32,
        raw_sw: f32,
        raw_sh: f32,
    ) {
        self.rebuild_camera_for_viewport_with_tilt(target_seat, 1.0, snap, dt, raw_sw, raw_sh);
    }

    pub fn rebuild_camera_for_viewport_with_tilt(
        &mut self,
        target_seat: Seat,
        target_tilt: f32,
        snap: bool,
        dt: f32,
        raw_sw: f32,
        raw_sh: f32,
    ) {
        let target_yaw = -target_seat.camera_angle_deg().to_radians();
        let target_tilt = target_tilt.clamp(-1.0, 1.0);
        if snap {
            self.current_yaw = target_yaw;
            self.current_tilt = target_tilt;
        } else {
            let mut diff = (target_yaw - self.current_yaw).rem_euclid(TAU);
            if diff >= PI - 1e-5 {
                diff -= TAU;
            }
            if diff.abs() < 0.0006 {
                self.current_yaw = target_yaw;
            } else {
                let alpha = 1.0 - (-8.5 * dt.clamp(0.0, 0.1)).exp();
                self.current_yaw += diff * alpha;
            }

            let tdiff = target_tilt - self.current_tilt;
            if tdiff.abs() < 0.0006 {
                self.current_tilt = target_tilt;
            } else {
                let alpha = 1.0 - (-9.5 * dt.clamp(0.0, 0.1)).exp();
                self.current_tilt += tdiff * alpha;
            }
        }

        let sw = raw_sw.max(240.0);
        let sh = raw_sh.max(240.0);
        let aspect = sw / sh;
        let compact_landscape = sh <= 450.0 && aspect > 1.35;

        // Symmetric vertical padding keeps the board strictly centered vertically across all modes
        // and leaves balanced clearance for single-side or dual-side Tabletop 2P HUD bars.
        let sym_pad = if compact_landscape { 24.0 } else { 116.0 };
        let usable_v = ((sh - 2.0 * sym_pad) / sh).clamp(0.45, 0.92);

        let out_dir = vec3(self.current_yaw.sin(), 0.0, self.current_yaw.cos());
        let up_dir = -out_dir;

        if self.ortho {
            self.current_tilt = 0.0;
            let outer_half = HALF_PLAY + RAIL_THICKNESS;
            let board_span = 2.0 * outer_half + 0.05;
            let usable_h = if aspect < 0.65 { 0.94 } else { 0.90 };
            let h_from_v = board_span / usable_v;
            let h_from_h = (board_span / usable_h) / aspect;
            let ortho_h = h_from_v.max(h_from_h);
            self.camera3d = Camera3D {
                position: vec3(0.0, 3.0, 0.0),
                target: Vec3::ZERO,
                up: up_dir,
                fovy: ortho_h,
                aspect: Some(aspect),
                projection: Projection::Orthographics,
                render_target: None,
                viewport: None,
                z_near: 1.5,
                z_far: 4.5,
            };
            return;
        }

        let elev_deg = if aspect < 0.65 {
            64.0_f32
        } else if compact_landscape {
            57.5_f32
        } else {
            55.0_f32
        };
        let polar = (90.0_f32 - elev_deg).to_radians() * self.current_tilt;
        let fovy = 36.0_f32.to_radians();
        let tan_half = (fovy * 0.5).tan();

        // Ensure full 91.44 cm outer board + rails + active cue draw-back fit without clipping.
        let d_vert = 0.555 / (tan_half * usable_v * 0.88) + 0.25;
        // Portrait phones are width-bound: keep full board + full-pull angled stick unclipped on 360x780.
        let d_horiz = if aspect < 0.65 {
            0.555 / (tan_half * aspect * 0.96) + 0.08
        } else {
            0.545 / (tan_half * aspect * 0.91) + 0.30
        };
        let dist = d_vert.max(d_horiz);

        let cam_offset = out_dir * (dist * polar.sin()) + vec3(0.0, dist * polar.cos(), 0.0);

        let outer_half = HALF_PLAY + RAIL_THICKNESS;
        let corners = [
            board_to_world3(vec2(-outer_half, -outer_half), RAIL_HEIGHT * 0.5),
            board_to_world3(vec2(outer_half, -outer_half), RAIL_HEIGHT * 0.5),
            board_to_world3(vec2(-outer_half, outer_half), RAIL_HEIGHT * 0.5),
            board_to_world3(vec2(outer_half, outer_half), RAIL_HEIGHT * 0.5),
        ];

        // Iteratively solve target shift along up_dir so the projected outer board is strictly
        // centered vertically at sh * 0.5 (compensating perspective foreshortening for both tilts).
        let mut center_shift = 0.0_f32;
        for _ in 0..3 {
            let target = up_dir * center_shift + vec3(0.0, -0.004, 0.0);
            let position = target + cam_offset;
            self.camera3d = Camera3D {
                position,
                target,
                up: up_dir,
                fovy,
                aspect: Some(aspect),
                projection: Projection::Perspective,
                render_target: None,
                viewport: None,
                z_near: 0.12,
                z_far: 20.0,
            };
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for c in corners {
                let py = self.world3_to_screen_for_viewport(c, sw, sh).y;
                min_y = min_y.min(py);
                max_y = max_y.max(py);
            }
            let span_y = (max_y - min_y).max(1.0);
            let err_y = 0.5 * (min_y + max_y) - sh * 0.5;
            if err_y.abs() < 0.02 {
                break;
            }
            center_shift -= (err_y / span_y) * (2.0 * outer_half);
        }
    }

    /// Projected screen-space edge lengths and vertical bounds of the outer board frame:
    /// `(top_width_px, bottom_width_px, left_height_px, right_height_px, min_y_px, max_y_px)`.
    pub fn board_screen_edges_for_viewport(
        &self,
        raw_sw: f32,
        raw_sh: f32,
    ) -> (f32, f32, f32, f32, f32, f32) {
        let sw = raw_sw.max(1.0);
        let sh = raw_sh.max(1.0);
        let outer = HALF_PLAY + RAIL_THICKNESS;
        let h = RAIL_HEIGHT * 0.5;
        let nw = self.board_to_screen_for_viewport(vec2(-outer, outer), h, sw, sh);
        let ne = self.board_to_screen_for_viewport(vec2(outer, outer), h, sw, sh);
        let sw_c = self.board_to_screen_for_viewport(vec2(-outer, -outer), h, sw, sh);
        let se = self.board_to_screen_for_viewport(vec2(outer, -outer), h, sw, sh);
        let top_w = ne.distance(nw);
        let bot_w = se.distance(sw_c);
        let left_h = sw_c.distance(nw);
        let right_h = se.distance(ne);
        let min_y = nw.y.min(ne.y).min(sw_c.y).min(se.y);
        let max_y = nw.y.max(ne.y).max(sw_c.y).max(se.y);
        (top_w, bot_w, left_h, right_h, min_y, max_y)
    }

    /// Projected screen-space metrics of the outer board frame:
    /// `(top_width_px, bottom_width_px, min_y_px, max_y_px)`.
    #[cfg(test)]
    pub fn board_screen_bounds_for_viewport(&self, raw_sw: f32, raw_sh: f32) -> (f32, f32, f32, f32) {
        let (top_w, bot_w, _left_h, _right_h, min_y, max_y) =
            self.board_screen_edges_for_viewport(raw_sw, raw_sh);
        (top_w, bot_w, min_y, max_y)
    }

    fn view_proj_matrix(&self, sw: f32, sh: f32) -> Mat4 {
        let aspect = self.camera3d.aspect.unwrap_or_else(|| sw / sh.max(1.0));
        let proj = match self.camera3d.projection {
            Projection::Perspective => Mat4::perspective_rh_gl(
                self.camera3d.fovy,
                aspect,
                self.camera3d.z_near,
                self.camera3d.z_far,
            ),
            Projection::Orthographics => {
                let top = self.camera3d.fovy * 0.5;
                let right = top * aspect;
                Mat4::orthographic_rh_gl(
                    -right,
                    right,
                    -top,
                    top,
                    self.camera3d.z_near,
                    self.camera3d.z_far,
                )
            }
        };
        let view = Mat4::look_at_rh(
            self.camera3d.position,
            self.camera3d.target,
            self.camera3d.up,
        );
        proj * view
    }

    /// Ray-cast a screen pixel coordinate `(px, py)` onto the horizontal board plane `Y = plane_y`.
    pub fn screen_to_board(&self, screen_pos: Vec2, plane_y: f32) -> Option<Vec2> {
        self.screen_to_board_for_viewport(screen_pos, plane_y, screen_width(), screen_height())
    }

    pub fn screen_to_board_for_viewport(
        &self,
        screen_pos: Vec2,
        plane_y: f32,
        raw_sw: f32,
        raw_sh: f32,
    ) -> Option<Vec2> {
        let sw = raw_sw.max(1.0);
        let sh = raw_sh.max(1.0);
        let ndc_x = (screen_pos.x / sw) * 2.0 - 1.0;
        let ndc_y = 1.0 - (screen_pos.y / sh) * 2.0;

        let inv = self.view_proj_matrix(sw, sh).inverse();
        let near_p = inv.project_point3(vec3(ndc_x, ndc_y, -1.0));
        let far_p = inv.project_point3(vec3(ndc_x, ndc_y, 1.0));
        let dir = far_p - near_p;
        if dir.y.abs() < 1e-6 {
            return None;
        }
        let t = (plane_y - near_p.y) / dir.y;
        if t <= 0.0 {
            return None;
        }
        let hit = near_p + dir * t;
        Some(vec2(hit.x, -hit.z))
    }

    /// Project a 2D board point `(x, y)` at height `plane_y` to logical screen pixels.
    pub fn board_to_screen(&self, board_pos: Vec2, plane_y: f32) -> Vec2 {
        self.board_to_screen_for_viewport(board_pos, plane_y, screen_width(), screen_height())
    }

    pub fn board_to_screen_for_viewport(
        &self,
        board_pos: Vec2,
        plane_y: f32,
        raw_sw: f32,
        raw_sh: f32,
    ) -> Vec2 {
        self.world3_to_screen_for_viewport(board_to_world3(board_pos, plane_y), raw_sw, raw_sh)
    }

    pub fn world3_to_screen(&self, world_pos: Vec3) -> Vec2 {
        self.world3_to_screen_for_viewport(world_pos, screen_width(), screen_height())
    }

    pub fn world3_to_screen_for_viewport(&self, world_pos: Vec3, raw_sw: f32, raw_sh: f32) -> Vec2 {
        let sw = raw_sw.max(1.0);
        let sh = raw_sh.max(1.0);
        let clip = self.view_proj_matrix(sw, sh).project_point3(world_pos);
        vec2((clip.x * 0.5 + 0.5) * sw, (0.5 - clip.y * 0.5) * sh)
    }
}

#[derive(Clone, Copy, Debug)]
struct ActiveDropAnim {
    pocket_idx: usize,
    color_id: u8,
    is_molo: bool,
    t: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct AimVisual<'a> {
    pub show_stick: bool,
    pub show_aim: bool,
    pub aim_clamped: bool,
    pub aim_angle_deg: f32,
    pub power01: f32,
    pub show_slide_arrows: bool,
    pub strike_flash_t: f32,
    pub reduced_motion: bool,
    pub state: &'a MatchState,
}

/// Compute 3D world-space `(tip, butt)` endpoints of the cue stick behind the active molo.
pub fn cue_stick_world_endpoints(
    state: &MatchState,
    aim_angle_deg: f32,
    power01: f32,
    aiming: bool,
    strike_flash_t: f32,
) -> (Vec3, Vec3) {
    let dir2 = state.aim_direction_for(aim_angle_deg);
    let dir3 = vec3(dir2.x, 0.0, -dir2.y).normalize();

    let pull = if strike_flash_t > 0.0 {
        0.003 + strike_flash_t * 0.04
    } else if aiming {
        0.010 + power01.clamp(0.0, 1.0) * 0.10
    } else {
        0.008
    };

    // Tilt the birch cue stick upward at 16 deg behind the molo so it clears the 20 mm rail.
    let tilt = 16.0_f32.to_radians();
    let back3 = (-dir3 * tilt.cos() + vec3(0.0, tilt.sin(), 0.0)).normalize();
    let tip = board_to_world3(state.world.molo.pos, MOLO_HEIGHT * 0.58) - dir3 * (R_MOLO + pull);
    let butt = tip + back3 * VISUAL_CUE_LEN;
    (tip, butt)
}

pub struct BoardRenderer {
    board_meshes: Vec<Mesh>,
    dyn_meshes: Vec<Mesh>,
    drop_anims: Vec<ActiveDropAnim>,
}

/// Chunked mesh builder so no single `draw_mesh` call ever approaches macroquad's
/// internal 5,000-index `QuadGl` batch cap.
struct MeshBatch {
    chunks: Vec<Mesh>,
}

impl MeshBatch {
    fn new() -> Self {
        Self {
            chunks: vec![Self::empty_chunk()],
        }
    }

    fn empty_chunk() -> Mesh {
        Mesh {
            vertices: Vec::with_capacity(1600),
            indices: Vec::with_capacity(3000),
            texture: None,
        }
    }

    fn clear(&mut self) {
        for c in &mut self.chunks {
            c.vertices.clear();
            c.indices.clear();
        }
        if self.chunks.is_empty() {
            self.chunks.push(Self::empty_chunk());
        }
    }

    fn current(&mut self) -> &mut Mesh {
        let need_new = self
            .chunks
            .last()
            .map(|m| m.indices.len() >= 2700 || m.vertices.len() >= 1800)
            .unwrap_or(true);
        if need_new {
            // Reuse an existing cleared chunk if available before allocating a new one.
            if let Some(pos) = self.chunks.iter().position(|m| m.indices.is_empty()) {
                let len = self.chunks.len();
                self.chunks.swap(pos, len - 1);
            } else {
                self.chunks.push(Self::empty_chunk());
            }
        }
        self.chunks.last_mut().unwrap()
    }

    fn draw_all(&self) {
        for c in &self.chunks {
            if !c.indices.is_empty() {
                draw_mesh(c);
            }
        }
    }
}

impl BoardRenderer {
    pub fn new() -> Self {
        let board_meshes = build_static_board_meshes();
        Self {
            board_meshes,
            dyn_meshes: vec![MeshBatch::empty_chunk()],
            drop_anims: Vec::new(),
        }
    }

    pub fn ingest_drops(&mut self, events: &mut Vec<PocketDropEvent>, reduced_motion: bool) {
        if reduced_motion {
            events.clear();
            return;
        }
        for ev in events.drain(..) {
            self.drop_anims.push(ActiveDropAnim {
                pocket_idx: ev.pocket_idx,
                color_id: ev.color_id,
                is_molo: ev.is_molo,
                t: 0.0,
            });
        }
    }

    pub fn tick(&mut self, dt: f32) {
        for anim in &mut self.drop_anims {
            anim.t += dt;
        }
        self.drop_anims.retain(|a| a.t < 0.24);
    }

    pub fn draw(&mut self, cam: &BoardCamera, dark_mode: bool, aim: AimVisual<'_>) {
        // Warm retro walnut/teal-slate room in dark mode; warm sunlit linen/parchment in light mode.
        let room_bg = if dark_mode {
            rgb(22, 27, 34)
        } else {
            rgb(239, 228, 207)
        };
        clear_background(room_bg);

        set_camera(&cam.camera3d);

        // Static birch board, recessed pockets, inked markings, and raised 3D rails.
        for m in &self.board_meshes {
            if !m.indices.is_empty() {
                draw_mesh(m);
            }
        }

        // Dynamic discs, molo, pocket-drop animations, baseline glow, aim guide, and cue stick.
        let mut batch = MeshBatch {
            chunks: std::mem::take(&mut self.dyn_meshes),
        };
        batch.clear();

        self.build_pocket_highlights(&mut batch, &aim);
        self.build_active_guides(&mut batch, &aim);
        self.build_discs_and_molo(&mut batch, &aim);
        self.build_cue_stick(&mut batch, &aim);

        batch.draw_all();
        self.dyn_meshes = batch.chunks;
        set_default_camera();
    }

    fn build_pocket_highlights(&mut self, batch: &mut MeshBatch, aim: &AimVisual<'_>) {
        let state = aim.state;
        for (pidx, &rem) in state.pocket_highlights.iter().enumerate() {
            if rem <= 0.0 {
                continue;
            }
            let elapsed = (HIGHLIGHT_DURATION_S - rem).max(0.0);
            let pulse = if aim.reduced_motion {
                0.85
            } else {
                0.45 + 0.55 * (elapsed * 10.5).sin().abs()
            };
            let fade = (rem / 0.35).clamp(0.0, 1.0);
            let expand = if aim.reduced_motion {
                0.002
            } else {
                0.006 * (1.0 - pulse)
            };
            let alpha_main = (235.0 * fade * (0.55 + 0.45 * pulse)).round() as u8;
            let alpha_glow = (120.0 * fade * pulse).round() as u8;
            let p = POCKETS[pidx];
            // Draw above the 20 mm corner rail bolster so the full 360-deg pocket ring is visible.
            push_flat_ring_2d(
                batch.current(),
                p,
                R_POCKET - 0.0035 + expand,
                R_POCKET + 0.0055 + expand,
                RAIL_HEIGHT + 0.0014,
                28,
                rgba(82, 214, 126, alpha_main),
            );
            push_flat_ring_2d(
                batch.current(),
                p,
                R_POCKET + 0.0055 + expand,
                R_POCKET + 0.0135 + expand,
                RAIL_HEIGHT + 0.0011,
                28,
                rgba(255, 232, 132, alpha_glow),
            );
        }
    }

    fn build_active_guides(&mut self, batch: &mut MeshBatch, aim: &AimVisual<'_>) {
        let state = aim.state;
        if state.phase != MatchPhase::Aim && state.phase != MatchPhase::Teikkaus {
            return;
        }
        let seat = state.active_seat;

        // Glowing active baseline track (`[-0.255 .. +0.255]` at `local_y = -0.315`).
        let glow_col = if aim.show_aim && aim.aim_clamped {
            rgba(232, 138, 8, 92)
        } else {
            rgba(214, 118, 24, 72)
        };
        let p0 = seat.local_to_world(vec2(-BASELINE_HALF_SPAN, -BASELINE_OFFSET));
        let p1 = seat.local_to_world(vec2(BASELINE_HALF_SPAN, -BASELINE_OFFSET));
        push_ribbon_2d(batch.current(), p0, p1, 0.011, 0.00065, glow_col);

        // Left / right slide chevrons flanking the molo when idle on a human turn.
        if aim.show_slide_arrows && state.world.molo.visible {
            let m_local = seat.world_to_local(state.world.molo.pos);
            let arrow_col = rgba(154, 48, 24, 175);
            for dir_x in [-1.0_f32, 1.0_f32] {
                let cx = m_local.x + dir_x * (R_MOLO + 0.020);
                if cx.abs() <= BASELINE_HALF_SPAN + 0.012 {
                    let tip = seat.local_to_world(vec2(cx + dir_x * 0.010, -BASELINE_OFFSET));
                    let b1 = seat.local_to_world(vec2(cx - dir_x * 0.004, -BASELINE_OFFSET + 0.008));
                    let b2 = seat.local_to_world(vec2(cx - dir_x * 0.004, -BASELINE_OFFSET - 0.008));
                    push_tri_3d(
                        batch.current(),
                        board_to_world3(tip, 0.0008),
                        board_to_world3(b1, 0.0008),
                        board_to_world3(b2, 0.0008),
                        arrow_col,
                    );
                }
            }
        }

        // Dotted forward aim line + power gauge arc around molo when aiming.
        if aim.show_aim && state.world.molo.visible {
            let molo_pos = state.world.molo.pos;
            let dir = state.aim_direction_for(aim.aim_angle_deg);
            let max_trace = trace_aim_distance(state, molo_pos, dir);

            let line_col = if aim.aim_clamped {
                rgba(232, 138, 8, 235)
            } else {
                rgba(62, 36, 18, 178)
            };
            let mut s = R_MOLO + 0.010;
            let dash = 0.018;
            let gap = 0.013;
            while s < max_trace {
                let e = (s + dash).min(max_trace);
                if e > s + 0.003 {
                    let a = molo_pos + dir * s;
                    let b = molo_pos + dir * e;
                    push_ribbon_2d(batch.current(), a, b, 0.0030, 0.0009, line_col);
                }
                s += dash + gap;
            }

            // Target ghost ring at contact distance.
            let ring_col = if aim.aim_clamped {
                rgba(232, 138, 8, 225)
            } else {
                rgba(198, 40, 40, 145)
            };
            let end_pt = molo_pos + dir * max_trace;
            push_flat_ring_2d(
                batch.current(),
                end_pt,
                R_MOLO * 0.42,
                R_MOLO * 0.56,
                0.00095,
                20,
                ring_col,
            );

            // Power arc behind the molo (`0..100%` fills from warm gold to vermilion).
            if aim.power01 >= MIN_SHOT_POWER {
                let p_col = mix_color(
                    rgba(218, 148, 24, 195),
                    rgba(198, 40, 40, 220),
                    aim.power01,
                );
                let sweep = PI * 0.72 * aim.power01.clamp(0.0, 1.0);
                let center_ang = dir.y.atan2(dir.x) + PI; // behind molo
                push_arc_2d(
                    batch.current(),
                    molo_pos,
                    R_MOLO + 0.006,
                    R_MOLO + 0.011,
                    center_ang - sweep * 0.5,
                    center_ang + sweep * 0.5,
                    0.0010,
                    18,
                    p_col,
                );
            }
        }
    }

    fn build_discs_and_molo(&mut self, batch: &mut MeshBatch, aim: &AimVisual<'_>) {
        let state = aim.state;

        // 1. Active game pieces (`nappulat`)
        for d in &state.world.discs {
            if d.state != BodyState::OnBoard {
                continue;
            }
            let ret_rem = state.returned_disc_glow(d.id);
            if ret_rem > 0.0 {
                let elapsed = (HIGHLIGHT_DURATION_S - ret_rem).max(0.0);
                let pulse = if aim.reduced_motion {
                    0.9
                } else {
                    0.50 + 0.50 * (elapsed * 9.5).sin().abs()
                };
                let fade = (ret_rem / 0.35).clamp(0.0, 1.0);
                let a_in = (238.0 * fade * (0.60 + 0.40 * pulse)).round() as u8;
                let a_out = (130.0 * fade * pulse).round() as u8;
                push_flat_ring_2d(
                    batch.current(),
                    d.pos,
                    R_DISC + 0.0015,
                    R_DISC + 0.0085,
                    0.00115,
                    24,
                    rgba(255, 198, 64, a_in),
                );
                push_flat_ring_2d(
                    batch.current(),
                    d.pos,
                    R_DISC + 0.0085,
                    R_DISC + 0.0170,
                    0.00095,
                    24,
                    rgba(255, 152, 32, a_out),
                );
            } else if state.is_mummo_disc(d.id) {
                // Subtle warm amber indicator halo for obligated 2P Mummo pieces.
                push_flat_ring_2d(
                    batch.current(),
                    d.pos,
                    R_DISC + 0.0025,
                    R_DISC + 0.0075,
                    0.00085,
                    24,
                    rgba(232, 138, 8, 215),
                );
            }
            let (base, mut rim_spec) = piece_palette(PieceColor::from_id(d.color_id));
            if ret_rem > 0.0 {
                rim_spec = (rim_spec + 0.35).min(0.95);
            }
            push_turned_disc(
                batch.current(),
                d.pos,
                0.0,
                R_DISC,
                DISC_HOLE_R,
                DISC_HEIGHT,
                base,
                rim_spec,
                None,
            );
        }

        // 2. Molo striker (`plutsi`) — natural birch/ivory with dark concentric groove & open hole.
        if state.world.molo.visible && state.world.molo.state == BodyState::OnBoard {
            push_turned_disc(
                batch.current(),
                state.world.molo.pos,
                0.0,
                R_MOLO,
                MOLO_HOLE_R,
                MOLO_HEIGHT,
                rgb(242, 229, 198),
                0.28,
                Some(rgb(122, 82, 38)),
            );
        }

        // 3. Animated pocket-dropping discs falling into the 3D corner pocket wells.
        let anims = self.drop_anims.clone();
        for a in anims {
            let u = (a.t / 0.24).clamp(0.0, 1.0);
            let p = POCKETS[a.pocket_idx.min(3)];
            let y_drop = -0.020 * (u * u);
            let scale = 1.0 - 0.16 * u;
            if a.is_molo {
                push_turned_disc(
                    batch.current(),
                    p,
                    y_drop,
                    R_MOLO * scale,
                    MOLO_HOLE_R * scale,
                    MOLO_HEIGHT * scale,
                    scale_rgb(rgb(242, 229, 198), 1.0 - 0.45 * u),
                    0.15,
                    None,
                );
            } else {
                let (base, spec) = piece_palette(PieceColor::from_id(a.color_id));
                push_turned_disc(
                    batch.current(),
                    p,
                    y_drop,
                    R_DISC * scale,
                    DISC_HOLE_R * scale,
                    DISC_HEIGHT * scale,
                    scale_rgb(base, 1.0 - 0.45 * u),
                    spec * 0.5,
                    None,
                );
            }
        }
    }

    fn build_cue_stick(&mut self, batch: &mut MeshBatch, aim: &AimVisual<'_>) {
        let state = aim.state;
        let show_strike = aim.strike_flash_t > 0.0;
        if (!aim.show_stick && !show_strike) || !state.world.molo.visible {
            return;
        }

        let (tip_center, butt_center) = cue_stick_world_endpoints(
            state,
            aim.aim_angle_deg,
            aim.power01,
            aim.show_aim,
            aim.strike_flash_t,
        );
        let back3 = (butt_center - tip_center).normalize_or_zero();
        let len = VISUAL_CUE_LEN;

        // Segment 1: Dark leather tip
        let p0 = tip_center;
        let p1 = tip_center + back3 * (len * 0.025);
        // Segment 2: Ivory ferrule
        let p2 = tip_center + back3 * (len * 0.060);
        // Segment 3: Varnished birch tapered shaft
        let p3 = tip_center + back3 * (len * 0.690);
        // Segment 4: Retro 1970s vermilion lacquer band
        let p4 = tip_center + back3 * (len * 0.750);
        // Segment 5: Stained walnut/ebony butt
        let p5 = butt_center;

        let r_at = |frac: f32| CUE_TIP_R + (CUE_BUTT_R - CUE_TIP_R) * frac;

        push_tapered_tube(
            batch.current(),
            p0,
            p1,
            r_at(0.0),
            r_at(0.025),
            10,
            rgb(56, 36, 22),
            true,
            false,
        );
        push_tapered_tube(
            batch.current(),
            p1,
            p2,
            r_at(0.025),
            r_at(0.060),
            10,
            rgb(242, 233, 210),
            false,
            false,
        );
        push_tapered_tube(
            batch.current(),
            p2,
            p3,
            r_at(0.060),
            r_at(0.690),
            10,
            rgb(225, 186, 122),
            false,
            false,
        );
        push_tapered_tube(
            batch.current(),
            p3,
            p4,
            r_at(0.690),
            r_at(0.750),
            10,
            rgb(186, 42, 36),
            false,
            false,
        );
        push_tapered_tube(
            batch.current(),
            p4,
            p5,
            r_at(0.750),
            r_at(1.0),
            10,
            rgb(54, 35, 22),
            false,
            true,
        );
    }
}

fn piece_palette(color: PieceColor) -> (Color, f32) {
    match color {
        // Classic 1970s Finnish lacquer palette + warm specular rim (higher on Ink Black).
        PieceColor::Red => (rgb(198, 40, 40), 0.30),
        PieceColor::Black => (rgb(38, 38, 40), 0.52),
        PieceColor::Gold => (rgb(201, 138, 24), 0.30),
        PieceColor::Green => (rgb(35, 107, 67), 0.32),
    }
}

fn trace_aim_distance(state: &MatchState, start: Vec2, dir: Vec2) -> f32 {
    let mut best = 0.85_f32;
    let limit = HALF_PLAY - R_MOLO;
    if dir.x.abs() > 1e-5 {
        let tx = ((if dir.x > 0.0 { limit } else { -limit }) - start.x) / dir.x;
        if tx > 0.0 {
            best = best.min(tx);
        }
    }
    if dir.y.abs() > 1e-5 {
        let ty = ((if dir.y > 0.0 { limit } else { -limit }) - start.y) / dir.y;
        if ty > 0.0 {
            best = best.min(ty);
        }
    }

    let rad_sum = R_MOLO + R_DISC;
    for d in &state.world.discs {
        if d.state != BodyState::OnBoard {
            continue;
        }
        let oc = d.pos - start;
        let proj = oc.dot(dir);
        if proj <= 0.0 {
            continue;
        }
        let perp_sq = oc.length_squared() - proj * proj;
        if perp_sq < rad_sum * rad_sum {
            let hit_d = proj - (rad_sum * rad_sum - perp_sq).sqrt();
            if hit_d > R_MOLO {
                best = best.min(hit_d);
            }
        }
    }
    best.clamp(R_MOLO + 0.02, 0.90)
}

/// Build the static 3D Finnish birch board meshes once at startup.
fn build_static_board_meshes() -> Vec<Mesh> {
    let mut batch = MeshBatch::new();

    let outer_h = (HALF_PLAY + RAIL_THICKNESS).min(crate::physics::BOARD_OUTER * 0.5); // 0.4572 m
    let inner_cut = 0.355_f32; // inner birch boundary clear of `0.418 - 0.0425 = 0.3755`

    // 1. Soft layered table shadow under the board plinth (`Y = -0.025`).
    for (pad, alpha) in [(0.042_f32, 26u8), (0.024, 42), (0.010, 65)] {
        push_flat_quad_y(
            batch.current(),
            vec2(-outer_h - pad + 0.008, -outer_h - pad - 0.010),
            vec2(outer_h + pad + 0.008, outer_h + pad - 0.010),
            -0.0252 + pad * 0.004,
            rgba(12, 9, 6, alpha),
        );
    }

    // 2. Lower wooden base plinth (`Y = -0.024 .. 0.0`) around outer perimeter.
    push_box_walls(
        batch.current(),
        vec2(-outer_h, -outer_h),
        vec2(outer_h, outer_h),
        -0.024,
        0.0,
        rgb(118, 76, 32),
    );

    // 3. Four recessed dark corner pocket wells (`Y = -0.022 .. 0.0`).
    let pocket_floor = rgb(32, 20, 13);
    let pocket_wall = rgb(44, 27, 17);
    for p in POCKETS {
        push_flat_disc_2d(batch.current(), p, R_POCKET, -0.022, 28, pocket_floor);
        push_cylinder_wall(batch.current(), p, R_POCKET, -0.022, 0.0002, 28, pocket_wall, true);
    }

    // 4. Varnished Finnish birch playfield (`Y = 0.0`) with procedural grain planks
    //    and 4 genuine circular corner-pocket holes!
    let birch_a = rgb(228, 195, 137); // `#e4c389`
    let birch_b = rgb(219, 182, 121);
    let planks = 18usize;
    for i in 0..planks {
        let x0 = -inner_cut + (2.0 * inner_cut) * (i as f32 / planks as f32);
        let x1 = -inner_cut + (2.0 * inner_cut) * ((i + 1) as f32 / planks as f32);
        let wave = ((i as f32 * 1.7).sin() * 0.5 + 0.5) * 0.65;
        let col = mix_color(birch_a, birch_b, wave);
        // Central + North + South plank span (`-HALF_PLAY .. +HALF_PLAY` along Y within `-inner_cut..inner_cut` X!)
        push_flat_quad_y(batch.current(), vec2(x0, -HALF_PLAY), vec2(x1, HALF_PLAY), 0.0, col);
    }
    // West and East side birch strips (`-inner_cut .. +inner_cut` along Y)
    push_flat_quad_y(
        batch.current(),
        vec2(-HALF_PLAY, -inner_cut),
        vec2(-inner_cut, inner_cut),
        0.0,
        mix_color(birch_a, birch_b, 0.35),
    );
    push_flat_quad_y(
        batch.current(),
        vec2(inner_cut, -inner_cut),
        vec2(HALF_PLAY, inner_cut),
        0.0,
        mix_color(birch_a, birch_b, 0.45),
    );

    // Corner birch patches `[sx*inner_cut .. sx*HALF_PLAY] x [sy*inner_cut .. sy*HALF_PLAY]`
    // perforated by the circular pocket opening `R_POCKET` at `(sx*POCKET_COORD, sy*POCKET_COORD)`.
    let corner_col = mix_color(birch_a, birch_b, 0.40);
    for &(sx, sy) in &[(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        build_perforated_corner_patch(batch.current(), sx, sy, inner_cut, corner_col);
        // Turned dark-birch pocket rim lip around the inner arc of each pocket opening.
        let p = vec2(sx * POCKET_COORD, sy * POCKET_COORD);
        let segs = 28usize;
        for k in 0..segs {
            let a0 = (k as f32 / segs as f32) * TAU;
            let a1 = ((k + 1) as f32 / segs as f32) * TAU;
            let m = (a0 + a1) * 0.5;
            let test = p + vec2(m.cos(), m.sin()) * (R_POCKET + 0.002);
            if test.x.abs() <= HALF_PLAY + 0.001 && test.y.abs() <= HALF_PLAY + 0.001 {
                push_arc_2d(
                    batch.current(),
                    p,
                    R_POCKET,
                    R_POCKET + 0.0032,
                    a0,
                    a1,
                    0.00045,
                    1,
                    rgb(112, 70, 30),
                );
            }
        }
    }

    // Subtle procedural birch wood-grain veins (`Y = 0.00022`).
    let grain_col = rgba(190, 146, 84, 72);
    for g in 0..22 {
        let frac = (g as f32 + 0.5) / 22.0;
        let x = -0.35 + frac * 0.70 + ((g as f32 * 2.3).sin() * 0.008);
        let y_span = if x.abs() < 0.34 { 0.42 } else { 0.33 };
        push_ribbon_2d(
            batch.current(),
            vec2(x, -y_span),
            vec2(x + ((g as f32 * 1.1).cos() * 0.012), y_span),
            0.0016,
            0.00022,
            grain_col,
        );
    }

    // Subtle ambient occlusion strip along the inner base of the 4 straight rails.
    let cutout = pocket_cutout_start();
    let ao = rgba(70, 42, 16, 48);
    push_flat_quad_y(
        batch.current(),
        vec2(-cutout, HALF_PLAY - 0.009),
        vec2(cutout, HALF_PLAY),
        0.0003,
        ao,
    );
    push_flat_quad_y(
        batch.current(),
        vec2(-cutout, -HALF_PLAY),
        vec2(cutout, -HALF_PLAY + 0.009),
        0.0003,
        ao,
    );
    push_flat_quad_y(
        batch.current(),
        vec2(-HALF_PLAY, -cutout),
        vec2(-HALF_PLAY + 0.009, cutout),
        0.0003,
        ao,
    );
    push_flat_quad_y(
        batch.current(),
        vec2(HALF_PLAY - 0.009, -cutout),
        vec2(HALF_PLAY, cutout),
        0.0003,
        ao,
    );

    // 5. Crisp dark-umber inked board markings (`Y = 0.0005`, `#2c1d12`).
    let ink = rgb(44, 29, 18);
    let line_w = 0.0025;
    let mark_y = 0.0005;

    // Centre circle (`R = 0.110 m`) + solid centre dot.
    push_flat_ring_2d(
        batch.current(),
        Vec2::ZERO,
        CENTER_CIRCLE_R - line_w * 0.5,
        CENTER_CIRCLE_R + line_w * 0.5,
        mark_y,
        64,
        ink,
    );
    push_flat_disc_2d(batch.current(), Vec2::ZERO, 0.0046, mark_y, 20, ink);

    // Four baselines (`±0.315 m`, spanning `-0.255 .. +0.255 m`) + ristikko end-crosses + midpoint ticks.
    let cross_half = 0.016_f32;
    for seat in Seat::ALL {
        let b0 = seat.local_to_world(vec2(-BASELINE_HALF_SPAN, -BASELINE_OFFSET));
        let b1 = seat.local_to_world(vec2(BASELINE_HALF_SPAN, -BASELINE_OFFSET));
        push_ribbon_2d(batch.current(), b0, b1, line_w, mark_y, ink);

        for end_x in [-BASELINE_HALF_SPAN, BASELINE_HALF_SPAN] {
            let c0 = seat.local_to_world(vec2(end_x, -BASELINE_OFFSET - cross_half));
            let c1 = seat.local_to_world(vec2(end_x, -BASELINE_OFFSET + cross_half));
            push_ribbon_2d(batch.current(), c0, c1, line_w, mark_y, ink);
            // Small outer cap beyond the cross so it forms a classic `+` ristikko.
            let h0 = seat.local_to_world(vec2(end_x - 0.012, -BASELINE_OFFSET));
            let h1 = seat.local_to_world(vec2(end_x + 0.012, -BASELINE_OFFSET));
            push_ribbon_2d(batch.current(), h0, h1, line_w, mark_y, ink);
        }

        // Playfield rail midpoint tick (`0.0`).
        let t0 = seat.local_to_world(vec2(0.0, HALF_PLAY - 0.014));
        let t1 = seat.local_to_world(vec2(0.0, HALF_PLAY));
        push_ribbon_2d(batch.current(), t0, t1, line_w, mark_y, ink);
    }

    // 6. Raised 3D honey-varnished birch rails (`Y = 0.0 .. +0.020 m`).
    let rail_base = rgb(181, 127, 61); // `#b57f3d`
    // North & South rail beams:
    push_shaded_box(
        batch.current(),
        vec2(-cutout, HALF_PLAY),
        vec2(cutout, outer_h),
        0.0,
        RAIL_HEIGHT,
        rail_base,
    );
    push_shaded_box(
        batch.current(),
        vec2(-cutout, -outer_h),
        vec2(cutout, -HALF_PLAY),
        0.0,
        RAIL_HEIGHT,
        rail_base,
    );
    // West & East rail beams:
    push_shaded_box(
        batch.current(),
        vec2(-outer_h, -cutout),
        vec2(-HALF_PLAY, cutout),
        0.0,
        RAIL_HEIGHT,
        rail_base,
    );
    push_shaded_box(
        batch.current(),
        vec2(HALF_PLAY, -cutout),
        vec2(outer_h, cutout),
        0.0,
        RAIL_HEIGHT,
        rail_base,
    );

    // Rail midpoint ticks inlaid on top of all 4 rails (`Y = RAIL_HEIGHT + 0.0003`).
    for seat in Seat::ALL {
        let r0 = seat.local_to_world(vec2(0.0, HALF_PLAY + 0.002));
        let r1 = seat.local_to_world(vec2(0.0, outer_h - 0.002));
        push_ribbon_2d(batch.current(), r0, r1, 0.0026, RAIL_HEIGHT + 0.0003, ink);
    }

    // Rounded corner bolsters wrapping each corner pocket from `R_POCKET` out to `outer_h`.
    for &(sx, sy) in &[(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        build_corner_bolster(batch.current(), sx, sy, cutout, outer_h, rail_base);
    }

    batch.chunks
}

fn build_perforated_corner_patch(
    mesh: &mut Mesh,
    sx: f32,
    sy: f32,
    inner_cut: f32,
    color: Color,
) {
    let center = vec2(sx * POCKET_COORD, sy * POCKET_COORD);
    let anchor = vec2(sx * inner_cut, sy * inner_cut);

    // Exact angular half-span from inward diagonal to the two rail jaws `(±cutout, ±HALF_PLAY)`.
    let half_span = std::f32::consts::FRAC_PI_4 + (crate::physics::POCKET_INSET / R_POCKET).asin();
    let base_angle = (anchor.y - center.y).atan2(anchor.x - center.x);
    let steps = 20usize;
    let mut arc_pts: Vec<Vec2> = Vec::with_capacity(steps + 1);

    for i in 0..=steps {
        let frac = (i as f32 / steps as f32) * 2.0 - 1.0;
        let ang = base_angle + frac * half_span;
        let mut p = center + vec2(ang.cos(), ang.sin()) * R_POCKET;
        p.x = (p.x * sx).clamp(inner_cut, HALF_PLAY) * sx;
        p.y = (p.y * sy).clamp(inner_cut, HALF_PLAY) * sy;
        arc_pts.push(p);
    }

    // Fan triangles from `anchor` and the two inner edges so the `[inner_cut..HALF_PLAY]^2` corner
    // outside `R_POCKET` is completely covered while the circular pocket mouth stays open!
    let mid = arc_pts.len() / 2;
    let edge_a = vec2(arc_pts[0].x, sy * inner_cut);
    let edge_b = vec2(sx * inner_cut, arc_pts[0].y);
    // Determine which side `arc_pts[0]` lies on (`|x| == HALF_PLAY` vs `|y| == HALF_PLAY`).
    let first_is_x_rail = (arc_pts[0].x.abs() - HALF_PLAY).abs() < (arc_pts[0].y.abs() - HALF_PLAY).abs();
    let corner_side_0 = if first_is_x_rail {
        vec2(sx * HALF_PLAY, sy * inner_cut)
    } else {
        vec2(sx * inner_cut, sy * HALF_PLAY)
    };
    let corner_side_1 = if first_is_x_rail {
        vec2(sx * inner_cut, sy * HALF_PLAY)
    } else {
        vec2(sx * HALF_PLAY, sy * inner_cut)
    };
    let _ = (edge_a, edge_b);

    push_tri_2d_y(mesh, anchor, corner_side_0, arc_pts[0], 0.0, color);
    for i in 0..mid {
        push_tri_2d_y(mesh, anchor, arc_pts[i], arc_pts[i + 1], 0.0, color);
    }
    for i in mid..(arc_pts.len() - 1) {
        push_tri_2d_y(mesh, anchor, arc_pts[i], arc_pts[i + 1], 0.0, color);
    }
    push_tri_2d_y(
        mesh,
        anchor,
        *arc_pts.last().unwrap(),
        corner_side_1,
        0.0,
        color,
    );
}

fn build_corner_bolster(
    mesh: &mut Mesh,
    sx: f32,
    sy: f32,
    cutout: f32,
    outer_h: f32,
    base: Color,
) {
    let p_center = vec2(sx * POCKET_COORD, sy * POCKET_COORD);
    // Angle range from one rail jaw `(sx * cutout, sy * HALF_PLAY)` around the outside corner to `(sx * HALF_PLAY, sy * cutout)`.
    let j_a = vec2(sx * cutout, sy * HALF_PLAY);
    let j_b = vec2(sx * HALF_PLAY, sy * cutout);
    let mut a0 = (j_a.y - p_center.y).atan2(j_a.x - p_center.x);
    let mut a1 = (j_b.y - p_center.y).atan2(j_b.x - p_center.x);

    // Choose the outer reflex arc (spanning ~200° around the outer corner `(sx, sy)`).
    let outward_ang = sy.atan2(sx);
    while (a0 - outward_ang) > PI {
        a0 -= TAU;
    }
    while (a0 - outward_ang) < -PI {
        a0 += TAU;
    }
    while (a1 - outward_ang) > PI {
        a1 -= TAU;
    }
    while (a1 - outward_ang) < -PI {
        a1 += TAU;
    }
    if a0 > a1 {
        std::mem::swap(&mut a0, &mut a1);
    }

    let steps = 16usize;
    let top_col = shade_normal(base, vec3(0.0, 1.0, 0.0), 0.76, 0.30, 0.10);

    for i in 0..steps {
        let t0 = a0 + (a1 - a0) * (i as f32 / steps as f32);
        let t1 = a0 + (a1 - a0) * ((i + 1) as f32 / steps as f32);
        let in0 = p_center + vec2(t0.cos(), t0.sin()) * R_POCKET;
        let in1 = p_center + vec2(t1.cos(), t1.sin()) * R_POCKET;

        // Outer rounded square perimeter clamp at `outer_h` with `16 mm` corner radius:
        let out0 = project_to_rounded_outer(p_center, t0, outer_h, 0.018);
        let out1 = project_to_rounded_outer(p_center, t1, outer_h, 0.018);

        // Top bolster face:
        push_quad_3d(
            mesh,
            board_to_world3(in0, RAIL_HEIGHT),
            board_to_world3(out0, RAIL_HEIGHT),
            board_to_world3(out1, RAIL_HEIGHT),
            board_to_world3(in1, RAIL_HEIGHT),
            top_col,
        );

        // Inner pocket-mouth wall (`0 .. RAIL_HEIGHT`):
        let tm = (t0 + t1) * 0.5;
        let n_in = vec3(-tm.cos(), 0.15, tm.sin()).normalize();
        let in_col = shade_normal(base, n_in, 0.45, 0.42, 0.0);
        push_quad_3d(
            mesh,
            board_to_world3(in0, 0.0),
            board_to_world3(in1, 0.0),
            board_to_world3(in1, RAIL_HEIGHT),
            board_to_world3(in0, RAIL_HEIGHT),
            in_col,
        );

        // Outer corner wall (`0 .. RAIL_HEIGHT`):
        let n_out = vec3(tm.cos(), 0.10, -tm.sin()).normalize();
        let out_col = shade_normal(base, n_out, 0.48, 0.45, 0.05);
        push_quad_3d(
            mesh,
            board_to_world3(out1, 0.0),
            board_to_world3(out0, 0.0),
            board_to_world3(out0, RAIL_HEIGHT),
            board_to_world3(out1, RAIL_HEIGHT),
            out_col,
        );
    }
}

fn project_to_rounded_outer(origin: Vec2, angle: f32, outer_h: f32, corner_r: f32) -> Vec2 {
    let dir = vec2(angle.cos(), angle.sin());
    // Ray from `origin` along `dir` to rounded box `[-outer_h, outer_h]^2` with corner radius `corner_r`.
    let inner_box = outer_h - corner_r;
    let mut lo = R_POCKET;
    let mut hi = 0.12_f32;
    for _ in 0..10 {
        let mid = (lo + hi) * 0.5;
        let p = origin + dir * mid;
        let q = vec2(
            (p.x.abs() - inner_box).max(0.0),
            (p.y.abs() - inner_box).max(0.0),
        );
        let sdf = q.length() + (p.x.abs() - inner_box).max(p.y.abs() - inner_box).min(0.0) - corner_r;
        if sdf < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    origin + dir * ((lo + hi) * 0.5)
}

#[allow(clippy::too_many_arguments)]
fn push_turned_disc(
    mesh: &mut Mesh,
    center: Vec2,
    y_base: f32,
    r_outer: f32,
    r_hole: f32,
    height: f32,
    base: Color,
    rim_spec: f32,
    groove_ring: Option<Color>,
) {
    let segs = 24usize;
    let y_top = y_base + height;
    let bevel_h = height * 0.18;
    let r_top = (r_outer - 0.0020).max(r_hole + 0.002);

    // Subtle offset contact shadow on the birch playfield (`Y = 0.00075`).
    if y_base >= -0.001 {
        let shadow_c = center + vec2(0.0024, -0.0026);
        push_flat_ring_2d(
            mesh,
            shadow_c,
            r_hole * 0.9,
            r_outer * 1.08,
            0.00075,
            20,
            rgba(22, 13, 6, 58),
        );
    }

    let top_col = shade_normal(base, vec3(0.0, 1.0, 0.0), 0.78, 0.28, rim_spec * 0.35);
    let inner_wall_col = scale_rgb(base, 0.36);

    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * TAU;
        let am = (a0 + a1) * 0.5;
        let d0 = vec2(a0.cos(), a0.sin());
        let d1 = vec2(a1.cos(), a1.sin());

        let n_side = vec3(am.cos(), 0.12, -am.sin()).normalize();
        let side_col = shade_normal(base, n_side, 0.44, 0.48, rim_spec * 0.45);

        let n_bevel = vec3(am.cos() * 0.62, 0.78, -am.sin() * 0.62).normalize();
        let bevel_col = shade_normal(base, n_bevel, 0.62, 0.42, rim_spec);

        // 1. Cylindrical outer band (`y_base .. y_top - bevel_h`).
        push_quad_3d(
            mesh,
            board_to_world3(center + d0 * r_outer, y_base),
            board_to_world3(center + d1 * r_outer, y_base),
            board_to_world3(center + d1 * r_outer, y_top - bevel_h),
            board_to_world3(center + d0 * r_outer, y_top - bevel_h),
            side_col,
        );

        // 2. Top bevel rim (`r_outer -> r_top`, `y_top - bevel_h -> y_top`).
        push_quad_3d(
            mesh,
            board_to_world3(center + d0 * r_outer, y_top - bevel_h),
            board_to_world3(center + d1 * r_outer, y_top - bevel_h),
            board_to_world3(center + d1 * r_top, y_top),
            board_to_world3(center + d0 * r_top, y_top),
            bevel_col,
        );

        // 3. Turned top annulus (`r_top -> r_hole`) with optional decorative concentric ring (on molo).
        if let Some(g_col) = groove_ring {
            let rg1 = r_hole + (r_top - r_hole) * 0.62;
            let rg0 = r_hole + (r_top - r_hole) * 0.48;
            push_quad_3d(
                mesh,
                board_to_world3(center + d0 * r_top, y_top),
                board_to_world3(center + d1 * r_top, y_top),
                board_to_world3(center + d1 * rg1, y_top),
                board_to_world3(center + d0 * rg1, y_top),
                top_col,
            );
            push_quad_3d(
                mesh,
                board_to_world3(center + d0 * rg1, y_top),
                board_to_world3(center + d1 * rg1, y_top),
                board_to_world3(center + d1 * rg0, y_top),
                board_to_world3(center + d0 * rg0, y_top),
                g_col,
            );
            push_quad_3d(
                mesh,
                board_to_world3(center + d0 * rg0, y_top),
                board_to_world3(center + d1 * rg0, y_top),
                board_to_world3(center + d1 * r_hole, y_top),
                board_to_world3(center + d0 * r_hole, y_top),
                top_col,
            );
        } else {
            push_quad_3d(
                mesh,
                board_to_world3(center + d0 * r_top, y_top),
                board_to_world3(center + d1 * r_top, y_top),
                board_to_world3(center + d1 * r_hole, y_top),
                board_to_world3(center + d0 * r_hole, y_top),
                top_col,
            );
        }

        // 4. Inner hole bore cylinder (`y_top -> y_base + 0.0009`) leaving the centre hole open
        //    so the birch board and inked baseline show right through!
        push_quad_3d(
            mesh,
            board_to_world3(center + d0 * r_hole, y_top),
            board_to_world3(center + d1 * r_hole, y_top),
            board_to_world3(center + d1 * r_hole, y_base + 0.0009),
            board_to_world3(center + d0 * r_hole, y_base + 0.0009),
            inner_wall_col,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn push_tapered_tube(
    mesh: &mut Mesh,
    a: Vec3,
    b: Vec3,
    r_a: f32,
    r_b: f32,
    segs: usize,
    base: Color,
    cap_a: bool,
    cap_b: bool,
) {
    let axis = (b - a).normalize_or_zero();
    let up_ref = if axis.y.abs() < 0.9 {
        vec3(0.0, 1.0, 0.0)
    } else {
        vec3(1.0, 0.0, 0.0)
    };
    let u = axis.cross(up_ref).normalize();
    let v = axis.cross(u).normalize();

    for i in 0..segs {
        let t0 = (i as f32 / segs as f32) * TAU;
        let t1 = ((i + 1) as f32 / segs as f32) * TAU;
        let tm = (t0 + t1) * 0.5;

        let n0 = u * t0.cos() + v * t0.sin();
        let n1 = u * t1.cos() + v * t1.sin();
        let nm = (u * tm.cos() + v * tm.sin()).normalize();
        let col = shade_normal(base, nm, 0.52, 0.44, 0.22);

        let p0a = a + n0 * r_a;
        let p1a = a + n1 * r_a;
        let p1b = b + n1 * r_b;
        let p0b = b + n0 * r_b;
        push_quad_3d(mesh, p0a, p1a, p1b, p0b, col);

        if cap_a {
            let ca = shade_normal(base, -axis, 0.50, 0.40, 0.0);
            push_tri_3d(mesh, a, p1a, p0a, ca);
        }
        if cap_b {
            let cb = shade_normal(base, axis, 0.55, 0.40, 0.1);
            push_tri_3d(mesh, b, p0b, p1b, cb);
        }
    }
}

fn push_shaded_box(mesh: &mut Mesh, min: Vec2, max: Vec2, y0: f32, y1: f32, base: Color) {
    let top = shade_normal(base, vec3(0.0, 1.0, 0.0), 0.76, 0.30, 0.10);
    push_flat_quad_y(mesh, min, max, y1, top);
    push_box_walls(mesh, min, max, y0, y1, base);
}

fn push_box_walls(mesh: &mut Mesh, min: Vec2, max: Vec2, y0: f32, y1: f32, base: Color) {
    // South face (`y = min.y`, normal `+Z` in 3D)
    let c_s = shade_normal(base, vec3(0.0, 0.1, 1.0), 0.50, 0.45, 0.05);
    push_quad_3d(
        mesh,
        board_to_world3(vec2(min.x, min.y), y0),
        board_to_world3(vec2(max.x, min.y), y0),
        board_to_world3(vec2(max.x, min.y), y1),
        board_to_world3(vec2(min.x, min.y), y1),
        c_s,
    );
    // North face (`y = max.y`, normal `-Z` in 3D)
    let c_n = shade_normal(base, vec3(0.0, 0.1, -1.0), 0.46, 0.45, 0.05);
    push_quad_3d(
        mesh,
        board_to_world3(vec2(max.x, max.y), y0),
        board_to_world3(vec2(min.x, max.y), y0),
        board_to_world3(vec2(min.x, max.y), y1),
        board_to_world3(vec2(max.x, max.y), y1),
        c_n,
    );
    // East face (`x = max.x`, normal `+X` in 3D)
    let c_e = shade_normal(base, vec3(1.0, 0.1, 0.0), 0.48, 0.45, 0.05);
    push_quad_3d(
        mesh,
        board_to_world3(vec2(max.x, min.y), y0),
        board_to_world3(vec2(max.x, max.y), y0),
        board_to_world3(vec2(max.x, max.y), y1),
        board_to_world3(vec2(max.x, min.y), y1),
        c_e,
    );
    // West face (`x = min.x`, normal `-X` in 3D)
    let c_w = shade_normal(base, vec3(-1.0, 0.1, 0.0), 0.52, 0.45, 0.05);
    push_quad_3d(
        mesh,
        board_to_world3(vec2(min.x, max.y), y0),
        board_to_world3(vec2(min.x, min.y), y0),
        board_to_world3(vec2(min.x, min.y), y1),
        board_to_world3(vec2(min.x, max.y), y1),
        c_w,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_cylinder_wall(
    mesh: &mut Mesh,
    center: Vec2,
    r: f32,
    y0: f32,
    y1: f32,
    segs: usize,
    base: Color,
    inward: bool,
) {
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * TAU;
        let am = (a0 + a1) * 0.5;
        let p0 = center + vec2(a0.cos(), a0.sin()) * r;
        let p1 = center + vec2(a1.cos(), a1.sin()) * r;
        let sign = if inward { -1.0 } else { 1.0 };
        let n = vec3(sign * am.cos(), 0.1, -sign * am.sin()).normalize();
        let col = shade_normal(base, n, 0.45, 0.45, 0.0);
        push_quad_3d(
            mesh,
            board_to_world3(p0, y0),
            board_to_world3(p1, y0),
            board_to_world3(p1, y1),
            board_to_world3(p0, y1),
            col,
        );
    }
}

fn push_flat_quad_y(mesh: &mut Mesh, min: Vec2, max: Vec2, y: f32, color: Color) {
    push_quad_3d(
        mesh,
        board_to_world3(vec2(min.x, min.y), y),
        board_to_world3(vec2(max.x, min.y), y),
        board_to_world3(vec2(max.x, max.y), y),
        board_to_world3(vec2(min.x, max.y), y),
        color,
    );
}

fn push_ribbon_2d(mesh: &mut Mesh, a: Vec2, b: Vec2, width: f32, y: f32, color: Color) {
    let d = b - a;
    let len = d.length();
    if len < 1e-6 {
        return;
    }
    let perp = vec2(-d.y / len, d.x / len) * (width * 0.5);
    push_quad_3d(
        mesh,
        board_to_world3(a - perp, y),
        board_to_world3(b - perp, y),
        board_to_world3(b + perp, y),
        board_to_world3(a + perp, y),
        color,
    );
}

fn push_flat_disc_2d(mesh: &mut Mesh, center: Vec2, r: f32, y: f32, segs: usize, color: Color) {
    let c3 = board_to_world3(center, y);
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * TAU;
        let p0 = board_to_world3(center + vec2(a0.cos(), a0.sin()) * r, y);
        let p1 = board_to_world3(center + vec2(a1.cos(), a1.sin()) * r, y);
        push_tri_3d(mesh, c3, p0, p1, color);
    }
}

fn push_flat_ring_2d(
    mesh: &mut Mesh,
    center: Vec2,
    r_in: f32,
    r_out: f32,
    y: f32,
    segs: usize,
    color: Color,
) {
    push_arc_2d(mesh, center, r_in, r_out, 0.0, TAU, y, segs, color);
}

#[allow(clippy::too_many_arguments)]
fn push_arc_2d(
    mesh: &mut Mesh,
    center: Vec2,
    r_in: f32,
    r_out: f32,
    a_start: f32,
    a_end: f32,
    y: f32,
    segs: usize,
    color: Color,
) {
    let segs = segs.max(1);
    for i in 0..segs {
        let a0 = a_start + (a_end - a_start) * (i as f32 / segs as f32);
        let a1 = a_start + (a_end - a_start) * ((i + 1) as f32 / segs as f32);
        let d0 = vec2(a0.cos(), a0.sin());
        let d1 = vec2(a1.cos(), a1.sin());
        push_quad_3d(
            mesh,
            board_to_world3(center + d0 * r_in, y),
            board_to_world3(center + d0 * r_out, y),
            board_to_world3(center + d1 * r_out, y),
            board_to_world3(center + d1 * r_in, y),
            color,
        );
    }
}

fn push_tri_2d_y(mesh: &mut Mesh, a: Vec2, b: Vec2, c: Vec2, y: f32, color: Color) {
    push_tri_3d(
        mesh,
        board_to_world3(a, y),
        board_to_world3(b, y),
        board_to_world3(c, y),
        color,
    );
}

fn push_tri_3d(mesh: &mut Mesh, a: Vec3, b: Vec3, c: Vec3, color: Color) {
    let base = mesh.vertices.len() as u16;
    let rgba_b: [u8; 4] = color.into();
    for p in [a, b, c] {
        mesh.vertices.push(Vertex {
            position: p,
            uv: Vec2::ZERO,
            color: rgba_b,
            normal: vec4(0.0, 1.0, 0.0, 0.0),
        });
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
}

fn push_quad_3d(mesh: &mut Mesh, a: Vec3, b: Vec3, c: Vec3, d: Vec3, color: Color) {
    let base = mesh.vertices.len() as u16;
    let rgba_b: [u8; 4] = color.into();
    for p in [a, b, c, d] {
        mesh.vertices.push(Vertex {
            position: p,
            uv: Vec2::ZERO,
            color: rgba_b,
            normal: vec4(0.0, 1.0, 0.0, 0.0),
        });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::MatchConfig;

    #[test]
    fn stick_tip_and_aim_fit_viewport_360x780_at_full_pull() {
        let mut state = MatchState::new(MatchConfig::default());
        state.skip_teikkaus();
        let mut cam = BoardCamera::default();
        let (sw, sh) = (360.0_f32, 780.0_f32);
        cam.rebuild_camera_for_viewport(Seat::South, true, 0.0, sw, sh);

        for norm_x in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
            state.place_molo_norm(norm_x);
            let molo_s = cam.board_to_screen_for_viewport(state.world.molo.pos, MOLO_HEIGHT * 0.5, sw, sh);
            assert!(
                molo_s.x >= 8.0 && molo_s.x <= sw - 8.0 && molo_s.y >= 54.0 && molo_s.y <= sh - 54.0,
                "molo clipped at norm_x={norm_x}: {molo_s:?}"
            );

            for ang in [-80.0_f32, -45.0, 0.0, 45.0, 80.0] {
                let (tip3, butt3) = cue_stick_world_endpoints(&state, ang, 1.0, true, 0.0);
                let tip_s = cam.world3_to_screen_for_viewport(tip3, sw, sh);
                let butt_s = cam.world3_to_screen_for_viewport(butt3, sw, sh);
                let dir = state.aim_direction_for(ang);
                let end2 = state.world.molo.pos + dir * trace_aim_distance(&state, state.world.molo.pos, dir);
                let end_s = cam.board_to_screen_for_viewport(end2, 0.001, sw, sh);

                // Grip end must stay above the bottom strip; at extreme corner angles from the
                // baseline ends it may overhang the side edge slightly.
                assert!(butt_s.y <= sh - 50.0 && butt_s.x >= -70.0 && butt_s.x <= sw + 70.0,
                    "butt off-screen at norm_x={norm_x}, ang={ang}: {butt_s:?}");
                for (label, pt) in [("tip", tip_s), ("aim_end", end_s)] {
                    assert!(
                        pt.x >= 2.0 && pt.x <= sw - 2.0 && pt.y >= 50.0 && pt.y <= sh - 50.0,
                        "{label} clipped on 360x780 at norm_x={norm_x}, ang={ang}: {pt:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn tabletop_tilt_roundtrip_and_perspective_flip() {
        let mut cam = BoardCamera::default();
        let viewports = [
            (360.0_f32, 800.0_f32),
            (412.0, 915.0),
            (844.0, 390.0),
            (820.0, 1180.0),
            (1440.0, 900.0),
        ];
        let sample_pts = [
            vec2(0.0, 0.0),
            vec2(-0.35, -0.35),
            vec2(0.35, -0.35),
            vec2(-0.35, 0.35),
            vec2(0.35, 0.35),
            vec2(0.18, -BASELINE_OFFSET),
            vec2(-0.18, BASELINE_OFFSET),
        ];

        for (sw, sh) in viewports {
            // South tilt (+1.0): bottom (South) edge wider than top (North) edge
            cam.rebuild_camera_for_viewport_with_tilt(Seat::South, 1.0, true, 0.0, sw, sh);
            let (top_s, bot_s, _, _) = cam.board_screen_bounds_for_viewport(sw, sh);
            assert!(
                bot_s > top_s + 10.0,
                "South tilt should make bottom wider than top on {sw}x{sh}: top={top_s:.1}, bot={bot_s:.1}"
            );
            for p in sample_pts {
                let s = cam.board_to_screen_for_viewport(p, MOLO_HEIGHT * 0.5, sw, sh);
                let back = cam
                    .screen_to_board_for_viewport(s, MOLO_HEIGHT * 0.5, sw, sh)
                    .expect("south tilt unproject");
                assert!(
                    p.distance(back) < 1e-4,
                    "South tilt round-trip failed for {p:?}: got {back:?}"
                );
            }

            // North tilt (-1.0): top (North) edge wider than bottom (South) edge, North still at top of screen
            cam.rebuild_camera_for_viewport_with_tilt(Seat::South, -1.0, true, 0.0, sw, sh);
            let (top_n, bot_n, _, _) = cam.board_screen_bounds_for_viewport(sw, sh);
            assert!(
                top_n > bot_n + 10.0,
                "North tilt should make top wider than bottom on {sw}x{sh}: top={top_n:.1}, bot={bot_n:.1}"
            );
            let north_pt = cam.board_to_screen_for_viewport(vec2(0.0, BASELINE_OFFSET), 0.0, sw, sh);
            let south_pt = cam.board_to_screen_for_viewport(vec2(0.0, -BASELINE_OFFSET), 0.0, sw, sh);
            assert!(
                north_pt.y < south_pt.y,
                "North must remain at top of screen in Tabletop mode on {sw}x{sh}: north_y={}, south_y={}",
                north_pt.y, south_pt.y
            );
            for p in sample_pts {
                let s = cam.board_to_screen_for_viewport(p, MOLO_HEIGHT * 0.5, sw, sh);
                let back = cam
                    .screen_to_board_for_viewport(s, MOLO_HEIGHT * 0.5, sw, sh)
                    .expect("north tilt unproject");
                assert!(
                    p.distance(back) < 1e-4,
                    "North tilt round-trip failed for {p:?}: got {back:?}"
                );
            }
        }
    }

    #[test]
    fn board_centered_vertically_for_all_modes_and_viewports() {
        use crate::rules::GameMode;

        let configs = [
            ("2P vs AI", MatchConfig::default(), Seat::South),
            (
                "2P Tabletop South",
                MatchConfig {
                    mode: GameMode::TwoPlayer,
                    seat_human: [true, false, true, false],
                    tabletop_tilt: true,
                    ..MatchConfig::default()
                },
                Seat::South,
            ),
            (
                "2P Tabletop North",
                MatchConfig {
                    mode: GameMode::TwoPlayer,
                    seat_human: [true, false, true, false],
                    tabletop_tilt: true,
                    ..MatchConfig::default()
                },
                Seat::North,
            ),
            (
                "4P Partners",
                MatchConfig {
                    mode: GameMode::FourPartners,
                    ..MatchConfig::default()
                },
                Seat::South,
            ),
            (
                "4P FFA West",
                MatchConfig {
                    mode: GameMode::FourFfa,
                    seat_human: [false, true, false, false],
                    ..MatchConfig::default()
                },
                Seat::West,
            ),
        ];

        let viewports = [
            (360.0_f32, 800.0_f32),
            (412.0, 915.0),
            (844.0, 390.0),
            (820.0, 1180.0),
            (1440.0, 900.0),
        ];

        let mut cam = BoardCamera::default();
        for (name, cfg, active_seat) in configs {
            let target_seat = cfg.camera_target_seat(active_seat);
            let target_tilt = cfg.camera_tilt_sign(active_seat);
            for (sw, sh) in viewports {
                cam.rebuild_camera_for_viewport_with_tilt(target_seat, target_tilt, true, 0.0, sw, sh);
                let (_tw, _bw, min_y, max_y) = cam.board_screen_bounds_for_viewport(sw, sh);
                let mid_y = 0.5 * (min_y + max_y);
                let err = (mid_y - sh * 0.5).abs();
                assert!(
                    err <= 2.0,
                    "Board not vertically centered for {name} on {sw}x{sh}: mid_y={mid_y:.2}, sh/2={:.2}, err={err:.2}",
                    sh * 0.5
                );
            }
        }
    }

    #[test]
    fn tabletop_north_aim_pullback_and_push_cancel_geometry() {
        use crate::rules::{clamp_aim_from_pull_local, push_cancel_state, GameMode, PushCancel};

        let cfg = MatchConfig {
            mode: GameMode::TwoPlayer,
            seat_human: [true, false, true, false],
            tabletop_tilt: true,
            ..MatchConfig::default()
        };
        let mut state = MatchState::new(cfg);
        state.skip_teikkaus();
        // Force North's turn on North baseline
        state.active_seat = Seat::North;
        state.place_molo_norm(0.0);

        let (sw, sh) = (820.0_f32, 1180.0_f32);
        let mut cam = BoardCamera::default();
        cam.rebuild_camera_for_viewport_with_tilt(
            state.camera_target_seat(),
            state.camera_tilt_sign(),
            true,
            0.0,
            sw,
            sh,
        );

        let molo_w = state.world.molo.pos;
        let molo_s = cam.board_to_screen_for_viewport(molo_w, MOLO_HEIGHT * 0.5, sw, sh);
        // Forward from North's seat points downward on screen (+Y in screen coords)
        let ahead_w = Seat::North.local_to_world(Seat::North.world_to_local(molo_w) + vec2(0.0, 0.1));
        let ahead_s = cam.board_to_screen_for_viewport(ahead_w, MOLO_HEIGHT * 0.5, sw, sh);
        let fwd = (ahead_s - molo_s).normalize();
        assert!(fwd.y > 0.9, "North forward on screen must point downward (+y), got {fwd:?}");

        // Cue stick butt must be ABOVE the molo (smaller screen Y, pointing toward North player)
        let (tip3, butt3) = cue_stick_world_endpoints(&state, 0.0, 0.8, true, 0.0);
        let tip_s = cam.world3_to_screen_for_viewport(tip3, sw, sh);
        let butt_s = cam.world3_to_screen_for_viewport(butt3, sw, sh);
        assert!(
            butt_s.y < tip_s.y && tip_s.y < molo_s.y,
            "North stick should extend upward toward top edge: butt_y={}, tip_y={}, molo_y={}",
            butt_s.y, tip_s.y, molo_s.y
        );

        // Pulling UPWARD (away from board) aims straight ahead (0 deg) and does NOT cancel
        let pull_up_screen = molo_s + vec2(0.0, -90.0);
        let pull_world = cam
            .screen_to_board_for_viewport(pull_up_screen, MOLO_HEIGHT * 0.5, sw, sh)
            .unwrap();
        let pull_local = Seat::North.world_to_local(molo_w) - Seat::North.world_to_local(pull_world);
        let (ang, clamped) = clamp_aim_from_pull_local(pull_local, 0.0);
        assert!(ang.abs() < 1.0 && !clamped, "Pulling straight up should aim 0 deg, got {ang}");
        assert_eq!(push_cancel_state(vec2(0.0, -90.0), fwd, 120.0), PushCancel::None);

        // Pushing DOWNWARD (into the board, past -100%) triggers PushCancel::Reset
        assert_eq!(push_cancel_state(vec2(0.0, 140.0), fwd, 120.0), PushCancel::Reset);
    }

    #[test]
    fn ortho_exact_square_roundtrip_and_centering() {
        use crate::rules::GameMode;

        let configs = [
            ("2P", MatchConfig { ortho_view: true, ..MatchConfig::default() }, Seat::South),
            (
                "2P Tabletop South",
                MatchConfig {
                    mode: GameMode::TwoPlayer,
                    seat_human: [true, false, true, false],
                    tabletop_tilt: true,
                    ortho_view: true,
                    ..MatchConfig::default()
                },
                Seat::South,
            ),
            (
                "2P Tabletop North",
                MatchConfig {
                    mode: GameMode::TwoPlayer,
                    seat_human: [true, false, true, false],
                    tabletop_tilt: true,
                    ortho_view: true,
                    ..MatchConfig::default()
                },
                Seat::North,
            ),
            (
                "4P Partners",
                MatchConfig {
                    mode: GameMode::FourPartners,
                    ortho_view: true,
                    ..MatchConfig::default()
                },
                Seat::South,
            ),
            (
                "4P FFA West",
                MatchConfig {
                    mode: GameMode::FourFfa,
                    seat_human: [false, true, false, false],
                    ortho_view: true,
                    ..MatchConfig::default()
                },
                Seat::West,
            ),
            (
                "4P FFA North",
                MatchConfig {
                    mode: GameMode::FourFfa,
                    seat_human: [false, false, true, false],
                    ortho_view: true,
                    ..MatchConfig::default()
                },
                Seat::North,
            ),
        ];

        let viewports = [
            (360.0_f32, 800.0_f32),
            (412.0, 915.0),
            (844.0, 390.0),
            (820.0, 1180.0),
            (1440.0, 900.0),
        ];
        let sample_pts = [
            vec2(0.0, 0.0),
            vec2(-0.35, -0.35),
            vec2(0.35, -0.35),
            vec2(-0.35, 0.35),
            vec2(0.35, 0.35),
            vec2(0.18, -BASELINE_OFFSET),
            vec2(-0.18, BASELINE_OFFSET),
        ];

        let mut cam = BoardCamera::default();
        cam.set_ortho(true);
        assert!(cam.is_ortho());

        for (name, cfg, active_seat) in configs {
            let target_seat = cfg.camera_target_seat(active_seat);
            let target_tilt = cfg.camera_tilt_sign(active_seat);
            assert_eq!(target_tilt, 0.0, "ortho tilt sign must be 0.0 for {name}");
            for (sw, sh) in viewports {
                cam.rebuild_camera_for_viewport_with_tilt(target_seat, target_tilt, true, 0.0, sw, sh);
                let (top_w, bot_w, left_h, right_h, min_y, max_y) =
                    cam.board_screen_edges_for_viewport(sw, sh);
                assert!(
                    (top_w - bot_w).abs() < 0.5,
                    "ortho width mismatch {name} {sw}x{sh}: top={top_w:.4} bot={bot_w:.4}"
                );
                assert!(
                    (left_h - right_h).abs() < 0.5,
                    "ortho height mismatch {name} {sw}x{sh}: left={left_h:.4} right={right_h:.4}"
                );
                assert!(
                    (top_w - left_h).abs() < 0.5,
                    "ortho not square {name} {sw}x{sh}: w={top_w:.4} h={left_h:.4}"
                );
                let mid_y = 0.5 * (min_y + max_y);
                assert!(
                    (mid_y - sh * 0.5).abs() <= 1.0,
                    "ortho not centered {name} {sw}x{sh}: mid_y={mid_y:.3} sh/2={:.3}",
                    sh * 0.5
                );
                for p in sample_pts {
                    let s = cam.board_to_screen_for_viewport(p, MOLO_HEIGHT * 0.5, sw, sh);
                    let back = cam
                        .screen_to_board_for_viewport(s, MOLO_HEIGHT * 0.5, sw, sh)
                        .expect("ortho unproject");
                    assert!(
                        p.distance(back) < 1e-4,
                        "ortho roundtrip failed {name} {sw}x{sh} {p:?} -> {back:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn ortho_aim_pullback_and_push_cancel_south_and_north() {
        use crate::rules::{clamp_aim_from_pull_local, push_cancel_state, GameMode, PushCancel};

        let cfg = MatchConfig {
            mode: GameMode::TwoPlayer,
            seat_human: [true, false, true, false],
            tabletop_tilt: true,
            ortho_view: true,
            ..MatchConfig::default()
        };
        let mut state = MatchState::new(cfg);
        state.skip_teikkaus();
        let (sw, sh) = (820.0_f32, 1180.0_f32);
        let mut cam = BoardCamera::default();
        cam.set_ortho(true);

        // South plays from bottom edge, pulls downward, pushes upward to cancel
        state.active_seat = Seat::South;
        state.place_molo_norm(0.0);
        cam.rebuild_camera_for_viewport_with_tilt(
            state.camera_target_seat(),
            state.camera_tilt_sign(),
            true,
            0.0,
            sw,
            sh,
        );
        let ms = state.world.molo.pos;
        let ms_s = cam.board_to_screen_for_viewport(ms, MOLO_HEIGHT * 0.5, sw, sh);
        let ahead_s = cam.board_to_screen_for_viewport(
            Seat::South.local_to_world(Seat::South.world_to_local(ms) + vec2(0.0, 0.1)),
            MOLO_HEIGHT * 0.5,
            sw,
            sh,
        );
        let fwd_s = (ahead_s - ms_s).normalize();
        assert!(fwd_s.y < -0.99, "South ortho forward should be straight up: {fwd_s:?}");
        assert!(ms_s.y > sh * 0.5, "South molo must be in bottom half: {ms_s:?}");
        let pull_s_world = cam
            .screen_to_board_for_viewport(ms_s + vec2(0.0, 90.0), MOLO_HEIGHT * 0.5, sw, sh)
            .unwrap();
        let pull_s_local = Seat::South.world_to_local(ms) - Seat::South.world_to_local(pull_s_world);
        let (ang_s, clamped_s) = clamp_aim_from_pull_local(pull_s_local, 0.0);
        assert!(ang_s.abs() < 0.5 && !clamped_s, "South ortho pull down -> 0 deg, got {ang_s}");
        assert_eq!(push_cancel_state(vec2(0.0, 90.0), fwd_s, 120.0), PushCancel::None);
        assert_eq!(push_cancel_state(vec2(0.0, -140.0), fwd_s, 120.0), PushCancel::Reset);

        // North plays from top edge in Tabletop + ortho, pulls upward, pushes downward to cancel
        state.active_seat = Seat::North;
        state.place_molo_norm(0.0);
        cam.rebuild_camera_for_viewport_with_tilt(
            state.camera_target_seat(),
            state.camera_tilt_sign(),
            true,
            0.0,
            sw,
            sh,
        );
        let mn = state.world.molo.pos;
        let mn_s = cam.board_to_screen_for_viewport(mn, MOLO_HEIGHT * 0.5, sw, sh);
        let ahead_n = cam.board_to_screen_for_viewport(
            Seat::North.local_to_world(Seat::North.world_to_local(mn) + vec2(0.0, 0.1)),
            MOLO_HEIGHT * 0.5,
            sw,
            sh,
        );
        let fwd_n = (ahead_n - mn_s).normalize();
        assert!(fwd_n.y > 0.99, "North ortho forward should be straight down: {fwd_n:?}");
        assert!(mn_s.y < sh * 0.5, "North molo must be in top half: {mn_s:?}");
        let (tip_n, butt_n) = cue_stick_world_endpoints(&state, 0.0, 0.8, true, 0.0);
        let tip_ns = cam.world3_to_screen_for_viewport(tip_n, sw, sh);
        let butt_ns = cam.world3_to_screen_for_viewport(butt_n, sw, sh);
        assert!(butt_ns.y < tip_ns.y && tip_ns.y < mn_s.y, "North ortho stick points up");
        let pull_n_world = cam
            .screen_to_board_for_viewport(mn_s + vec2(0.0, -90.0), MOLO_HEIGHT * 0.5, sw, sh)
            .unwrap();
        let pull_n_local = Seat::North.world_to_local(mn) - Seat::North.world_to_local(pull_n_world);
        let (ang_n, clamped_n) = clamp_aim_from_pull_local(pull_n_local, 0.0);
        assert!(ang_n.abs() < 0.5 && !clamped_n, "North ortho pull up -> 0 deg, got {ang_n}");
        assert_eq!(push_cancel_state(vec2(0.0, -90.0), fwd_n, 120.0), PushCancel::None);
        assert_eq!(push_cancel_state(vec2(0.0, 140.0), fwd_n, 120.0), PushCancel::Reset);
    }
}
