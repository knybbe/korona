# Korona — Game Specification (v0.2.0)

## 1. Concept & Aesthetic
**Korona** is a browser adaptation of the classic Finnish wooden disc table game (also called Corona or Koroona), built in Rust + WebAssembly (macroquad 0.4.16) for Newborg Game Labs.

### Visual Identity — Retro 1970s Finnish Board Game Box
- **Board & Materials**: Warm varnished Finnish birch plywood playfield (`#e4c389` / `#d6ae6c` with subtle procedural wood grain lines), raised honey-varnished birch perimeter rails (`#b57f3d` / `#8e5c24`) with rounded corner pockets (dark felt/wood recessed boxes `#26180f`), crisp black/dark-umber inked board markings (centre circle, centre dot, four baselines with end-crosses / ristikko, midpoint ticks on each rail).
- **Pieces (Nappulat)**: Turned wooden discs with a visible centre hole (torus/annulus look in 3D: cylinder + top bevel + darker centre hole).
  - 2-player: Classic **Vermilion Red** (`#c62828`) vs **Ink Black** (`#212121`, with warm specular rim so it reads clearly in dark mode).
  - 4-player Partners (opposite seats share colour): Red (North+South) vs Black (East+West).
  - 4-player Free-for-All (FFA): Red (South), Black (North), Ochre/Mustard Gold (`#c98a18`, West), Pine Green (`#236b43`, East) — classic 1970s Finnish lacquer palette.
  - **Molo (Striker / Plutsi)**: Larger turned natural birch/ivory disc (`#f2e5c6`) with a darker wooden ring and centre hole so the baseline shows through its hole.
  - **Cue Stick (Maila)**: Tapered varnished birch cue stick shown behind the molo when aiming/pulling back, animated on strike.
- **Period Typography & Colours**: Warm cream / paper card accents, bold retro geometric display titles, crisp readable OFL UI font (`src/fonts/ui-regular.ttf`), dark-mode and light-mode support for the table room backdrop and HUD chrome.
- **Brand rule**: Do NOT use or copy the "Jukka" brand name or logo anywhere.

### Page Chrome & Licensing
- **Yearly Labs theme** in `web/index.html` (matching Saaristo's CSS custom properties, light/dark `prefers-color-scheme`, safe-area insets, loading card with `v__VERSION__` pill and `v__VERSION__ · __SHA__` badge).
- **Proprietary license** (`LICENSE`), unlabelled (no Preview tag).
- **WASM budget**: `korona.wasm` gzipped <= 266,240 bytes (260 KiB).

---

## 2. Physical Dimensions & Coordinate System
All physics run in a 2D top-down plane in **metres** (origin `(0, 0)` at board centre, `+X` = East/Right, `+Y` = North/Far when South shoots), then rendered in 3D tilted perspective via macroquad 3D (`Camera3D`).

- **Outer board**: `0.9144 m × 0.9144 m` (3 ft × 3 ft).
- **Play area (inner rail-to-rail)**: `0.880 m × 0.880 m` (half-extent `H = 0.440 m`).
- **Rails**: `0.0172 m` thick, `0.020 m` (20 mm) high above the play surface (rendered at 12 mm so tilted cameras never hide the near pocket rims).
- **Corner pockets**: 4 corner openings, diameter `0.085 m` (radius `R_POCKET = 0.0425 m`), centred at `(±(H - 0.022), ±(H - 0.022))` so corner-angled shots drop cleanly into the recessed pocket boxes.
- **Pieces (Nappulat)**: diameter `0.030 m` (`R_DISC = 0.015 m`), height `0.012 m` (12 mm), centre hole diameter `0.008 m`.
- **Molo (Striker)**: diameter `0.045 m` (`R_MOLO = 0.0225 m`), height `0.015 m` (15 mm), centre hole diameter `0.010 m`.
- **Cue stick (Maila)**: `0.98 m` length (within 92–110 cm), tapered from `0.014 m` butt to `0.007 m` tip.
- **Board markings**:
  - **Centre circle**: radius `0.110 m` with a centre dot.
  - **Baselines (Lyöntiviivat)**: 4 lines parallel to each rail, inset `0.125 m` from the inner rail edge (i.e. at `±0.315 m`), spanning from `-0.255 m` to `+0.255 m` with perpendicular end-crosses (ristikko) at both ends.
  - **Rail midpoint marks**: small tick at `0.0` on all 4 rails.

---

## 3. Physics Model (2D Disc Physics, Tuned & Documented)
Fixed timestep simulation (`DT = 1.0 / 240.0` s, sub-stepped up to 8 steps per frame) so fast breaks never tunnel through discs or rails.

### Selectable Physics Presets (chosen at Setup)
1. **Realistic** (strict tournament feel — breaking rail-hugged pieces is genuinely challenging):
   - Sliding kinetic friction deceleration: `mu_g = 1.35 m/s²` (potato-starch-dusted birch)
   - Disc–disc restitution: `e_disc = 0.86`
   - Disc–rail restitution: `e_rail = 0.72` (wooden rails absorb noticeable energy)
   - Molo mass: `m_molo = 2.4`, Piece mass: `m_disc = 1.0`
   - Max strike speed: `v_max = 3.8 m/s`
   - Pocket capture: disc centre within `R_POCKET - 0.30 * r` (Realistic; Forgiving `0.10 * r`) of pocket centre (clean entry required; fast glancing hits can lip out).
   - **Lintu / Kotka (leaving the board)**: if a disc or molo impacts a rail at normal speed > `2.65 m/s` (or gets pinched against a rail at high impulse), it hops the 20 mm rail and leaves the board (triggers lintu/kotka rule).
2. **Forgiving** (accessible, livelier breaks):
   - Sliding kinetic friction deceleration: `mu_g = 0.95 m/s²`
   - Disc–disc restitution: `e_disc = 0.92`
   - Disc–rail restitution: `e_rail = 0.84`
   - Molo mass: `m_molo = 2.6`, Piece mass: `m_disc = 1.0`
   - Max strike speed: `v_max = 4.2 m/s`
   - Pocket capture: disc centre within `R_POCKET - 0.10 * r` of pocket centre (generous funneling).
   - **Lintu / Kotka**: higher hop threshold (`3.55 m/s` normal speed), so only reckless full-power slams fly off the board.

### Core Physics Details
- **Sliding stop threshold**: speed < `0.008 m/s` snaps to `0.0`.
- **Disc–disc collision**: exact circle–circle overlap resolution (positional correction + elastic impulse along contact normal using `m_i`, `e_disc`).
- **Disc–rail collision**: inner square bounds `[-H + r, H - r]`, except within the 4 corner pocket cutouts where discs can enter the pocket zone.
- **Shot settle**: shot finishes when all active discs + molo have speed `0.0` (or after a 12 s safety cap).
- **Document constants**: keep physics preset parameters in a dedicated, well-commented `src/physics.rs` struct with unit tests for conservation/rebound, pocket capture, lintu trigger, and rail break.

---

## 4. Game Modes & Strict Tournament Rules (Kemistikilta)

### Setup Options
- **Players**:
  - **2 Players**: South (Seat 0) vs North (Seat 2). Each seat can be Human or AI. Default: Human (South) vs AI (North).
  - **4 Players — Partners (Nelinpeli)**: Opposite seats form teams — Team Red (South + North, 16 pieces total: 8 on North rail, 8 on South rail) vs Team Black (West + East, 16 pieces total). Any seat can be Human or AI. Default: Human (South) + AI Partner (North) vs 2 AI (West, East).
  - **4 Players — Free-for-All (Jokainen omillaan)**: 4 independent players (South Red, West Gold, North Black, East Green), 8 pieces each on their opposite rail. Any seat can be Human or AI.
- **AI Difficulty**: **Easy**, **Normal**, **Hard** (controls aim angular jitter, power accuracy, bank-shot selection, and target priority).
- **Physics Feel**: **Realistic** or **Forgiving** (default: Realistic, clearly selectable at setup).

### Strict Kemistikilta Tournament Rules
1. **Starting Setup (Alkuasetelma)**:
   - Each player's 8 pieces sit tightly against their **opposite** rail, 4 on each side of the rail midpoint mark, touching the rail and each other (spaced by `2 * R_DISC + 0.0005 m`).
2. **Opening Order — Teikkaus**:
   - Before regular play, a fast, clean **Teikkaus** round decides who goes first:
     - Each side (2 sides in 2p and 4p Partners; or 4 players in 4p FFA — human shoots, AI shoots automatically with a short animation) places the molo on their baseline and strikes it forward to bank off the **far rail** and stop as close as possible to their **own baseline**.
     - **Disqualification**: if the molo touches any piece or enters a pocket or leaves the board, that player's teikkaus is disqualified.
     - Closest valid molo to own baseline wins and starts first (or in 4p Partners, the winning team starts). Include a **"Skip Teikkaus"** button on the teikkaus banner for quick casual restarts if desired, while defaulting to playing teikkaus!
3. **Baseline Placement & Forward Stroke**:
   - On your turn, place the molo anywhere along your own baseline (between the two end-crosses / ristikko, inclusive) without overlapping any piece on the board. If the entire baseline is blocked, automatically shift to the nearest valid baseline slot.
   - **Forward stroke**: the molo MUST be struck forward (velocity component away from your own rail > 0, never backward behind your baseline). Aiming backward is clamped/prevented in the UI with a clear hint ("Forward shots only").
4. **Scoring & Turn Continuation**:
   - Pocketing one or more of your own (or team's) pieces **continues your turn**, even if an opponent's piece was also pocketed — UNLESS you committed a foul.
   - All 4 pockets are equal (no need to call "omat").
   - Turn order in 4-player rotates **clockwise** (South → West → North → East).
5. **Fouls & Penalties (Virheet)**:
   - **Molo pocketed** (or **Kotka** — molo leaves the board): turn ends immediately. One of the shooter's already-pocketed pieces is returned to the board against their opposite rail as close to the midpoint as possible (if the midpoint is occupied, placed adjacent against the rail). If the shooter has 0 pocketed pieces, they incur **1 debt piece (velka)** — the next time they pocket one of their own pieces, it is immediately returned to the opposite rail to pay the debt. (In 4p Partners, debt is shared by the team.)
   - **Lintu** (a game piece leaves the board): turn ends immediately. The lintu piece is placed inside the **centre circle** at an open spot (in Kemistikilta rules, opponent places it in the centre circle; to keep pace snappy, place it automatically at the clearest centre-circle spot and announce "Lintu! Returned to centre circle").
   - **Wrong-piece-only hit** (hitting an opponent's piece without moving any of your own pieces — except when clearing a mummo): turn ends immediately (announced clearly in the status banner).
6. **Mummo Rule (2-Player only; not used in 4-player Partners per Kemistikilta 2.1)**:
   - A piece is in the **"pimeä" (behind your own baseline)** zone when its centre lies between your own rail and your own baseline.
   - If you knock an **opponent's piece** behind their baseline (into their pimeä) while it wasn't already there, you have given them a **Mummo**!
   - Consequence: you are obligated to knock that mummo out (or pocket it) within **3 of your turns** (and you cannot end/win the game while an uncleared mummo you caused remains). If you fail to clear it within 3 turns, that opponent's piece is immediately pocketed for them! If you pocket your last piece while still owing a mummo, your last pocketed piece is returned to the opposite rail (like a molo foul).
   - Display a subtle amber indicator on any active mummo piece and a HUD badge ("Mummo: 2 turns left") so players understand it immediately.
7. **End of Game, Catch-Up Turn (Tasoittava vuoro), & Tiebreaker (Uusinta)**:
   - When a player/team pockets their last piece (and has no uncleared mummo and no unpaid debt), if the other side(s) have taken **one fewer turn**, they get a **catch-up turn (tasoittava lyöntivuoro)** to try to clear all their remaining pieces in one turn!
   - If the catch-up player also clears all their pieces, the game is tied and enters **Uusinta** (sudden-death tiebreaker starting with 4 pieces per side, then 2, then 1, then molo-uusinta, started by the player who tied it).
   - If a player pockets both their own last piece AND the opponent's last piece on the same stroke: if the shooter started the game, the opponent wins; if the opponent started, it goes to Uusinta.

---

## 5. Camera & 3D Rendering (macroquad 3D)
- **Tilted 3D Perspective**: `Camera3D` looking down at the board at ~62°–66° elevation (tuned per aspect ratio, steep enough that the near rails leave a birch strip below every pocket rim, so the ENTIRE 91.44 cm board + active baseline + cue stick fit comfortably with zero clipping on phone portrait 360×780, 412×915, phone landscape 844×390, tablet 820×1180, and desktop 1440×900).
- **Smooth Camera Rotation**: rotates smoothly around the board's vertical axis (Y-up in macroquad 3D) to face the **active shooter's side** (South = 0°, West = 90°, North = 180°, East = 270°). Respects `prefers-reduced-motion` (snaps instantly when reduced motion is on).
- **3D Table Geometry**:
  - Room/table surround (warm retro walnut/teal-slate in dark mode, warm sunlit linen/parchment in light mode).
  - Birch board top with procedural wood-grain lines, dark inked baselines + ristikko + centre circle + centre dot + midpoint ticks.
  - Raised 3D perimeter rails (4 side beams + corner bolsters) with shading so they pop in 3D.
  - 4 recessed dark corner pockets with wooden rim lips.
  - 3D cylindrical discs (pieces + molo) with darker side band, top bevel highlight, centre hole, and subtle drop shadow on the birch surface.
  - 3D tapered cue stick behind the molo during aiming/swiping, plus a subtle dotted forward aim line and power gauge arc/bar when aiming.
  - Crisp pocket-drop animation and subtle wood-clack WebAudio procedural sound effects (mute toggleable).

---

## 6. Controls (Phone-First Touch + Desktop Mouse & Keyboard)

### Phone / Touch (Primary)
1. **Place Molo along Baseline**:
   - Touch & drag the **molo** (or anywhere along the highlighted baseline strip) sideways to slide it between the left and right ristikko marks.
   - Visual indicator: glowing baseline track + subtle left/right drag arrows when idle.
2. **Swipe Through the Striker to Shoot**:
   - Touch near or behind the molo and **swipe forward through the molo** toward your target!
   - **Aim direction**: determined by the swipe vector (from touch start through/past the molo; strictly forward — backward swipes are ignored/cancelled cleanly).
   - **Shot power**: determined by swipe length and velocity (capped smoothly at 100%, with a live power bar + cue-stick draw-back preview while swiping, firing on release or when swiping briskly through the molo).
   - Also allow a gentle "cancel" by dragging back below the baseline before release.
3. **Zero accidental gestures**: `touch-action: none` on canvas, large (>=44 px) HUD buttons, safe-area insets.

### Desktop Mouse & Keyboard
- **Mouse**:
  - Drag the molo sideways along the baseline to position it (or click any point on the baseline to move the molo there).
  - Click-and-swipe forward through the molo (same as touch!), OR drag back from the molo like a cue stick and release to shoot (support forward swipe through the molo as primary, and if the user pulls straight back behind the molo > 25 px, show cue pull-back aiming forward so both intuitions work effortlessly!).
- **Keyboard**:
  - `A` / `D` or `Left` / `Right`: slide molo along baseline (hold `Shift` for fine control).
  - `Q` / `E` or `[` / `]`: adjust aim angle.
  - `W` / `S` or `Up` / `Down`: adjust shot power.
  - `Space` or `Enter`: strike!
  - `H`: toggle in-game Rules overlay.
  - `M`: toggle mute.
  - `N`: open New Game / Setup modal.
  - `Escape`: close open overlay.

---

## 7. UI Layout & Phone-First Design

### Screens & Overlays
1. **Setup / Title Screen** (shown on launch, or via "New" button):
   - Compact, retro-1970s Finnish birch-and-vermilion card floating over the live 3D board!
   - Title: **KORONA** with `v0.2.0` version badge and subtitle *"Finnish wooden disc game"*.
   - Segmented selectors (all >= 44 px tall, zero clipping on 360 px width):
     - **Mode**: `2P` | `4P Partners` | `4P FFA`
     - **Seats** (compact pills toggling `Human` / `AI` per seat, e.g. `S: You`, `N: AI`)
     - **AI**: `Easy` | `Normal` | `Hard`
     - **Physics**: `Realistic` | `Forgiving`
   - Primary CTA: **Play** (starts Teikkaus) + secondary **Rules** button.
2. **In-Game HUD** (minimal chrome so the 3D board gets >=75% of the screen):
   - **Single compact top bar** (height ~44–48 px, respects safe-area-inset-top):
     - Left: Active turn indicator pill (colour dot + seat name + remaining piece counts, e.g. `Red 8 · Black 8`, plus debt/mummo badge if active).
     - Right: Compact icon/text buttons (>=44×44 px touch targets): **Rules** (`?`), **Mute** (`♪`), **New** (`↻`).
   - **Bottom context strip** (compact, ~36–44 px, respects safe-area-inset-bottom):
     - Short dynamic hint & status banner (e.g., *"Slide molo on baseline, then swipe forward through it to shoot"*, *"Teikkaus: bank off the far rail near your line"*, *"Nice shot! Shoot again"*, *"Molo foul! 1 piece returned"*).
     - During Teikkaus: compact **Skip Teikkaus** button on the right of the bottom strip.
     - During aiming: slim live power meter bar integrated into the bottom strip.
   - **Landscape phone (~844×390)**: compact top bar + side-tucked status so the square board still fills vertical height cleanly without vertical overflow or overlap.
3. **In-Game Rules Overlay**:
   - Concise, scannable, scrollable card covering: Objective, Teikkaus, Baseline & Forward Stroke, Continuing Turn, Fouls (Molo/Kotka, Lintu, Debt), Mummo (2P), Catch-Up Turn & Uusinta, and Controls (Touch + Mouse/Keyboard).
   - Close button (`×` / `Got it`, >=44 px).
4. **Match End Overlay**:
   - Winner banner, turns taken, pieces pocketed, fouls, and **Play Again** / **Setup** buttons.

---

## 8. Platform Bridge, Accessibility & Debug Hooks (for E2E Quality Gate)
Mirror Saaristo's clean JS↔WASM bridge in `src/platform.rs` and `web/index.html`:
- `korona_ready()` hides the loading overlay when the first frame renders.
- `korona_dark_mode()` and `korona_reduced_motion()` drive theme and camera animation.
- `korona_sync(json)` populates `#a11y-controls` (screen name, interactive buttons with `aria-pressed`/`disabled`, `#help-text`, `#live` announcements) so keyboard users, screen readers, and Playwright tests can inspect and drive every control reliably.
- `?debug=1` exposes `window.__korona_debug`:
  - `getState()`: returns JSON string (or calls a callback / writes to `#a11y-controls` dataset) with screen, phase (setup / teikkaus / aim / moving / gameover), active seat, remaining counts, physics preset, mode, camera angle, shot count.
  - `shoot(angleDeg, power01)`: executes a deterministic shot from current molo position.
  - `moveMolo(normX)`: moves molo along baseline (`-1.0..1.0`).
  - `skipTeikkaus()`: jumps directly from teikkaus to regular play.
  - `setSeed(seed)`: deterministic RNG for AI and tests.

---

## 9. Acceptance Tests
1. **Rust Unit Tests (`cargo test`)**:
   - Physics: disc–disc elastic collision conserves momentum; disc–rail rebound stays inside `[-H+r, H-r]`; pocket capture triggers at corner pockets; high-speed rail hit triggers lintu/kotka in Realistic mode; Forgiving mode has lower friction & higher restitution than Realistic.
   - Rules: initial 8-piece placement on opposite rails; forward-stroke enforcement; pocketing own piece continues turn; molo foul returns 1 piece (or adds debt when 0 pocketed, paid on next pocket); lintu returns piece to centre circle; 2P mummo detection, 3-turn obligation, and win-prevention; catch-up turn and Uusinta (4→2→1) trigger when tied; 4P Partners shared pieces & clockwise order; 4P FFA independent pieces.
2. **Build & Size Gate**:
   - `./scripts/build-web.sh` succeeds cleanly and `site/korona.wasm` gzipped <= 266,240 bytes (260 KiB).
3. **Playwright Release Quality Gate** (phone 360×780, 412×915 portrait with touch, phone landscape 844×390, tablet 820×1180, desktop 1440×900 — all in **light** and **dark** mode):
   - Zero console errors, zero uncaught page errors.
   - Version badge shows `v0.1.0`.
   - First-five-minutes flow: load → inspect Setup → toggle Physics / Mode → Start → perform Teikkaus (or Skip) → drag molo along baseline → swipe forward through molo to shoot → pieces move & settle → open Rules → close Rules → open New Game → reload cleanly.
   - Every screenshot inspected visually: no overlapping text, no clipped controls, full 3D board visible, crisp retro 1970s birch aesthetic in both light and dark modes.


---

## v0.1.2 Addendum (supersedes conflicting items above)

### Camera
- If all human seats are on one side (2P vs AI, or 4P Partners with humans on one team only, or a single human anywhere), the camera stays FIXED on that human's side all game, including AI turns. No rotation.
- With humans on several sides (pass-and-play), add a Setup toggle "Rotate to shooter" (On/Off, default On, persisted). On = smooth ease to the active shooter; Off = fixed on the first human's side.
- Molo must always be drawn on the ACTIVE shooter's baseline.

### Controls (replace swipe-through-striker entirely)
1. Place molo: touch/mouse-drag the molo (hit radius >= 22 px screen, i.e. 44 px target) along the active baseline; clamped between the ristikko ends and off overlapping pieces.
2. Grab stick: touch the cue stick or anywhere behind the molo (the half-plane on the shooter's rail side, >= 44 px from molo is fine) to grab. While held:
   - Direction = from finger through molo centre (stick sits behind molo, pointing at it). Aim line drawn forward from molo (dotted, to first rail/disc hit).
   - Power = pull-back distance finger→molo, mapped 0..100% over ~35% of min(screen w,h); power bar + numeric % shown next to the molo/bottom strip; stick visibly draws back.
   - Forward-stroke rule: aim clamped to at most ±80° from straight forward; when clamped, aim line turns amber and hint reads "Forward shots only".
   - Release shoots. Release with power < 5% = cancel (no shot). A Cancel button (>=44 px) in the bottom strip while aiming also aborts.
3. Keyboard: A/D molo, Q/E aim (Shift = fine 0.25°), W/S power, Space/Enter shoot, Esc cancel.
4. The camera framing must keep molo, whole stick at full pull and the aim line visible on 360x780 (move/shorten stick drawing if needed).
5. Rules/help overlay and hints describe the new controls (no mention of swipe).

### Acceptance tests (added)
- Unit: camera_fixed_when_humans_one_side; rotate_toggle_respected; aim_clamped_forward; release_below_threshold_cancels; power_maps_from_pullback.
- E2E (touch, 360/412): drag molo → state moloNormX changes; touch behind molo, drag to pull back → state shows aiming with power>0 (debug getState fields "aiming", "aimPower", "aimAngleDeg"); release → shotCount increments. vs AI, cameraAngle stays 0 across AI turn.
- Version 0.1.2.


## v0.1.3 Addendum
- Cue rendered at real scale (0.98 m) so it extends from the molo back past the rail; draw-back = 10 mm + power x 200 mm. On 360 px the grip may leave the screen; tip, molo and aim line stay visible.
- Power: full power at 60% of min(screen w,h) pull (was 35%; 216 px vs 126 px on a 360 px phone), power = t^1.4. Keyboard W/S rate 0.40/s (was 0.68/s).
- Test power_maps_from_pullback: 108 px on 360x780 -> 0.5^1.4; 216 px -> 1.0; 844x390 full at 234 px.

## v0.1.4 Addendum
- Cue drawn 0.38 m (visual), draw-back 10 mm + power x 100 mm; stick stays above the bottom strip at 360x780 (grip may overhang a side edge slightly at extreme corner angles).
- Power = drag distance in screen px from the grab point (any direction), full at 25% of min(w,h) (90 px on 360), curve t^1.1. If the screen edge limits room in the drag direction, the span shrinks to the available room (min 24 px) so 100% is always reachable.
- E2E: at 360 px, pulls toward each of the four sides reach 100%.

## v0.1.5 Addendum
- Teikkaus: disturbed/pocketed pieces restore to pre-shot positions on stop and never count as pocketed; touching pieces disqualifies with plain-English reason; summary banner shows e.g. `You: 6 cm, North: 11 cm - you start`.
- Coach hints on human's first turn (both teikkaus and first real turn, mentioning tight rail rack break): 3 step callouts with arrows (molo -> stick -> power readout), advancing on matching action, hiding after first successful real shot (`korona-tips-done` in `localStorage`), resettable via Rules `Show tips` button or `window.__korona_debug.resetTips()`.
- Bottom strip (`status`) always shows what to do now (`Your turn: place the molo`, `Your turn: pull the stick back`, `AI is aiming…`, `Pieces moving…`).
- Pacing & highlights: camera framing unchanged while pieces move; 0.8 s wait after stop, then ~2.0 s tappable result banner (`banner`) before switching turns or letting AI act; 1.5 s pulsing pocket rings and returned-piece glows; AI shows stick + aim line for ~0.7 s before firing.
- Debug `getState` exposes `hint`, `banner`, and `status`.

## v0.1.18 Addendum
- **5 Player Aim-Guide Levels** (`playerLevel` in `korona-prefs-v1`, default/fallback `1` = Rookie):
  - `Rookie (1)`: full dotted forward line to first contact (`100%` of `max_trace`) + target ghost ring.
  - `Casual (2)`: `60%` of `max_trace`, no target ghost ring.
  - `Club (3)`: `35%` of `max_trace`, no target ghost ring.
  - `Pro (4)`: `15%` of `max_trace` (2–3 dash stub), no target ghost ring.
  - `Expert (5)`: no forward aim line and no target ghost ring.
  - Power arc behind the molo stays visible on all 5 levels; zero `%` text in the UI.
  - Settings → Game shows the 5-level selector in one row with an inline one-line description; the dialog stays 694 px on desktop.
- **Authentic Finnish Birch-Box Corner Pockets (`purkki`)**:
  - Continuous 90° mitered birch outer frame rails all the way to the four corners (corner bolsters removed).
  - Flush circular corner pocket holes (`R_POCKET = 0.0425 m`, `POCKET_MARGIN = 0.0095 m`, `POCKET_INSET = 0.052 m`, `POCKET_COORD = 0.388 m`) sit strictly inside the square rails, shared by rendering and physics.
  - Shaded warm solid-birch wooden catch box interiors with thin plywood cut edge and directional top-left inner shadow.
  - Rail collisions bounce cleanly off all four continuous inner rails across their full span.
- Version `0.1.18`. Player level trims only human aim guides; AI previews keep the full line.

## v0.2.0 Addendum — Online Multiplayer
- **Version `0.2.0`.** Local offline play is unchanged and never needs an account. Signed-in users make zero network requests until they open the Online tab.
- **Sign-in**: the same email + access code as City Bake. `korona-edge` validates them server-side against `CITY_BAKE_UNLOCK_URL` and returns a 7-day HMAC-SHA256 token whose payload is only `{ sub: label, iat, exp }`. Emails are never put in tokens and City Bake's `bundleKey` is never forwarded. The client stores only `{ token, label, expiresAt }` in `localStorage['korona:online:auth']` and never the access code. Failed logins are limited to 10 per IP hash per 15 minutes.
- **Worker** (`worker/`, `korona-edge`, zero npm deps):
  - Endpoints: `GET /health`, `POST /auth/login`, `GET /auth/me`, `POST|GET /rooms` (Bearer), and `GET /ws?room=CODE&token=…&pid=…`.
  - Durable Objects: `KoronaRoom` (hibernatable WebSockets plus persisted room state), `AuthLimiter` (in-memory), and `RoomDirectory` (public open rooms).
  - Room codes are 4 characters drawn from `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`.
  - Seats are `{ index, kind: human|ai|empty, name, connected, playerId }`. A player reclaims their seat by `playerId`, or by name for a disconnected seat once a match is running.
  - Host-only actions: `start_match` (fills empty seats with AI), `takeover_ai` and `rematch`. Leaving the lobby frees the seat or hands host to another player. During a match, a dropped player's seat stays reserved.
  - `DEV_BYPASS_AUTH=true` is only ever passed with `--var` to local `wrangler dev`. With it, any `x@y` email plus any non-empty code except `wrong` signs in, and the label is taken from the part before the `@`.
- **Wire protocol** (very low bandwidth):
  - Every client runs the full 240 Hz simulation locally. A shot sends only `{ t:"shot", x:molo_norm_x, a:aim_deg, p:power01 }`.
  - The shooter (or the host for AI seats) re-places the molo with `place_molo_norm(x)` before firing, so every client repeats the identical computation.
  - When the shot settles, the same authority sends a `settled` snapshot (`K1;…`, about 1 KB, under 16 KB). Floats are sent as exact f32 bit patterns in hex and cover the full rules state: discs, molo, debt, mummos, turns, uusinta, teikkaus queue and results, counters, winner, and result text.
  - Receivers apply the snapshot only after their own simulation of that shot settles. They lock their own input until the snapshot arrives, with timeouts of 5 s after settling and 15 s while pieces are moving. Stale snapshots are ignored.
  - The debug state exposes `online.drift`, which is 0 when the local simulation matched the snapshot bit for bit.
  - Live aim previews are sent at most 5 Hz (every 200 ms), only when `|dx| > 0.005 || |dDeg| > 0.5 || |dPower| > 0.02`, and nothing is sent while idle. The server drops more than one aim per 150 ms.
- **WASM bridge** (no serde): exports `korona_online_start`, `_set_names`, `_remote_aim`, `_remote_shot`, `_apply_snapshot`, `_set_ai_mask`, `_stop`, plus `korona_alloc` and `korona_dealloc`. The single import is `korona_online_emit(kind, a, b, c, ptr, len)`, where kind 1 = aim, 2 = shot and 3 = settled.
  - Room seats map to game seats as 2P `0→S, 1→N` and 4P `i→S,W,N,E`.
  - Online matches skip Teikkaus (South breaks). The camera is locked to the local seat (Rotate and Tabletop are ignored), while Board View, Player Level, Theme and Audio stay local.
  - Only the host runs AI seats.
  - The status strip shows `Waiting for <Name>…` on remote turns, and the HUD pill shows player names.
- **UI**: a new **Online** tab sits next to Game, making 6 tabs that fit at 360 px. Its states are Signed out, Room picker (Create 2P / 4P Partners / 4P FFA with physics and AI level, Join by code, Open Rooms with Refresh) and Room lobby.
  - The lobby has the room code, Copy Invite Link (`?room=CODE`), seat table (online dots, Host / You / Offline tags, AI-fill labels), Start Match / Waiting for host, Let AI Take Over, Rematch and Leave Room.
  - Invite links open the Online tab directly and join automatically, either straight away or right after sign-in.
  - All online controls are at least 44 px tall.
  - A compact `CODE · N online` pill appears over the HUD only while in a room.
  - The worker URL defaults to `https://korona-edge.knybbe.workers.dev` and can be overridden with `?worker=URL` or `window.__KORONA_WORKER_URL`.
- **Tests**:
  - `tests/multiplayer-online.mjs` uses two Playwright contexts against `wrangler dev` with `DEV_BYPASS_AUTH=true`.
  - It covers auth, the invite flow, a 2P match with bit-identical sync both ways, reconnect, 4P with 2 AI seats, and a viewport/theme sweep. Screenshots go to `qa-screenshots-v020/`.
  - Rust unit tests in `src/online.rs` cover snapshot round-trip fidelity and rejection of corrupt snapshots, seat ownership, remote shot clamping, the aim throttle, and perspective.

## v0.2.2 Addendum — Login Paste
- **Version `0.2.2`.**
- **Native paste**: miniquad's window-level `paste`/`copy`/`cut` handlers canceled every clipboard event, so long-press Paste (Android Chrome, iOS Safari) and Ctrl/⌘+V did nothing in form fields. `index.html` now stops these events at `document` when the target is an input, textarea, select or contenteditable, so the browser default runs. Canvas clipboard events and canvas touch handling are unchanged.
- **Paste buttons**: the Email and Access code fields on the Online sign-in form each have a 44 px clipboard-icon button (`aria-label` "Paste email" / "Paste access code"). It calls `navigator.clipboard.readText()` directly in the click, trims the text, fills the field and fires `input`. It never submits. If the clipboard is denied, unsupported or empty, the field is left unchanged and a short inline hint appears (long-press and Paste on touch, Ctrl/⌘+V on desktop). iOS may show its own Paste prompt first.
- **Tests**: `tests/login-paste.mjs` covers native paste on phone touch (Chromium, plus WebKit when installed) and desktop, checks that touch and contextmenu defaults are not canceled on the inputs, and tests the button with the clipboard granted, denied and unsupported.
