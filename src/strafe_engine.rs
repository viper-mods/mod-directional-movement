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

/// Posture mode values accepted by `PED::_SET_PED_MODE_TYPE` (`0xD1E1_C64D_F6DE_A04F`).
pub const POSTURE_STANDING: i32 = 0;
pub const POSTURE_CROUCHING: i32 = 1;

/// RAGE walk move-blend ratio (`PEDMOVEBLENDRATIO_WALK = 1.0`, vs `2.0` run / `3.0` sprint).
/// Keeps Confrontation style in the slow, deliberate unarmed backpedal & sidestep cadence.
pub const WALK_MOVE_BLEND_RATIO: f32 = 1.0;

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
pub const GET_GAMEPLAY_CAM_HEADING_RVA: u32 = 0x00BE_3690;

/// Minimum WASD / left-stick input magnitude required for 8-way camera-relative helpers.
#[allow(dead_code)]
pub const MOVE_INPUT_DEADZONE: f32 = 0.15;

/// One verified 5-byte `call rel32` (`0xE8`) site in GTA VI `1.0.2.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallSiteSpec {
    pub name: &'static str,
    pub call_rva: u32,
    pub original_rva: u32,
    pub orig_bytes: [u8; 5],
}

/// Two verified frame-synced `CTaskPlayerOnFoot::ProcessMovement` (`0x140DF5050`) call sites:
/// 0. `0x0202_69DC` (`OnFootPostMove::FrameSync`, called at `0x140DF6F03`): sets body facing
///    (`0x04E2_C700`) and recomputes smooth relative strafe angle (`0x04E2_DD40`).
/// 1. `0x00DF_563C` (`OnFootPreMove::IsStrafing`, `call 0x140D8A650` at top of `ProcessMovement`):
///    re-asserts `Comp37 + 0xE6D |= 0x40` and `Blackboard 0x8A9AD0A2 = true` (beating `0x1452BFBC0`
///    which deletes `0x8A9AD0A2` every frame for the player ped) and returns `true` so ALL of
///    `CTaskPlayerOnFoot` (`v317=0`, `0x14089E730`, `0x140BF8E50`, `0x1405EC1B0`) stays 100%
///    locked in smooth native 3rd-person strafe locomotion with zero breakaways.
pub const FRAME_SYNC_SITES: [CallSiteSpec; 2] = [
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
];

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
        sanitize_yaw, ApplyReport, DesiredHeadingDesc, MotionGraphBoolHandle, TaskHazards,
        FRAME_SYNC_SITES, GET_FPS_CAM_FN_RVA, GET_GAMEPLAY_CAM_HEADING_RVA,
        IS_STRAFING_OR_FORCED_FN_RVA,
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
    const POSTURE_SET_DESIRED_FACING_RVA: u32 = 0x04E2_DD40;
    const POSTURE_SET_DESIRED_FACING_SIG: [u8; 16] = [
        0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x00, 0x01, 0x00, 0x00, 0xC5, 0x78,
        0x29,
    ];
    const POSTURE_SET_DESIRED_HEADING_RVA: u32 = 0x04E2_C700;
    const POSTURE_SET_DESIRED_HEADING_SIG: [u8; 12] = [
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
    const GET_GAMEPLAY_CAM_HEADING_SIG: [u8; 5] = [0xE9, 0x0B, 0x00, 0x00, 0x00];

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

    /// `PedPosture + 0x1520` (`25` bytes): `DesiredMoveOrient` sub-struct written by
    /// `PedPosture_SetDesiredMoveHeading` (`0x04E2_DD40` -> `0x144E2C790`: `posture + 0x14B0 + 0x70`).
    /// `CTaskPlayerOnFoot` (`0x140DF6E2D`) writes the live WASD/stick movement orientation here
    /// right before `0x0202_69DC` runs.
    const POSTURE_DESIRED_MOVE_OFF: usize = 0x1520;
    const POSTURE_DESIRED_MOVE_LEN: usize = 25;

    /// Blackboard key read FIRST by `PedPosture_IsStrafing` (`0x1450A1410`).
    const BB_KEY_IS_STRAFING: u64 = 0x0000_0000_8A9A_D0A2;
    /// Persistent Blackboard flag passed to `PropertyBag_SetBool` (`r9w = 0x8000`).
    const BB_FLAG_PERSISTENT: u16 = 0x8000;

    /// Subtask pointer inside a `CTask` (`+0x20`).
    const TASK_SUBTASK: usize = 0x20;
    /// Verified GTA VI `1.0.2.1` ragdoll task IDs (`TASK_RAGDOLL` & `CTask439NMWrapper`).
    const TASK_TYPE_RAGDOLL: u32 = 319;
    const TASK_TYPE_NM_WRAPPER: u32 = 439;

    type GetFpsCamFn = unsafe extern "C" fn(usize) -> usize;
    type IsStrafingOrForcedFn = unsafe extern "C" fn(u32) -> u8;
    type GetGameplayCamHeadingFn = unsafe extern "C" fn() -> f32;

    static STRAFE_ACTIVE: AtomicBool = AtomicBool::new(false);
    static FACING_LOCK_ACTIVE: AtomicBool = AtomicBool::new(false);
    static OVERRIDE_FACING_ACTIVE: AtomicBool = AtomicBool::new(false);
    static OVERRIDE_FACING_YAW_BITS: AtomicU32 = AtomicU32::new(0);
    static MOVE_LR_BITS: AtomicU32 = AtomicU32::new(0);
    static MOVE_UD_BITS: AtomicU32 = AtomicU32::new(0);
    static ACTIVE_PLAYER_ECS_ID: AtomicU32 = AtomicU32::new(0);
    static FRAME_HOOK_HITS: AtomicU64 = AtomicU64::new(0);
    static MOVE_HEADING_APPLIED_HITS: AtomicU64 = AtomicU64::new(0);
    static HEADING_CLOBBER_RESTORED_HITS: AtomicU64 = AtomicU64::new(0);
    static ORIG_GET_FPS_CAM_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_IS_STRAFING_FN: AtomicUsize = AtomicUsize::new(0);
    static GAMEPLAY_CAM_HEADING_FN: AtomicUsize = AtomicUsize::new(0);

    // 0 = unchecked, 1 = ok, 2 = failed/unavailable.
    static HOOK_STATE: AtomicU8 = AtomicU8::new(0);
    static CORE_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static BB_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static FACING_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static HEADING_SITE_OK: AtomicU8 = AtomicU8::new(0);
    static INTEL_SITE_OK: AtomicU8 = AtomicU8::new(0);

    static mut FORCE_STRAFE_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();
    static mut STRAFE_FACING_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();

    static PATCHED_SITES: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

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
            POSTURE_SET_DESIRED_FACING_RVA,
            &POSTURE_SET_DESIRED_FACING_SIG,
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
            POSTURE_SET_DESIRED_HEADING_RVA,
            &POSTURE_SET_DESIRED_HEADING_SIG,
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

    unsafe fn set_bb_is_strafing(ecs_id: u32, on: bool) -> bool {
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
            set_bool(bag, BB_KEY_IS_STRAFING, &val, BB_FLAG_PERSISTENT);
        } else {
            let remove_key: extern "C" fn(usize, u64) =
                core::mem::transmute(game_addr(PROPERTY_BAG_REMOVE_RVA));
            remove_key(bag, BB_KEY_IS_STRAFING);
        }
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

    /// Frame-synced post-`CTaskPlayerOnFoot::ProcessMovement` callback (`0x0202_69DC`).
    ///
    /// Decouples facing from movement cleanly on every locomotion frame using GTA VI's own
    /// smoothly-filtered movement orientation:
    /// 1. Re-asserts `Comp37 + 0xE6D |= 0x40`, `Blackboard 0x8A9AD0A2 = true`, and
    ///    `PedPosture + 0x173 |= 0x20`.
    /// 2. Snapshots `PedPosture + 0x1520` (`25` bytes), which `CTaskPlayerOnFoot` just computed
    ///    with its native angular filter (`0x143490940` + `0x143490AF0`) for WASD & analog stick.
    /// 3. Calls `0x04E2_C700` (`PedPosture + 0x1500` = Body Facing) FIRST with `facing_yaw`, then
    ///    `0x04E2_DD40` (`PedPosture + 0x1520` = Movement Direction) SECOND with the smoothly-
    ///    filtered `move_desc`, recomputing `PedPosture + 0x1540` (`M_move * M_facing^T`) cleanly
    ///    with zero jerky raw-key snapping and zero breakaway turns.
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
                if plausible(posture) {
                    if writable_byte_checked(posture + POSTURE_STRAFE_FACING_OFF) {
                        let p = (posture + POSTURE_STRAFE_FACING_OFF) as *mut u8;
                        *p |= POSTURE_STRAFE_FACING_BIT;
                    }

                    let cam_yaw: Option<f32> = {
                        let get_yaw = GAMEPLAY_CAM_HEADING_FN.load(Ordering::Acquire);
                        if get_yaw != 0 {
                            let yaw_fn: GetGameplayCamHeadingFn = core::mem::transmute(get_yaw);
                            sanitize_yaw(yaw_fn())
                        } else {
                            None
                        }
                    };
                    let facing_yaw: Option<f32> = if OVERRIDE_FACING_ACTIVE.load(Ordering::Acquire)
                    {
                        sanitize_yaw(f32::from_bits(
                            OVERRIDE_FACING_YAW_BITS.load(Ordering::Relaxed),
                        ))
                        .or(cam_yaw)
                    } else {
                        cam_yaw
                    };

                    if let Some(fyaw) = facing_yaw {
                        if facing_sites_ok() && heading_site_ok() {
                            let from_yaw: extern "C" fn(*mut DesiredHeadingDesc, f32) =
                                core::mem::transmute(game_addr(DESIRED_HEADING_FROM_YAW_RVA));
                            // Verified across GTA VI 1.0.2.1 (`MotionRequest_Fill` `0x14046EC60`,
                            // `MotionRequest_FillContext` `0x14046F680`, `0x1447154C5`,
                            // `0x140DF6EF5`, `0x144E2DD40`):
                            // - `0x04E2_C700` (`PedPosture + 0x1500` `DesiredOrient`) = **MOVEMENT
                            //   TRAVEL DIRECTION** (start-direction deltas in `MotionRequest_FillContext`,
                            //   and `v306` in `0x140DF6EF5`). Skips `+0x1520` while `posture+0x173 & 0x20`.
                            // - `0x04E2_DD40` (`PedPosture + 0x1520` `OrientC` + `+0x1540` relative
                            //   strafe angle) = **BODY FACING DIRECTION** (`turn_angle` in
                            //   `MotionRequest_Fill` `0x14046EE21` and target facing in `0x1447154C5`).
                            //   Reads `+0x1500` (movement) and computes `+0x1540 = M(facing) * M(move)^T`,
                            //   so `0x04E2_C700` (movement) MUST run FIRST and `0x04E2_DD40` (facing)
                            //   MUST run SECOND!
                            let set_move_heading: extern "C" fn(usize, *const DesiredHeadingDesc) =
                                core::mem::transmute(game_addr(POSTURE_SET_DESIRED_HEADING_RVA));
                            let set_body_facing: extern "C" fn(usize, *const DesiredHeadingDesc) =
                                core::mem::transmute(game_addr(POSTURE_SET_DESIRED_FACING_RVA));

                            // Snapshot `CTaskPlayerOnFoot`'s smoothly-filtered 8-way WASD / analog
                            // stick movement orientation (`0x143490940` + `0x143490AF0`) written
                            // to `PedPosture + 0x1520` at `0x140DF6E2D`.
                            let move_addr = posture + POSTURE_DESIRED_MOVE_OFF;
                            let mut move_desc = DesiredHeadingDesc::new();
                            let has_saved_move =
                                writable_range_checked(move_addr, POSTURE_DESIRED_MOVE_LEN);
                            if has_saved_move {
                                core::ptr::copy_nonoverlapping(
                                    move_addr as *const u8,
                                    (&mut move_desc as *mut DesiredHeadingDesc) as *mut u8,
                                    POSTURE_DESIRED_MOVE_LEN,
                                );
                            }

                            // 1. FIRST: Set MOVEMENT TRAVEL DIRECTION (`PedPosture + 0x1500`) to
                            //    `CTaskPlayerOnFoot`'s smoothly-filtered 8-way `move_desc`.
                            if has_saved_move {
                                set_move_heading(posture, &move_desc);
                                HEADING_CLOBBER_RESTORED_HITS.fetch_add(1, Ordering::Relaxed);
                            }

                            // 2. SECOND: Set BODY FACING (`PedPosture + 0x1520`) to `fyaw` (camera
                            //    or locked NPC) so `0x04E2_DD40` computes the exact relative strafe
                            //    angle `M(facing) * M(move)^T` into `PedPosture + 0x1540`!
                            let mut facing_desc = DesiredHeadingDesc::new();
                            from_yaw(&mut facing_desc, fyaw);
                            set_body_facing(posture, &facing_desc);
                        }
                    }
                }
            }
        }
        0
    }

    /// Verifies target prologues and installs both frame-sync hooks (`0x0202_69DC` & `0x00DF_563C`).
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

        let replacements: [*const c_void; 2] = [
            hook_on_foot_frame_sync as *const c_void,
            hook_on_foot_is_strafing as *const c_void,
        ];
        let mut installed = 0u32;
        for (idx, spec) in FRAME_SYNC_SITES.iter().enumerate() {
            if idx == 1 && !pre_strafe_ok {
                viper::log!("directional-movement: IsStrafingOrForced prologue mismatch (skipping 0x00DF_563C)");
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
                "directional-movement: installed {installed}/{} frame-sync hooks (0x0202_69DC + 0x00DF_563C)",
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
        let ecs_id = unsafe { engine::entity_id(ptr) };

        report.frame_hook_installed = hook_ok;
        ACTIVE_PLAYER_ECS_ID.store(ecs_id, Ordering::Release);
        FACING_LOCK_ACTIVE.store(want_facing_lock, Ordering::Release);
        STRAFE_ACTIVE.store(true, Ordering::Release);
        if sync_transition {
            FRAME_HOOK_HITS.store(0, Ordering::Relaxed);
            MOVE_HEADING_APPLIED_HITS.store(0, Ordering::Relaxed);
            HEADING_CLOBBER_RESTORED_HITS.store(0, Ordering::Relaxed);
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
                    if sync_transition {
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
        OVERRIDE_FACING_ACTIVE.store(false, Ordering::Release);
        MOVE_LR_BITS.store(0, Ordering::Relaxed);
        MOVE_UD_BITS.store(0, Ordering::Relaxed);
        ACTIVE_PLAYER_ECS_ID.store(0, Ordering::Release);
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

    pub fn release_native_strafe(ped: &Ped<'_>) -> bool {
        clear_strafe_state();
        let ptr = ped.entity().address();
        if !plausible(ptr) || !core_sites_ok() {
            return true;
        }
        // SAFETY: `core_sites_ok()` verified; `ptr` is a live `CPed`.
        unsafe {
            let ecs_id = engine::entity_id(ptr);
            let _ = set_bb_is_strafing(ecs_id, false);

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
                let sync_strafe: extern "C" fn(usize) =
                    core::mem::transmute(game_addr(POSTURE_SYNC_STRAFE_RVA));
                sync_strafe(posture);
            }
        }
        true
    }

    fn scan_primary_task_tree(tree: usize, out: &mut TaskHazards) {
        if !plausible(tree) {
            return;
        }
        for slot in 0..tt::SLOT_COUNT {
            let Some(mut task) = rd_usize_checked(tree + tt::SLOTS + slot * 8) else {
                continue;
            };
            let mut depth = 0usize;
            while plausible(task) && depth < 12 {
                if let Some(word) = rd_u32_checked(task + tt::TASK_WORD) {
                    let ty = word & 0x7FF;
                    if ty == TASK_TYPE_RAGDOLL || ty == TASK_TYPE_NM_WRAPPER {
                        out.ragdolled = true;
                        return;
                    }
                }
                match rd_usize_checked(task + TASK_SUBTASK) {
                    Some(next) if next != task => task = next,
                    _ => break,
                }
                depth += 1;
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
                scan_primary_task_tree(primary, &mut out);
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

    pub fn install_hooks_once() -> bool {
        false
    }

    pub fn uninstall_hooks() {}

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

    pub fn release_native_strafe(_ped: &Ped<'_>) -> bool {
        false
    }

    pub fn sample_task_hazards(_ped: &Ped<'_>) -> TaskHazards {
        TaskHazards::default()
    }
}

pub fn verify_and_install_hooks_once() -> bool {
    win64::install_hooks_once()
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
    a.handle(h).bool(on).i32(-1).u64(0);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, bool on, i32 time, const char* action) -> ()`.
    unsafe { g.call_by_hash(HASH_SET_PED_USING_ACTION_MODE, &a, 0) }.is_some()
}

/// Caps a ped's maximum movement blend ratio (`PED::SET_PED_MAX_MOVE_BLEND_RATIO`, `0xBD882D146BFE0D2D`).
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

pub fn sample_task_hazards(ped: &Ped<'_>) -> TaskHazards {
    win64::sample_task_hazards(ped)
}

/// Engages pure 3rd-person decoupled 8-way directional strafing for `style`.
pub fn engage_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_facing: bool,
    desired_facing_yaw: Option<f32>,
) -> ApplyReport {
    let mut report = win64::apply_native_strafe(ped, style, camera_facing, true);
    if !report.frame_hook_installed && camera_facing && style.uses_strafe_facing_lock() {
        if let Some(yaw) = desired_facing_yaw {
            report.heading_applied = set_ped_desired_heading(g, ped, yaw);
        }
    }
    if style.uses_walk_speed_cap() {
        let _ = set_max_move_blend_ratio(g, ped, WALK_MOVE_BLEND_RATIO);
    }
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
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
) -> ApplyReport {
    let mut report = win64::apply_native_strafe(ped, style, camera_facing, false);
    if !report.frame_hook_installed && camera_facing && style.uses_strafe_facing_lock() {
        if let Some(yaw) = desired_facing_yaw {
            report.heading_applied = set_ped_desired_heading(g, ped, yaw);
        }
    }
    if style.uses_walk_speed_cap() {
        let _ = set_max_move_blend_ratio(g, ped, WALK_MOVE_BLEND_RATIO);
    }
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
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
) -> ApplyReport {
    if from.uses_walk_speed_cap() && !to.uses_walk_speed_cap() {
        let _ = clear_max_move_blend_ratio(g, ped);
    }
    if from.uses_target_lock_on() && !to.uses_target_lock_on() {
        let _ = clear_look_at(g, ped);
    }
    if from.uses_action_mode() && !to.uses_action_mode() {
        let _ = set_action_mode(g, ped, false);
    }
    if from.uses_stealth_crouch() && !to.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_STANDING, false);
    }
    engage_strafe(g, ped, to, camera_facing, desired_facing_yaw)
}

/// Cleanly releases all directional strafe overrides and style modifiers.
pub fn disengage_strafe(g: &Game<'_>, ped: &Ped<'_>, previous_style: MovementStyle) -> bool {
    if previous_style.uses_walk_speed_cap() {
        let _ = clear_max_move_blend_ratio(g, ped);
    }
    if previous_style.uses_target_lock_on() {
        let _ = clear_look_at(g, ped);
    }
    if previous_style.uses_action_mode() {
        let _ = set_action_mode(g, ped, false);
    }
    if previous_style.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_STANDING, false);
    }
    win64::release_native_strafe(ped)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
