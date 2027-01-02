//! Pure 3rd-Person GTA VI `1.0.2.1` Directional Strafe & Confrontation Locomotion Engine.
//!
//! Zero First-Person camera spoofing: `CTaskPlayerOnFoot` always transforms WASD / left-stick
//! input through the real 3rd-person gameplay camera (full 8-way forward, backpedal, sidestep,
//! diagonal movement, and crisp stop on release).
//!
//! Architecture (all RVAs, prologues, and native hashes verified against GTA VI `1.0.2.1`):
//! 1. **Persistent 3rd-Person Strafe State**:
//!    - Persistent ref-counted `MotionGraphBoolHandle` `0x1E20A59E` (`BindMotionGraphParam`
//!      `0x0004_CF50` / `SetMotionGraphBool` `0x004B_8F10` / `ClearMotionGraphParam` `0x0543_6AF0`)
//!      + standing foot-pivot handle `0x9F09A71D`.
//!    - Persistent Blackboard `0x0000_0000_8A9A_D0A2` (`PropertyBag_SetBool` `0x0026_4AC0`,
//!      removed via `0x0021_91E0` on disengage) read FIRST by `PedPosture_IsStrafing` (`0x1450A1410`).
//!    - Transition-only `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`) called ONCE on Engage /
//!      SwitchStyle / Disengage (never every 16 ms, preventing MoVE animation stutter).
//! 2. **Single Frame-Synced Locomotion Hook (`0x0202_69DC`)**:
//!    - Called unconditionally once per game frame at `0x140DF6F03` (the end of
//!      `CTaskPlayerOnFoot::ProcessMovement`) to synchronously re-assert `Comp37 + 0xE6D |= 0x40`
//!      (`PRF_ForcePedToStrafe`) and `PedPosture + 0x173 |= 0x20` without ever spoofing
//!      First-Person mode or returning a fake camera proxy.
//! 3. **Non-Destructive Desired Heading (`PED::SET_PED_DESIRED_HEADING`, `0xD557018F55A58131`)**:
//!    - Matches GTA V / FiveM's canonical `PRF_ForcePedToStrafe` + `SET_PED_DESIRED_HEADING`
//!      pattern: aligns facing smoothly toward the gameplay camera (or locked NPC in
//!      `Confrontation` style) without overwriting `CTaskPlayerOnFoot`'s WASD movement direction.

use viper::{DeathState, Game, Ped};
use viper_rt::command::{Args, Handle};
use viper_rt::math::{forward, heading_of, wrap_angle, Vec3};

use crate::config::MovementStyle;

/// Verified GTA VI `1.0.2.1` native hashes (verified against `profiles/natives.1.0.2.1.json`).
pub const HASH_SET_PED_USING_ACTION_MODE: u64 = 0x1F04_AC98_28A5_330A; // PED::SET_PED_USING_ACTION_MODE (0x04BDA960)
pub const HASH_SET_PED_POSTURE_MODE: u64 = 0xD1E1_C64D_F6DE_A04F; // PED::_SET_PED_MODE_TYPE (0x04BDA0C0)
pub const HASH_SET_PED_DESIRED_HEADING: u64 = 0xD557_018F_55A5_8131; // PED::SET_PED_DESIRED_HEADING (0x04BD89B0)
pub const HASH_IS_PED_AIMING: u64 = 0x4A30_2195_3243_129D; // PED::_IS_PED_AIMING (0x04BCFC60)
pub const HASH_IS_PED_STRAFING: u64 = 0xD21B_81F6_1BA4_80DD; // TASK::IS_PED_STRAFING (0x044C1530)
pub const HASH_SET_PED_MAX_MOVE_BLEND_RATIO: u64 = 0xBD88_2D14_6BFE_0D2D; // PED::SET_PED_MAX_MOVE_BLEND_RATIO (0x04BD9930)
pub const HASH_CLEAR_PED_MAX_MOVE_BLEND_RATIO: u64 = 0x213B_0A1D_34B2_79B2; // PED::_CLEAR_PED_MAX_MOVE_BLEND_RATIO (0x04BC7EE0)
pub const HASH_TASK_LOOK_AT_ENTITY: u64 = 0x794E_332B_FAC1_C285; // TASK::TASK_LOOK_AT_ENTITY (0x044C7530)
pub const HASH_TASK_CLEAR_LOOK_AT: u64 = 0x4E64_6976_F07F_B0E2; // TASK::TASK_CLEAR_LOOK_AT (0x044BD2A0)
pub const HASH_SET_PED_MOTION_FOCUS_ENTITY: u64 = 0xB666_544A_553F_11C4; // PED::_SET_PED_MOTION_FOCUS_ENTITY (0x04BDA1C0)
pub const HASH_SET_PED_DESIRED_LOCO_MOTION_TYPE: u64 = 0x1333_4B63_760A_1852; // PED::_SET_PED_DESIRED_LOCO_MOTION_TYPE (0x04BD8A40)
pub const HASH_CLEAR_PED_DESIRED_LOCO_MOTION_TYPE: u64 = 0x2705_DD77_A708_24A4; // PED::_CLEAR_PED_DESIRED_LOCO_MOTION_TYPE (0x04BC7E00)
pub const HASH_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER: u64 = 0x34F5_6E76_DC3A_A7C8; // PLAYER::_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER (0x045063F0)

const HASH_LOADING_SCREEN: u64 = 0x6F9A_64F3_8E2B_40A7;
const HASH_SCREEN_FADED_IN: u64 = 0x0430_B50D_C806_5BD9;
const HASH_PLAYER_PLAYING: u64 = 0x9355_1A73_4004_CA67;
const HASH_READY_TO_RENDER: u64 = 0x2730_14C3_5F43_7051;
const IFM: u32 = 0xB99B_1878; // joaat("ifm"), used by the native IFM presets

macro_rules! log_once {
    ($message:literal) => {{
        use core::sync::atomic::{AtomicBool, Ordering};
        static LOGGED: AtomicBool = AtomicBool::new(false);
        if !LOGGED.swap(true, Ordering::Relaxed) {
            viper::log!($message);
        }
    }};
}

/// Posture mode values accepted by `PED::_SET_PED_MODE_TYPE` (`0xD1E1_C64D_F6DE_A04F`).
pub const POSTURE_STANDING: i32 = 0;
pub const POSTURE_CROUCHING: i32 = 1;

/// RAGE walk move-blend ratios for Confrontation style:
/// - `CONFRONTATION_SLOW_WALK_MBR` (`0.65`) matches GTA VI's native `ifm@standing@walk@semi_strafe`
///   slow/mid authoring cadence (`~0.55–0.75`).
/// - `WALK_MOVE_BLEND_RATIO` (`1.0`, `PEDMOVEBLENDRATIO_WALK`) uses standard outdoor walk pace.
pub const CONFRONTATION_SLOW_WALK_MBR: f32 = 0.65;
pub const WALK_MOVE_BLEND_RATIO: f32 = 1.0;

/// Per-style live tuning options passed into `engage_strafe` / `maintain_strafe` / `switch_style`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleOptions {
    pub confrontation_slow_walk: bool,
}

impl Default for StyleOptions {
    fn default() -> Self {
        Self {
            confrontation_slow_walk: true,
        }
    }
}

impl StyleOptions {
    /// Returns the active Confrontation `MoveBlendRatio` cap (`0.65` Slow vs `1.0` Normal).
    pub const fn confrontation_walk_mbr(self) -> f32 {
        if self.confrontation_slow_walk {
            CONFRONTATION_SLOW_WALK_MBR
        } else {
            WALK_MOVE_BLEND_RATIO
        }
    }
}

/// Maximum distance (m) for unarmed Confrontation target-ped facing lock-on.
pub const CONFRONTATION_LOCK_RANGE_M: f32 = 12.0;
/// Minimum horizontal cosine alignment (`cos(55°) ≈ 0.5736`) with camera forward for target lock-on.
pub const CONFRONTATION_MIN_CONE_DOT: f32 = 0.5736;
/// Maximum vertical delta (m) between player and target ped for confrontation lock-on.
pub const CONFRONTATION_MAX_DZ_M: f32 = 3.0;
/// Minimum horizontal distance (m) below which facing yaw is ill-defined.
pub const MIN_TARGET_DIST_M: f32 = 0.15;
/// Hysteresis score bonus for retaining the currently locked NPC so target facing never jitters.
pub const LOCK_HYSTERESIS_BONUS: f32 = 0.35;

/// Minimum water depth (m) above the ped's root Z that counts as swimming / wading deep enough
/// to auto-yield directional strafe.
pub const SWIM_WATER_DEPTH_M: f32 = 0.60;

/// Verified GTA VI `1.0.2.1` RVAs for the frame-sync hooks and live gameplay camera yaw getter.
pub const GET_FPS_CAM_FN_RVA: u32 = 0x00D9_B440;
pub const IS_STRAFING_OR_FORCED_FN_RVA: u32 = 0x00D8_A650;
pub const ON_FOOT_SET_FACING_QUAT_FN_RVA: u32 = 0x004D_DEA0;
pub const CLEAR_PLAYER_STRAFE_BB_FN_RVA: u32 = 0x052B_FBC0;
pub const MOVE_TREE_PRE_POSTURE_SYNC_FN_RVA: u32 = 0x005E_C1B0;
pub const READ_MOVE_STICK_FN_RVA: u32 = 0x0096_28C0;
pub const GET_GAMEPLAY_CAM_HEADING_RVA: u32 = 0x00BE_3690;

/// Minimum WASD / left-stick input magnitude required for active movement detection.
pub const MOVE_INPUT_DEADZONE: f32 = 0.15;
/// Threshold for treating combined keyboard/stick input or `PedPosture.input_mbr` as moving
/// (below this, the ped is standing still).
pub const IDLE_MOVE_THRESHOLD: f32 = 0.05;

/// 2D analog-like movement smoother applied inside `OnFootPreMove::ReadMoveStick`
/// (`0x00DF_51BF` -> `0x0096_28C0`) while directional strafing is active.
///
/// Direct reversals pass the new direction to the native sector selector immediately.
/// - **Instant crisp stop on release**: releasing all keys drops immediately to `(0.0, 0.0)` so
///   GTA VI's native Strafe Stop (`CTaskLocoStop280`) triggers with zero floaty carry.
/// - **Smooth diagonal glide**: `45°–120°` direction changes (`W -> D`, `W -> W+D`, analog rolls)
///   glide smoothly across diagonals with no pause.
pub const STICK_TAU_START_S: f32 = 0.045;
pub const STICK_TAU_TRACK_S: f32 = 0.045;
pub const STICK_TAU_TURN_S: f32 = 0.085;
/// Cosine threshold (`cos(120°) = -0.5`) below which a sharp `> 120°` reversal (`A↔D`, `W↔S`)
/// bypasses interpolation, avoiding a synthetic stop request.
pub const STICK_REVERSE_COS_THRESHOLD: f32 = -0.5;
/// Minimum and maximum clamped per-frame timestep (seconds) for the stick smoother.
pub const STICK_MIN_DT_S: f32 = 0.001;
pub const STICK_MAX_DT_S: f32 = 0.050;
/// Exponential smoothing time constant (seconds) for Semi-Strafe torso lead transitions.
pub const SEMI_STRAFE_LEAD_TAU_S: f32 = 0.14;
/// Grace window (microseconds) after movement stops during which `+0x1520` holds the last travel
/// direction so GTA VI's native Strafe Stop (`0x4000`) finishes smoothly without snapping to
/// `facing_yaw`.
pub const STOP_HOLD_US: u64 = 250_000;
/// Engagement and style-change blend floor (seconds) fed into GTA VI's native
/// `PropertyBagComp` timer `0xCA3B0A87` (`0x05D6_6A80`, consumed by `sub_14203AB10` inside
/// `CTaskMotionOnFoot269::State1_OnEnter` `0x1409E51B0`).
pub const MIN_LOCO_BLEND_FLOOR_S: f32 = 0.30;

/// Pure `#![no_std]` fast `e^(-x)` for `x >= 0.0` using 4-step range reduction (`e^(-x) = (e^(-x/16))^16`)
/// with a degree-4 Taylor polynomial on `u = -x / 16`. Accurate to `< 2e-6` across `[0.0, 12.0]`.
pub fn fast_exp_neg(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 1.0;
    }
    if x >= 12.0 {
        return 0.0;
    }
    let u = -x * 0.0625;
    let p = 1.0 + u * (1.0 + u * (0.5 + u * (0.166_666_67 + u * 0.041_666_668)));
    let p2 = p * p;
    let p4 = p2 * p2;
    let p8 = p4 * p4;
    (p8 * p8).clamp(0.0, 1.0)
}

/// Pure `#![no_std]` square root using 4 Newton-Raphson iterations (accurate to full `f32` precision
/// for all finite non-negative magnitudes in `[0.0, 4.0]`).
fn fast_sqrt(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 0.0;
    }
    // Seed from IEEE-754 exponent halving (`0x1FBD1DF5 + (bits >> 1)`).
    let mut y = f32::from_bits(0x1FBD_1DF5 + (x.to_bits() >> 1));
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    0.5 * (y + x / y)
}

/// Frame-rate-independent 2D camera-local stick smoother fed into `CTaskPlayerOnFoot`'s
/// `sub_1409628C0` (`0x00DF_51BF`).
///
/// - **Crisp release**: releasing all keys drops immediately to `(0.0, 0.0)` with zero coast.
/// - **Direct reversal**: retain movement intent without an intermediate neutral or forward step.
/// - **Smooth diagonal glide**: `45°–120°` turns and analog thumbstick rolls track smoothly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StickSmoother {
    pub x: f32,
    pub y: f32,
    lateral_key: i8,
}

impl StickSmoother {
    pub const fn new() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            lateral_key: 0,
        }
    }

    pub fn reset(&mut self) {
        self.x = 0.0;
        self.y = 0.0;
        self.lateral_key = 0;
    }

    // Resolve A+D only if the previous exclusive key agreed with the game's
    // full lateral axis. No prediction across releases, remaps or stick rolls.
    fn keyboard_x(&mut self, raw: [f32; 2], a: bool, d: bool) -> f32 {
        let key = d as i8 - a as i8;
        if a && d && raw == [0.0, 0.0] {
            return -(self.lateral_key as f32);
        }
        self.lateral_key = if raw == [key as f32, 0.0] { key } else { 0 };
        raw[0]
    }

    /// Advances the 2D smoothed stick vector toward `(raw_x, raw_y)` over `dt_s` seconds.
    pub fn step(&mut self, raw_x: f32, raw_y: f32, dt_s: f32) -> (f32, f32) {
        let mut tx = if raw_x.is_finite() { raw_x } else { 0.0 };
        let mut ty = if raw_y.is_finite() { raw_y } else { 0.0 };
        let raw_mag_sq = tx * tx + ty * ty;
        let raw_mag = if raw_mag_sq > 1.0 {
            let inv = 1.0 / fast_sqrt(raw_mag_sq);
            tx *= inv;
            ty *= inv;
            1.0
        } else {
            fast_sqrt(raw_mag_sq)
        };

        let dt = if dt_s.is_finite() {
            dt_s.clamp(STICK_MIN_DT_S, STICK_MAX_DT_S)
        } else {
            1.0 / 60.0
        };

        // Crisp native stop on release — zero artificial coast.
        if raw_mag < IDLE_MOVE_THRESHOLD {
            self.x = 0.0;
            self.y = 0.0;
            return (0.0, 0.0);
        }

        let cur_mag = fast_sqrt(self.x * self.x + self.y * self.y);

        // Fresh launch from idle: ramp cleanly along the exact target direction.
        if cur_mag < IDLE_MOVE_THRESHOLD {
            let alpha = 1.0 - fast_exp_neg(dt / STICK_TAU_START_S);
            self.x = tx * alpha;
            self.y = ty * alpha;
            return (self.x, self.y);
        }

        let dot = self.x * tx + self.y * ty;
        let cos_theta = (dot / (cur_mag * raw_mag)).clamp(-1.0, 1.0);

        // 0x00DF51DB derives magnitude from this vector. Crossing zero tells
        // the game to stop, even when the player never released movement.
        // Let the native sector/clip selector see the actual reversal.
        if cos_theta < STICK_REVERSE_COS_THRESHOLD {
            self.x = tx;
            self.y = ty;
            return (tx, ty);
        }

        // Smooth `<= 120°` tracking & diagonal turns (`W -> D`, `W -> W+D`, analog thumbstick rolls).
        let tau = if cos_theta < 0.707 {
            STICK_TAU_TURN_S
        } else {
            STICK_TAU_TRACK_S
        };
        let alpha = 1.0 - fast_exp_neg(dt / tau);
        self.x += (tx - self.x) * alpha;
        self.y += (ty - self.y) * alpha;

        // Clamp combined magnitude to unit circle so diagonal blends stay normalized.
        let out_mag_sq = self.x * self.x + self.y * self.y;
        if out_mag_sq > 1.0 {
            let inv = 1.0 / fast_sqrt(out_mag_sq);
            self.x *= inv;
            self.y *= inv;
        }
        (self.x, self.y)
    }
}

/// Smoothly-damped Semi-Strafe body-facing yaw lead (`radians`, CCW positive = left) for
/// unarmed styles (`Confrontation`: ~27.5°, `Relaxed`: ~20°), matching vanilla GTA VI's L2
/// Interact Lock-On / `IFM` semi-strafe (`sub_142830440`): rotates the pelvis/torso smoothly
/// toward lateral sidestepping (`A` -> `+max_lead`, `D` -> `-max_lead`), sweeps cleanly across
/// `0°` during `A↔D` reversals, and decays to exact `0.0°` when walking straight or idle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SemiStrafeLeadFilter {
    pub yaw_rad: f32,
}

impl SemiStrafeLeadFilter {
    pub const fn new() -> Self {
        Self { yaw_rad: 0.0 }
    }

    pub fn reset(&mut self) {
        self.yaw_rad = 0.0;
    }

    pub fn step(&mut self, lateral_x: f32, max_lead_rad: f32, dt_s: f32) -> f32 {
        let lx = if lateral_x.is_finite() {
            lateral_x.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let max_lead = if max_lead_rad.is_finite() && max_lead_rad > 0.0 {
            max_lead_rad
        } else {
            0.0
        };
        let dt = if dt_s.is_finite() {
            dt_s.clamp(STICK_MIN_DT_S, STICK_MAX_DT_S)
        } else {
            1.0 / 60.0
        };
        // RAGE yaw increases CCW (left): `lx = -1` (A/left) -> `+max_lead`, `lx = +1` (D/right) -> `-max_lead`.
        let target = -lx * max_lead;
        let alpha = 1.0 - fast_exp_neg(dt / SEMI_STRAFE_LEAD_TAU_S);
        self.yaw_rad += (target - self.yaw_rad) * alpha;
        if target == 0.0 && self.yaw_rad.abs() < 1e-4 {
            self.yaw_rad = 0.0;
        }
        self.yaw_rad
    }
}

/// Returns `true` when `apply_decoupled_facing_and_move` should keep applying the cached travel
/// orientation (`+0x1520`) instead of settling `+0x1520` back to `facing_yaw`.
///
/// Holding `+0x1520` during [`STOP_HOLD_US`] (`250 ms`) matches native `CTaskPlayerOnFoot`:
/// the ped's native Strafe Stop (`0x4000`) plays smoothly without a 90°/180° forward glitch,
/// and quick `A -> (gap) -> D` keyboard taps never snap through `0°`.
pub fn should_hold_cached_move_dir(
    moving: bool,
    has_cached_move: bool,
    now_us: u64,
    last_moving_us: u64,
) -> bool {
    if !has_cached_move {
        return false;
    }
    if moving {
        return true;
    }
    last_moving_us != 0 && now_us.saturating_sub(last_moving_us) < STOP_HOLD_US
}

/// Returns `true` when the player has active movement input (keyboard WASD, gamepad stick,
/// `INPUT_MOVE_LR/UD`, or live `PedPosture + 0x14A0` `input_mbr`). When `false`, the ped is
/// standing still and `CTaskPlayerOnFoot` skipped `0x140DF6E2D`, so `PedPosture + 0x1520`
/// holds stale last-walk direction and should reset to `facing_yaw`.
pub fn is_movement_active(move_lr: f32, move_ud: f32, posture_input_mbr: Option<f32>) -> bool {
    if move_lr.is_finite() && move_ud.is_finite() {
        let mag_sq = move_lr * move_lr + move_ud * move_ud;
        if mag_sq.is_finite() && mag_sq >= IDLE_MOVE_THRESHOLD * IDLE_MOVE_THRESHOLD {
            return true;
        }
    }
    posture_input_mbr.is_some_and(|mbr| mbr.is_finite() && mbr > IDLE_MOVE_THRESHOLD)
}

/// One verified 5-byte `call rel32` (`0xE8`) site in GTA VI `1.0.2.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallSiteSpec {
    pub name: &'static str,
    pub call_rva: u32,
    pub original_rva: u32,
    pub orig_bytes: [u8; 5],
}

/// Seven verified frame-synced GTA VI `1.0.2.1` locomotion call sites:
/// 0. `0x0202_69DC` (`OnFootPostMove::FrameSync`, called at `0x140DF6F03`): snapshots
///    `CTaskPlayerOnFoot`'s smoothly-filtered 8-way WASD/stick movement travel direction from
///    `+0x1520`, sets `+0x1500` (`0x04E2_C700` = Body Facing) FIRST with `facing_yaw`, and sets
///    `+0x1520` (`0x04E2_DD40` = Movement Travel Dir + `+0x1540` relative strafe angle) SECOND
///    with the smoothly-filtered WASD travel direction (held across a 250 ms stop-settle grace
///    window so Strafe Stop animations never snap, then settled to `facing_yaw` when fully idle).
/// 1. `0x00DF_563C` (`OnFootPreMove::IsStrafing`, `call 0x140D8A650` at top of `ProcessMovement`):
///    re-asserts `Comp37 + 0xE6D |= 0x40` and `Blackboard 0x8A9AD0A2 = true` and returns `1` so
///    ALL of `CTaskPlayerOnFoot` stays in native 3rd-person strafe locomotion.
/// 2. `0x052B_E90B` (`PostureUpdate::PreserveStrafeBB`, ONLY call site to `0x1452BFBC0` in the
///    entire game binary): prevents `sub_1452BFBC0` from deleting Blackboard `0x8A9AD0A2` for the
///    active player ped so ALL 43 callers of `PedPosture_IsStrafing` (`0x1450A1410`) consistently
///    see `IsStrafing == true` and `sub_1405EC1B0` never clobbers `+0x1500` with `+0x1520`.
/// 3. `0x0048_6005` (`MoveTreeUpdate::PrePostureSync`, `call 0x1405EC1B0` right before
///    `PedPosture_Update`): re-applies decoupled `(+0x1500 Facing, +0x1520 Move, +0x1540 RelStrafe)`
///    immediately before `sub_1405EC1B0` & `PedPosture_Update` using the cached movement snapshot
///    so intermediate writers (`sub_1452BE490`, etc.) cannot overwrite `+0x1500`.
/// 4. `0x00DF_6CE1` (`OnFootMove::FacingQuat`, `call 0x1404DDEA0` inside `CTaskPlayerOnFoot`):
///    replaces the `quat(WASD)` written to the MotionGraph's desired-facing quat parameter while
///    moving with `quat(facing_yaw)` so the ped's body stays locked to `facing_yaw` during all
///    8 WASD directions instead of turning around to face the travel vector.
/// 5. `0x00DF_51BF` (`OnFootPreMove::ReadMoveStick`, `call 0x1409628C0` at top of
///    `ProcessMovement`): applies a frame-rate-independent 2D analog-stick velocity smoother
///    (`StickSmoother`) to the raw 2D movement vector while directional strafing is active so
///    keyboard `A↔D` / `W↔S` reversals stay nonzero and `90°`
///    direction changes glide through diagonals for seamless RAGE9 Motion Matching blends.
/// 6. Observe MotionOnFoot's final child task and actual blend argument.
pub const FRAME_SYNC_SITES: [CallSiteSpec; 7] = [
    CallSiteSpec {
        name: "OnFootPostMove::FrameSync",
        call_rva: 0x0202_69DC,
        original_rva: GET_FPS_CAM_FN_RVA,
        orig_bytes: [0xE8, 0x5F, 0x4A, 0xD7, 0xFE],
    },
    CallSiteSpec {
        name: "OnFootPreMove::IsStrafing",
        call_rva: 0x00DF_563C,
        original_rva: IS_STRAFING_OR_FORCED_FN_RVA,
        orig_bytes: [0xE8, 0x0F, 0x50, 0xF9, 0xFF],
    },
    CallSiteSpec {
        name: "PostureUpdate::PreserveStrafeBB",
        call_rva: 0x052B_E90B,
        original_rva: CLEAR_PLAYER_STRAFE_BB_FN_RVA,
        orig_bytes: [0xE8, 0xB0, 0x12, 0x00, 0x00],
    },
    CallSiteSpec {
        name: "MoveTreeUpdate::PrePostureSync",
        call_rva: 0x0048_6005,
        original_rva: MOVE_TREE_PRE_POSTURE_SYNC_FN_RVA,
        orig_bytes: [0xE8, 0xA6, 0x61, 0x16, 0x00],
    },
    CallSiteSpec {
        name: "OnFootMove::FacingQuat",
        call_rva: 0x00DF_6CE1,
        original_rva: ON_FOOT_SET_FACING_QUAT_FN_RVA,
        orig_bytes: [0xE8, 0xBA, 0x71, 0x6E, 0xFF],
    },
    CallSiteSpec {
        name: "OnFootPreMove::ReadMoveStick",
        call_rva: 0x00DF_51BF,
        original_rva: READ_MOVE_STICK_FN_RVA,
        orig_bytes: [0xE8, 0xFC, 0xD6, 0xB6, 0xFF],
    },
    CallSiteSpec {
        name: "MotionOnFoot::ObserveBlend",
        call_rva: 0x009E_55F3,
        original_rva: 0x0309_C890,
        orig_bytes: [0xE8, 0x98, 0x72, 0x6B, 0x02],
    },
];

/// Converts a RAGE Z-up heading in radians (`0` = north, CCW) into a 16-byte-aligned unit
/// quaternion `[0.0, 0.0, sin(yaw/2), cos(yaw/2)]` matching GTA VI `1.0.2.1`'s `0x140DF6CD3`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlignedQuat(pub [f32; 4]);

pub fn yaw_to_z_quat(yaw_rad: f32) -> AlignedQuat {
    let half = wrap_angle(yaw_rad) * 0.5;
    let f = forward(half);
    AlignedQuat([0.0, 0.0, -f.x, f.y])
}

/// Verified GTA VI `1.0.2.1` `MotionGraphBoolHandle` (`0x18` bytes, ctor `0x1408AB380`,
/// invalidation callback `0x143091ED0`).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionGraphBoolHandle {
    pub ped: usize,
    pub entry: usize,
    pub param_hash: u32,
    pub state: u32,
}

impl MotionGraphBoolHandle {
    /// Initial uninitialized state matching `0x1408AB380` (`ped=0, entry=0, param_hash=0, state=2`).
    pub const fn uninitialized() -> Self {
        Self {
            ped: 0,
            entry: 0,
            param_hash: 0,
            state: 2,
        }
    }

    /// Returns true if this handle is currently bound to `ped_ptr` with a live entry.
    pub const fn is_bound_to(&self, ped_ptr: usize, hash: u32) -> bool {
        self.state == 1 && self.ped == ped_ptr && self.entry != 0 && self.param_hash == hash
    }
}

/// Verified GTA VI `1.0.2.1` `DesiredHeadingDesc` (`0x20` bytes, 16-byte aligned, matching
/// `0x140DF6DF9..0x140DF6E2D`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct DesiredHeadingDesc {
    pub vec: [f32; 4],
    pub pad_u32: u32,
    pub blend: f32,
    pub mode: u8,
    pub _tail: [u8; 7],
}

impl DesiredHeadingDesc {
    pub const fn new() -> Self {
        Self {
            vec: [0.0; 4],
            pad_u32: 0,
            blend: 0.5,
            mode: 2,
            _tail: [0; 7],
        }
    }
}

/// Normalizes a yaw angle (radians) to `(-pi, pi]`, returning `None` for non-finite inputs.
pub fn sanitize_yaw(yaw: f32) -> Option<f32> {
    if !yaw.is_finite() {
        return None;
    }
    Some(wrap_angle(yaw))
}

/// Computes the exact 8-way camera-relative world movement heading (radians, CCW from north)
/// from `cam_yaw` and `INPUT_MOVE_LR` (`-1` left .. `+1` right) / `INPUT_MOVE_UD` (`-1` forward ..
/// `+1` back). Returns `None` when the stick/WASD input is within [`MOVE_INPUT_DEADZONE`].
#[allow(dead_code)]
pub fn compute_camera_relative_move_yaw(
    cam_yaw: f32,
    move_lr: f32,
    move_ud: f32,
) -> Option<f32> {
    if !cam_yaw.is_finite() || !move_lr.is_finite() || !move_ud.is_finite() {
        return None;
    }
    let mag_sq = move_lr * move_lr + move_ud * move_ud;
    if !mag_sq.is_finite() || mag_sq < MOVE_INPUT_DEADZONE * MOVE_INPUT_DEADZONE {
        return None;
    }
    // `fwd = -move_ud` (+1 on W, -1 on S), `right = move_lr` (-1 on A, +1 on D).
    // RAGE heading increases CCW (left), so `local_offset = atan2(-right, fwd)`.
    let local_offset = heading_of(Vec3::new(move_lr, -move_ud, 0.0));
    sanitize_yaw(cam_yaw + local_offset)
}

/// Picks the strongest movement input `(move_lr, move_ud)` across keyboard WASD, gamepad left
/// stick, and native `INPUT_MOVE_LR`/`INPUT_MOVE_UD` controls (`-1` left/forward .. `+1` right/back).
pub fn combine_move_inputs(
    kb: (f32, f32),
    pad: (f32, f32),
    ctrl: (f32, f32),
) -> (f32, f32) {
    let mut best = (0.0f32, 0.0f32);
    let mut best_sq = 0.0f32;
    for (x, y) in [kb, pad, ctrl] {
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let sq = x * x + y * y;
        if sq > best_sq {
            best_sq = sq;
            best = (x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0));
        }
    }
    best
}

/// Converts a RAGE heading in radians (`0` = north, CCW) to degrees in `[0.0, 360.0)` for
/// `PED::SET_PED_DESIRED_HEADING` (`0xD557018F55A58131`).
pub fn yaw_rad_to_heading_deg(yaw_rad: f32) -> Option<f32> {
    if !yaw_rad.is_finite() {
        return None;
    }
    let mut deg = wrap_angle(yaw_rad).to_degrees();
    if deg < 0.0 {
        deg += 360.0;
    }
    if deg >= 360.0 {
        deg -= 360.0;
    }
    deg.is_finite().then_some(deg)
}

/// Diagnostic snapshot returned by `engage_strafe` / `maintain_strafe` for logging & verification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied: bool,
    pub frame_hook_installed: bool,
    pub heading_applied: bool,
    pub force_state: u32,
    pub facing_state: u32,
    pub bb_set: bool,
}

/// Verified GTA VI `1.0.2.1` task hazards sampled from primary task tree (`INTEL_TREE +0x650`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskHazards {
    pub ragdolled: bool,
    pub player_on_foot: bool,
}

/// Candidate NPC ped considered for unarmed Confrontation target-ped facing lock-on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetCandidate {
    pub slot: u32,
    pub pos: Vec3,
}

/// Computes the GTA VI world heading (radians, CCW from north) from `from` toward `to`.
/// Returns `None` if coordinates are non-finite or horizontally closer than [`MIN_TARGET_DIST_M`].
pub fn compute_facing_yaw(from: Vec3, to: Vec3) -> Option<f32> {
    if !from.is_finite() || !to.is_finite() {
        return None;
    }
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let dist_sq = dx * dx + dy * dy;
    if !dist_sq.is_finite() || dist_sq < MIN_TARGET_DIST_M * MIN_TARGET_DIST_M {
        return None;
    }
    let yaw = heading_of(Vec3::new(dx, dy, 0.0));
    yaw.is_finite().then_some(yaw)
}

/// Selects the best NPC in front of the gameplay camera for unarmed Confrontation facing lock-on.
/// Returns `Some((ped_slot, facing_yaw_rad))` or `None` when no valid NPC is within the forward cone.
pub fn select_confrontation_target(
    player_pos: Vec3,
    cam_yaw: f32,
    candidates: &[TargetCandidate],
    current_slot: Option<u32>,
) -> Option<(u32, f32)> {
    if !player_pos.is_finite() || !cam_yaw.is_finite() {
        return None;
    }
    let cam_fwd = forward(cam_yaw);
    let mut best: Option<(u32, f32, f32)> = None;

    for c in candidates {
        if !c.pos.is_finite() {
            continue;
        }
        let dz = c.pos.z - player_pos.z;
        if dz < -CONFRONTATION_MAX_DZ_M || dz > CONFRONTATION_MAX_DZ_M {
            continue;
        }
        let dx = c.pos.x - player_pos.x;
        let dy = c.pos.y - player_pos.y;
        let dist_sq = dx * dx + dy * dy;
        if dist_sq < MIN_TARGET_DIST_M * MIN_TARGET_DIST_M
            || dist_sq > CONFRONTATION_LOCK_RANGE_M * CONFRONTATION_LOCK_RANGE_M
        {
            continue;
        }
        let dist = Vec3::new(dx, dy, 0.0).length();
        if dist < MIN_TARGET_DIST_M {
            continue;
        }
        let dot = (dx * cam_fwd.x + dy * cam_fwd.y) / dist;
        if dot < CONFRONTATION_MIN_CONE_DOT {
            continue;
        }
        let mut score = dot * 2.0 + (1.0 - dist / CONFRONTATION_LOCK_RANGE_M);
        if current_slot == Some(c.slot) {
            score += LOCK_HYSTERESIS_BONUS;
        }
        let Some(yaw) = compute_facing_yaw(player_pos, c.pos) else {
            continue;
        };
        if best.is_none_or(|(_, _, best_score)| score > best_score) {
            best = Some((c.slot, yaw, score));
        }
    }

    best.map(|(slot, yaw, _)| (slot, yaw))
}

/// Returns true if a ped at `ped_z` with local water surface `water_z` is in deep/swimming water.
pub fn is_in_swim_water(ped_z: f32, water_z: Option<f32>) -> bool {
    match water_z {
        Some(wz) if wz.is_finite() && ped_z.is_finite() => (wz - ped_z) >= SWIM_WATER_DEPTH_M,
        _ => false,
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod win64 {
    use core::ffi::c_void;
    use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
    use viper::Ped;
    use viper_rt::engine;
    use viper_rt::hooks::{self, CallSite, HookStatus};
    use viper_rt::layout::game::{self as gl, task_tree as tt};
    use viper_rt::link::game_addr;
    use viper_rt::sys;

    use crate::config::MovementStyle;
    use crate::strafe_engine::{
        is_movement_active, sanitize_yaw, should_hold_cached_move_dir, yaw_to_z_quat, ApplyReport,
        DesiredHeadingDesc, MotionGraphBoolHandle, SemiStrafeLeadFilter, StickSmoother,
        TaskHazards, CLEAR_PLAYER_STRAFE_BB_FN_RVA, FRAME_SYNC_SITES, GET_FPS_CAM_FN_RVA,
        GET_GAMEPLAY_CAM_HEADING_RVA, IDLE_MOVE_THRESHOLD, IS_STRAFING_OR_FORCED_FN_RVA,
        MIN_LOCO_BLEND_FLOOR_S, MOVE_TREE_PRE_POSTURE_SYNC_FN_RVA, ON_FOOT_SET_FACING_QUAT_FN_RVA,
        READ_MOVE_STICK_FN_RVA,
    };

    // --- Verified GTA VI 1.0.2.1 RVAs & 16-byte prologues ---
    const BIND_MOTION_GRAPH_PARAM_RVA: u32 = 0x0004_CF50;
    const BIND_MOTION_GRAPH_PARAM_SIG: [u8; 16] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCF, 0x41, 0x8B, 0x88, 0x9C, 0x00,
        0x00,
    ];
    const SET_MOTION_GRAPH_BOOL_RVA: u32 = 0x004B_8F10;
    const SET_MOTION_GRAPH_BOOL_SIG: [u8; 16] = [
        0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x41, 0x14, 0x85, 0xC0, 0x74, 0x21, 0x83, 0xF8,
        0x01,
    ];
    const CLEAR_MOTION_GRAPH_PARAM_RVA: u32 = 0x0543_6AF0;
    const CLEAR_MOTION_GRAPH_PARAM_SIG: [u8; 16] = [
        0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x41, 0x08, 0x48, 0x85, 0xC0, 0x75, 0x15, 0xC5,
        0xF8,
    ];
    const GET_PED_FLAGS_COMP_RVA: u32 = 0x04FA_1860;
    const GET_PED_FLAGS_COMP_SIG: [u8; 16] = [
        0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x06, 0x00, 0x75, 0x3A, 0x81,
        0xE1,
    ];
    const GET_PED_POSTURE_COMP_RVA: u32 = 0x04D9_F7C0;
    const GET_PED_POSTURE_COMP_SIG: [u8; 16] = [
        0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x06, 0x00, 0x75, 0x3A, 0x81,
        0xE1,
    ];
    const GET_PED_BLACKBOARD_COMP_RVA: u32 = 0x04E6_EA40;
    const GET_PED_BLACKBOARD_COMP_SIG: [u8; 16] = [
        0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x06, 0x00, 0x75, 0x3A, 0x81,
        0xE1,
    ];
    const BLACKBOARD_GET_BAG_RVA: u32 = 0x04E6_E9F0;
    const BLACKBOARD_GET_BAG_SIG: [u8; 5] = [0x48, 0x8D, 0x41, 0x40, 0xC3];
    const PROPERTY_BAG_SET_BOOL_RVA: u32 = 0x0026_4AC0;
    const PROPERTY_BAG_SET_BOOL_SIG: [u8; 16] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC,
        0x68,
    ];
    const PROPERTY_BAG_REMOVE_RVA: u32 = 0x0021_91E0;
    const PROPERTY_BAG_REMOVE_SIG: [u8; 16] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC,
        0x28,
    ];
    const POSTURE_SYNC_STRAFE_RVA: u32 = 0x0047_D790;
    const POSTURE_SYNC_STRAFE_SIG: [u8; 16] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8B, 0x41, 0x08, 0x48, 0x89, 0xCE, 0x48,
        0x83,
    ];
    const DESIRED_HEADING_FROM_YAW_RVA: u32 = 0x04E2_D0F0;
    const DESIRED_HEADING_FROM_YAW_SIG: [u8; 16] = [
        0x48, 0x81, 0xEC, 0x98, 0x00, 0x00, 0x00, 0xC5, 0x78, 0x29, 0x9C, 0x24, 0x80, 0x00, 0x00,
        0x00,
    ];
    /// `0x04E2_DD40`: sets `PedPosture + 0x1520` (`OrientC` = **MOVEMENT TRAVEL DIRECTION**) and
    /// recomputes `PedPosture + 0x1540 = M(Move +0x1520) * M(Facing +0x1500)^T` (desired relative
    /// strafe angle). Live-verified: `+0x1520` directly controls world velocity/travel direction.
    const POSTURE_SET_DESIRED_MOVE_DIR_RVA: u32 = 0x04E2_DD40;
    const POSTURE_SET_DESIRED_MOVE_DIR_SIG: [u8; 16] = [
        0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x00, 0x01, 0x00, 0x00, 0xC5, 0x78,
        0x29,
    ];
    /// `0x04E2_C700`: sets `PedPosture + 0x1500` (`DesiredOrient` = **BODY FACING DIRECTION**).
    /// Skips `+0x1520` whenever `PedPosture + 0x173 & 0x20` is set.
    const POSTURE_SET_DESIRED_BODY_FACING_RVA: u32 = 0x04E2_C700;
    const POSTURE_SET_DESIRED_BODY_FACING_SIG: [u8; 12] = [
        0x48, 0x81, 0xC1, 0xB0, 0x14, 0x00, 0x00, 0xE9, 0x04, 0x00, 0x00, 0x00,
    ];
    const GET_FPS_CAM_FN_SIG: [u8; 16] = [
        0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0x48, 0x8B, 0x89, 0x10, 0x09, 0x00, 0x00,
        0x48,
    ];
    const IS_STRAFING_OR_FORCED_FN_SIG: [u8; 16] = [
        0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x89, 0xCE, 0xE8, 0x63, 0x51, 0x01, 0x04, 0x89, 0xF1,
        0x48,
    ];
    const ON_FOOT_SET_FACING_QUAT_FN_SIG: [u8; 16] = [
        0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x41, 0x14, 0x85, 0xC0, 0x74, 0x21, 0x83, 0xF8,
        0x01,
    ];
    const CLEAR_PLAYER_STRAFE_BB_FN_SIG: [u8; 16] = [
        0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x78, 0xC5, 0xF8, 0x29, 0x7C, 0x24, 0x60,
        0xC5,
    ];
    const MOVE_TREE_PRE_POSTURE_SYNC_FN_SIG: [u8; 16] = [
        0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x79, 0x08, 0x48, 0x89, 0xCE, 0x48, 0x83,
        0xE7,
    ];
    const READ_MOVE_STICK_FN_SIG: [u8; 16] = [
        0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x38, 0x48, 0x89, 0xCB, 0x48, 0x8B, 0x49,
        0x10,
    ];
    const GET_GAMEPLAY_CAM_HEADING_SIG: [u8; 5] = [0xE9, 0x0B, 0x00, 0x00, 0x00];
    /// `0x05D6_6A80`: sets `PropertyBagComp` minimum locomotion transition blend-duration timer
    /// `0xCA3B0A87` (`(ecx: u32 ecs_id, xmm1: f32 duration_s)`). In-place update (`sub_140923160`,
    /// zero allocations) consumed by `sub_14203AB10` inside `CTaskMotionOnFoot269::State1_OnEnter`
    /// (`0x1409E51B0`) before the native clip cap and scale.
    const SET_MIN_LOCO_BLEND_TIMER_RVA: u32 = 0x05D6_6A80;
    const SET_MIN_LOCO_BLEND_TIMER_SIG: [u8; 16] = [
        0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF8, 0x29, 0x74, 0x24, 0x20, 0xC5, 0xF8, 0x57, 0xC0, 0xC5,
        0xF8,
    ];
    /// `0x0074_6EC0`: read-only getter `(ecx: u32 ecs_id, rdx: *mut u32 out_hash) -> u8` that
    /// reads `PropBag[0xD06FDE5E]` (active Desired Loco Motion Type written by
    /// `PED::_SET_PED_DESIRED_LOCO_MOTION_TYPE`). This is a request, not proof of selection.
    const GET_DESIRED_LOCO_MOTION_TYPE_RVA: u32 = 0x0074_6EC0;
    const GET_DESIRED_LOCO_MOTION_TYPE_SIG: [u8; 16] = [
        0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xD6, 0xC7, 0x02, 0x00, 0x00, 0x00, 0x00, 0xE8,
        0x6D,
    ];

    /// MotionGraph force-strafe bool (`0x0000_0005_1E20_A59E`).
    const MG_PARAM_FORCE_STRAFE: u32 = 0x1E20_A59E;
    /// MotionGraph strafe-facing bool (`0x0000_0005_9F09_A71D`), keeps standing foot pivots alive.
    const MG_PARAM_STRAFE_FACING: u32 = 0x9F09_A71D;

    /// `Comp37 + 0xE6D` bit `0x40` (`PRF_ForcePedToStrafe`).
    const COMP37_FORCE_STRAFE_OFF: usize = 0x0E6D;
    const COMP37_FORCE_STRAFE_BIT: u8 = 0x40;

    /// `PedPosture + 0x173` bit `0x20` (`posture + 0x170` bit 29 = active strafe-facing flag).
    const POSTURE_STRAFE_FACING_OFF: usize = 0x0173;
    const POSTURE_STRAFE_FACING_BIT: u8 = 0x20;

    /// `PedPosture + 0x14A0` (`f32`): live `input_mbr` (verified in `0x140DF5050`, `0x14076CEF0`,
    /// `0x144EDC710`). Non-zero while moving or decelerating to a stop across any keybind/stick.
    const POSTURE_INPUT_MBR_OFF: usize = 0x14A0;

    /// `PedPosture + 0x1520` (`25` bytes): `OrientC` (`DesiredMoveOrient`) written by
    /// `CTaskPlayerOnFoot` (`0x140DF6E2D` -> `0x04E2_DD40` -> `0x144E2C790`: `posture + 0x14B0 + 0x70`)
    /// from the player's smoothly-filtered 8-way WASD/stick movement input right before `0x0202_69DC`.
    const POSTURE_DESIRED_MOVE_OFF: usize = 0x1520;
    const POSTURE_DESIRED_MOVE_LEN: usize = 25;

    /// Blackboard key read FIRST by `PedPosture_IsStrafing` (`0x1450A1410`).
    const BB_KEY_IS_STRAFING: u64 = 0x0000_0000_8A9A_D0A2;
    /// Blackboard key synchronized by `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`).
    /// Updating this key softly via `PropertyBag_SetBool`/`PropertyBag_Remove` lets RAGE9's
    /// `sub_145126410` smoothly blend MotionDefs without `0x0047_D790`'s 4-timer hard-cut reset.
    const BB_KEY_STRAFE_SYNC: u64 = 0x0000_0000_5B89_2291;
    /// Blackboard key `ActiveIsStrafing` read alongside `0x7E4A226` by `sub_1411CBEA0`,
    /// `sub_1430A6420`, `sub_1413DDFF0`, `sub_14175FD70`, and `CTaskLocoStart281_UpdateTurn`.
    /// Synced immediately in native First-Person by `sub_145126410`; syncing it on Engage/Disengage
    /// prevents `0xD74D43BF != 0x7E4A226` mismatch glitches on the first step from idle.
    const BB_KEY_ACTIVE_STRAFE: u64 = 0x0000_0000_D74D_43BF;
    /// Persistent Blackboard flag passed to `PropertyBag_SetBool` (`r9w = 0x8000`).
    const BB_FLAG_PERSISTENT: u16 = 0x8000;

    /// `CTaskPlayerOnFoot + 0x10`: owning `CPed*` (verified in `sub_1409628C0`).
    const TASK_PED_OFF: usize = 0x10;
    /// Verified GTA VI `1.0.2.1` ragdoll task IDs (`TASK_RAGDOLL` & `CTask439NMWrapper`).
    const TASK_TYPE_RAGDOLL: u32 = 319;
    const TASK_TYPE_NM_WRAPPER: u32 = 439;

    /// `CPed + 0x9C`: 32-bit ECS entity id (`entity_id`), and `PedPosture + 0x08`: tagged `CPed*`.
    const PED_ECS_ID_OFF: usize = 0x009C;
    const POSTURE_PED_TAGGED_OFF: usize = 0x0008;

    type GetFpsCamFn = unsafe extern "C" fn(usize) -> usize;
    type IsStrafingOrForcedFn = unsafe extern "C" fn(u32) -> u8;
    type OnFootSetFacingQuatFn = unsafe extern "C" fn(usize, *const [f32; 4]) -> usize;
    type ClearPlayerStrafeBbFn = unsafe extern "C" fn(usize, usize, usize, u8);
    type MoveTreePrePostureSyncFn = unsafe extern "C" fn(usize) -> usize;
    type ReadMoveStickFn = unsafe extern "C" fn(usize, *mut [f32; 2]);
    type GetGameplayCamHeadingFn = unsafe extern "C" fn() -> f32;

    static STRAFE_ACTIVE: AtomicBool = AtomicBool::new(false);
    static FACING_LOCK_ACTIVE: AtomicBool = AtomicBool::new(false);
    static SEMI_STRAFE_MAX_LEAD_BITS: AtomicU32 = AtomicU32::new(0);
    static SEMI_STRAFE_LEAD_BITS: AtomicU32 = AtomicU32::new(0);
    static OVERRIDE_FACING_ACTIVE: AtomicBool = AtomicBool::new(false);
    static OVERRIDE_FACING_YAW_BITS: AtomicU32 = AtomicU32::new(0);
    static MOVE_LR_BITS: AtomicU32 = AtomicU32::new(0);
    static MOVE_UD_BITS: AtomicU32 = AtomicU32::new(0);
    static SMOOTHED_MOVE_X_BITS: AtomicU32 = AtomicU32::new(0);
    static SMOOTHED_MOVE_Y_BITS: AtomicU32 = AtomicU32::new(0);
    static LAST_STICK_US: AtomicU64 = AtomicU64::new(0);
    static LAST_MOVING_US: AtomicU64 = AtomicU64::new(0);
    static ACTIVE_PLAYER_ECS_ID: AtomicU32 = AtomicU32::new(0);
    static FRAME_HOOK_HITS: AtomicU64 = AtomicU64::new(0);
    static MOVE_HEADING_APPLIED_HITS: AtomicU64 = AtomicU64::new(0);
    static HEADING_CLOBBER_RESTORED_HITS: AtomicU64 = AtomicU64::new(0);
    static STICK_SMOOTH_HITS: AtomicU64 = AtomicU64::new(0);
    static ORIG_GET_FPS_CAM_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_IS_STRAFING_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_SET_FACING_QUAT_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_CLEAR_STRAFE_BB_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_PRE_POSTURE_SYNC_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_READ_MOVE_STICK_FN: AtomicUsize = AtomicUsize::new(0);
    static GAMEPLAY_CAM_HEADING_FN: AtomicUsize = AtomicUsize::new(0);

    // 0 = unchecked, 1 = ok, 2 = failed/unavailable.
    static HOOK_STATE: AtomicU8 = AtomicU8::new(0);
    static CORE_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static BB_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static FACING_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static HEADING_SITE_OK: AtomicU8 = AtomicU8::new(0);
    static INTEL_SITE_OK: AtomicU8 = AtomicU8::new(0);
    static BLEND_TIMER_SITE_OK: AtomicU8 = AtomicU8::new(0);
    static DESIRED_MT_SITE_OK: AtomicU8 = AtomicU8::new(0);

    static mut FORCE_STRAFE_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();
    static mut STRAFE_FACING_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();
    static mut STICK_SMOOTHER: StickSmoother = StickSmoother::new();
    static mut SEMI_STRAFE_LEAD: SemiStrafeLeadFilter = SemiStrafeLeadFilter::new();
    /// Cached smoothly-filtered 8-way WASD/stick travel orientation snapshotted from `+0x1520`
    /// right after `CTaskPlayerOnFoot` (`0x0202_69DC`), held across `STOP_HOLD_US` (`250 ms`) on
    /// stop so Strafe Stop animations never snap, and re-applied right before `PedPosture_Update`
    /// (`0x0048_6005`) so intermediate writers cannot clobber `+0x1500`.
    static mut CACHED_MOVE_DESC: DesiredHeadingDesc = DesiredHeadingDesc::new();
    static CACHED_MOVE_VALID: AtomicBool = AtomicBool::new(false);

    static PATCHED_SITES: [AtomicU64; FRAME_SYNC_SITES.len()] = [const { AtomicU64::new(0) }; FRAME_SYNC_SITES.len()];
    static RAW_X: AtomicU32 = AtomicU32::new(0);
    // Preserve intervening transitions even if Stop and Start both arrive
    // between two ticks. High 16 bits are a wrapping per-player sequence.
    static BLENDS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
    static LAST_BLEND: AtomicU64 = AtomicU64::new(0);
    static TRACE_DONE: AtomicBool = AtomicBool::new(false);

    // 0x009E53B8..D9 installs the new child in slot zero. 0x009E55C5..F3
    // passes the final duration *after* the floor, clip cap and scale.
    // Never call the logger or change the transition from the game hook.
    unsafe extern "C" fn observe_blend(task: usize, a: u32, b: u32, flag: u8, data: usize, seconds: f32, last: u8) {
        let original: extern "C" fn(usize, u32, u32, u8, usize, f32, u8) = core::mem::transmute(game_addr(0x0309_C890));
        if STRAFE_ACTIVE.load(Ordering::Acquire) && !TRACE_DONE.load(Ordering::Relaxed) && plausible(task) {
            let id = ACTIVE_PLAYER_ECS_ID.load(Ordering::Acquire);
            let ped = rd_usize_checked(task + TASK_PED_OFF).filter(|&p| plausible(p));
            if id != 0 && ped.and_then(|p| rd_u32_checked(p + PED_ECS_ID_OFF)) == Some(id) {
                let child = rd_usize_checked(task + 0x20).filter(|&p| plausible(p));
                let ty = child.and_then(|p| rd_u32_checked(p + tt::TASK_WORD)).unwrap_or(0) & 0x7ff;
                let seq = ((LAST_BLEND.load(Ordering::Relaxed) >> 48) as u16).wrapping_add(1);
                let event = ((seq as u64) << 48) | ((ty as u64) << 32) | seconds.to_bits() as u64;
                BLENDS[seq as usize % BLENDS.len()].store(event, Ordering::Release);
                LAST_BLEND.store(event, Ordering::Release);
            }
        }
        original(task, a, b, flag, data, seconds, last);
    }

    pub fn trace_tick(trace: &mut super::ReversalTrace, ped: &Ped<'_>) {
        if TRACE_DONE.load(Ordering::Relaxed) {
            return;
        }
        if !STRAFE_ACTIVE.load(Ordering::Acquire) {
            *trace = Default::default();
            return;
        }
        let frame = stick_smooth_hits();
        if frame < trace.frame {
            *trace = Default::default();
        }
        if frame == 0 || frame == trace.frame {
            return;
        }
        if trace.step.is_none() && f32::from_bits(SMOOTHED_MOVE_Y_BITS.load(Ordering::Relaxed)).abs() >= IDLE_MOVE_THRESHOLD {
            *trace = Default::default();
            return;
        }
        let input = f32::from_bits(SMOOTHED_MOVE_X_BITS.load(Ordering::Relaxed));
        let blend = LAST_BLEND.load(Ordering::Acquire);
        let previous = trace.blend;
        let Some(step) = trace.sample(frame, input, blend) else { return };
        if step == 0 || blend != previous || step == super::TRACE_FRAMES {
            let first = if step == 0 { trace.before } else { previous };
            for seq in super::intermediate_blends(first, blend) {
                let event = BLENDS[seq as usize % BLENDS.len()].load(Ordering::Acquire);
                if (event >> 48) as u16 == seq {
                    viper::log!(
                        "directional-movement: reversal intermediate seq={seq} task={} blend_s={:.3}",
                        (event >> 32) & 0x7ff,
                        f32::from_bits(event as u32)
                    );
                }
            }
            let raw = f32::from_bits(RAW_X.load(Ordering::Relaxed));
            let posture = posture_of(ped).unwrap_or(0);
            let sector = rd_u32_checked(posture + 0x6368).unwrap_or(0);
            let kind = rd_usize_checked(posture + 0x27d0)
                .filter(|&p| plausible(p))
                .and_then(|p| rd_u32_checked(p + 0x30))
                .unwrap_or(0);
            // 0x031F8E40 commits the candidate from +0x800 to +0x6B8.
            let current = rd_usize_checked(posture + 0x2688)
                .filter(|&p| plausible(p))
                .and_then(|p| rd_u32_checked(p + 0x30))
                .unwrap_or(0);
            let mbr = f32::from_bits(rd_u32_checked(posture + POSTURE_INPUT_MBR_OFF).unwrap_or(0));
            viper::log!("directional-movement: reversal +{step} raw_x={raw:.2} out_x={input:.2} gap_samples={} before_task={} seq={} task={} blend_s={:.3} mbr={mbr:.2} sector={sector:#x} current={current:#x} candidate={kind:#x}",
                trace.gap, (trace.before >> 32) & 0x7ff, blend >> 48,
                (blend >> 32) & 0x7ff, f32::from_bits(blend as u32));
        }
        if step == super::TRACE_FRAMES {
            TRACE_DONE.store(true, Ordering::Relaxed);
        }
    }

    fn plausible(p: usize) -> bool {
        p >= 0x1_0000 && p < 0x0000_7FFF_FFFF_0000 && (p & 3) == 0
    }

    fn verify_site(rva: u32, sig: &[u8]) -> Option<usize> {
        let at = game_addr(rva);
        let r = sys::query(at)?;
        if !r.readable() || at.checked_add(sig.len())? > r.base.checked_add(r.size)? {
            return None;
        }
        // SAFETY: committed, readable, and within queried region bounds.
        let code = unsafe { core::slice::from_raw_parts(at as *const u8, sig.len()) };
        (code == sig).then_some(at)
    }

    fn rd_usize_checked(addr: usize) -> Option<usize> {
        if addr < 0x1_0000 {
            return None;
        }
        let r = sys::query(addr)?;
        if !r.readable()
            || addr.checked_add(core::mem::size_of::<usize>())? > r.base.checked_add(r.size)?
        {
            return None;
        }
        // SAFETY: committed, readable, and within queried region bounds.
        Some(unsafe { (addr as *const usize).read_unaligned() })
    }

    fn rd_u32_checked(addr: usize) -> Option<u32> {
        if addr < 0x1_0000 {
            return None;
        }
        let r = sys::query(addr)?;
        if !r.readable()
            || addr.checked_add(core::mem::size_of::<u32>())? > r.base.checked_add(r.size)?
        {
            return None;
        }
        // SAFETY: committed, readable, and within queried region bounds.
        Some(unsafe { (addr as *const u32).read_unaligned() })
    }

    fn writable_byte_checked(addr: usize) -> bool {
        writable_range_checked(addr, 1)
    }

    fn writable_range_checked(addr: usize, len: usize) -> bool {
        if addr < 0x1_0000 || len == 0 {
            return false;
        }
        let Some(r) = sys::query(addr) else {
            return false;
        };
        r.writable()
            && addr
                .checked_add(len)
                .is_some_and(|e| e <= r.base.saturating_add(r.size))
    }

    fn core_sites_ok() -> bool {
        match CORE_SITES_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let bind_mg =
            verify_site(BIND_MOTION_GRAPH_PARAM_RVA, &BIND_MOTION_GRAPH_PARAM_SIG).is_some();
        let set_mg = verify_site(SET_MOTION_GRAPH_BOOL_RVA, &SET_MOTION_GRAPH_BOOL_SIG).is_some();
        let clear_mg =
            verify_site(CLEAR_MOTION_GRAPH_PARAM_RVA, &CLEAR_MOTION_GRAPH_PARAM_SIG).is_some();
        let flags = verify_site(GET_PED_FLAGS_COMP_RVA, &GET_PED_FLAGS_COMP_SIG).is_some();
        let posture = verify_site(GET_PED_POSTURE_COMP_RVA, &GET_PED_POSTURE_COMP_SIG).is_some();
        let sync = verify_site(POSTURE_SYNC_STRAFE_RVA, &POSTURE_SYNC_STRAFE_SIG).is_some();

        let ok = bind_mg && set_mg && clear_mg && flags && posture && sync;
        CORE_SITES_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!(
            "directional-movement: core_sites ok={ok} (bind_mg={bind_mg} set_mg={set_mg} clear_mg={clear_mg} flags={flags} posture={posture} sync={sync})"
        );
        ok
    }

    fn bb_sites_ok() -> bool {
        match BB_SITES_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let get_bb =
            verify_site(GET_PED_BLACKBOARD_COMP_RVA, &GET_PED_BLACKBOARD_COMP_SIG).is_some();
        let get_bag = verify_site(BLACKBOARD_GET_BAG_RVA, &BLACKBOARD_GET_BAG_SIG).is_some();
        let set_bool =
            verify_site(PROPERTY_BAG_SET_BOOL_RVA, &PROPERTY_BAG_SET_BOOL_SIG).is_some();
        let remove = verify_site(PROPERTY_BAG_REMOVE_RVA, &PROPERTY_BAG_REMOVE_SIG).is_some();
        let ok = get_bb && get_bag && set_bool && remove;
        BB_SITES_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!(
            "directional-movement: bb_sites ok={ok} (get_bb={get_bb} get_bag={get_bag} set_bool={set_bool} remove={remove})"
        );
        ok
    }

    fn facing_sites_ok() -> bool {
        match FACING_SITES_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let posture = verify_site(GET_PED_POSTURE_COMP_RVA, &GET_PED_POSTURE_COMP_SIG).is_some();
        let from_yaw =
            verify_site(DESIRED_HEADING_FROM_YAW_RVA, &DESIRED_HEADING_FROM_YAW_SIG).is_some();
        let set_facing = verify_site(
            POSTURE_SET_DESIRED_MOVE_DIR_RVA,
            &POSTURE_SET_DESIRED_MOVE_DIR_SIG,
        )
        .is_some();
        let ok = posture && from_yaw && set_facing;
        FACING_SITES_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!(
            "directional-movement: facing_sites ok={ok} (posture={posture} from_yaw={from_yaw} set_facing={set_facing})"
        );
        ok
    }

    fn heading_site_ok() -> bool {
        match HEADING_SITE_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let ok = verify_site(
            POSTURE_SET_DESIRED_BODY_FACING_RVA,
            &POSTURE_SET_DESIRED_BODY_FACING_SIG,
        )
        .is_some();
        HEADING_SITE_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!("directional-movement: move_heading_site ok={ok}");
        ok
    }

    fn intel_site_ok() -> bool {
        match INTEL_SITE_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let ok = verify_site(gl::PED_INTELLIGENCE.rva, gl::PED_INTELLIGENCE.bytes).is_some();
        INTEL_SITE_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!("directional-movement: intel_site ok={ok}");
        ok
    }

    fn blend_timer_site_ok() -> bool {
        match BLEND_TIMER_SITE_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let ok = verify_site(SET_MIN_LOCO_BLEND_TIMER_RVA, &SET_MIN_LOCO_BLEND_TIMER_SIG).is_some();
        BLEND_TIMER_SITE_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!("directional-movement: blend_timer_site ok={ok}");
        ok
    }

    fn posture_of(ped: &Ped<'_>) -> Option<usize> {
        let ptr = ped.entity().address();
        if !plausible(ptr) || !core_sites_ok() {
            return None;
        }
        let id = rd_u32_checked(ptr + PED_ECS_ID_OFF)?;
        if id == 0 {
            return None;
        }
        // SAFETY: verified by core_sites_ok, live ped on game tick.
        let get: extern "C" fn(u32) -> usize = unsafe { core::mem::transmute(game_addr(GET_PED_POSTURE_COMP_RVA)) };
        let posture = get(id);
        (plausible(posture) && rd_usize_checked(posture + 0x1fd0) == Some(ptr)).then_some(posture)
    }

    // 0x0343E011 -> 0x031FD210 compares the selected type's +8 with the
    // desired hash. This is distinct from reading the request back.
    pub fn selected_type(ped: &Ped<'_>) -> Option<u32> {
        let ty = rd_usize_checked(posture_of(ped)? + 0x2150)?;
        plausible(ty).then(|| rd_u32_checked(ty + 8)).flatten()
    }

    // 1.0.2.1: 0x029EA86D -> 0x024B66C9 -> 0x024B655F -> 0x024B6570.
    // Use the same primary motion-set branch directly, never the script
    // owner registry. The returned 4-byte handle owns a reference. It is
    // movable (0x04EA55A0), never copied, and has no retained ped pointer.
    pub struct MotionAsset {
        raw: u32,
        loaded: extern "C" fn(u16) -> u8,
        destroy: extern "C" fn(*mut u32),
    }

    impl MotionAsset {
        pub fn request(ped: &Ped<'_>) -> Option<Self> {
            let posture = posture_of(ped)?;
            let set = rd_usize_checked(posture + 0x2128)?;
            if !plausible(set) || !plausible(rd_usize_checked(set + 0x50)?) {
                return None;
            }
            let contains = verify_site(
                0x00EE_5F40,
                &[
                    0x48, 0x83, 0xec, 0x28, 0x48, 0x85, 0xc9, 0x74, 0x11, 0x48, 0x8b, 0x49, 0x50, 0xe8, 0xde, 0xe8,
                ],
            )?;
            let resolve = verify_site(
                0x031F_D110,
                &[
                    0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x38, 0x4c, 0x8d, 0x74, 0x24, 0x2c, 0x48, 0x89,
                ],
            )?;
            let request = verify_site(
                0x0529_7970,
                &[
                    0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x20, 0x0f, 0xb7, 0x29, 0x48, 0x89, 0xce,
                ],
            )?;
            let loaded = verify_site(
                0x0535_E590,
                &[
                    0x56, 0x48, 0x83, 0xec, 0x20, 0x89, 0xce, 0xe8, 0xd4, 0xcb, 0xa7, 0xff, 0x84, 0xc0, 0x74, 0x14,
                ],
            )?;
            let destroy = verify_site(
                0x04EA_5460,
                &[
                    0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xce, 0xe8, 0x13, 0, 0, 0, 0x48, 0x89, 0xf1,
                ],
            )?;
            // SAFETY: all five sites checked before acquiring anything. Resolve
            // constructs directly into our storage as at 0x024B65C9. No
            // second handle/assignment required. -1 is invalid (0x04DDB170).
            unsafe {
                let contains: extern "C" fn(usize, u32) -> u8 = core::mem::transmute(contains);
                if contains(set, super::IFM) == 0 {
                    return None;
                }
                let resolve: extern "C" fn(usize, *mut u32, u32) = core::mem::transmute(resolve);
                let request: extern "C" fn(*mut u32, i32) = core::mem::transmute(request);
                let mut asset = Self {
                    raw: 0x00ff_ffff,
                    loaded: core::mem::transmute(loaded),
                    destroy: core::mem::transmute(destroy),
                };
                resolve(posture + 0x1fd0, &mut asset.raw, super::IFM);
                if asset.raw as u16 == u16::MAX {
                    return None;
                }
                request(&mut asset.raw, 7);
                Some(asset)
            }
        }

        pub fn ready(&self) -> bool {
            // Same word-sized index and poll as 0x04BE89EE.
            (self.loaded)(self.raw as u16) != 0
        }
    }

    impl Drop for MotionAsset {
        fn drop(&mut self) {
            // 0x04EA5460 cancels the priority request (0x04EA5550) then
            // releases the reference. Called only from tick/unload.
            (self.destroy)(&mut self.raw);
        }
    }

    pub fn desired_mt_site_ok() -> bool {
        match DESIRED_MT_SITE_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let ok = verify_site(
            GET_DESIRED_LOCO_MOTION_TYPE_RVA,
            &GET_DESIRED_LOCO_MOTION_TYPE_SIG,
        )
        .is_some();
        DESIRED_MT_SITE_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!("directional-movement: desired_mt_site ok={ok}");
        ok
    }

    /// Reads the ped's active Desired Loco Motion Type (`PropBag[0xD06FDE5E]`) via GTA VI
    /// `1.0.2.1`'s read-only getter `sub_140746EC0`, returning `0` when unset or unavailable.
    pub fn get_desired_loco_motion_type(ped: &Ped<'_>) -> u32 {
        let ptr = ped.entity().address();
        if !plausible(ptr) || !desired_mt_site_ok() {
            return 0;
        }
        // SAFETY: `desired_mt_site_ok()` verified the exact 16-byte prologue of `sub_140746EC0`;
        // `ptr` is a live `CPed` on the game thread.
        unsafe {
            let ecs_id = engine::entity_id(ptr);
            if ecs_id == 0 {
                return 0;
            }
            let getter: extern "C" fn(u32, *mut u32) -> u8 =
                core::mem::transmute(game_addr(GET_DESIRED_LOCO_MOTION_TYPE_RVA));
            let mut hash: u32 = 0;
            if getter(ecs_id, &mut hash) != 0 {
                hash
            } else {
                0
            }
        }
    }

    unsafe fn set_min_loco_blend_timer(ecs_id: u32, duration_s: f32) {
        if ecs_id == 0 || !duration_s.is_finite() || duration_s < 0.0 || !blend_timer_site_ok() {
            return;
        }
        let set_timer: extern "C" fn(u32, f32) =
            core::mem::transmute(game_addr(SET_MIN_LOCO_BLEND_TIMER_RVA));
        set_timer(ecs_id, duration_s);
    }

    unsafe fn set_bb_key_bool(ecs_id: u32, key: u64, on: bool) -> bool {
        if !bb_sites_ok() {
            return false;
        }
        let get_bb: extern "C" fn(u32) -> usize =
            core::mem::transmute(game_addr(GET_PED_BLACKBOARD_COMP_RVA));
        let bb_comp = get_bb(ecs_id);
        if !plausible(bb_comp) {
            return false;
        }
        let get_bag: extern "C" fn(usize) -> usize =
            core::mem::transmute(game_addr(BLACKBOARD_GET_BAG_RVA));
        let bag = get_bag(bb_comp);
        if !plausible(bag) {
            return false;
        }
        if on {
            let set_bool: extern "C" fn(usize, u64, *const u8, u16) =
                core::mem::transmute(game_addr(PROPERTY_BAG_SET_BOOL_RVA));
            let val: u8 = 1;
            set_bool(bag, key, &val, BB_FLAG_PERSISTENT);
        } else {
            let remove_key: extern "C" fn(usize, u64) =
                core::mem::transmute(game_addr(PROPERTY_BAG_REMOVE_RVA));
            remove_key(bag, key);
        }
        true
    }

    unsafe fn set_bb_is_strafing(ecs_id: u32, on: bool) -> bool {
        set_bb_key_bool(ecs_id, BB_KEY_IS_STRAFING, on)
    }

    unsafe fn set_bb_strafe_sync(ecs_id: u32, on: bool) -> bool {
        set_bb_key_bool(ecs_id, BB_KEY_STRAFE_SYNC, on)
    }

    unsafe fn set_bb_active_strafe(ecs_id: u32, on: bool) -> bool {
        if !bb_sites_ok() {
            return false;
        }
        let get_bb: extern "C" fn(u32) -> usize =
            core::mem::transmute(game_addr(GET_PED_BLACKBOARD_COMP_RVA));
        let bb_comp = get_bb(ecs_id);
        if !plausible(bb_comp) {
            return false;
        }
        let get_bag: extern "C" fn(usize) -> usize =
            core::mem::transmute(game_addr(BLACKBOARD_GET_BAG_RVA));
        let bag = get_bag(bb_comp);
        if !plausible(bag) {
            return false;
        }
        let set_bool: extern "C" fn(usize, u64, *const u8, u16) =
            core::mem::transmute(game_addr(PROPERTY_BAG_SET_BOOL_RVA));
        let val: u8 = if on { 1 } else { 0 };
        set_bool(bag, BB_KEY_ACTIVE_STRAFE, &val, BB_FLAG_PERSISTENT);
        true
    }

    unsafe fn assert_mg_bool(
        handle: *mut MotionGraphBoolHandle,
        param_hash: u32,
        ped_ptr: usize,
    ) -> u32 {
        let bind_fn: extern "C" fn(*mut MotionGraphBoolHandle, u32, usize) =
            core::mem::transmute(game_addr(BIND_MOTION_GRAPH_PARAM_RVA));
        let set_fn: extern "C" fn(*mut MotionGraphBoolHandle, *const u8) =
            core::mem::transmute(game_addr(SET_MOTION_GRAPH_BOOL_RVA));

        if !(*handle).is_bound_to(ped_ptr, param_hash) {
            bind_fn(handle, param_hash, ped_ptr);
        }
        let val: u8 = 1;
        set_fn(handle, &val);
        (*handle).state
    }

    unsafe fn clear_mg_handle(handle: *mut MotionGraphBoolHandle) {
        if (*handle).entry != 0 || (*handle).state == 1 {
            let clear_fn: extern "C" fn(*mut MotionGraphBoolHandle) =
                core::mem::transmute(game_addr(CLEAR_MOTION_GRAPH_PARAM_RVA));
            clear_fn(handle);
        }
        *handle = MotionGraphBoolHandle::uninitialized();
    }

    pub fn release_mg_handles_only() {
        if !core_sites_ok() {
            return;
        }
        // SAFETY: `core_sites_ok()` verified; runs on game thread; safe even after ped destruction.
        unsafe {
            clear_mg_handle(core::ptr::addr_of_mut!(FORCE_STRAFE_HANDLE));
            clear_mg_handle(core::ptr::addr_of_mut!(STRAFE_FACING_HANDLE));
        }
    }

    /// Pre-`CTaskPlayerOnFoot::ProcessMovement` 2D movement stick smoother (`0x00DF_51BF` -> `0x0096_28C0`).
    ///
    /// Runs at the very top of `CTaskPlayerOnFoot::ProcessMovement` right after the engine reads
    /// raw keyboard/gamepad `(lr, -ud)` into `*out_xy`. While directional strafe is active for the
    /// player ped, smoothly interpolates `(x, y)` in 2D camera-local space via [`StickSmoother`]
    /// so `A↔D` / `W↔S` reversals stay nonzero and `90°` turns glide
    /// through diagonals — feeding continuous, analog-like input into `sub_14105D130`, `input_mbr`,
    /// `+0x1520`, `+0x1540`, and RAGE9 Motion Matching.
    unsafe extern "C" fn hook_on_foot_read_move_stick(task: usize, out_xy: *mut [f32; 2]) {
        let orig = ORIG_READ_MOVE_STICK_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: ReadMoveStickFn = core::mem::transmute(orig);
            f(task, out_xy);
        }
        if out_xy.is_null() || !STRAFE_ACTIVE.load(Ordering::Acquire) || !plausible(task) {
            return;
        }
        let ecs_id = ACTIVE_PLAYER_ECS_ID.load(Ordering::Acquire);
        if ecs_id == 0 {
            return;
        }
        let Some(ped) = rd_usize_checked(task + TASK_PED_OFF) else {
            return;
        };
        if !plausible(ped) || rd_u32_checked(ped + PED_ECS_ID_OFF) != Some(ecs_id) {
            return;
        }

        let now_us = sys::now_us();
        let prev_us = LAST_STICK_US.swap(now_us, Ordering::Relaxed);
        let dt_s = if prev_us != 0 && now_us > prev_us {
            let delta_us = now_us - prev_us;
            if delta_us > 250_000 {
                1.0 / 60.0
            } else {
                (delta_us as f32) * 1e-6
            }
        } else {
            1.0 / 60.0
        };

        let raw = *out_xy;
        let smoother = &mut *core::ptr::addr_of_mut!(STICK_SMOOTHER);
        let x = smoother.keyboard_x(
            raw,
            viper::host::async_key_down(crate::VK_A),
            viper::host::async_key_down(crate::VK_D),
        );
        let (sx, sy) = smoother.step(x, raw[1], dt_s);
        RAW_X.store(raw[0].to_bits(), Ordering::Relaxed);
        (*out_xy)[0] = sx;
        (*out_xy)[1] = sy;
        SMOOTHED_MOVE_X_BITS.store(sx.to_bits(), Ordering::Relaxed);
        SMOOTHED_MOVE_Y_BITS.store(sy.to_bits(), Ordering::Relaxed);
        let max_lead = f32::from_bits(SEMI_STRAFE_MAX_LEAD_BITS.load(Ordering::Acquire));
        if max_lead.is_finite() && max_lead > 0.0 {
            let lead = (*core::ptr::addr_of_mut!(SEMI_STRAFE_LEAD)).step(sx, max_lead, dt_s);
            SEMI_STRAFE_LEAD_BITS.store(lead.to_bits(), Ordering::Relaxed);
        } else {
            (*core::ptr::addr_of_mut!(SEMI_STRAFE_LEAD)).reset();
            SEMI_STRAFE_LEAD_BITS.store(0, Ordering::Relaxed);
        }
        STICK_SMOOTH_HITS.fetch_add(1, Ordering::Relaxed);
    }

    /// Pre-`CTaskPlayerOnFoot::ProcessMovement` `IsStrafing` hook (`0x00DF_563C`).
    ///
    /// Runs at the TOP of `CTaskPlayerOnFoot::ProcessMovement` (`0x140DF5050`):
    /// - Re-asserts `Comp37 + 0xE6D |= 0x40` (`PRF_ForcePedToStrafe`) after `0x1424A6770` clears it.
    /// - Re-asserts `Blackboard 0x8A9AD0A2 = true` after `0x1452BFBC0` deletes it every frame for
    ///   the player ped, preventing `0x1405EC1B0` / `0x14047D790` from breaking away into regular
    ///   free-roam turning!
    /// - Returns `1` so ALL of `CTaskPlayerOnFoot` (`v317 = 0`, `0x14089E730`, `0x140BF8E50`)
    ///   stays 100% locked in smooth native 3rd-person strafe locomotion.
    unsafe extern "C" fn hook_on_foot_is_strafing(ecs_id: u32) -> u8 {
        if STRAFE_ACTIVE.load(Ordering::Acquire)
            && ecs_id != 0
            && ecs_id == ACTIVE_PLAYER_ECS_ID.load(Ordering::Acquire)
        {
            if core_sites_ok() {
                let get_flags: extern "C" fn(u32) -> usize =
                    core::mem::transmute(game_addr(GET_PED_FLAGS_COMP_RVA));
                let comp37 = get_flags(ecs_id);
                if plausible(comp37) && writable_byte_checked(comp37 + COMP37_FORCE_STRAFE_OFF) {
                    let p = (comp37 + COMP37_FORCE_STRAFE_OFF) as *mut u8;
                    *p |= COMP37_FORCE_STRAFE_BIT;
                }
                let _ = set_bb_is_strafing(ecs_id, true);
            }
            MOVE_HEADING_APPLIED_HITS.fetch_add(1, Ordering::Relaxed);
            return 1;
        }
        let orig = ORIG_IS_STRAFING_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: IsStrafingOrForcedFn = core::mem::transmute(orig);
            f(ecs_id)
        } else {
            0
        }
    }

    /// Resolves the live desired body-facing yaw (Confrontation target override or live gameplay
    /// camera heading in radians).
    unsafe fn current_facing_yaw() -> Option<f32> {
        let cam_yaw: Option<f32> = {
            let get_yaw = GAMEPLAY_CAM_HEADING_FN.load(Ordering::Acquire);
            if get_yaw != 0 {
                let yaw_fn: GetGameplayCamHeadingFn = core::mem::transmute(get_yaw);
                sanitize_yaw(yaw_fn())
            } else {
                None
            }
        };
        let base_yaw = if OVERRIDE_FACING_ACTIVE.load(Ordering::Acquire) {
            sanitize_yaw(f32::from_bits(
                OVERRIDE_FACING_YAW_BITS.load(Ordering::Relaxed),
            ))
            .or(cam_yaw)
        } else {
            cam_yaw
        };
        let base = base_yaw?;
        let max_lead = f32::from_bits(SEMI_STRAFE_MAX_LEAD_BITS.load(Ordering::Acquire));
        if max_lead.is_finite() && max_lead > 0.0 {
            let lead = f32::from_bits(SEMI_STRAFE_LEAD_BITS.load(Ordering::Relaxed));
            if lead.is_finite() && lead != 0.0 {
                return sanitize_yaw(base + lead);
            }
        }
        Some(base)
    }

    /// Replaces `CTaskPlayerOnFoot`'s `quat(WASD)` MotionGraph desired-facing write (`0x00DF_6CE1`
    /// -> `sub_1404DDEA0`) with `quat(facing_yaw)` so the ped's body stays locked to `facing_yaw`
    /// during all 8 WASD directions instead of turning around toward the travel vector.
    unsafe extern "C" fn hook_on_foot_facing_quat(
        handle: usize,
        quat: *const [f32; 4],
    ) -> usize {
        let orig = ORIG_SET_FACING_QUAT_FN.load(Ordering::Acquire);
        if orig == 0 {
            return 0;
        }
        let f: OnFootSetFacingQuatFn = core::mem::transmute(orig);
        if STRAFE_ACTIVE.load(Ordering::Acquire) && FACING_LOCK_ACTIVE.load(Ordering::Acquire) {
            if let Some(fyaw) = current_facing_yaw() {
                let q = yaw_to_z_quat(fyaw);
                return f(handle, &q.0 as *const [f32; 4]);
            }
        }
        f(handle, quat)
    }

    /// Applies decoupled `(Body Facing -> +0x1500, Movement Travel Dir -> +0x1520, Relative
    /// Strafe Angle -> +0x1540)` to `posture` while keeping `posture + 0x173 |= 0x20`.
    ///
    /// When `capture_from_onfoot` is `true` (called at `0x0202_69DC`, immediately after
    /// `CTaskPlayerOnFoot::ProcessMovement` wrote its smoothly-filtered 8-way WASD/stick travel
    /// orientation into `+0x1520`), snapshots `+0x1520` into `CACHED_MOVE_DESC` while moving
    /// (or clears the cache when idle). When `false` (called at `0x0048_6005`, immediately before
    /// `sub_1405EC1B0` & `PedPosture_Update`), reuses `CACHED_MOVE_DESC` so `+0x1500` stays locked
    /// to `facing_yaw` and `+0x1520` stays locked to 8-way WASD travel.
    unsafe fn apply_decoupled_facing_and_move(posture: usize, capture_from_onfoot: bool) {
        if !plausible(posture) {
            return;
        }
        if writable_byte_checked(posture + POSTURE_STRAFE_FACING_OFF) {
            let p = (posture + POSTURE_STRAFE_FACING_OFF) as *mut u8;
            *p |= POSTURE_STRAFE_FACING_BIT;
        }

        if let Some(fyaw) = current_facing_yaw() {
            if facing_sites_ok() && heading_site_ok() {
                let from_yaw: extern "C" fn(*mut DesiredHeadingDesc, f32) =
                    core::mem::transmute(game_addr(DESIRED_HEADING_FROM_YAW_RVA));
                // Live-verified GTA VI 1.0.2.1 semantics (confirmed across Attempt 1 vs Attempt 2
                // live probes on gummy):
                // - `0x04E2_C700` (`PedPosture + 0x1500` `DesiredOrient`) = **BODY FACING**
                //   (skips `+0x1520` whenever `posture + 0x173 & 0x20` is set).
                // - `0x04E2_DD40` (`PedPosture + 0x1520` `OrientC` + `+0x1540` relative strafe
                //   angle) = **MOVEMENT TRAVEL DIR** (directly controls world velocity/displacement)
                //   and recomputes `+0x1540 = M(Move +0x1520) * M(Facing +0x1500)^T`.
                // - `0x00DF_6CE1` (`sub_1404DDEA0`) feeds `quat(fyaw)` into the MotionGraph
                //   desired-facing parameter so body heading stays locked to `fyaw` while moving.
                // - `0x052B_E90B` preserves Blackboard `0x8A9AD0A2 = true` across all 43 callers
                //   of `PedPosture_IsStrafing`.
                let set_body_facing: extern "C" fn(usize, *const DesiredHeadingDesc) =
                    core::mem::transmute(game_addr(POSTURE_SET_DESIRED_BODY_FACING_RVA));
                let set_move_dir: extern "C" fn(usize, *const DesiredHeadingDesc) =
                    core::mem::transmute(game_addr(POSTURE_SET_DESIRED_MOVE_DIR_RVA));

                let move_lr = f32::from_bits(MOVE_LR_BITS.load(Ordering::Relaxed));
                let move_ud = f32::from_bits(MOVE_UD_BITS.load(Ordering::Relaxed));
                let smooth_x = f32::from_bits(SMOOTHED_MOVE_X_BITS.load(Ordering::Relaxed));
                let smooth_y = f32::from_bits(SMOOTHED_MOVE_Y_BITS.load(Ordering::Relaxed));
                let smooth_active = smooth_x.is_finite()
                    && smooth_y.is_finite()
                    && (smooth_x * smooth_x + smooth_y * smooth_y)
                        >= IDLE_MOVE_THRESHOLD * IDLE_MOVE_THRESHOLD;
                let stick_hook_active = STICK_SMOOTH_HITS.load(Ordering::Relaxed) > 0;
                let posture_mbr =
                    rd_u32_checked(posture + POSTURE_INPUT_MBR_OFF).map(f32::from_bits);
                let moving = smooth_active || is_movement_active(move_lr, move_ud, posture_mbr);
                let now_us = sys::now_us();

                // Snapshot `+0x1520` only when CTaskPlayerOnFoot actually received non-zero stick
                // output (`smooth_active`), keeping `CACHED_MOVE_DESC` cleanly frozen on the prior
                // travel direction during a real stop.
                let should_capture = if stick_hook_active {
                    smooth_active
                } else {
                    moving
                };
                if capture_from_onfoot && should_capture {
                    let move_addr = posture + POSTURE_DESIRED_MOVE_OFF;
                    if writable_range_checked(move_addr, POSTURE_DESIRED_MOVE_LEN) {
                        let mut snap = DesiredHeadingDesc::new();
                        core::ptr::copy_nonoverlapping(
                            move_addr as *const u8,
                            (&mut snap as *mut DesiredHeadingDesc) as *mut u8,
                            POSTURE_DESIRED_MOVE_LEN,
                        );
                        *core::ptr::addr_of_mut!(CACHED_MOVE_DESC) = snap;
                        CACHED_MOVE_VALID.store(true, Ordering::Release);
                        LAST_MOVING_US.store(now_us, Ordering::Relaxed);
                    }
                }

                let mut facing_desc = DesiredHeadingDesc::new();
                from_yaw(&mut facing_desc, fyaw);

                // 1. FIRST: Set BODY FACING (`PedPosture + 0x1500`) to `fyaw`.
                set_body_facing(posture, &facing_desc);

                // 2. SECOND: Preserve MOVEMENT TRAVEL DIRECTION (`PedPosture + 0x1520`) while
                //    moving AND across the `STOP_HOLD_US` (`250 ms`) stop-settle grace window so
                //    GTA VI's native Strafe Stop (`0x4000`) plays smoothly without a 90°/180°
                //    snap to `facing_yaw`, and quick `A -> (gap) -> D` taps never glitch through
                //    forward `0°`. Once fully at rest, settle cleanly to `facing_desc`.
                let hold_move = should_hold_cached_move_dir(
                    moving,
                    CACHED_MOVE_VALID.load(Ordering::Acquire),
                    now_us,
                    LAST_MOVING_US.load(Ordering::Relaxed),
                );
                if hold_move {
                    let move_desc = *core::ptr::addr_of!(CACHED_MOVE_DESC);
                    set_move_dir(posture, &move_desc);
                } else {
                    CACHED_MOVE_VALID.store(false, Ordering::Release);
                    set_move_dir(posture, &facing_desc);
                }
                HEADING_CLOBBER_RESTORED_HITS.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Frame-synced post-`CTaskPlayerOnFoot::ProcessMovement` callback (`0x0202_69DC`).
    unsafe extern "C" fn hook_on_foot_frame_sync(director: usize) -> usize {
        let orig = ORIG_GET_FPS_CAM_FN.load(Ordering::Acquire);
        let real_cam = if orig != 0 {
            let f: GetFpsCamFn = core::mem::transmute(orig);
            f(director)
        } else {
            0
        };
        if real_cam != 0 || !STRAFE_ACTIVE.load(Ordering::Acquire) {
            return real_cam;
        }
        FRAME_HOOK_HITS.fetch_add(1, Ordering::Relaxed);

        let ecs_id = ACTIVE_PLAYER_ECS_ID.load(Ordering::Acquire);
        if ecs_id != 0 && core_sites_ok() {
            let get_flags: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_FLAGS_COMP_RVA));
            let comp37 = get_flags(ecs_id);
            if plausible(comp37) && writable_byte_checked(comp37 + COMP37_FORCE_STRAFE_OFF) {
                let p = (comp37 + COMP37_FORCE_STRAFE_OFF) as *mut u8;
                *p |= COMP37_FORCE_STRAFE_BIT;
            }
            let _ = set_bb_is_strafing(ecs_id, true);

            if FACING_LOCK_ACTIVE.load(Ordering::Acquire) {
                let get_posture: extern "C" fn(u32) -> usize =
                    core::mem::transmute(game_addr(GET_PED_POSTURE_COMP_RVA));
                let posture = get_posture(ecs_id);
                apply_decoupled_facing_and_move(posture, true);
            }
        }
        0
    }

    /// Prevents `sub_1452BFBC0` (`0x052B_E90B`, the ONLY writer/remover of `0x8A9AD0A2` in the
    /// entire binary) from deleting Blackboard `0x8A9AD0A2` for the active player ped.
    unsafe extern "C" fn hook_preserve_player_strafe_bb(
        a1: usize,
        ped: usize,
        bag: usize,
        a4: u8,
    ) {
        if STRAFE_ACTIVE.load(Ordering::Acquire) && plausible(ped) {
            let ecs_id = ACTIVE_PLAYER_ECS_ID.load(Ordering::Acquire);
            if ecs_id != 0 && rd_u32_checked(ped + PED_ECS_ID_OFF) == Some(ecs_id) {
                let _ = set_bb_is_strafing(ecs_id, true);
                return;
            }
        }
        let orig = ORIG_CLEAR_STRAFE_BB_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: ClearPlayerStrafeBbFn = core::mem::transmute(orig);
            f(a1, ped, bag, a4);
        }
    }

    /// Pre-`PedPosture_Update` sync hook (`0x0048_6005`, `MoveTree_Update -> call sub_1405EC1B0`).
    ///
    /// Runs immediately before `sub_1405EC1B0` and `PedPosture_Update`: re-asserts `0x8A9AD0A2`
    /// and re-applies `(+0x1500 Facing, +0x1520 Move, +0x1540 RelStrafe)` for the active player
    /// ped so intermediate writers (`sub_1452BE490`, etc.) can never overwrite `+0x1500` before
    /// `PedPosture_Update` / MoVE / physics consume it.
    unsafe extern "C" fn hook_move_tree_pre_posture_sync(posture: usize) -> usize {
        if STRAFE_ACTIVE.load(Ordering::Acquire) && plausible(posture) {
            let ecs_id = ACTIVE_PLAYER_ECS_ID.load(Ordering::Acquire);
            if ecs_id != 0 {
                if let Some(tagged) = rd_usize_checked(posture + POSTURE_PED_TAGGED_OFF) {
                    let ped = tagged & !0xFusize;
                    if plausible(ped) && rd_u32_checked(ped + PED_ECS_ID_OFF) == Some(ecs_id) {
                        let _ = set_bb_is_strafing(ecs_id, true);
                        if FACING_LOCK_ACTIVE.load(Ordering::Acquire) {
                            apply_decoupled_facing_and_move(posture, false);
                        }
                    }
                }
            }
        }
        let orig = ORIG_PRE_POSTURE_SYNC_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: MoveTreePrePostureSyncFn = core::mem::transmute(orig);
            f(posture)
        } else {
            0
        }
    }

    /// Verifies target prologues and installs all 4 frame-sync hooks.
    pub fn install_hooks_once() -> bool {
        match HOOK_STATE.load(Ordering::Acquire) {
            1 => return true,
            2 => return false,
            _ => {}
        }

        let _ = core_sites_ok();
        let _ = bb_sites_ok();
        let _ = facing_sites_ok();
        let _ = heading_site_ok();
        let _ = intel_site_ok();
        let _ = blend_timer_site_ok();
        let _ = desired_mt_site_ok();

        let base = hooks::game_base();
        let size = hooks::game_size();
        if base == 0 || size == 0 {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: game image base unavailable");
            return false;
        }

        if verify_site(GET_FPS_CAM_FN_RVA, &GET_FPS_CAM_FN_SIG).is_none() {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: GetFirstPersonShooterCamera prologue mismatch");
            return false;
        }
        let pre_strafe_ok =
            verify_site(IS_STRAFING_OR_FORCED_FN_RVA, &IS_STRAFING_OR_FORCED_FN_SIG).is_some();
        let preserve_bb_ok = verify_site(
            CLEAR_PLAYER_STRAFE_BB_FN_RVA,
            &CLEAR_PLAYER_STRAFE_BB_FN_SIG,
        )
        .is_some();
        let pre_posture_ok = verify_site(
            MOVE_TREE_PRE_POSTURE_SYNC_FN_RVA,
            &MOVE_TREE_PRE_POSTURE_SYNC_FN_SIG,
        )
        .is_some();
        let facing_quat_ok = verify_site(
            ON_FOOT_SET_FACING_QUAT_FN_RVA,
            &ON_FOOT_SET_FACING_QUAT_FN_SIG,
        )
        .is_some();
        let read_stick_ok = verify_site(READ_MOVE_STICK_FN_RVA, &READ_MOVE_STICK_FN_SIG).is_some();
        if verify_site(GET_GAMEPLAY_CAM_HEADING_RVA, &GET_GAMEPLAY_CAM_HEADING_SIG).is_some() {
            GAMEPLAY_CAM_HEADING_FN.store(
                base + GET_GAMEPLAY_CAM_HEADING_RVA as usize,
                Ordering::Release,
            );
        }
        ORIG_GET_FPS_CAM_FN.store(base + GET_FPS_CAM_FN_RVA as usize, Ordering::Release);
        ORIG_IS_STRAFING_FN.store(
            base + IS_STRAFING_OR_FORCED_FN_RVA as usize,
            Ordering::Release,
        );
        ORIG_CLEAR_STRAFE_BB_FN.store(
            base + CLEAR_PLAYER_STRAFE_BB_FN_RVA as usize,
            Ordering::Release,
        );
        ORIG_PRE_POSTURE_SYNC_FN.store(
            base + MOVE_TREE_PRE_POSTURE_SYNC_FN_RVA as usize,
            Ordering::Release,
        );
        ORIG_SET_FACING_QUAT_FN.store(
            base + ON_FOOT_SET_FACING_QUAT_FN_RVA as usize,
            Ordering::Release,
        );
        ORIG_READ_MOVE_STICK_FN.store(base + READ_MOVE_STICK_FN_RVA as usize, Ordering::Release);

        let replacements: [*const c_void; FRAME_SYNC_SITES.len()] = [
            hook_on_foot_frame_sync as *const c_void,
            hook_on_foot_is_strafing as *const c_void,
            hook_preserve_player_strafe_bb as *const c_void,
            hook_move_tree_pre_posture_sync as *const c_void,
            hook_on_foot_facing_quat as *const c_void,
            hook_on_foot_read_move_stick as *const c_void,
            observe_blend as *const c_void,
        ];
        let site_ready = [
            true,
            pre_strafe_ok,
            preserve_bb_ok,
            pre_posture_ok,
            facing_quat_ok,
            read_stick_ok,
            verify_site(
                0x0309_C890,
                &[
                    0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x40, 0xc5, 0xf8,
                ],
            )
            .is_some(),
        ];
        let mut installed = 0u32;
        for (idx, spec) in FRAME_SYNC_SITES.iter().enumerate() {
            if !site_ready[idx] {
                viper::log!(
                    "directional-movement: {} target prologue mismatch (skipping 0x{:08X})",
                    spec.name,
                    spec.call_rva
                );
                continue;
            }
            let site = [CallSite {
                call_rva: spec.call_rva,
                original_rva: spec.original_rva,
                replacement: replacements[idx],
            }];
            match unsafe { hooks::redirect_with_tail_jumps(base, size, &site, &[]) } {
                Ok(HookStatus::Installed) => {
                    let site_ptr = (base + spec.call_rva as usize) as *const u8;
                    let mut patched = [0u8; 8];
                    unsafe {
                        core::ptr::copy_nonoverlapping(site_ptr, patched.as_mut_ptr(), 5);
                    }
                    patched[7] = 1;
                    PATCHED_SITES[idx].store(u64::from_le_bytes(patched), Ordering::Release);
                    installed += 1;
                }
                Ok(HookStatus::AlreadyPatched) => {
                    viper::log!(
                        "directional-movement: {} (0x{:08X}) already patched by another module",
                        spec.name,
                        spec.call_rva
                    );
                }
                Err(e) => {
                    viper::log!(
                        "directional-movement: failed to install {} (0x{:08X}): {e}",
                        spec.name,
                        spec.call_rva
                    );
                }
            }
        }

        if installed > 0 {
            HOOK_STATE.store(1, Ordering::Release);
            viper::log!(
                "directional-movement: installed {installed}/{} frame-sync hooks (0x0202_69DC + 0x00DF_563C + 0x052B_E90B + 0x0048_6005 + 0x00DF_6CE1 + 0x00DF_51BF + 0x009E_55F3)",
                FRAME_SYNC_SITES.len()
            );
            true
        } else {
            HOOK_STATE.store(2, Ordering::Release);
            false
        }
    }

    /// Cleanly disables strafe overrides and restores hooked call sites back to stock bytes on unload.
    pub fn uninstall_hooks() {
        clear_strafe_state();
        if HOOK_STATE.swap(0, Ordering::AcqRel) != 1 {
            return;
        }
        let base = hooks::game_base();
        let size = hooks::game_size();
        if base == 0 || size == 0 {
            return;
        }
        for (idx, spec) in FRAME_SYNC_SITES.iter().enumerate() {
            let packed = PATCHED_SITES[idx].swap(0, Ordering::AcqRel).to_le_bytes();
            if packed[7] == 1 {
                // SAFETY: restores exact stock 5-byte `E8` instruction if still pointing to our relay.
                let ok = unsafe {
                    hooks::patch_bytes(base, size, spec.call_rva, &spec.orig_bytes, &packed[..5], false)
                }
                .is_ok();
                viper::log!(
                    "directional-movement: restored {} (0x{:08X}) ok={ok}",
                    spec.name,
                    spec.call_rva
                );
            }
        }
    }

    /// Engages or maintains pure 3rd-person strafe state (`0x1E20A59E`, `0x9F09A71D`, `0x8A9AD0A2`,
    /// `Comp37 + 0xE6D`, `PedPosture + 0x173`, and transition-only `PedPosture_SyncStrafeBlackboard`).
    pub fn apply_native_strafe(
        ped: &Ped<'_>,
        style: MovementStyle,
        camera_facing: bool,
        sync_transition: bool,
    ) -> ApplyReport {
        let mut report = ApplyReport::default();
        let ptr = ped.entity().address();
        if !plausible(ptr) {
            clear_strafe_state();
            return report;
        }

        let hook_ok = install_hooks_once();
        let want_facing_lock = camera_facing && style.uses_strafe_facing_lock();
        let max_semi_lead = if want_facing_lock {
            style.semi_strafe_max_lead_rad()
        } else {
            0.0
        };
        let ecs_id = unsafe { engine::entity_id(ptr) };

        report.frame_hook_installed = hook_ok;
        ACTIVE_PLAYER_ECS_ID.store(ecs_id, Ordering::Release);
        FACING_LOCK_ACTIVE.store(want_facing_lock, Ordering::Release);
        SEMI_STRAFE_MAX_LEAD_BITS.store(max_semi_lead.to_bits(), Ordering::Release);
        if max_semi_lead == 0.0 {
            SEMI_STRAFE_LEAD_BITS.store(0, Ordering::Relaxed);
            // SAFETY: single game thread; zero lead cleanly on styles without semi-strafe lead.
            unsafe {
                (*core::ptr::addr_of_mut!(SEMI_STRAFE_LEAD)).reset();
            }
        }
        STRAFE_ACTIVE.store(true, Ordering::Release);
        if sync_transition {
            FRAME_HOOK_HITS.store(0, Ordering::Relaxed);
            MOVE_HEADING_APPLIED_HITS.store(0, Ordering::Relaxed);
            HEADING_CLOBBER_RESTORED_HITS.store(0, Ordering::Relaxed);
            STICK_SMOOTH_HITS.store(0, Ordering::Relaxed);
            LAST_BLEND.store(0, Ordering::Relaxed);
            LAST_STICK_US.store(0, Ordering::Relaxed);
            LAST_MOVING_US.store(0, Ordering::Relaxed);
            SEMI_STRAFE_LEAD_BITS.store(0, Ordering::Relaxed);
            // SAFETY: single game thread; resets smoothers cleanly on Engage/Style transition.
            unsafe {
                (*core::ptr::addr_of_mut!(STICK_SMOOTHER)).reset();
                (*core::ptr::addr_of_mut!(SEMI_STRAFE_LEAD)).reset();
            }
        }

        if core_sites_ok() {
            // SAFETY: all core prologues verified once via `core_sites_ok()`; `ptr` is a live `CPed`.
            unsafe {
                let force_ptr = core::ptr::addr_of_mut!(FORCE_STRAFE_HANDLE);
                report.force_state = assert_mg_bool(force_ptr, MG_PARAM_FORCE_STRAFE, ptr);

                let facing_ptr = core::ptr::addr_of_mut!(STRAFE_FACING_HANDLE);
                if want_facing_lock {
                    report.facing_state = assert_mg_bool(facing_ptr, MG_PARAM_STRAFE_FACING, ptr);
                } else {
                    clear_mg_handle(facing_ptr);
                    report.facing_state = 2;
                }

                report.bb_set = set_bb_is_strafing(ecs_id, true);
                let sync_bb_ok = if sync_transition {
                    // This is a shared countdown, not a per-frame blend knob.
                    // 0x009E5587 takes max(authored, remaining), then applies
                    // a clip cap and scale. Let it expire and leave later
                    // game-owned writes (including 0x009E5762) intact.
                    set_min_loco_blend_timer(ecs_id, MIN_LOCO_BLEND_FLOOR_S);
                    let _ = set_bb_active_strafe(ecs_id, true);
                    set_bb_strafe_sync(ecs_id, true)
                } else {
                    true
                };

                let get_flags: extern "C" fn(u32) -> usize =
                    core::mem::transmute(game_addr(GET_PED_FLAGS_COMP_RVA));
                let comp37 = get_flags(ecs_id);
                if plausible(comp37) && writable_byte_checked(comp37 + COMP37_FORCE_STRAFE_OFF) {
                    let p = (comp37 + COMP37_FORCE_STRAFE_OFF) as *mut u8;
                    *p |= COMP37_FORCE_STRAFE_BIT;
                }

                let get_posture: extern "C" fn(u32) -> usize =
                    core::mem::transmute(game_addr(GET_PED_POSTURE_COMP_RVA));
                let posture = get_posture(ecs_id);
                if plausible(posture) {
                    if want_facing_lock
                        && writable_byte_checked(posture + POSTURE_STRAFE_FACING_OFF)
                    {
                        let p = (posture + POSTURE_STRAFE_FACING_OFF) as *mut u8;
                        *p |= POSTURE_STRAFE_FACING_BIT;
                    }
                    // Prefer soft Blackboard `0x5B892291` update (lets RAGE9's `sub_145126410`
                    // blend MotionDefs naturally without `0x0047_D790`'s 4-timer hard-cut reset);
                    // only fall back to `0x0047_D790` if `bb_sites_ok()` was unavailable.
                    if sync_transition && !sync_bb_ok {
                        let sync_strafe: extern "C" fn(usize) =
                            core::mem::transmute(game_addr(POSTURE_SYNC_STRAFE_RVA));
                        sync_strafe(posture);
                    }
                }
            }
        }

        report.applied = report.force_state == 1 || report.bb_set;
        report
    }

    pub fn set_facing_yaw_override(yaw: Option<f32>) {
        match yaw.and_then(sanitize_yaw) {
            Some(y) => {
                OVERRIDE_FACING_YAW_BITS.store(y.to_bits(), Ordering::Relaxed);
                OVERRIDE_FACING_ACTIVE.store(true, Ordering::Release);
            }
            None => {
                OVERRIDE_FACING_ACTIVE.store(false, Ordering::Release);
            }
        }
    }

    pub fn set_move_input(move_lr: f32, move_ud: f32) {
        let lr = if move_lr.is_finite() { move_lr } else { 0.0 };
        let ud = if move_ud.is_finite() { move_ud } else { 0.0 };
        MOVE_LR_BITS.store(lr.to_bits(), Ordering::Relaxed);
        MOVE_UD_BITS.store(ud.to_bits(), Ordering::Relaxed);
    }

    pub fn clear_strafe_state() {
        STRAFE_ACTIVE.store(false, Ordering::Release);
        FACING_LOCK_ACTIVE.store(false, Ordering::Release);
        SEMI_STRAFE_MAX_LEAD_BITS.store(0, Ordering::Release);
        SEMI_STRAFE_LEAD_BITS.store(0, Ordering::Relaxed);
        OVERRIDE_FACING_ACTIVE.store(false, Ordering::Release);
        MOVE_LR_BITS.store(0, Ordering::Relaxed);
        MOVE_UD_BITS.store(0, Ordering::Relaxed);
        SMOOTHED_MOVE_X_BITS.store(0, Ordering::Relaxed);
        SMOOTHED_MOVE_Y_BITS.store(0, Ordering::Relaxed);
        LAST_STICK_US.store(0, Ordering::Relaxed);
        LAST_MOVING_US.store(0, Ordering::Relaxed);
        CACHED_MOVE_VALID.store(false, Ordering::Release);
        ACTIVE_PLAYER_ECS_ID.store(0, Ordering::Release);
        // SAFETY: runs on game thread while `STRAFE_ACTIVE == false`.
        unsafe {
            (*core::ptr::addr_of_mut!(STICK_SMOOTHER)).reset();
            (*core::ptr::addr_of_mut!(SEMI_STRAFE_LEAD)).reset();
        }
        release_mg_handles_only();
    }

    pub fn frame_hook_hits() -> u64 {
        FRAME_HOOK_HITS.load(Ordering::Relaxed)
    }

    pub fn move_heading_applied_hits() -> u64 {
        MOVE_HEADING_APPLIED_HITS.load(Ordering::Relaxed)
    }

    pub fn heading_clobber_restored_hits() -> u64 {
        HEADING_CLOBBER_RESTORED_HITS.load(Ordering::Relaxed)
    }

    pub fn stick_smooth_hits() -> u64 {
        STICK_SMOOTH_HITS.load(Ordering::Relaxed)
    }

    pub fn release_native_strafe(ped: &Ped<'_>, keep_strafe_sync_bb: bool) -> bool {
        clear_strafe_state();
        let ptr = ped.entity().address();
        if !plausible(ptr) || !core_sites_ok() {
            return true;
        }
        // SAFETY: `core_sites_ok()` verified; `ptr` is a live `CPed`.
        unsafe {
            let ecs_id = engine::entity_id(ptr);
            let _ = set_bb_is_strafing(ecs_id, false);
            let sync_bb_ok = if keep_strafe_sync_bb {
                true
            } else {
                let _ = set_bb_active_strafe(ecs_id, false);
                set_bb_strafe_sync(ecs_id, false)
            };

            let get_flags: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_FLAGS_COMP_RVA));
            let comp37 = get_flags(ecs_id);
            if plausible(comp37) && writable_byte_checked(comp37 + COMP37_FORCE_STRAFE_OFF) {
                let p = (comp37 + COMP37_FORCE_STRAFE_OFF) as *mut u8;
                *p &= !COMP37_FORCE_STRAFE_BIT;
            }

            let get_posture: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_POSTURE_COMP_RVA));
            let posture = get_posture(ecs_id);
            if plausible(posture) {
                if writable_byte_checked(posture + POSTURE_STRAFE_FACING_OFF) {
                    let p = (posture + POSTURE_STRAFE_FACING_OFF) as *mut u8;
                    *p &= !POSTURE_STRAFE_FACING_BIT;
                }
                if !keep_strafe_sync_bb && !sync_bb_ok {
                    let sync_strafe: extern "C" fn(usize) =
                        core::mem::transmute(game_addr(POSTURE_SYNC_STRAFE_RVA));
                    sync_strafe(posture);
                }
            }
        }
        true
    }

    fn scan_primary_task_tree(tree: usize, ped: usize, out: &mut TaskHazards) {
        if !plausible(tree) {
            return;
        }
        let active = rd_u32_checked(tree + tt::ACTIVE_SLOT);
        for slot in 0..tt::SLOT_COUNT {
            let Some(task) = rd_usize_checked(tree + tt::SLOTS + slot * 8) else {
                continue;
            };
            // Match the bounded child walk at 0x04F3EAA0. A suspended on-foot task
            // elsewhere in the tree does not mean the player has control.
            let mut stack = [0usize; 32];
            stack[0] = task;
            let mut count = 1;
            for _ in 0..64 {
                if count == 0 {
                    break;
                }
                count -= 1;
                let task = stack[count];
                if !plausible(task) {
                    continue;
                }
                let Some(word) = rd_u32_checked(task + tt::TASK_WORD) else {
                    continue;
                };
                let ty = word & 0x7ff;
                if ty == TASK_TYPE_RAGDOLL || ty == TASK_TYPE_NM_WRAPPER {
                    out.ragdolled = true;
                }
                if super::on_foot_task(active, slot, ty) && rd_usize_checked(task + TASK_PED_OFF) == Some(ped) {
                    out.player_on_foot = true;
                }
                let children = rd_u32_checked(task + 0x68).unwrap_or(0) as usize;
                if children > 9 || count + children > stack.len() {
                    continue;
                }
                for i in 0..children {
                    if let Some(child) = rd_usize_checked(task + 0x20 + i * 8) {
                        stack[count] = child;
                        count += 1;
                    }
                }
            }
        }
    }

    pub fn sample_task_hazards(ped: &Ped<'_>) -> TaskHazards {
        let mut out = TaskHazards::default();
        let ptr = ped.entity().address();
        if !plausible(ptr) || !intel_site_ok() {
            return out;
        }
        // SAFETY: `PED_INTELLIGENCE` prologue verified once; every read uses `rd_*_checked`.
        unsafe {
            let ecs_id = engine::entity_id(ptr);
            let intel_of: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(gl::PED_INTELLIGENCE.rva));
            let intel = intel_of(ecs_id);
            if !plausible(intel) {
                return out;
            }
            if let Some(primary) = rd_usize_checked(intel + tt::INTEL_TREE) {
                scan_primary_task_tree(primary, ptr, &mut out);
            }
        }
        out
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod win64 {
    use viper::Ped;

    use crate::config::MovementStyle;
    use crate::strafe_engine::{ApplyReport, TaskHazards};

    pub fn uninstall_hooks() {}
    pub fn trace_tick(_: &mut super::ReversalTrace, _: &Ped<'_>) {}

    pub fn apply_native_strafe(
        _ped: &Ped<'_>,
        _style: MovementStyle,
        _camera_facing: bool,
        _sync_transition: bool,
    ) -> ApplyReport {
        ApplyReport::default()
    }

    pub fn set_facing_yaw_override(_yaw: Option<f32>) {}

    pub fn set_move_input(_move_lr: f32, _move_ud: f32) {}

    pub fn clear_strafe_state() {}

    pub fn frame_hook_hits() -> u64 {
        0
    }

    pub fn move_heading_applied_hits() -> u64 {
        0
    }

    pub fn heading_clobber_restored_hits() -> u64 {
        0
    }

    pub fn stick_smooth_hits() -> u64 {
        0
    }

    pub fn release_native_strafe(_ped: &Ped<'_>, _keep_strafe_sync_bb: bool) -> bool {
        false
    }

    pub fn sample_task_hazards(_ped: &Ped<'_>) -> TaskHazards {
        TaskHazards::default()
    }

    pub fn desired_mt_site_ok() -> bool {
        false
    }

    pub struct MotionAsset;
    impl MotionAsset {
        pub fn request(_: &Ped<'_>) -> Option<Self> {
            None
        }
        pub fn ready(&self) -> bool {
            false
        }
    }
    pub fn selected_type(_: &Ped<'_>) -> Option<u32> {
        None
    }

    pub fn get_desired_loco_motion_type(_ped: &Ped<'_>) -> u32 {
        0
    }
}

pub use win64::trace_tick;

const TRACE_FRAMES: u8 = 30;

fn intermediate_blends(first: u64, last: u64) -> impl Iterator<Item = u16> {
    let end = (last >> 48) as u16;
    let count = end.wrapping_sub((first >> 48) as u16).min(8);
    (1..count).rev().map(move |offset| end.wrapping_sub(offset))
}

#[derive(Default)]
pub struct ReversalTrace {
    frame: u64,
    blend: u64,
    before: u64,
    direction: i8,
    gap: u8,
    step: Option<u8>,
}

impl ReversalTrace {
    fn sample(&mut self, frame: u64, x: f32, blend: u64) -> Option<u8> {
        self.frame = frame;
        self.blend = blend;
        if let Some(step) = self.step {
            self.step = step.checked_add(1).filter(|n| *n <= TRACE_FRAMES);
        } else if x.abs() < IDLE_MOVE_THRESHOLD {
            self.gap = self.gap.saturating_add(1);
        } else {
            let dir = if x < 0.0 { -1 } else { 1 };
            if self.direction == -dir && self.gap <= 12 {
                self.step = Some(0);
            } else {
                self.before = blend;
                self.gap = 0;
            }
            self.direction = dir;
        }
        self.step
    }
}

// Constructors 0x011F50F0 and 0x03496290 set type 14. Their vtable at
// 0x06411980 dispatches to 0x00DF2510 -> 0x00DF2960 -> ProcessMovement.
fn on_foot_task(active: Option<u32>, slot: usize, ty: u32) -> bool {
    active == Some(slot as u32) && ty == 14
}

pub fn set_facing_yaw_override(yaw: Option<f32>) {
    win64::set_facing_yaw_override(yaw);
}

pub fn set_move_input(move_lr: f32, move_ud: f32) {
    win64::set_move_input(move_lr, move_ud);
}

pub fn clear_strafe_state() {
    win64::clear_strafe_state();
}

pub fn frame_hook_hits() -> u64 {
    win64::frame_hook_hits()
}

pub fn move_heading_applied_hits() -> u64 {
    win64::move_heading_applied_hits()
}

pub fn heading_clobber_restored_hits() -> u64 {
    win64::heading_clobber_restored_hits()
}

pub fn stick_smooth_hits() -> u64 {
    win64::stick_smooth_hits()
}

pub fn uninstall_hooks() {
    win64::uninstall_hooks();
}

/// Sets the ped's desired facing heading in degrees (`PED::SET_PED_DESIRED_HEADING`,
/// `0xD557018F55A58131`) without overwriting `CTaskPlayerOnFoot`'s WASD movement vector.
pub fn set_ped_desired_heading(g: &Game<'_>, ped: &Ped<'_>, yaw_rad: f32) -> bool {
    let Some(deg) = yaw_rad_to_heading_deg(yaw_rad) else {
        return false;
    };
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h).f32(deg);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, f32 heading_deg) -> ()`.
    unsafe { g.call_by_hash(HASH_SET_PED_DESIRED_HEADING, &a, 0) }.is_some()
}

/// Sets or clears GTA VI's native Action Mode (`PED::SET_PED_USING_ACTION_MODE`, `0x1F04AC9828A5330A`).
pub fn set_action_mode(g: &Game<'_>, ped: &Ped<'_>, on: bool) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h).bool(on).i32(-1);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, bool on, i32 time) -> ()`.
    unsafe { g.call_by_hash(HASH_SET_PED_USING_ACTION_MODE, &a, 0) }.is_some()
}

/// Forces or releases GTA VI's player-level Action Mode (`PLAYER::_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER`,
/// `0x34F56E76DC3AA7C8`, RVA `0x045063F0` -> `sub_144512910` -> `sub_142E91E00`).
///
/// Unlike `PED::SET_PED_USING_ACTION_MODE` (`0x144BDFF80`), this native does **NOT** call
/// `PedPosture_ClearCrouch` — pairing it with `PED::_SET_PED_MODE_TYPE(ped, 1, false)` cleanly
/// engages GTA VI's native `combat@crouching` (`Alert Crouch`) MotionSet!
pub fn set_player_action_mode_forced(g: &Game<'_>, on: bool) -> bool {
    let mut a = Args::new();
    a.bool(on);
    log_once!("directional-movement: first PLAYER::_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER");
    // SAFETY: Verified GTA VI 1.0.2.1 native `(bool on) -> ()` (`sub_1445063F0`).
    unsafe { g.call_by_hash(HASH_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER, &a, 0) }.is_some()
}

/// Fail closed before sampling tasks or touching movement, including unload callbacks.
pub fn ready_player<'g>(g: &'g Game<'_>) -> Option<(viper::Player<'g>, TaskHazards)> {
    log_once!("directional-movement: first DLC::GET_IS_LOADING_SCREEN_ACTIVE");
    // SAFETY: 0x03CCE040 takes no arguments and returns a bool.
    if unsafe { g.call_by_hash(HASH_LOADING_SCREEN, &Args::new(), 1) }?.bool() {
        return None;
    }
    log_once!("directional-movement: first CAMERA::IS_SCREEN_FADED_IN");
    // SAFETY: 0x03CD48C0 takes no arguments and returns a bool.
    if !unsafe { g.call_by_hash(HASH_SCREEN_FADED_IN, &Args::new(), 1) }?.bool() || g.cutscene_active() {
        return None;
    }
    let ped = g.player().ok()?;
    if ped.death_state().ok()? != DeathState::Alive {
        return None;
    }
    let mut args = Args::new();
    args.handle(ped.handle().ok()?);
    log_once!("directional-movement: first PED::IS_PED_READY_TO_RENDER");
    // SAFETY: 0x04BD14F0 takes a two-slot ped handle and returns a bool.
    if !unsafe { g.call_by_hash(HASH_READY_TO_RENDER, &args, 1) }?.bool() {
        return None;
    }
    let mut player = Args::new();
    player.u32(0);
    log_once!("directional-movement: first PLAYER::IS_PLAYER_PLAYING");
    // SAFETY: 0x04503310 reads a byte. 0x004B0330 resolves only index 0 (local).
    if !unsafe { g.call_by_hash(HASH_PLAYER_PLAYING, &player, 1) }?.bool() {
        return None;
    }
    let tasks = win64::sample_task_hazards(&ped);
    tasks.player_on_foot.then_some((ped, tasks))
}

fn desired_args(h: Handle) -> Args {
    let mut args = Args::new();
    args.handle(h).u32(IFM);
    args
}

#[derive(Default)]
pub struct OutdoorIfm {
    asset: Option<(Handle, win64::MotionAsset)>,
    applied: Option<Handle>,
    selected: Option<u32>,
}

impl OutdoorIfm {
    fn can_apply(&self, h: Handle, live: u32, ready: bool) -> bool {
        live == 0 && ready && self.asset.as_ref().is_some_and(|(owner, _)| *owner == h)
    }

    /// Run only for a ready player. Never transfer a pending request or clear to a new ped.
    pub fn sync(&mut self, g: &Game<'_>, ped: &Ped<'_>, wanted: bool) -> u32 {
        let Ok(h) = ped.handle() else {
            return 0;
        };
        if self.asset.as_ref().is_some_and(|(owner, _)| *owner != h) {
            *self = Self::default();
        }
        if !wanted {
            if self.applied == Some(h) && win64::get_desired_loco_motion_type(ped) == IFM {
                let mut args = Args::new();
                args.handle(h);
                log_once!("directional-movement: first PED::_CLEAR_PED_DESIRED_LOCO_MOTION_TYPE");
                // SAFETY: 0x04BC7E00 takes just the ped handle.
                let _ = unsafe { g.call_by_hash(HASH_CLEAR_PED_DESIRED_LOCO_MOTION_TYPE, &args, 0) };
            }
            *self = Self::default();
            return 0;
        }
        if !win64::desired_mt_site_ok() {
            return 0;
        }
        let live = win64::get_desired_loco_motion_type(ped);
        if live != 0 && (live != IFM || self.applied != Some(h)) {
            // Do not take ownership of a game preset, including indoor IFM.
            *self = Self::default();
            return live;
        }
        if live == IFM {
            let selected = win64::selected_type(ped);
            if self.selected != selected {
                self.selected = selected;
                viper::log!(
                    "directional-movement: IFM desired={IFM:#x} selected={:#x} active={}",
                    selected.unwrap_or(0),
                    selected == Some(IFM)
                );
            }
            return live;
        }
        self.applied = None;
        if self.asset.is_none() {
            log_once!("directional-movement: resolving IFM via primary motion set");
            let Some(asset) = win64::MotionAsset::request(ped) else {
                log_once!("directional-movement: IFM unavailable, no verified primary asset");
                return 0;
            };
            self.asset = Some((h, asset));
            viper::log!("directional-movement: IFM requested, waiting for residency");
            return 0;
        }
        if !self.can_apply(h, live, self.asset.as_ref().is_some_and(|(_, a)| a.ready())) {
            return 0;
        }
        log_once!("directional-movement: IFM loaded, first PED::_SET_PED_DESIRED_LOCO_MOTION_TYPE");
        // SAFETY: 0x04BD8A40 reads (Handle ped, u32 hash).
        if unsafe { g.call_by_hash(HASH_SET_PED_DESIRED_LOCO_MOTION_TYPE, &desired_args(h), 0) }.is_some()
            && win64::get_desired_loco_motion_type(ped) == IFM
        {
            self.applied = Some(h);
            self.selected = win64::selected_type(ped);
            viper::log!(
                "directional-movement: IFM desired={IFM:#x} selected={:#x} active={}",
                self.selected.unwrap_or(0),
                self.selected == Some(IFM)
            );
            return IFM;
        }
        log_once!("directional-movement: game declined IFM request");
        0
    }
}

/// Caps a ped's maximum movement blend ratio.
pub fn set_max_move_blend_ratio(g: &Game<'_>, ped: &Ped<'_>, ratio: f32) -> bool {
    if !ratio.is_finite() {
        return false;
    }
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h).f32(ratio);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, f32 ratio) -> ()`.
    unsafe { g.call_by_hash(HASH_SET_PED_MAX_MOVE_BLEND_RATIO, &a, 0) }.is_some()
}

/// Clears any move-blend cap (`PED::_CLEAR_PED_MAX_MOVE_BLEND_RATIO`, `0x213B0A1D34B279B2`).
pub fn clear_max_move_blend_ratio(g: &Game<'_>, ped: &Ped<'_>) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped) -> ()`.
    unsafe { g.call_by_hash(HASH_CLEAR_PED_MAX_MOVE_BLEND_RATIO, &a, 0) }.is_some()
}

/// Requests upper-body/head IK look-at onto `target_handle` (`TASK::TASK_LOOK_AT_ENTITY`,
/// `0x794E332BFAC1C285`) without interrupting on-foot strafe locomotion.
pub fn task_look_at_entity(
    g: &Game<'_>,
    ped: &Ped<'_>,
    target_handle: Handle,
    duration_ms: i32,
) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    if target_handle.is_none() {
        return false;
    }
    let mut a = Args::new();
    a.handle(h)
        .handle(target_handle)
        .i32(duration_ms)
        .i32(0)
        .i32(2);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, Handle target, i32 duration, i32 flags, i32 priority) -> ()`.
    unsafe { g.call_by_hash(HASH_TASK_LOOK_AT_ENTITY, &a, 0) }.is_some()
}

/// Clears any active head/eye look-at IK task (`TASK::TASK_CLEAR_LOOK_AT`, `0x4E646976F07FB0E2`).
pub fn clear_look_at(g: &Game<'_>, ped: &Ped<'_>) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped) -> ()`.
    unsafe { g.call_by_hash(HASH_TASK_CLEAR_LOOK_AT, &a, 0) }.is_some()
}

/// Sets or clears GTA VI's native Motion Focus entity (`PED::_SET_PED_MOTION_FOCUS_ENTITY`,
/// `0xB666544A553F11C4`, RVA `0x04BDA1C0`). Writing `Some(target)` populates `PedPosture + 0x1F90`,
/// which drives `sub_140675E00` (`PropBag 0x5D49EE49 = true` + `0x93D73270`) and `sub_140DF42C0`
/// (`sub_1443B8280`) — the exact native focus channel used by L2 Interact Lock-On (`IFM`).
/// Passing `None` passes `Handle::NONE` (`[0, 0]`) so `sub_145118560` cleanly clears focus.
pub fn set_ped_motion_focus_entity(
    g: &Game<'_>,
    ped: &Ped<'_>,
    target: Option<Handle>,
) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let target_handle = target.unwrap_or(Handle::NONE);
    let mut a = Args::new();
    a.handle(h).handle(target_handle);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, Handle entity) -> ()` (`sub_144BDA1C0`).
    unsafe { g.call_by_hash(HASH_SET_PED_MOTION_FOCUS_ENTITY, &a, 0) }.is_some()
}

/// Scans alive nearby NPCs in front of the gameplay camera and returns the best confrontation
/// lock-on target `(slot, handle, facing_yaw_rad)`.
pub fn find_confrontation_target(
    g: &Game<'_>,
    me: &Ped<'_>,
    current_slot: Option<u32>,
) -> Option<(u32, Handle, f32)> {
    let player_pos = me.position().ok()?;
    let cam_yaw = g.gameplay_camera().rotation.yaw;
    let my_slot = me.entity().slot();
    let nearby = g.peds_near(player_pos, CONFRONTATION_LOCK_RANGE_M);
    if nearby.is_empty() {
        return None;
    }
    let mut candidates = alloc::vec::Vec::with_capacity(nearby.len());
    let mut handles = alloc::vec::Vec::with_capacity(nearby.len());
    for ped in nearby {
        let slot = ped.entity().slot();
        if slot == my_slot {
            continue;
        }
        if !ped.death_state().is_ok_and(|d| d == DeathState::Alive) {
            continue;
        }
        let Ok(pos) = ped.position() else {
            continue;
        };
        let Ok(handle) = ped.handle() else {
            continue;
        };
        if handle.is_none() {
            continue;
        }
        candidates.push(TargetCandidate { slot, pos });
        handles.push((slot, handle));
    }
    let (best_slot, yaw) =
        select_confrontation_target(player_pos, cam_yaw, &candidates, current_slot)?;
    let (_, best_handle) = handles.into_iter().find(|&(s, _)| s == best_slot)?;
    Some((best_slot, best_handle, yaw))
}

/// Sets GTA VI's native Posture Mode (`PED::_SET_PED_MODE_TYPE`, `0xD1E1C64DF6DEA04F`: 0 stand, 1 crouch).
pub fn set_posture_mode(g: &Game<'_>, ped: &Ped<'_>, mode: i32, immediate: bool) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h).i32(mode).bool(immediate);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, i32 mode, bool immediate) -> ()`.
    unsafe { g.call_by_hash(HASH_SET_PED_POSTURE_MODE, &a, 0) }.is_some()
}

/// Queries GTA VI's native `PED::_IS_PED_AIMING` (`0x4A3021953243129D`).
pub fn is_ped_aiming(g: &Game<'_>, ped: &Ped<'_>) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped) -> bool`.
    unsafe { g.call_by_hash(HASH_IS_PED_AIMING, &a, 1) }
        .map(|r| r.bool())
        .unwrap_or(false)
}

/// Queries GTA VI's native `TASK::IS_PED_STRAFING` (`0xD21B81F61BA480DD`).
pub fn is_ped_strafing(g: &Game<'_>, ped: &Ped<'_>) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped) -> bool`.
    unsafe { g.call_by_hash(HASH_IS_PED_STRAFING, &a, 1) }
        .map(|r| r.bool())
        .unwrap_or(false)
}

/// Engages pure 3rd-person decoupled 8-way directional strafing for `style`.
pub fn engage_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_facing: bool,
    desired_facing_yaw: Option<f32>,
    opts: StyleOptions,
) -> ApplyReport {
    let mut report = win64::apply_native_strafe(ped, style, camera_facing, true);
    if !report.frame_hook_installed && camera_facing && style.uses_strafe_facing_lock() {
        if let Some(yaw) = desired_facing_yaw {
            report.heading_applied = set_ped_desired_heading(g, ped, yaw);
        }
    }
    if style.uses_walk_speed_cap() {
        let _ = set_max_move_blend_ratio(g, ped, opts.confrontation_walk_mbr());
    }
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    if style.uses_forced_action_mode() {
        let _ = set_player_action_mode_forced(g, true);
    }
    if style.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_CROUCHING, false);
    }
    report
}

/// Maintains pure 3rd-person decoupled 8-way directional strafing without re-triggering
/// `PedPosture_SyncStrafeBlackboard` every tick.
pub fn maintain_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_facing: bool,
    desired_facing_yaw: Option<f32>,
    opts: StyleOptions,
) -> ApplyReport {
    let mut report = win64::apply_native_strafe(ped, style, camera_facing, false);
    if !report.frame_hook_installed && camera_facing && style.uses_strafe_facing_lock() {
        if let Some(yaw) = desired_facing_yaw {
            report.heading_applied = set_ped_desired_heading(g, ped, yaw);
        }
    }
    if style.uses_walk_speed_cap() {
        let _ = set_max_move_blend_ratio(g, ped, opts.confrontation_walk_mbr());
    }
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    if style.uses_forced_action_mode() {
        let _ = set_player_action_mode_forced(g, true);
    }
    report
}

/// Cleanly switches between two live `MovementStyle` values.
pub fn switch_style(
    g: &Game<'_>,
    ped: &Ped<'_>,
    from: MovementStyle,
    to: MovementStyle,
    camera_facing: bool,
    desired_facing_yaw: Option<f32>,
    opts: StyleOptions,
) -> ApplyReport {
    if from.uses_walk_speed_cap() && !to.uses_walk_speed_cap() {
        let _ = clear_max_move_blend_ratio(g, ped);
    }
    if from.uses_target_lock_on() && !to.uses_target_lock_on() {
        let _ = clear_look_at(g, ped);
        let _ = set_ped_motion_focus_entity(g, ped, None);
    }
    if from.uses_action_mode() && !to.uses_action_mode() {
        let _ = set_action_mode(g, ped, false);
    }
    if from.uses_forced_action_mode() && !to.uses_forced_action_mode() {
        let _ = set_player_action_mode_forced(g, false);
    }
    if from.uses_stealth_crouch() && !to.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_STANDING, false);
    }
    engage_strafe(g, ped, to, camera_facing, desired_facing_yaw, opts)
}

/// Cleanly releases all directional strafe overrides and style modifiers.
pub fn disengage_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    previous_style: MovementStyle,
    keep_strafe_sync_bb: bool,
) -> bool {
    if previous_style.uses_walk_speed_cap() {
        let _ = clear_max_move_blend_ratio(g, ped);
    }
    if previous_style.uses_target_lock_on() {
        let _ = clear_look_at(g, ped);
        let _ = set_ped_motion_focus_entity(g, ped, None);
    }
    if previous_style.uses_action_mode() {
        let _ = set_action_mode(g, ped, false);
    }
    if previous_style.uses_forced_action_mode() {
        let _ = set_player_action_mode_forced(g, false);
    }
    if previous_style.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_STANDING, false);
    }
    win64::release_native_strafe(ped, keep_strafe_sync_bb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_active_on_foot_task_grants_control() {
        assert!(!on_foot_task(None, 0, 14));
        assert!(!on_foot_task(Some(u32::MAX), 0, 14));
        assert!(!on_foot_task(Some(1), 0, 14));
        assert!(!on_foot_task(Some(1), 1, 18));
        assert!(on_foot_task(Some(1), 1, 14));
    }

    #[test]
    fn ifm_abi_uses_both_handle_slots_and_zero_extended_hash() {
        let h = Handle([0x1234567812345678, 0x9876543298765432]);
        assert_eq!(desired_args(h).slots(), &[h.0[0], h.0[1], 0xb99b1878]);
    }

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn ifm_requires_our_loaded_handle_and_an_unclaimed_preset() {
        let h = Handle([1, 2]);
        let mut state = OutdoorIfm::default();
        assert!(!state.can_apply(h, 0, true));
        state.asset = Some((h, win64::MotionAsset));
        assert!(!state.can_apply(h, 0, false));
        assert!(!state.can_apply(Handle([1, 3]), 0, true));
        assert!(!state.can_apply(h, IFM, true));
        assert!(!state.can_apply(h, 123, true));
        assert!(state.can_apply(h, 0, true));
    }

    #[test]
    fn blend_history_includes_intervening_stop_across_sequence_wrap() {
        let mut seq = intermediate_blends(65534 << 48, 1 << 48);
        assert_eq!(seq.next(), Some(65535));
        assert_eq!(seq.next(), Some(0));
        assert_eq!(seq.next(), None);
        assert_eq!(intermediate_blends(0, 99 << 48).count(), 7);
    }

    #[test]
    fn trace_preserves_pre_stop_task_and_limits_output() {
        let mut trace = ReversalTrace::default();
        assert_eq!(trace.sample(1, -1.0, 275 << 32), None);
        assert_eq!(trace.sample(2, 0.0, 280 << 32), None);
        assert_eq!(trace.sample(3, 1.0, 281 << 32), Some(0));
        assert_eq!((trace.before >> 32, trace.gap), (275, 1));
        for i in 1..=TRACE_FRAMES {
            assert_eq!(trace.sample(i as u64 + 3, 1.0, 0), Some(i));
        }
        assert_eq!(trace.sample(99, 1.0, 0), None);
    }

    #[test]
    fn frame_sync_call_site_encodes_exact_rel32_target() {
        for spec in FRAME_SYNC_SITES {
            assert_eq!(spec.orig_bytes[0], 0xE8, "{} must be CALL rel32", spec.name);
            let rel = i32::from_le_bytes([
                spec.orig_bytes[1],
                spec.orig_bytes[2],
                spec.orig_bytes[3],
                spec.orig_bytes[4],
            ]);
            let target = (spec.call_rva as i64) + 5 + (rel as i64);
            assert_eq!(
                target as u32, spec.original_rva,
                "{} target mismatch",
                spec.name
            );
        }
    }

    #[test]
    fn motion_graph_handle_abi_layout_matches_gtavi_1021() {
        assert_eq!(core::mem::size_of::<MotionGraphBoolHandle>(), 0x18);
        assert_eq!(core::mem::align_of::<MotionGraphBoolHandle>(), 8);
        assert_eq!(core::mem::offset_of!(MotionGraphBoolHandle, ped), 0x00);
        assert_eq!(core::mem::offset_of!(MotionGraphBoolHandle, entry), 0x08);
        assert_eq!(core::mem::offset_of!(MotionGraphBoolHandle, param_hash), 0x10);
        assert_eq!(core::mem::offset_of!(MotionGraphBoolHandle, state), 0x14);

        let h = MotionGraphBoolHandle::uninitialized();
        assert_eq!(h.state, 2);
        assert!(!h.is_bound_to(0x1000, 0x1E20_A59E));

        let bound = MotionGraphBoolHandle {
            ped: 0x1000,
            entry: 0x2000,
            param_hash: 0x1E20_A59E,
            state: 1,
        };
        assert!(bound.is_bound_to(0x1000, 0x1E20_A59E));
        assert!(!bound.is_bound_to(0x3000, 0x1E20_A59E));
    }

    #[test]
    fn combine_move_inputs_prefers_active_keyboard_pad_or_controls() {
        assert_eq!(combine_move_inputs((0.0, 0.0), (0.0, 0.0), (0.0, 0.0)), (0.0, 0.0));
        // Keyboard W/A/S/D works even when INPUT_MOVE_LR/UD returns (0, 0)
        assert_eq!(combine_move_inputs((-1.0, 1.0), (0.0, 0.0), (0.0, 0.0)), (-1.0, 1.0));
        // Analog pad works when keyboard is idle
        assert_eq!(combine_move_inputs((0.0, 0.0), (0.5, -0.75), (0.0, 0.0)), (0.5, -0.75));
        // Non-finite inputs are ignored safely
        assert_eq!(combine_move_inputs((f32::NAN, 0.0), (0.0, 0.0), (0.0, 1.0)), (0.0, 1.0));
    }

    #[test]
    fn compute_camera_relative_move_yaw_covers_all_8_directions_and_deadzone() {
        use core::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        let cam = 0.0; // looking North (+Y)

        // Centered stick / no WASD -> None (no self-walking!)
        assert!(compute_camera_relative_move_yaw(cam, 0.0, 0.0).is_none());
        assert!(compute_camera_relative_move_yaw(cam, 0.05, -0.05).is_none());

        // W (forward) -> 0
        assert!(compute_camera_relative_move_yaw(cam, 0.0, -1.0).unwrap().abs() < 1e-5);
        // S (backpedal) -> pi
        assert!((compute_camera_relative_move_yaw(cam, 0.0, 1.0).unwrap().abs() - PI).abs() < 1e-5);
        // A (left sidestep) -> +pi/2
        assert!((compute_camera_relative_move_yaw(cam, -1.0, 0.0).unwrap() - FRAC_PI_2).abs() < 1e-5);
        // D (right sidestep) -> -pi/2
        assert!((compute_camera_relative_move_yaw(cam, 1.0, 0.0).unwrap() + FRAC_PI_2).abs() < 1e-5);
        // W+A (forward-left) -> +pi/4
        assert!((compute_camera_relative_move_yaw(cam, -1.0, -1.0).unwrap() - FRAC_PI_4).abs() < 1e-5);
        // W+D (forward-right) -> -pi/4
        assert!((compute_camera_relative_move_yaw(cam, 1.0, -1.0).unwrap() + FRAC_PI_4).abs() < 1e-5);
    }

    #[test]
    fn yaw_rad_to_heading_deg_normalizes_to_0_360() {
        use core::f32::consts::{FRAC_PI_2, PI};
        assert!(yaw_rad_to_heading_deg(f32::NAN).is_none());
        assert!(yaw_rad_to_heading_deg(f32::INFINITY).is_none());
        assert!((yaw_rad_to_heading_deg(0.0).unwrap() - 0.0).abs() < 1e-4);
        assert!((yaw_rad_to_heading_deg(FRAC_PI_2).unwrap() - 90.0).abs() < 1e-3);
        assert!((yaw_rad_to_heading_deg(PI).unwrap() - 180.0).abs() < 1e-3);
        assert!((yaw_rad_to_heading_deg(-FRAC_PI_2).unwrap() - 270.0).abs() < 1e-3);
    }

    #[test]
    fn swim_water_detection_respects_depth_threshold() {
        assert!(!is_in_swim_water(10.0, None));
        assert!(!is_in_swim_water(10.0, Some(10.2)));
        assert!(!is_in_swim_water(10.0, Some(10.59)));
        assert!(is_in_swim_water(10.0, Some(10.60)));
        assert!(is_in_swim_water(10.0, Some(12.5)));
        assert!(!is_in_swim_water(f32::NAN, Some(10.0)));
        assert!(!is_in_swim_water(10.0, Some(f32::INFINITY)));
    }

    #[test]
    fn compute_facing_yaw_matches_rage_heading_convention() {
        use core::f32::consts::{FRAC_PI_2, PI};
        let origin = Vec3::new(0.0, 0.0, 0.0);

        let north = compute_facing_yaw(origin, Vec3::new(0.0, 5.0, 0.0)).unwrap();
        assert!(north.abs() < 1e-5, "north={north}");

        let west = compute_facing_yaw(origin, Vec3::new(-5.0, 0.0, 0.0)).unwrap();
        assert!((west - FRAC_PI_2).abs() < 1e-5, "west={west}");

        let east = compute_facing_yaw(origin, Vec3::new(5.0, 0.0, 0.0)).unwrap();
        assert!((east + FRAC_PI_2).abs() < 1e-5, "east={east}");

        let south = compute_facing_yaw(origin, Vec3::new(0.0, -5.0, 0.0)).unwrap();
        assert!((south.abs() - PI).abs() < 1e-5, "south={south}");

        assert!(compute_facing_yaw(origin, Vec3::new(0.05, 0.05, 0.0)).is_none());
        assert!(compute_facing_yaw(origin, Vec3::new(f32::NAN, 1.0, 0.0)).is_none());
    }

    #[test]
    fn confrontation_target_selection_filters_cone_range_and_applies_hysteresis() {
        let player = Vec3::new(0.0, 0.0, 10.0);
        let cam_yaw = 0.0;

        let candidates = [
            TargetCandidate { slot: 10, pos: Vec3::new(0.0, -4.0, 10.0) },
            TargetCandidate { slot: 11, pos: Vec3::new(0.0, 15.0, 10.0) },
            TargetCandidate { slot: 12, pos: Vec3::new(0.0, 4.0, 15.0) },
            TargetCandidate { slot: 13, pos: Vec3::new(0.5, 4.0, 10.0) },
        ];
        let (slot, yaw) = select_confrontation_target(player, cam_yaw, &candidates, None).unwrap();
        assert_eq!(slot, 13);
        assert!(yaw.is_finite());

        let pair = [
            TargetCandidate { slot: 20, pos: Vec3::new(-0.3, 4.0, 10.0) },
            TargetCandidate { slot: 21, pos: Vec3::new(0.2, 3.8, 10.0) },
        ];
        let (locked, _) = select_confrontation_target(player, cam_yaw, &pair, Some(20)).unwrap();
        assert_eq!(locked, 20);

        assert!(select_confrontation_target(player, cam_yaw, &[], None).is_none());
    }

    #[test]
    fn movement_active_detects_input_and_posture_mbr_and_resets_when_idle() {
        // Fully idle -> false (allows resetting stale +0x1520 to facing_yaw)
        assert!(!is_movement_active(0.0, 0.0, None));
        assert!(!is_movement_active(0.0, 0.0, Some(0.0)));
        assert!(!is_movement_active(0.02, -0.02, Some(0.02)));
        assert!(!is_movement_active(f32::NAN, 0.0, Some(f32::NAN)));

        // Active keyboard/stick input -> true immediately even before input_mbr ramps up
        assert!(is_movement_active(0.0, -1.0, Some(0.0)));
        assert!(is_movement_active(-1.0, 0.0, None));
        assert!(is_movement_active(0.1, 0.0, Some(0.0)));

        // Custom/AZERTY keybind or deceleration where input_mbr > threshold -> true
        assert!(is_movement_active(0.0, 0.0, Some(0.5)));
        assert!(is_movement_active(0.0, 0.0, Some(1.0)));
    }

    #[test]
    fn yaw_to_z_quat_matches_gtavi_1021_convention() {
        use core::f32::consts::FRAC_PI_2;
        assert_eq!(core::mem::align_of::<AlignedQuat>(), 16);
        let q0 = yaw_to_z_quat(0.0).0;
        assert_eq!((q0[0], q0[1]), (0.0, 0.0));
        assert!(q0[2].abs() < 1e-5 && (q0[3] - 1.0).abs() < 1e-5);

        // +90 deg CCW -> sin(45) ≈ +0.7071, cos(45) ≈ +0.7071
        let q90 = yaw_to_z_quat(FRAC_PI_2).0;
        assert!((q90[2] - 0.70710677).abs() < 1e-5);
        assert!((q90[3] - 0.70710677).abs() < 1e-5);

        // -90 deg -> sin(-45) ≈ -0.7071, cos(-45) ≈ +0.7071
        let qm90 = yaw_to_z_quat(-FRAC_PI_2).0;
        assert!((qm90[2] + 0.70710677).abs() < 1e-5);
        assert!((qm90[3] - 0.70710677).abs() < 1e-5);
    }

    #[test]
    fn fast_exp_neg_matches_std_exp_across_range() {
        for &x in &[0.0f32, 0.01, 0.05, 0.15, 0.3, 0.5, 1.0, 2.0, 4.0, 8.0] {
            let approx = fast_exp_neg(x);
            let exact = (-x).exp();
            assert!(
                (approx - exact).abs() < 5e-5,
                "x={x}: approx={approx} exact={exact}"
            );
        }
        assert_eq!(fast_exp_neg(-1.0), 1.0);
        assert_eq!(fast_exp_neg(20.0), 0.0);
        assert_eq!(fast_exp_neg(f32::NAN), 1.0);
    }

    #[test]
    fn style_options_selects_confrontation_walk_speed_cap() {
        let default_opts = StyleOptions::default();
        assert!(default_opts.confrontation_slow_walk);
        assert!((default_opts.confrontation_walk_mbr() - 0.65).abs() < 1e-6);

        let normal_opts = StyleOptions {
            confrontation_slow_walk: false,
        };
        assert!((normal_opts.confrontation_walk_mbr() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn stick_smoother_stops_crisply_on_release_with_zero_coast() {
        let mut sm = StickSmoother::new();
        let dt = 1.0 / 60.0;

        for _ in 0..20 {
            sm.step(1.0, 0.0, dt);
        }
        assert!(sm.x > 0.95 && sm.y.abs() < 1e-5, "after D: {sm:?}");

        // Releasing all keys must snap immediately to (0.0, 0.0) with zero coast.
        assert_eq!(sm.step(0.0, 0.0, dt), (0.0, 0.0));
        assert_eq!((sm.x, sm.y), (0.0, 0.0));

        // Pressing A right after release launches directly along A with zero forward drift!
        let (sx, sy) = sm.step(-1.0, 0.0, dt);
        assert!(sx < -0.20 && sy.abs() < 1e-6, "fresh A launch: ({sx}, {sy})");
    }

    #[test]
    fn stick_smoother_reverses_a_to_d_and_w_to_s_with_zero_forward_or_lateral_lunge() {
        let mut sm = StickSmoother::new();
        let dt = 1.0 / 60.0;

        // Ramp into left (`A`: -1, 0) -> instant flip to right (`D`: +1, 0)
        for _ in 0..30 {
            sm.step(-1.0, 0.0, dt);
        }
        for hz in [30.0, 60.0, 120.0, 240.0] {
            for sign in [1.0, -1.0, 1.0, -1.0] {
                assert_eq!(sm.step(sign, 0.0, 1.0 / hz), (sign, 0.0));
            }
        }
        sm.reset();
        sm.step(0.0, 1.0, dt);
        assert_eq!(sm.step(0.0, -1.0, dt), (0.0, -1.0));
    }

    #[test]
    fn overlapping_keys_resolve_only_after_confirmed_axis() {
        let mut sm = StickSmoother::new();
        let neutral = [0.0; 2];
        assert_eq!(sm.keyboard_x(neutral, true, true), 0.0);
        assert_eq!(sm.keyboard_x([-1.0, 0.0], true, false), -1.0);
        for _ in 0..3 {
            assert_eq!(sm.keyboard_x(neutral, true, true), 1.0);
        }
        assert_eq!(sm.keyboard_x([1.0, 0.0], false, true), 1.0);
        assert_eq!(sm.keyboard_x(neutral, true, true), -1.0);
        assert_eq!(sm.keyboard_x(neutral, false, false), 0.0);
        assert_eq!(sm.keyboard_x(neutral, true, true), 0.0);
        assert_eq!(sm.keyboard_x([0.3, 0.4], true, true), 0.3);
    }

    #[test]
    fn semi_strafe_lead_twists_toward_lateral_travel_and_sweeps_smoothly_on_reversal() {
        let mut lead = SemiStrafeLeadFilter::new();
        let dt = 1.0 / 60.0;

        // Confrontation: strafe left (A: lateral_x = -1.0) -> positive CCW lead (+~0.48 rad)
        let conf_max = MovementStyle::Confrontation.semi_strafe_max_lead_rad();
        for _ in 0..60 {
            lead.step(-1.0, conf_max, dt);
        }
        assert!(
            (lead.yaw_rad - conf_max).abs() < 0.02,
            "left lead={}",
            lead.yaw_rad
        );

        // Reverse to strafe right (D: lateral_x = +1.0) -> sweeps smoothly across 0 to -0.48 rad
        let mut prev = lead.yaw_rad;
        let mut crossed_zero = false;
        for _ in 0..60 {
            let cur = lead.step(1.0, conf_max, dt);
            assert!(cur <= prev + 1e-6, "lead must decrease monotonically: {prev} -> {cur}");
            if prev > 0.0 && cur <= 0.0 {
                crossed_zero = true;
            }
            prev = cur;
        }
        assert!(crossed_zero, "A -> D must sweep cleanly across 0 rad");
        assert!(
            (lead.yaw_rad + conf_max).abs() < 0.02,
            "right lead={}",
            lead.yaw_rad
        );

        // Relaxed/Tactical/Stealth/AlertCrouch keep pure camera-locked 0.0 lead (Confrontation only)
        assert_eq!(MovementStyle::Relaxed.semi_strafe_max_lead_rad(), 0.0);
        assert_eq!(MovementStyle::Tactical.semi_strafe_max_lead_rad(), 0.0);
        assert_eq!(MovementStyle::Stealth.semi_strafe_max_lead_rad(), 0.0);
        assert_eq!(MovementStyle::AlertCrouch.semi_strafe_max_lead_rad(), 0.0);

        // Straight W/S or idle (lateral_x = 0.0) -> decays smoothly to exact 0.0 rad
        for _ in 0..90 {
            lead.step(0.0, conf_max, dt);
        }
        assert_eq!(lead.yaw_rad, 0.0);

        // NaN safety
        assert!(lead.step(f32::NAN, f32::NAN, f32::NAN).is_finite());
    }

    #[test]
    fn stick_smoother_glides_90_deg_turn_and_analog_roll_smoothly() {
        let mut sm = StickSmoother::new();
        let dt = 1.0 / 60.0;

        // Ramp into forward (`W`: 0.0, +1.0)
        for _ in 0..30 {
            sm.step(0.0, 1.0, dt);
        }
        assert!(sm.y > 0.95 && sm.x.abs() < 1e-5);

        // Switch to right (`D`: +1.0, 0.0) -> 90° turn glides through diagonal (+x, +y)
        let mut saw_diagonal = false;
        for _ in 0..30 {
            let (sx, sy) = sm.step(1.0, 0.0, dt);
            let mag = (sx * sx + sy * sy).sqrt();
            assert!(mag > 0.6 && mag <= 1.001, "90° turn must stay smooth: mag={mag}");
            if sx > 0.25 && sy > 0.25 {
                saw_diagonal = true;
            }
        }
        assert!(saw_diagonal, "W -> D must glide through W+D diagonal");
        assert!(sm.x > 0.95 && sm.y.abs() < 0.05);

        // Smooth controller thumbstick arc tracks smoothly with zero center pause.
        for step in 1..=20 {
            let ang = (step as f32 / 20.0) * core::f32::consts::PI;
            let (sx, sy) = sm.step(ang.cos(), ang.sin(), dt);
            let mag = (sx * sx + sy * sy).sqrt();
            assert!(mag > 0.7, "smooth analog arc must track smoothly: step={step} mag={mag}");
        }
    }

    #[test]
    fn stick_smoother_is_frame_rate_independent_and_normalizes_diagonals() {
        let mut sm60 = StickSmoother::new();
        let mut sm120 = StickSmoother::new();
        for _ in 0..12 {
            sm60.step(1.0, 1.0, 1.0 / 60.0);
        }
        for _ in 0..24 {
            sm120.step(1.0, 1.0, 1.0 / 120.0);
        }
        assert!((sm60.x - sm120.x).abs() < 0.02, "60fps={sm60:?} 120fps={sm120:?}");
        assert!((sm60.y - sm120.y).abs() < 0.02, "60fps={sm60:?} 120fps={sm120:?}");
        // Diagonal (1.0, 1.0) normalized to unit circle (0.707, 0.707)
        for _ in 0..60 {
            sm60.step(1.0, 1.0, 1.0 / 60.0);
        }
        let mag = (sm60.x * sm60.x + sm60.y * sm60.y).sqrt();
        assert!((mag - 1.0).abs() < 0.01, "diagonal mag={mag}");
    }

    #[test]
    fn stop_hold_grace_window_prevents_key_up_snap_then_settles_at_rest() {
        assert!(!should_hold_cached_move_dir(false, false, 1_000_000, 900_000));
        assert!(should_hold_cached_move_dir(true, true, 1_000_000, 1_000_000));
        // 50 ms after key-up (mid-stop): hold last travel dir!
        assert!(should_hold_cached_move_dir(false, true, 1_050_000, 1_000_000));
        // 249 ms after key-up: still holding!
        assert!(should_hold_cached_move_dir(false, true, 1_249_000, 1_000_000));
        // 250 ms after key-up (fully idle): settle cleanly to facing_yaw!
        assert!(!should_hold_cached_move_dir(false, true, 1_250_000, 1_000_000));
        assert!(!should_hold_cached_move_dir(false, true, 1_050_000, 0));
    }
}
