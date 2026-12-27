//! Tilted 3D macroquad renderer (`Camera3D`) for the retro 1970s Finnish varnished birch
//! Korona board, recessed corner pockets, raised rails, inked markings, holed wooden discs,
//! ivory molo, aim guide, and tapered birch cue stick.

use crate::physics::{
    BodyState, PocketDropEvent, BASELINE_HALF_SPAN, BASELINE_OFFSET, CENTER_CIRCLE_R, CUE_BUTT_R,
    CUE_TIP_R, DISC_HEIGHT, DISC_HOLE_R, HALF_PLAY, MOLO_HEIGHT, MOLO_HOLE_R, POCKETS,
    POCKET_COORD, POCKET_MARGIN, RAIL_THICKNESS, R_DISC, R_MOLO, R_POCKET,
};
use crate::rules::{
    MatchPhase, MatchState, PieceColor, PlayerLevel, Seat, HIGHLIGHT_DURATION_S, MIN_SHOT_POWER,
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

/// Rendered rail height: kept lower than the physical 20 mm so tilted cameras never hide
/// the near side of the corner pockets.
const RAIL_VISUAL_HEIGHT: f32 = 0.012;
/// Width of the plywood cut-edge ring drawn around each pocket hole.
const POCKET_EDGE_RING: f32 = 0.0020;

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

        let elev_deg = if aspect < 0.65 { 66.0_f32 } else { 62.0_f32 };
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
            board_to_world3(vec2(-outer_half, -outer_half), RAIL_VISUAL_HEIGHT * 0.5),
            board_to_world3(vec2(outer_half, -outer_half), RAIL_VISUAL_HEIGHT * 0.5),
            board_to_world3(vec2(-outer_half, outer_half), RAIL_VISUAL_HEIGHT * 0.5),
            board_to_world3(vec2(outer_half, outer_half), RAIL_VISUAL_HEIGHT * 0.5),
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

    /// Minimum visible birch strip (m) between any pocket's outer cut-edge ring and the near
    /// rail's perspective occlusion, over all four pockets, for the current camera.
    pub fn pocket_rail_clearance(&self) -> f32 {
        if self.ortho {
            return POCKET_MARGIN - POCKET_EDGE_RING;
        }
        let c = self.camera3d.position;
        let mut worst = f32::INFINITY;
        for p in POCKETS {
            for i in 0..360 {
                let a = i as f32 / 360.0 * TAU;
                let q = p + vec2(a.cos(), a.sin()) * (R_POCKET + POCKET_EDGE_RING);
                let d = c - board_to_world3(q, 0.0);
                let horiz = (d.x * d.x + d.z * d.z).sqrt();
                let dir = vec2(d.x, -d.z) / horiz;
                let mut to_rail = f32::INFINITY;
                for (comp, pos) in [(dir.x, q.x), (-dir.x, -q.x), (dir.y, q.y), (-dir.y, -q.y)] {
                    if comp > 1e-6 {
                        to_rail = to_rail.min((HALF_PLAY - pos) / comp);
                    }
                }
                let occluded = RAIL_VISUAL_HEIGHT * horiz / d.y;
                worst = worst.min(to_rail - occluded);
            }
        }
        worst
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
        let h = RAIL_VISUAL_HEIGHT * 0.5;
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
    pub fn board_screen_bounds_for_viewport(
        &self,
        raw_sw: f32,
        raw_sh: f32,
    ) -> (f32, f32, f32, f32) {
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
            // Keep the flush highlight ring strictly inside the playfield rails.
            let max_r = R_POCKET + POCKET_MARGIN - 0.0002;
            let main_in = (R_POCKET - 0.0022).max(0.0);
            let main_out = (R_POCKET + 0.0026 + expand * 0.35).min(max_r);
            push_flat_ring_2d(
                batch.current(),
                p,
                main_in,
                main_out,
                0.00135,
                40,
                rgba(82, 214, 126, alpha_main),
            );
            if main_out < max_r - 0.0002 {
                push_flat_ring_2d(
                    batch.current(),
                    p,
                    main_out,
                    max_r,
                    0.0011,
                    40,
                    rgba(255, 232, 132, alpha_glow),
                );
            }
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
                    let b1 =
                        seat.local_to_world(vec2(cx - dir_x * 0.004, -BASELINE_OFFSET + 0.008));
                    let b2 =
                        seat.local_to_world(vec2(cx - dir_x * 0.004, -BASELINE_OFFSET - 0.008));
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

        // Forward aim line + target ghost ring (scaled by player level) + power arc behind molo.
        if aim.show_aim && state.world.molo.visible {
            let molo_pos = state.world.molo.pos;
            let dir = state.aim_direction_for(aim.aim_angle_deg);
            let (guide_end, max_trace, show_ring) = aim_guide_extent(state, aim.aim_angle_deg);

            if guide_end > 0.0 {
                let line_col = if aim.aim_clamped {
                    rgba(232, 138, 8, 235)
                } else {
                    rgba(62, 36, 18, 178)
                };
                let mut s = GUIDE_DASH_START.min(guide_end - GUIDE_MIN_STUB).max(R_MOLO);
                let dash = 0.018;
                let gap = 0.013;
                while s < guide_end {
                    let e = (s + dash).min(guide_end);
                    if e > s + 0.003 {
                        let a = molo_pos + dir * s;
                        let b = molo_pos + dir * e;
                        push_ribbon_2d(batch.current(), a, b, 0.0030, 0.0009, line_col);
                    }
                    s += dash + gap;
                }
            }

            // Target ghost ring at contact distance (Rookie only).
            if show_ring {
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
            }

            // Power arc behind the molo stays visible on all 5 player levels.
            if aim.power01 >= MIN_SHOT_POWER {
                let p_col = mix_color(rgba(218, 148, 24, 195), rgba(198, 40, 40, 220), aim.power01);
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

/// Distance from the molo centre where the forward guide's first dash begins.
const GUIDE_DASH_START: f32 = R_MOLO + 0.010;
/// Shortest visible forward stub for trimmed (non-Expert) guides.
const GUIDE_MIN_STUB: f32 = 0.008;

/// Forward guide length, first-contact distance, and target-ring visibility for the active shooter.
/// The player level only trims human guides; AI previews always show the full line.
pub fn aim_guide_extent(state: &MatchState, aim_angle_deg: f32) -> (f32, f32, bool) {
    let dir = state.aim_direction_for(aim_angle_deg);
    let max_trace = trace_aim_distance(state, state.world.molo.pos, dir);
    let level = if state.is_active_human() {
        state.config.player_level
    } else {
        PlayerLevel::Rookie
    };
    let mut end = level.aim_guide_end(max_trace);
    if end > 0.0 {
        end = end.max(max_trace.min(GUIDE_DASH_START + GUIDE_MIN_STUB));
    }
    (end, max_trace, level.show_target_ring())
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
    let inner_cut = POCKET_COORD - R_POCKET - 0.008; // clear of pocket inner edge (0.3375 m)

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

    // 3. Four flush Finnish birch catch-box (purkki) corner pocket wells (`Y = -0.022 .. 0.0`).
    for p in POCKETS {
        build_birch_pocket_box(batch.current(), p);
    }

    // 4. Varnished Finnish birch playfield (`Y = 0.0`) with procedural grain planks
    //    and 4 clean flush circular corner-pocket holes strictly inside the rails.
    let birch_a = rgb(228, 195, 137); // `#e4c389`
    let birch_b = rgb(219, 182, 121);
    let planks = 18usize;
    for i in 0..planks {
        let x0 = -inner_cut + (2.0 * inner_cut) * (i as f32 / planks as f32);
        let x1 = -inner_cut + (2.0 * inner_cut) * ((i + 1) as f32 / planks as f32);
        let wave = ((i as f32 * 1.7).sin() * 0.5 + 0.5) * 0.65;
        let col = mix_color(birch_a, birch_b, wave);
        push_flat_quad_y(
            batch.current(),
            vec2(x0, -HALF_PLAY),
            vec2(x1, HALF_PLAY),
            0.0,
            col,
        );
    }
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

    // Corner birch patches perforated by the full circular pocket hole `R_POCKET` at `POCKETS`.
    let corner_col = mix_color(birch_a, birch_b, 0.40);
    for &(sx, sy) in &[(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        build_perforated_corner_patch(batch.current(), sx, sy, inner_cut, corner_col);
    }

    // Subtle procedural birch wood-grain veins (`Y = 0.00022`).
    let grain_col = rgba(190, 146, 84, 72);
    for g in 0..22 {
        let frac = (g as f32 + 0.5) / 22.0;
        let x = -0.34 + frac * 0.68 + ((g as f32 * 2.3).sin() * 0.006);
        let y_span = if x.abs() < 0.33 { 0.42 } else { 0.32 };
        push_ribbon_2d(
            batch.current(),
            vec2(x, -y_span),
            vec2(x + ((g as f32 * 1.1).cos() * 0.010), y_span),
            0.0016,
            0.00022,
            grain_col,
        );
    }

    // Subtle ambient occlusion strip hugging the 4 continuous inner rails (narrower than pocket margin).
    let ao_w = 0.0044_f32;
    let ao = rgba(70, 42, 16, 44);
    push_flat_quad_y(
        batch.current(),
        vec2(-HALF_PLAY, HALF_PLAY - ao_w),
        vec2(HALF_PLAY, HALF_PLAY),
        0.0003,
        ao,
    );
    push_flat_quad_y(
        batch.current(),
        vec2(-HALF_PLAY, -HALF_PLAY),
        vec2(HALF_PLAY, -HALF_PLAY + ao_w),
        0.0003,
        ao,
    );
    push_flat_quad_y(
        batch.current(),
        vec2(-HALF_PLAY, -HALF_PLAY),
        vec2(-HALF_PLAY + ao_w, HALF_PLAY),
        0.0003,
        ao,
    );
    push_flat_quad_y(
        batch.current(),
        vec2(HALF_PLAY - ao_w, -HALF_PLAY),
        vec2(HALF_PLAY, HALF_PLAY),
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

    // 6. Continuous, unbroken 90° mitered birch outer frame rails (`Y = 0.0 .. RAIL_VISUAL_HEIGHT`).
    let rail_base = rgb(181, 127, 61); // `#b57f3d`
    build_mitered_rails(
        batch.current(),
        HALF_PLAY,
        outer_h,
        RAIL_VISUAL_HEIGHT,
        rail_base,
    );

    // Rail midpoint ticks inlaid on top of all 4 rails (`Y = RAIL_VISUAL_HEIGHT + 0.0003`).
    for seat in Seat::ALL {
        let r0 = seat.local_to_world(vec2(0.0, HALF_PLAY + 0.002));
        let r1 = seat.local_to_world(vec2(0.0, outer_h - 0.002));
        push_ribbon_2d(
            batch.current(),
            r0,
            r1,
            0.0026,
            RAIL_VISUAL_HEIGHT + 0.0003,
            ink,
        );
    }

    batch.chunks
}

#[allow(clippy::too_many_arguments)]
fn push_colored_quad_3d(
    mesh: &mut Mesh,
    a: Vec3,
    b: Vec3,
    c: Vec3,
    d: Vec3,
    ca: Color,
    cb: Color,
    cc: Color,
    cd: Color,
) {
    let base = mesh.vertices.len() as u16;
    for (p, col) in [(a, ca), (b, cb), (c, cc), (d, cd)] {
        mesh.vertices.push(Vertex {
            position: p,
            uv: Vec2::ZERO,
            color: col.into(),
            normal: vec4(0.0, 1.0, 0.0, 0.0),
        });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Smooth shaded solid-birch wooden catch box (`purkki`) recessed flush inside a circular corner hole.
/// Top-left directional light shades the upper-left interior wall and floor warmer/darker, while
/// lower-right walls and floor catch soft warm light.
fn build_birch_pocket_box(mesh: &mut Mesh, center: Vec2) {
    let segs = 64usize;
    let y_floor = -0.022_f32;
    let y_ply = -0.0032_f32;
    let y_top = 0.00005_f32;
    let light_axis = vec2(
        std::f32::consts::FRAC_1_SQRT_2,
        -std::f32::consts::FRAC_1_SQRT_2,
    ); // +1 at bottom-right (lit), -1 at top-left (shadow)

    let floor_col = |offset_unit: Vec2| -> Color {
        let lit = (offset_unit.dot(light_axis) * 0.5 + 0.5).clamp(0.0, 1.0);
        let base = mix_color(rgb(88, 63, 36), rgb(168, 129, 79), lit.powf(0.85));
        let r = offset_unit.length();
        let ao = 1.0 - 0.25 * r.powf(2.2) * (1.0 - 0.42 * lit);
        scale_rgb(base, ao)
    };

    let wall_bot_col = |u: Vec2| -> Color {
        let lit = (u.dot(light_axis) * 0.5 + 0.5).clamp(0.0, 1.0);
        mix_color(rgb(74, 53, 30), rgb(146, 112, 68), lit.powf(0.9))
    };

    let wall_mid_col = |u: Vec2| -> Color {
        let lit = (u.dot(light_axis) * 0.5 + 0.5).clamp(0.0, 1.0);
        mix_color(rgb(96, 70, 40), rgb(174, 136, 86), lit.powf(0.9))
    };

    let wall_ply_col = |u: Vec2| -> Color {
        let lit = (u.dot(light_axis) * 0.5 + 0.5).clamp(0.0, 1.0);
        mix_color(rgb(138, 104, 62), rgb(206, 166, 109), lit)
    };

    let edge_ring_col = |u: Vec2| -> Color {
        let lit = (u.dot(light_axis) * 0.5 + 0.5).clamp(0.0, 1.0);
        mix_color(rgb(168, 129, 77), rgb(214, 176, 116), lit)
    };

    // 1. Shaded wooden box floor (3 concentric rings for silky radial + directional gradient).
    let ring_radii = [0.0_f32, 0.42, 0.76, 1.0];
    for r_idx in 0..(ring_radii.len() - 1) {
        let r0 = ring_radii[r_idx];
        let r1 = ring_radii[r_idx + 1];
        for i in 0..segs {
            let a0 = (i as f32 / segs as f32) * TAU;
            let a1 = ((i + 1) as f32 / segs as f32) * TAU;
            let d0 = vec2(a0.cos(), a0.sin());
            let d1 = vec2(a1.cos(), a1.sin());
            let u00 = d0 * r0;
            let u01 = d1 * r0;
            let u10 = d0 * r1;
            let u11 = d1 * r1;
            if r0 == 0.0 {
                let base = mesh.vertices.len() as u16;
                for (u, col) in [
                    (Vec2::ZERO, floor_col(Vec2::ZERO)),
                    (u10, floor_col(u10)),
                    (u11, floor_col(u11)),
                ] {
                    mesh.vertices.push(Vertex {
                        position: board_to_world3(center + u * R_POCKET, y_floor),
                        uv: Vec2::ZERO,
                        color: col.into(),
                        normal: vec4(0.0, 1.0, 0.0, 0.0),
                    });
                }
                mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
            } else {
                push_colored_quad_3d(
                    mesh,
                    board_to_world3(center + u00 * R_POCKET, y_floor),
                    board_to_world3(center + u10 * R_POCKET, y_floor),
                    board_to_world3(center + u11 * R_POCKET, y_floor),
                    board_to_world3(center + u01 * R_POCKET, y_floor),
                    floor_col(u00),
                    floor_col(u10),
                    floor_col(u11),
                    floor_col(u01),
                );
            }
        }
    }

    // 2. Smooth shaded birch interior cylinder wall + upper plywood cut band.
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * TAU;
        let d0 = vec2(a0.cos(), a0.sin());
        let d1 = vec2(a1.cos(), a1.sin());
        let p0 = center + d0 * R_POCKET;
        let p1 = center + d1 * R_POCKET;

        push_colored_quad_3d(
            mesh,
            board_to_world3(p0, y_floor),
            board_to_world3(p1, y_floor),
            board_to_world3(p1, y_ply),
            board_to_world3(p0, y_ply),
            wall_bot_col(d0),
            wall_bot_col(d1),
            wall_mid_col(d1),
            wall_mid_col(d0),
        );
        push_colored_quad_3d(
            mesh,
            board_to_world3(p0, y_ply),
            board_to_world3(p1, y_ply),
            board_to_world3(p1, y_top),
            board_to_world3(p0, y_top),
            wall_ply_col(d0),
            wall_ply_col(d1),
            edge_ring_col(d1),
            edge_ring_col(d0),
        );

        // Thin flush birch plywood cut-edge band on top surface (no raised collar/rim).
        let r_out = R_POCKET + POCKET_EDGE_RING;
        let c_in0 = edge_ring_col(d0);
        let c_in1 = edge_ring_col(d1);
        let c_out0 = Color::new(c_in0.r, c_in0.g, c_in0.b, 0.85);
        let c_out1 = Color::new(c_in1.r, c_in1.g, c_in1.b, 0.85);
        push_colored_quad_3d(
            mesh,
            board_to_world3(p0, 0.00010),
            board_to_world3(center + d0 * r_out, 0.00010),
            board_to_world3(center + d1 * r_out, 0.00010),
            board_to_world3(p1, 0.00010),
            c_in0,
            c_out0,
            c_out1,
            c_in1,
        );

        // Soft sub-millimetre antialias feather along the inner lip.
        let inner_aa = R_POCKET - 0.00055;
        let outer_aa = R_POCKET + 0.00035;
        let aa_c0 = Color::new(c_in0.r, c_in0.g, c_in0.b, 0.28);
        let aa_c1 = Color::new(c_in1.r, c_in1.g, c_in1.b, 0.28);
        let aa_z0 = Color::new(c_in0.r, c_in0.g, c_in0.b, 0.0);
        let aa_z1 = Color::new(c_in1.r, c_in1.g, c_in1.b, 0.0);
        push_colored_quad_3d(
            mesh,
            board_to_world3(center + d0 * inner_aa, 0.00016),
            board_to_world3(center + d0 * outer_aa, 0.00016),
            board_to_world3(center + d1 * outer_aa, 0.00016),
            board_to_world3(center + d1 * inner_aa, 0.00016),
            aa_z0,
            aa_c0,
            aa_c1,
            aa_z1,
        );
    }
}

/// Perforated flat birch corner patch enclosing the full circular pocket hole strictly inside the rails.
fn build_perforated_corner_patch(mesh: &mut Mesh, sx: f32, sy: f32, inner_cut: f32, color: Color) {
    let center = vec2(sx * POCKET_COORD, sy * POCKET_COORD);
    let x_min = (sx * inner_cut).min(sx * HALF_PLAY);
    let x_max = (sx * inner_cut).max(sx * HALF_PLAY);
    let y_min = (sy * inner_cut).min(sy * HALF_PLAY);
    let y_max = (sy * inner_cut).max(sy * HALF_PLAY);

    let dx0 = center.x - x_min;
    let dx1 = x_max - center.x;
    let dy0 = center.y - y_min;
    let dy1 = y_max - center.y;

    let mut angles: Vec<f32> = Vec::with_capacity(68);
    for i in 0..64 {
        angles.push((i as f32 / 64.0) * TAU);
    }
    for corner in [
        vec2(x_min, y_min),
        vec2(x_max, y_min),
        vec2(x_max, y_max),
        vec2(x_min, y_max),
    ] {
        let mut a = (corner.y - center.y).atan2(corner.x - center.x);
        if a < 0.0 {
            a += TAU;
        }
        angles.push(a);
    }
    angles.sort_by(|a, b| a.total_cmp(b));
    angles.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let box_pt = |ang: f32| -> Vec2 {
        let c = ang.cos();
        let s = ang.sin();
        let tx = if c > 1e-6 {
            dx1 / c
        } else if c < -1e-6 {
            dx0 / -c
        } else {
            f32::INFINITY
        };
        let ty = if s > 1e-6 {
            dy1 / s
        } else if s < -1e-6 {
            dy0 / -s
        } else {
            f32::INFINITY
        };
        center + vec2(c, s) * tx.min(ty)
    };

    let n = angles.len();
    for i in 0..n {
        let a0 = angles[i];
        let a1 = angles[(i + 1) % n];
        let in0 = center + vec2(a0.cos(), a0.sin()) * R_POCKET;
        let in1 = center + vec2(a1.cos(), a1.sin()) * R_POCKET;
        let out0 = box_pt(a0);
        let out1 = box_pt(a1);
        push_quad_3d(
            mesh,
            board_to_world3(in0, 0.0),
            board_to_world3(out0, 0.0),
            board_to_world3(out1, 0.0),
            board_to_world3(in1, 0.0),
            color,
        );
    }
}

/// Four continuous 90° mitered birch outer frame rails meeting at exact 45° corner seams.
fn build_mitered_rails(mesh: &mut Mesh, inner_h: f32, outer_h: f32, height: f32, base: Color) {
    let bevel = 0.0022_f32;
    let bevel_y = height - 0.0018_f32;
    let mid_h = outer_h - bevel;

    // Slight tone distinction between N/S and W/E rails shows the authentic 45° carpentry miter.
    let north_top = shade_normal(base, vec3(-0.18, 0.96, -0.18).normalize(), 0.78, 0.30, 0.10);
    let south_top = shade_normal(base, vec3(0.10, 0.94, 0.25).normalize(), 0.68, 0.28, 0.08);
    let west_top = shade_normal(base, vec3(-0.28, 0.94, -0.08).normalize(), 0.74, 0.30, 0.09);
    let east_top = shade_normal(base, vec3(0.28, 0.94, 0.08).normalize(), 0.66, 0.28, 0.08);

    let rails = [
        // (in0, in1, mid0, mid1, out0, out1, top_col, inner_n, outer_n)
        // North (+Y)
        (
            vec2(-inner_h, inner_h),
            vec2(inner_h, inner_h),
            vec2(-mid_h, mid_h),
            vec2(mid_h, mid_h),
            vec2(-outer_h, outer_h),
            vec2(outer_h, outer_h),
            north_top,
            vec3(0.0, 0.12, 1.0),
            vec3(0.0, 0.12, -1.0),
        ),
        // South (-Y)
        (
            vec2(inner_h, -inner_h),
            vec2(-inner_h, -inner_h),
            vec2(mid_h, -mid_h),
            vec2(-mid_h, -mid_h),
            vec2(outer_h, -outer_h),
            vec2(-outer_h, -outer_h),
            south_top,
            vec3(0.0, 0.12, -1.0),
            vec3(0.0, 0.12, 1.0),
        ),
        // West (-X)
        (
            vec2(-inner_h, -inner_h),
            vec2(-inner_h, inner_h),
            vec2(-mid_h, -mid_h),
            vec2(-mid_h, mid_h),
            vec2(-outer_h, -outer_h),
            vec2(-outer_h, outer_h),
            west_top,
            vec3(1.0, 0.12, 0.0),
            vec3(-1.0, 0.12, 0.0),
        ),
        // East (+X)
        (
            vec2(inner_h, inner_h),
            vec2(inner_h, -inner_h),
            vec2(mid_h, mid_h),
            vec2(mid_h, -mid_h),
            vec2(outer_h, outer_h),
            vec2(outer_h, -outer_h),
            east_top,
            vec3(-1.0, 0.12, 0.0),
            vec3(1.0, 0.12, 0.0),
        ),
    ];

    for (in0, in1, mid0, mid1, out0, out1, top_col, inner_n, outer_n) in rails {
        // Flat top face
        push_quad_3d(
            mesh,
            board_to_world3(in0, height),
            board_to_world3(in1, height),
            board_to_world3(mid1, height),
            board_to_world3(mid0, height),
            top_col,
        );
        // Subtle outer chamfer bevel
        let bevel_n = (vec3(outer_n.x, 0.72, outer_n.z)).normalize();
        let bevel_col = shade_normal(base, bevel_n, 0.62, 0.36, 0.10);
        push_quad_3d(
            mesh,
            board_to_world3(mid0, height),
            board_to_world3(mid1, height),
            board_to_world3(out1, bevel_y),
            board_to_world3(out0, bevel_y),
            bevel_col,
        );
        // Inner vertical wall facing playfield
        let in_col = shade_normal(base, inner_n.normalize(), 0.50, 0.44, 0.04);
        push_quad_3d(
            mesh,
            board_to_world3(in1, 0.0),
            board_to_world3(in0, 0.0),
            board_to_world3(in0, height),
            board_to_world3(in1, height),
            in_col,
        );
        // Outer vertical wall
        let out_col = shade_normal(base, outer_n.normalize(), 0.44, 0.46, 0.04);
        push_quad_3d(
            mesh,
            board_to_world3(out0, 0.0),
            board_to_world3(out1, 0.0),
            board_to_world3(out1, bevel_y),
            board_to_world3(out0, bevel_y),
            out_col,
        );
    }

    // Crisp faint carpentry miter seam lines across all 4 corners.
    let seam_col = rgba(108, 70, 30, 120);
    for &(sx, sy) in &[(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        push_ribbon_2d(
            mesh,
            vec2(sx * inner_h, sy * inner_h),
            vec2(sx * mid_h, sy * mid_h),
            0.0009,
            height + 0.00018,
            seam_col,
        );
    }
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
    fn aim_guide_extent_follows_player_level_for_humans_only() {
        let expected = [
            (PlayerLevel::Rookie, 1.0_f32, true),
            (PlayerLevel::Casual, 0.60, false),
            (PlayerLevel::Club, 0.35, false),
            (PlayerLevel::Pro, 0.15, false),
            (PlayerLevel::Expert, 0.0, false),
        ];
        for (level, frac, ring) in expected {
            let mut state = MatchState::new(MatchConfig {
                player_level: level,
                ..Default::default()
            });
            state.skip_teikkaus();
            assert!(state.is_active_human());
            let (end, max_trace, show_ring) = aim_guide_extent(&state, 0.0);
            assert!(max_trace > 0.1);
            assert!((end - max_trace * frac).abs() < 1e-5, "{level:?}");

            state.world.discs[0].pos = state.world.molo.pos + state.aim_direction_for(0.0) * 0.075;
            state.world.discs[0].state = BodyState::OnBoard;
            let (short_end, short_trace, _) = aim_guide_extent(&state, 0.0);
            assert!(
                short_trace < 0.1,
                "{level:?} blocker not hit: {short_trace}"
            );
            if level == PlayerLevel::Expert {
                assert_eq!(short_end, 0.0);
            } else {
                let start = GUIDE_DASH_START.min(short_end - GUIDE_MIN_STUB).max(R_MOLO);
                assert!(
                    short_end <= short_trace + 1e-6,
                    "{level:?} stub past contact"
                );
                assert!(
                    short_end - start >= GUIDE_MIN_STUB - 1e-6,
                    "{level:?} stub too short"
                );
            }
            if level == PlayerLevel::Rookie {
                assert!((short_end - short_trace).abs() < 1e-6);
            }
            assert_eq!(show_ring, ring, "{level:?}");

            state.config.seat_human = [false; 4];
            let (ai_end, ai_trace, ai_ring) = aim_guide_extent(&state, 0.0);
            assert!(
                (ai_end - ai_trace).abs() < 1e-6 && ai_ring,
                "AI preview trimmed at {level:?}"
            );
        }
    }

    #[test]
    fn stick_tip_and_aim_fit_viewport_360x780_at_full_pull() {
        let mut state = MatchState::new(MatchConfig::default());
        state.skip_teikkaus();
        let mut cam = BoardCamera::default();
        let (sw, sh) = (360.0_f32, 780.0_f32);
        cam.rebuild_camera_for_viewport(Seat::South, true, 0.0, sw, sh);

        for norm_x in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
            state.place_molo_norm(norm_x);
            let molo_s =
                cam.board_to_screen_for_viewport(state.world.molo.pos, MOLO_HEIGHT * 0.5, sw, sh);
            assert!(
                molo_s.x >= 8.0
                    && molo_s.x <= sw - 8.0
                    && molo_s.y >= 54.0
                    && molo_s.y <= sh - 54.0,
                "molo clipped at norm_x={norm_x}: {molo_s:?}"
            );

            for ang in [-80.0_f32, -45.0, 0.0, 45.0, 80.0] {
                let (tip3, butt3) = cue_stick_world_endpoints(&state, ang, 1.0, true, 0.0);
                let tip_s = cam.world3_to_screen_for_viewport(tip3, sw, sh);
                let butt_s = cam.world3_to_screen_for_viewport(butt3, sw, sh);
                let dir = state.aim_direction_for(ang);
                let end2 = state.world.molo.pos
                    + dir * trace_aim_distance(&state, state.world.molo.pos, dir);
                let end_s = cam.board_to_screen_for_viewport(end2, 0.001, sw, sh);

                // Grip end must stay above the bottom strip; at extreme corner angles from the
                // baseline ends it may overhang the side edge slightly.
                assert!(
                    butt_s.y <= sh - 50.0 && butt_s.x >= -70.0 && butt_s.x <= sw + 70.0,
                    "butt off-screen at norm_x={norm_x}, ang={ang}: {butt_s:?}"
                );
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
            let north_pt =
                cam.board_to_screen_for_viewport(vec2(0.0, BASELINE_OFFSET), 0.0, sw, sh);
            let south_pt =
                cam.board_to_screen_for_viewport(vec2(0.0, -BASELINE_OFFSET), 0.0, sw, sh);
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
                cam.rebuild_camera_for_viewport_with_tilt(
                    target_seat,
                    target_tilt,
                    true,
                    0.0,
                    sw,
                    sh,
                );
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
        let ahead_w =
            Seat::North.local_to_world(Seat::North.world_to_local(molo_w) + vec2(0.0, 0.1));
        let ahead_s = cam.board_to_screen_for_viewport(ahead_w, MOLO_HEIGHT * 0.5, sw, sh);
        let fwd = (ahead_s - molo_s).normalize();
        assert!(
            fwd.y > 0.9,
            "North forward on screen must point downward (+y), got {fwd:?}"
        );

        // Cue stick butt must be ABOVE the molo (smaller screen Y, pointing toward North player)
        let (tip3, butt3) = cue_stick_world_endpoints(&state, 0.0, 0.8, true, 0.0);
        let tip_s = cam.world3_to_screen_for_viewport(tip3, sw, sh);
        let butt_s = cam.world3_to_screen_for_viewport(butt3, sw, sh);
        assert!(
            butt_s.y < tip_s.y && tip_s.y < molo_s.y,
            "North stick should extend upward toward top edge: butt_y={}, tip_y={}, molo_y={}",
            butt_s.y,
            tip_s.y,
            molo_s.y
        );

        // Pulling UPWARD (away from board) aims straight ahead (0 deg) and does NOT cancel
        let pull_up_screen = molo_s + vec2(0.0, -90.0);
        let pull_world = cam
            .screen_to_board_for_viewport(pull_up_screen, MOLO_HEIGHT * 0.5, sw, sh)
            .unwrap();
        let pull_local =
            Seat::North.world_to_local(molo_w) - Seat::North.world_to_local(pull_world);
        let (ang, clamped) = clamp_aim_from_pull_local(pull_local, 0.0);
        assert!(
            ang.abs() < 1.0 && !clamped,
            "Pulling straight up should aim 0 deg, got {ang}"
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, -90.0), fwd, 120.0),
            PushCancel::None
        );

        // Pushing DOWNWARD (into the board, past -100%) triggers PushCancel::Reset
        assert_eq!(
            push_cancel_state(vec2(0.0, 140.0), fwd, 120.0),
            PushCancel::Reset
        );
    }

    #[test]
    fn ortho_exact_square_roundtrip_and_centering() {
        use crate::rules::GameMode;

        let configs = [
            (
                "2P",
                MatchConfig {
                    ortho_view: true,
                    ..MatchConfig::default()
                },
                Seat::South,
            ),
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
                cam.rebuild_camera_for_viewport_with_tilt(
                    target_seat,
                    target_tilt,
                    true,
                    0.0,
                    sw,
                    sh,
                );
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
        assert!(
            fwd_s.y < -0.99,
            "South ortho forward should be straight up: {fwd_s:?}"
        );
        assert!(
            ms_s.y > sh * 0.5,
            "South molo must be in bottom half: {ms_s:?}"
        );
        let pull_s_world = cam
            .screen_to_board_for_viewport(ms_s + vec2(0.0, 90.0), MOLO_HEIGHT * 0.5, sw, sh)
            .unwrap();
        let pull_s_local =
            Seat::South.world_to_local(ms) - Seat::South.world_to_local(pull_s_world);
        let (ang_s, clamped_s) = clamp_aim_from_pull_local(pull_s_local, 0.0);
        assert!(
            ang_s.abs() < 0.5 && !clamped_s,
            "South ortho pull down -> 0 deg, got {ang_s}"
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, 90.0), fwd_s, 120.0),
            PushCancel::None
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, -140.0), fwd_s, 120.0),
            PushCancel::Reset
        );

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
        assert!(
            fwd_n.y > 0.99,
            "North ortho forward should be straight down: {fwd_n:?}"
        );
        assert!(
            mn_s.y < sh * 0.5,
            "North molo must be in top half: {mn_s:?}"
        );
        let (tip_n, butt_n) = cue_stick_world_endpoints(&state, 0.0, 0.8, true, 0.0);
        let tip_ns = cam.world3_to_screen_for_viewport(tip_n, sw, sh);
        let butt_ns = cam.world3_to_screen_for_viewport(butt_n, sw, sh);
        assert!(
            butt_ns.y < tip_ns.y && tip_ns.y < mn_s.y,
            "North ortho stick points up"
        );
        let pull_n_world = cam
            .screen_to_board_for_viewport(mn_s + vec2(0.0, -90.0), MOLO_HEIGHT * 0.5, sw, sh)
            .unwrap();
        let pull_n_local =
            Seat::North.world_to_local(mn) - Seat::North.world_to_local(pull_n_world);
        let (ang_n, clamped_n) = clamp_aim_from_pull_local(pull_n_local, 0.0);
        assert!(
            ang_n.abs() < 0.5 && !clamped_n,
            "North ortho pull up -> 0 deg, got {ang_n}"
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, -90.0), fwd_n, 120.0),
            PushCancel::None
        );
        assert_eq!(
            push_cancel_state(vec2(0.0, 140.0), fwd_n, 120.0),
            PushCancel::Reset
        );
    }

    #[test]
    fn tilted_cameras_leave_all_pocket_rims_unobstructed_by_rails() {
        let viewports = [
            (360.0_f32, 780.0_f32),
            (390.0, 844.0),
            (412.0, 915.0),
            (844.0, 390.0),
            (820.0, 1180.0),
            (1024.0, 768.0),
            (1100.0, 780.0),
            (1440.0, 900.0),
            (1920.0, 1080.0),
        ];
        let mut cam = BoardCamera::default();
        for (sw, sh) in viewports {
            for seat in Seat::ALL {
                for tilt in [1.0_f32, -1.0] {
                    cam.rebuild_camera_for_viewport_with_tilt(seat, tilt, true, 0.0, sw, sh);
                    let clear = cam.pocket_rail_clearance();
                    assert!(
                        clear >= 0.003,
                        "rail hides pocket rim on {sw}x{sh} {seat:?} tilt {tilt}: birch strip {:.2} mm",
                        clear * 1000.0
                    );
                }
            }
        }
    }
}
