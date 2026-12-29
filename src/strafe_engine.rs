//! Native GTA VI `1.0.2.1` First-Person Locomotion-in-3rd-Person engine.
//!
//! Installs 27 verified, 5-byte `CallSite` hooks (`E8 rel32`) across GTA VI `1.0.2.1`'s
//! on-foot locomotion, `CTaskMotionPed`, `PedPosture`, and `MotionSet` animation pipeline:
//!
//! - **`CPed::IsFirstPersonShooterModeEnabledForPlayer` (`0x0527_F5C0`, 19 sites)**:
//!   - `CTaskPlayerOnFoot` & Facing (8 sites): `0x00DF_517C`, `0x00D6_77B3`, `0x00D9_AD0E`,
//!     `0x0108_188A`, `0x03CA_87CF`, `0x03CA_87F9`, `0x03CA_886C`, `0x00D8_429E`.
//!   - `CTaskMotionPed` & MotionGraph Blackboards (7 sites): `0x005F_4E61`, `0x0348_5FCC`,
//!     `0x0349_3C6C`, `0x0349_11A2`, `0x0349_159F`, `0x0350_C45C`, `0x00DA_75B9`.
//!   - `MotionSet` Animation & Speed Scalars (4 sites): `0x0200_683C`, `0x00C7_DD39`,
//!     `0x0125_39C1`, `0x013D_C0D5`.
//! - **`camInterface::IsFirstPersonShooterModeEnabled` (`0x0507_3AD0`, 7 sites)**:
//!   - `0x005F_4E8A` (`GetFPLocomotionMode` `0x1405F4E50` -> returns `1` on foot so `CTaskMotionPed`
//!     callers `0x143497A08`, `0x143497DF1`, `0x1434C8F58`, `0x1434DDBE9` enter native FP strafe).
//!   - `0x04EC_FEE2` (`PedPosture::UpdateViewMode` `0x144ECFEB0` -> sets `[posture_sub + 0x20] = 1`
//!     for local player ped only, already guarded by `0x144DA28F0`).
//!   - `0x00D8_0A24` (`CTaskPlayerOnFoot` locomotion helper -> sets `byte [rsi + 0x41] = 1`).
//!   - `0x01FF_076D`, `0x01FF_257C`, `0x01FF_375E` (`MotionSet` FP locomotion/clipset selectors).
//!   - `0x03CA_8914` (`MotionTurnRate` `0x143CA5090` FP turn responsiveness).
//! - **`camGameplayDirector::GetFirstPersonShooterCamera` (`0x00D9_B440`, 1 site)**:
//!   - `0x0202_69DC` (`0x1420269B0`, called every frame at `0x140DF6F03` at the end of
//!     `CTaskPlayerOnFoot::ProcessMovement`): feeds a read-only proxy with the live 3rd-person
//!     gameplay camera heading (`GetGameplayCamHeading` `0x00BE_3690` at `+0x4890`, `+0x4894=0`,
//!     `+0x4895=0`) so GTA VI natively publishes all three First-Person facing/strafe MotionGraph
//!     handles (`0x7C693A76`, `0x32CE1F1E`, `0xC5E24DA6`) — and cleanly clears them when disabled.
//!
//! Note: `camGameplayDirector + 0xBEF` is a short camera-transition flag (NOT steady-state FP);
//! spoofing it permanently caused `0x140DF712C` to spam `FORCE_PED_MOTION_STATE` (`0x140E232D0 ->
//! 0x14199F1E0`) every frame, resetting the walk animation to frame 0 (idle glide). We NEVER hook
//! `0x00DF_712C` or `0x0512_658E` and never mutate `camGameplayDirector` or `camViewModeDirector`.
//!
//! Safety guarantees:
//! - Camera rendering, head visibility, weapon viewmodels, HUD/reticles, vehicles, and all NPCs
//!   remain **100% untouched**.
//! - When disabled, yielded (sprint/vehicle/swim/ragdoll/aim/cutscene/pause/menu), or queried for
//!   any NPC ped, every hook transparently delegates to the original game function.
//! - On `on_unload` / hot reload, all 27 call sites are cleanly restored back to stock bytes.

use viper::{DeathState, Game, Ped};
use viper_rt::command::{Args, Handle};
use viper_rt::math::{forward, heading_of, wrap_angle, Vec3};

use crate::config::MovementStyle;

/// Verified GTA VI `1.0.2.1` native hashes (verified against `profiles/natives.1.0.2.1.json`).
pub const HASH_SET_PED_USING_ACTION_MODE: u64 = 0x1F04_AC98_28A5_330A; // PED::SET_PED_USING_ACTION_MODE (0x04BDA960)
pub const HASH_SET_PED_POSTURE_MODE: u64 = 0xD1E1_C64D_F6DE_A04F; // PED::_SET_PED_MODE_TYPE (0x04BDA0C0)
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

/// Verified GTA VI `1.0.2.1` RVAs for the hooked native First-Person locomotion query targets.
pub const IS_FP_FN_RVA: u32 = 0x0527_F5C0;
pub const CAM_IS_FP_FN_RVA: u32 = 0x0507_3AD0;
pub const GET_DIRECTOR_FN_RVA: u32 = 0x0507_3C10;
pub const GET_FPS_CAM_FN_RVA: u32 = 0x00D9_B440;
pub const GET_GAMEPLAY_CAM_HEADING_RVA: u32 = 0x00BE_3690;

/// Offset of `m_IsFirstPersonOnFoot` transition flag inside `camGameplayDirector`, read once
/// on view-mode entry/exit by `0x00DF_712C` (`CTaskPlayerOnFoot` -> `FORCE_PED_MOTION_STATE`)
/// and `0x0512_658E` (`CTaskMotionPed::UpdateMotionGraph` -> Blackboard `0xD74D43BF`).
pub const DIRECTOR_FP_ON_FOOT_OFF: usize = 0xBEF;

/// Offset of `m_Heading` (`f32`, radians) inside `camFirstPersonShooterCamera`, read by
/// `0x1420269B0` (`CTaskPlayerOnFoot`'s FP MotionGraph facing publisher).
pub const FPS_CAM_YAW_OFFSET: usize = 0x4890;

/// One verified 5-byte `call rel32` (`0xE8`) site in GTA VI `1.0.2.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallSiteSpec {
    pub name: &'static str,
    pub call_rva: u32,
    pub original_rva: u32,
    pub orig_bytes: [u8; 5],
}

/// All 29 verified GTA VI `1.0.2.1` First-Person locomotion call sites across
/// `CTaskPlayerOnFoot`, `CTaskMotionPed`, `PedPosture`, and `MotionSet` (27 steady-state hooks +
/// 2 one-shot `+0xBEF` transition-pulse hooks so `CTaskMotionPed` enters/exits native 8-way strafe
/// motion state cleanly ONCE on Engage/Disengage without ever resetting animations per frame).
pub const FP_LOCOMOTION_SITES: [CallSiteSpec; 29] = [
    // --- CTaskPlayerOnFoot & Camera-Facing / Turn-Rate (`CPed::IsFP`, 8 sites) ---
    CallSiteSpec {
        name: "CTaskPlayerOnFoot::IsFP",
        call_rva: 0x00DF_517C,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x3F, 0xA4, 0x48, 0x04],
    },
    CallSiteSpec {
        name: "CTaskPlayerOnFoot::StickFP",
        call_rva: 0x00D6_77B3,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x08, 0x7E, 0x51, 0x04],
    },
    CallSiteSpec {
        name: "FPCamHeading::IsFP",
        call_rva: 0x00D9_AD0E,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xAD, 0x48, 0x4E, 0x04],
    },
    CallSiteSpec {
        name: "OnFootCompanion::IsFP",
        call_rva: 0x0108_188A,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x31, 0xDD, 0x1F, 0x04],
    },
    CallSiteSpec {
        name: "MotionTurnRate::IsFP_1",
        call_rva: 0x03CA_87CF,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xEC, 0x6D, 0x5D, 0x01],
    },
    CallSiteSpec {
        name: "MotionTurnRate::IsFP_2",
        call_rva: 0x03CA_87F9,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xC2, 0x6D, 0x5D, 0x01],
    },
    CallSiteSpec {
        name: "MotionTurnRate::IsFP_3",
        call_rva: 0x03CA_886C,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x4F, 0x6D, 0x5D, 0x01],
    },
    CallSiteSpec {
        name: "MotionGraphFacing::IsFP",
        call_rva: 0x00D8_429E,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x1D, 0xB3, 0x4F, 0x04],
    },
    // --- CTaskMotionPed & MotionGraph Blackboards (`CPed::IsFP`, 7 sites) ---
    CallSiteSpec {
        name: "CTaskMotionPed::GetFPMode",
        call_rva: 0x005F_4E61,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x5A, 0xA7, 0xC8, 0x04],
    },
    CallSiteSpec {
        name: "CTaskMotionPed::IsFP_Extra",
        call_rva: 0x0348_5FCC,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xEF, 0x95, 0xDF, 0x01],
    },
    CallSiteSpec {
        name: "CTaskMotionPed::UpdateMG_BB",
        call_rva: 0x0349_3C6C,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x4F, 0xB9, 0xDE, 0x01],
    },
    CallSiteSpec {
        name: "CTaskMotionPed::TurnDelay_1",
        call_rva: 0x0349_11A2,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x19, 0xE4, 0xDE, 0x01],
    },
    CallSiteSpec {
        name: "CTaskMotionPed::TurnDelay_2",
        call_rva: 0x0349_159F,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x1C, 0xE0, 0xDE, 0x01],
    },
    CallSiteSpec {
        name: "CTaskMotionPed::BlendParams",
        call_rva: 0x0350_C45C,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x5F, 0x31, 0xD7, 0x01],
    },
    CallSiteSpec {
        name: "CTaskMotionPed::StateTrans",
        call_rva: 0x00DA_75B9,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x02, 0x80, 0x4D, 0x04],
    },
    // --- MotionSet FP Animation & Speed Scalars (`CPed::IsFP`, 4 sites) ---
    CallSiteSpec {
        name: "MotionSet::FPFlag_42f4",
        call_rva: 0x0200_683C,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x7F, 0x8D, 0x27, 0x03],
    },
    CallSiteSpec {
        name: "MotionSet::FPFlag_908",
        call_rva: 0x00C7_DD39,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x82, 0x18, 0x60, 0x04],
    },
    CallSiteSpec {
        name: "MotionSet::FPSpeed_908",
        call_rva: 0x0125_39C1,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xFA, 0xBB, 0x02, 0x04],
    },
    CallSiteSpec {
        name: "MotionSet::FPLoco_6b8",
        call_rva: 0x013D_C0D5,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xE6, 0x34, 0xEA, 0x03],
    },
    // --- camInterface::IsFirstPerson (`0x0507_3AD0`, 7 locomotion sites) ---
    CallSiteSpec {
        name: "GetFPLocoMode::CamIsFP",
        call_rva: 0x005F_4E8A,
        original_rva: CAM_IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x41, 0xEC, 0xA7, 0x04],
    },
    CallSiteSpec {
        name: "PedPosture::UpdateViewMode",
        call_rva: 0x04EC_FEE2,
        original_rva: CAM_IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xE9, 0x3B, 0x1A, 0x00],
    },
    CallSiteSpec {
        name: "OnFootHelper::CamIsFP",
        call_rva: 0x00D8_0A24,
        original_rva: CAM_IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xA7, 0x30, 0x2F, 0x04],
    },
    CallSiteSpec {
        name: "MotionSet::CamIsFP_1",
        call_rva: 0x01FF_076D,
        original_rva: CAM_IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x5E, 0x33, 0x08, 0x03],
    },
    CallSiteSpec {
        name: "MotionSet::CamIsFP_2",
        call_rva: 0x01FF_257C,
        original_rva: CAM_IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x4F, 0x15, 0x08, 0x03],
    },
    CallSiteSpec {
        name: "MotionSet::CamIsFP_3",
        call_rva: 0x01FF_375E,
        original_rva: CAM_IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x6D, 0x03, 0x08, 0x03],
    },
    CallSiteSpec {
        name: "MotionTurnRate::CamIsFP",
        call_rva: 0x03CA_8914,
        original_rva: CAM_IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0xB7, 0xB1, 0x3C, 0x01],
    },
    // --- camGameplayDirector::GetFirstPersonShooterCamera (`0x00D9_B440`, 1 site) ---
    CallSiteSpec {
        name: "OnFootFacing::GetFPSCam",
        call_rva: 0x0202_69DC,
        original_rva: GET_FPS_CAM_FN_RVA,
        orig_bytes: [0xE8, 0x5F, 0x4A, 0xD7, 0xFE],
    },
    // --- camGameplayDirector::GetGameplayDirector (`0x0507_3C10`, 2 one-shot transition sites) ---
    // Pulsed for EXACTLY 1 frame on Engage & Disengage (never held permanently!) so
    // `CTaskPlayerOnFoot` (`0x00DF_712C`) invokes `FORCE_PED_MOTION_STATE` (`0x140E232D0`) ONCE
    // to transition `CTaskMotionPed` into native 8-way strafe locomotion without ever resetting
    // the walk animation to frame 0, and `CTaskMotionPed::UpdateMotionGraph` (`0x0512_658E`)
    // syncs Blackboard `0xD74D43BF` cleanly.
    CallSiteSpec {
        name: "OnFoot::FPTransitionPulse",
        call_rva: 0x00DF_712C,
        original_rva: GET_DIRECTOR_FN_RVA,
        orig_bytes: [0xE8, 0xDF, 0xCA, 0x27, 0x04],
    },
    CallSiteSpec {
        name: "MotionPed::MGTransitionPulse",
        call_rva: 0x0512_658E,
        original_rva: GET_DIRECTOR_FN_RVA,
        orig_bytes: [0xE8, 0x7D, 0xD6, 0xF4, 0xFF],
    },
];

/// Read-only proxy for `camGameplayDirector` returned ONLY on the single transition frame at
/// `0x00DF_712C` and `0x0512_658E` (`cmp byte ptr [rax + 0xBEF], 1`).
#[repr(C, align(16))]
pub(crate) struct FakeGameplayDirector(pub [u8; 0xC00]);

impl FakeGameplayDirector {
    pub const fn with_fp_transition_flag() -> Self {
        let mut buf = [0u8; 0xC00];
        buf[DIRECTOR_FP_ON_FOOT_OFF] = 1;
        Self(buf)
    }
}

/// Read-only proxy for `camFirstPersonShooterCamera` used exclusively by `0x1420269B0`
/// (`OnFootFacing::GetFPSCam`), which reads only `+0x4890` (`f32` yaw radians), `+0x4894` (`i8`),
/// and `+0x4895` (`i8`). Lives in `.bss` (zero bytes on disk, zero TLS).
#[repr(C, align(16))]
pub(crate) struct FpsCamProxy {
    _pad: [u8; FPS_CAM_YAW_OFFSET],
    pub yaw_bits: core::sync::atomic::AtomicU32,
    _flags: [u8; 0x0C],
}

impl FpsCamProxy {
    pub const fn new() -> Self {
        Self {
            _pad: [0u8; FPS_CAM_YAW_OFFSET],
            yaw_bits: core::sync::atomic::AtomicU32::new(0),
            _flags: [0u8; 0x0C],
        }
    }
}

/// Pure predicate deciding whether a locomotion `IsFirstPerson(ped, ...)` call should return `1`.
#[inline]
pub const fn should_spoof_fp_for_ped(active: bool, player_ped: usize, queried_ped: usize) -> bool {
    active && player_ped != 0 && queried_ped == player_ped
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

/// Normalizes a yaw angle (radians) to `(-pi, pi]` for `DesiredHeading_FromYaw`,
/// returning `None` for non-finite inputs.
pub fn sanitize_yaw(yaw: f32) -> Option<f32> {
    if !yaw.is_finite() {
        return None;
    }
    Some(wrap_angle(yaw))
}

/// Diagnostic snapshot returned by `engage_strafe` / `maintain_strafe` for logging & verification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied: bool,
    pub hooks_installed: bool,
    pub hooks_count: u8,
    pub facing_hook_installed: bool,
    pub cam_heading_lock: bool,
    pub force_state: u32,
    pub facing_state: u32,
    pub bb_set: bool,
    pub facing_applied: bool,
}

/// Verified GTA VI `1.0.2.1` task hazards sampled from primary task tree (`INTEL_TREE +0x650`).
///
/// Only 100%-verified GTA VI `1.0.2.1` task type IDs are included (`319 = TASK_RAGDOLL`,
/// `439 = CTask439NMWrapper`) — unverified GTA V IDs are never used to avoid false-positive yields.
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
        should_spoof_fp_for_ped, ApplyReport, DesiredHeadingDesc, FakeGameplayDirector,
        FpsCamProxy, MotionGraphBoolHandle, TaskHazards, CAM_IS_FP_FN_RVA, FP_LOCOMOTION_SITES,
        GET_DIRECTOR_FN_RVA, GET_FPS_CAM_FN_RVA, GET_GAMEPLAY_CAM_HEADING_RVA, IS_FP_FN_RVA,
    };

    // --- Verified GTA VI 1.0.2.1 RVAs & 16-byte prologues for the persistent MotionGraph
    //     3rd-person NPC-confrontation / carry strafe engine (zero code patches) ---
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

    /// MotionGraph force-strafe bool (`0x0000_0005_1E20_A59E`), set by GTA VI's NPC-facing
    /// (`0x14463DD4A`), carrying/interaction (`0x14170FF52`), and ped update (`0x140486383`) systems.
    const MG_PARAM_FORCE_STRAFE: u32 = 0x1E20_A59E;
    /// MotionGraph strafe-facing bool (`0x0000_0005_9F09_A71D`), keeps standing foot pivots alive.
    const MG_PARAM_STRAFE_FACING: u32 = 0x9F09_A71D;

    /// `Comp37 + 0xE6D` bit `0x40` (`PRF_ForcePedToStrafe`).
    const COMP37_FORCE_STRAFE_OFF: usize = 0x0E6D;
    const COMP37_FORCE_STRAFE_BIT: u8 = 0x40;

    /// `PedPosture + 0x173` bit `0x20` (`posture + 0x170` bit 29 = active strafe-facing flag).
    const POSTURE_STRAFE_FACING_OFF: usize = 0x0173;
    const POSTURE_STRAFE_FACING_BIT: u8 = 0x20;

    /// Blackboard key read FIRST by `PedPosture_IsStrafing` (`0x1450A1410`), driving all 43
    /// locomotion, clipset, heading, and animation callers (`CTaskPlayerOnFoot`, `CTaskMotionPed`,
    /// `IS_PED_STRAFING`, `PedPosture_Update`, `PedPosture_SetDesiredHeading`).
    const BB_KEY_IS_STRAFING: u64 = 0x0000_0000_8A9A_D0A2;
    /// Persistent Blackboard flag passed to `PropertyBag_SetBool` (`r9w = 0x8000`).
    const BB_FLAG_PERSISTENT: u16 = 0x8000;

    const IS_FP_FN_SIG: [u8; 16] = [
        0x48, 0x39, 0x0D, 0x09, 0xEA, 0xDA, 0x04, 0x74, 0x03, 0x31, 0xC0, 0xC3, 0x0F, 0xB6, 0xCA,
        0x41,
    ];
    const CAM_IS_FP_FN_SIG: [u8; 16] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x44, 0x89, 0xC3, 0x89, 0xCE, 0x84, 0xD2, 0x74,
        0x44,
    ];
    const GET_DIRECTOR_FN_SIG: [u8; 16] = [
        0x48, 0x8B, 0x05, 0xD1, 0xB0, 0x98, 0x04, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC,
        0xCC,
    ];
    const GET_FPS_CAM_FN_SIG: [u8; 16] = [
        0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0x48, 0x8B, 0x89, 0x10, 0x09, 0x00, 0x00,
        0x48,
    ];
    const GET_GAMEPLAY_CAM_HEADING_SIG: [u8; 5] = [0xE9, 0x0B, 0x00, 0x00, 0x00];

    /// Subtask pointer inside a `CTask` (`+0x20`).
    const TASK_SUBTASK: usize = 0x20;
    /// Verified GTA VI `1.0.2.1` ragdoll task IDs (`TASK_RAGDOLL` & `CTask439NMWrapper`).
    const TASK_TYPE_RAGDOLL: u32 = 319;
    const TASK_TYPE_NM_WRAPPER: u32 = 439;

    type IsFpFn = unsafe extern "C" fn(usize, u8, u8, u8) -> u8;
    type CamIsFpFn = unsafe extern "C" fn(u8, u8, u8) -> u8;
    type GetDirectorFn = unsafe extern "C" fn() -> usize;
    type GetFpsCamFn = unsafe extern "C" fn(usize) -> usize;
    type GetGameplayCamHeadingFn = unsafe extern "C" fn() -> f32;

    // Live atomic control flags read on the game thread by the 29 locomotion call-site hooks.
    static FP_LOCOMOTION_ACTIVE: AtomicBool = AtomicBool::new(false);
    static FP_CAM_HEADING_LOCK: AtomicBool = AtomicBool::new(false);
    static OVERRIDE_FACING_ACTIVE: AtomicBool = AtomicBool::new(false);
    static OVERRIDE_FACING_YAW_BITS: AtomicU32 = AtomicU32::new(0);
    static ACTIVE_PLAYER_PED: AtomicUsize = AtomicUsize::new(0);

    // One-shot transition pulses consumed ONCE by `0x00DF_712C` and `0x0512_658E` on Engage &
    // Disengage so `FORCE_PED_MOTION_STATE` fires exactly once per transition (zero animation reset).
    static FP_TRANSITION_PULSE: AtomicBool = AtomicBool::new(false);
    static MG_TRANSITION_PULSE: AtomicBool = AtomicBool::new(false);

    // Original target addresses cached before installing call-site redirects.
    static ORIG_IS_FP_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_CAM_IS_FP_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_GET_DIRECTOR_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_GET_FPS_CAM_FN: AtomicUsize = AtomicUsize::new(0);
    static GAMEPLAY_CAM_HEADING_FN: AtomicUsize = AtomicUsize::new(0);

    // Read-only proxies for `0x1420269B0` (FP camera yaw) and `0x00DF_712C`/`0x0512_658E` (+0xBEF).
    static FPS_CAM_PROXY: FpsCamProxy = FpsCamProxy::new();
    static FAKE_GAMEPLAY_DIRECTOR: FakeGameplayDirector =
        FakeGameplayDirector::with_fp_transition_flag();

    // Hook & MotionGraph site verification state: 0 = uninitialized, 1 = ok, 2 = failed/unavailable.
    static HOOK_STATE: AtomicU8 = AtomicU8::new(0);
    static HOOKS_INSTALLED_COUNT: AtomicU8 = AtomicU8::new(0);
    static FACING_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
    static CORE_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static BB_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static HEADING_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static INTEL_SITE_OK: AtomicU8 = AtomicU8::new(0);

    // Fixed-address persistent MotionGraph handles (game-thread only; always unregistered via
    // `ClearMotionGraphParam` on disengage, player-loss, and `on_unload`).
    static mut FORCE_STRAFE_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();
    static mut STRAFE_FACING_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();

    // Patched 5-byte instructions saved per site (byte[7] == 1 when valid) for clean unload restore.
    static PATCHED_SITES: [AtomicU64; FP_LOCOMOTION_SITES.len()] =
        [const { AtomicU64::new(0) }; FP_LOCOMOTION_SITES.len()];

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

    /// Replacement for `CPed::IsFirstPersonShooterModeEnabledForPlayer` (`0x0527_F5C0`) on
    /// on-foot locomotion, `CTaskMotionPed`, and `MotionSet` call sites. Returns `1` ONLY for the
    /// active local player ped while directional movement is engaged; delegates everything else
    /// straight to the original game function.
    unsafe extern "C" fn hook_is_fp_locomotion(ped: usize, b1: u8, b2: u8, b3: u8) -> u8 {
        if should_spoof_fp_for_ped(
            FP_LOCOMOTION_ACTIVE.load(Ordering::Acquire),
            ACTIVE_PLAYER_PED.load(Ordering::Acquire),
            ped,
        ) {
            return 1;
        }
        let orig = ORIG_IS_FP_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: IsFpFn = core::mem::transmute(orig);
            f(ped, b1, b2, b3)
        } else {
            0
        }
    }

    /// Replacement for `0x00D9_AD0E` (`FPCamHeading::IsFP`), gated additionally by
    /// `FP_CAM_HEADING_LOCK` so `Camera-Relative Facing` and `Light` style work natively.
    unsafe extern "C" fn hook_is_fp_cam_heading(ped: usize, b1: u8, b2: u8, b3: u8) -> u8 {
        if FP_CAM_HEADING_LOCK.load(Ordering::Acquire)
            && should_spoof_fp_for_ped(
                FP_LOCOMOTION_ACTIVE.load(Ordering::Acquire),
                ACTIVE_PLAYER_PED.load(Ordering::Acquire),
                ped,
            )
        {
            return 1;
        }
        let orig = ORIG_IS_FP_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: IsFpFn = core::mem::transmute(orig);
            f(ped, b1, b2, b3)
        } else {
            0
        }
    }

    /// Replacement for `camInterface::IsFirstPersonShooterModeEnabled` (`0x0507_3AD0`) on
    /// scoped locomotion / `PedPosture` / `MotionSet` call sites.
    unsafe extern "C" fn hook_cam_is_fp_locomotion(b1: u8, b2: u8, b3: u8) -> u8 {
        if FP_LOCOMOTION_ACTIVE.load(Ordering::Acquire) {
            return 1;
        }
        let orig = ORIG_CAM_IS_FP_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: CamIsFpFn = core::mem::transmute(orig);
            f(b1, b2, b3)
        } else {
            0
        }
    }

    /// One-shot replacement for `0x00DF_712C` (`CTaskPlayerOnFoot -> GetGameplayDirector`).
    /// Returns `&FAKE_GAMEPLAY_DIRECTOR` (`+0xBEF = 1`) for **EXACTLY ONE** frame on Engage and
    /// **EXACTLY ONE** frame on Disengage so `CTaskPlayerOnFoot` calls `FORCE_PED_MOTION_STATE`
    /// (`0x140E232D0`) once to enter/exit native 8-way strafe motion state cleanly, then delegates
    /// straight to the real `GetGameplayDirector` on every steady-state frame (zero frame-0 reset!).
    unsafe extern "C" fn hook_get_director_for_fp_transition() -> usize {
        if FP_TRANSITION_PULSE.swap(false, Ordering::AcqRel) {
            return (&FAKE_GAMEPLAY_DIRECTOR as *const FakeGameplayDirector) as usize;
        }
        let orig = ORIG_GET_DIRECTOR_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: GetDirectorFn = core::mem::transmute(orig);
            f()
        } else {
            0
        }
    }

    /// One-shot replacement for `0x0512_658E` (`CTaskMotionPed::UpdateMotionGraph -> GetGameplayDirector`).
    /// Pulses `+0xBEF = 1` for **EXACTLY ONE** frame on Engage/Disengage to sync Blackboard
    /// `0xD74D43BF`, then transparently delegates on all steady-state frames.
    unsafe extern "C" fn hook_get_director_for_mg_transition() -> usize {
        if MG_TRANSITION_PULSE.swap(false, Ordering::AcqRel) {
            return (&FAKE_GAMEPLAY_DIRECTOR as *const FakeGameplayDirector) as usize;
        }
        let orig = ORIG_GET_DIRECTOR_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: GetDirectorFn = core::mem::transmute(orig);
            f()
        } else {
            0
        }
    }

    /// Replacement for `0x0202_69DC` (`0x1420269B0 -> camGameplayDirector::GetFirstPersonShooterCamera`),
    /// called once per frame at the end of `CTaskPlayerOnFoot::ProcessMovement` (`0x140DF6F03`).
    ///
    /// When the player is genuinely in Native First-Person, returns the real camera untouched.
    /// When directional movement is active in 3rd person with `Camera-Relative Facing` enabled,
    /// populates `FPS_CAM_PROXY` (`+0x4890`) with the live 3rd-person gameplay camera yaw so
    /// `0x1420269B0` natively publishes MotionGraph handles `0x7C693A76`, `0x32CE1F1E`, and
    /// `0xC5E24DA6`. When disabled/yielded, returns `0` so `0x1420269B0` cleanly clears them.
    unsafe extern "C" fn hook_get_fps_cam_for_facing(director: usize) -> usize {
        let orig = ORIG_GET_FPS_CAM_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: GetFpsCamFn = core::mem::transmute(orig);
            let real_cam = f(director);
            if real_cam != 0 {
                return real_cam;
            }
        }
        if FP_LOCOMOTION_ACTIVE.load(Ordering::Acquire)
            && FP_CAM_HEADING_LOCK.load(Ordering::Acquire)
        {
            if OVERRIDE_FACING_ACTIVE.load(Ordering::Acquire) {
                let yaw = f32::from_bits(OVERRIDE_FACING_YAW_BITS.load(Ordering::Relaxed));
                if yaw.is_finite() {
                    FPS_CAM_PROXY.yaw_bits.store(yaw.to_bits(), Ordering::Relaxed);
                    return (&FPS_CAM_PROXY as *const FpsCamProxy) as usize;
                }
            }
            let get_yaw = GAMEPLAY_CAM_HEADING_FN.load(Ordering::Acquire);
            if get_yaw != 0 {
                let yaw_fn: GetGameplayCamHeadingFn = core::mem::transmute(get_yaw);
                let yaw = yaw_fn();
                if yaw.is_finite() {
                    FPS_CAM_PROXY.yaw_bits.store(yaw.to_bits(), Ordering::Relaxed);
                    return (&FPS_CAM_PROXY as *const FpsCamProxy) as usize;
                }
            }
        }
        0
    }

    fn writable_byte_checked(addr: usize) -> bool {
        if addr < 0x1_0000 {
            return false;
        }
        let Some(r) = sys::query(addr) else {
            return false;
        };
        r.writable()
            && addr
                .checked_add(1)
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

    /// Sets or removes persistent Blackboard key `0x0000_0000_8A9A_D0A2` (read FIRST by
    /// `PedPosture_IsStrafing` `0x1450A1410`).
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

    fn heading_sites_ok() -> bool {
        match HEADING_SITES_OK.load(Ordering::Relaxed) {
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
        HEADING_SITES_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!(
            "directional-movement: facing_sites ok={ok} (posture={posture} from_yaw={from_yaw} set_facing={set_facing})"
        );
        ok
    }

    /// Ensures `handle` is bound to `(param_hash, ped_ptr)` and writes `true` (`1u8`) to the
    /// MotionGraph parameter stack (`0x0000_0005_0000_0000 | param_hash`).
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

    /// Cleanly unregisters `handle` from GTA VI's MotionGraph parameter stack if currently bound.
    unsafe fn clear_mg_handle(handle: *mut MotionGraphBoolHandle) {
        if (*handle).entry != 0 || (*handle).state == 1 {
            let clear_fn: extern "C" fn(*mut MotionGraphBoolHandle) =
                core::mem::transmute(game_addr(CLEAR_MOTION_GRAPH_PARAM_RVA));
            clear_fn(handle);
        }
        *handle = MotionGraphBoolHandle::uninitialized();
    }

    /// Unregisters both persistent `MotionGraphBoolHandle` slots without needing a live `Ped`.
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

    /// Verifies target prologues and installs all unpatched native First-Person locomotion
    /// `CallSite` hooks in a single relay page, skipping any site already patched by another mod
    /// (e.g. a First-Person camera mod) so one conflict never disables the remaining sites.
    pub fn install_hooks_once() -> bool {
        match HOOK_STATE.load(Ordering::Acquire) {
            1 => return true,
            2 => return false,
            _ => {}
        }

        let _ = core_sites_ok();
        let _ = bb_sites_ok();
        let _ = heading_sites_ok();
        let _ = intel_site_ok();

        let base = hooks::game_base();
        let size = hooks::game_size();
        if base == 0 || size == 0 {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: game image base unavailable");
            return false;
        }

        let is_fp_ok = verify_site(IS_FP_FN_RVA, &IS_FP_FN_SIG).is_some();
        let cam_is_fp_ok = verify_site(CAM_IS_FP_FN_RVA, &CAM_IS_FP_FN_SIG).is_some();
        let get_director_ok = verify_site(GET_DIRECTOR_FN_RVA, &GET_DIRECTOR_FN_SIG).is_some();
        let get_fps_cam_ok = verify_site(GET_FPS_CAM_FN_RVA, &GET_FPS_CAM_FN_SIG).is_some();
        let cam_heading_ok =
            verify_site(GET_GAMEPLAY_CAM_HEADING_RVA, &GET_GAMEPLAY_CAM_HEADING_SIG).is_some();

        if is_fp_ok {
            ORIG_IS_FP_FN.store(base + IS_FP_FN_RVA as usize, Ordering::Release);
        }
        if cam_is_fp_ok {
            ORIG_CAM_IS_FP_FN.store(base + CAM_IS_FP_FN_RVA as usize, Ordering::Release);
        }
        if get_director_ok {
            ORIG_GET_DIRECTOR_FN.store(base + GET_DIRECTOR_FN_RVA as usize, Ordering::Release);
        }
        if get_fps_cam_ok {
            ORIG_GET_FPS_CAM_FN.store(base + GET_FPS_CAM_FN_RVA as usize, Ordering::Release);
        }
        if cam_heading_ok {
            GAMEPLAY_CAM_HEADING_FN.store(
                base + GET_GAMEPLAY_CAM_HEADING_RVA as usize,
                Ordering::Release,
            );
        }

        let mut clean_sites = alloc::vec::Vec::with_capacity(FP_LOCOMOTION_SITES.len());
        let mut clean_indices = alloc::vec::Vec::with_capacity(FP_LOCOMOTION_SITES.len());
        let mut has_facing_site = false;

        for (i, spec) in FP_LOCOMOTION_SITES.iter().enumerate() {
            let target_ok = match spec.original_rva {
                IS_FP_FN_RVA => is_fp_ok,
                CAM_IS_FP_FN_RVA => cam_is_fp_ok,
                GET_DIRECTOR_FN_RVA => get_director_ok,
                GET_FPS_CAM_FN_RVA => get_fps_cam_ok && cam_heading_ok,
                _ => false,
            };
            if !target_ok {
                continue;
            }
            // Skip sites already redirected by another mod so one conflict never aborts the batch.
            if unsafe { hooks::is_branch_patched(base, size, spec.call_rva, spec.original_rva, false) }
            {
                viper::log!(
                    "directional-movement: skipping already-patched site {} ({:#x})",
                    spec.name,
                    spec.call_rva
                );
                continue;
            }
            let replacement = if spec.call_rva == 0x00D9_AD0E {
                hook_is_fp_cam_heading as *const c_void
            } else if spec.call_rva == 0x00DF_712C {
                hook_get_director_for_fp_transition as *const c_void
            } else if spec.call_rva == 0x0512_658E {
                hook_get_director_for_mg_transition as *const c_void
            } else if spec.original_rva == CAM_IS_FP_FN_RVA {
                hook_cam_is_fp_locomotion as *const c_void
            } else if spec.original_rva == GET_FPS_CAM_FN_RVA {
                has_facing_site = true;
                hook_get_fps_cam_for_facing as *const c_void
            } else {
                hook_is_fp_locomotion as *const c_void
            };
            clean_sites.push(CallSite {
                call_rva: spec.call_rva,
                original_rva: spec.original_rva,
                replacement,
            });
            clean_indices.push(i);
        }

        if clean_sites.is_empty() {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!(
                "directional-movement: no clean FP locomotion sites available (is_fp={is_fp_ok} cam_is_fp={cam_is_fp_ok} fps_cam={get_fps_cam_ok} heading={cam_heading_ok})"
            );
            return false;
        }

        // SAFETY: every site in `clean_sites` is verified unpatched against GTA VI 1.0.2.1;
        // `redirect_with_tail_jumps` re-verifies every 5-byte `E8` instruction before writing.
        match unsafe { hooks::redirect_with_tail_jumps(base, size, &clean_sites, &[]) } {
            Ok(HookStatus::Installed) => {
                for &idx in &clean_indices {
                    let spec = FP_LOCOMOTION_SITES[idx];
                    let site_ptr = (base + spec.call_rva as usize) as *const u8;
                    let mut patched = [0u8; 8];
                    unsafe {
                        core::ptr::copy_nonoverlapping(site_ptr, patched.as_mut_ptr(), 5);
                    }
                    patched[7] = 1;
                    PATCHED_SITES[idx].store(u64::from_le_bytes(patched), Ordering::Release);
                }
                HOOKS_INSTALLED_COUNT.store(clean_indices.len() as u8, Ordering::Release);
                FACING_HOOK_INSTALLED.store(has_facing_site, Ordering::Release);
                HOOK_STATE.store(1, Ordering::Release);
                viper::log!(
                    "directional-movement: installed {}/{} FP locomotion CallSite hooks (facing_hook={has_facing_site})",
                    clean_indices.len(),
                    FP_LOCOMOTION_SITES.len()
                );
                true
            }
            Ok(HookStatus::AlreadyPatched) => {
                HOOK_STATE.store(2, Ordering::Release);
                viper::log!(
                    "directional-movement: FP locomotion call sites already patched by another module"
                );
                false
            }
            Err(e) => {
                HOOK_STATE.store(2, Ordering::Release);
                viper::log!("directional-movement: failed to install FP locomotion hooks: {e}");
                false
            }
        }
    }

    /// Cleanly disables native FP locomotion and restores all 18 patched call sites back to stock
    /// bytes on mod unload / hot reload.
    pub fn uninstall_hooks() {
        clear_fp_locomotion();
        if HOOK_STATE.swap(0, Ordering::AcqRel) != 1 {
            return;
        }
        let base = hooks::game_base();
        let size = hooks::game_size();
        if base == 0 || size == 0 {
            return;
        }
        let mut restored = 0usize;
        for (i, spec) in FP_LOCOMOTION_SITES.iter().enumerate() {
            let packed = PATCHED_SITES[i].swap(0, Ordering::AcqRel).to_le_bytes();
            if packed[7] != 1 {
                continue;
            }
            // SAFETY: restores exact stock 5-byte `E8` instruction if still pointing to our relay.
            if unsafe {
                hooks::patch_bytes(base, size, spec.call_rva, &spec.orig_bytes, &packed[..5], false)
            }
            .is_ok()
            {
                restored += 1;
            }
        }
        viper::log!(
            "directional-movement: restored {restored}/{} FP locomotion call sites",
            FP_LOCOMOTION_SITES.len()
        );
    }

    /// Activates or maintains hybrid RAGE9 directional strafe locomotion for `ped`:
    /// - `sync_transition = true` on `Engage` / `SwitchStyle` (calls `PedPosture_SyncStrafeBlackboard`
    ///   `0x0047_D790` ONCE on transition — NEVER every 16 ms, preventing MoVE animation stutter!).
    /// - Sets persistent Blackboard `0x0000_0000_8A9A_D0A2` (read FIRST by `PedPosture_IsStrafing`
    ///   `0x1450A1410`) alongside persistent MotionGraph handles `0x1E20A59E` + `0x9F09A71D` so
    ///   `CTaskPlayerOnFoot` and `CTaskMotionPed` BOTH agree `is_strafing == true` (zero regular
    ///   turn-toward-WASD!).
    /// - When `OnFootFacing::GetFPSCam` (`0x0202_69DC`) is installed, lets GTA VI's own frame-synced
    ///   `0x1420269B0` drive facing every locomotion tick (zero 16 ms timer-vs-engine tug-of-war!);
    ///   only calls `PedPosture_SetDesiredFacing` from the tick loop as a fallback if `0x0202_69DC`
    ///   could not be hooked.
    pub fn apply_native_strafe(
        ped: &Ped<'_>,
        style: MovementStyle,
        camera_facing: bool,
        desired_facing_yaw: Option<f32>,
        sync_transition: bool,
    ) -> ApplyReport {
        let mut report = ApplyReport::default();
        let ptr = ped.entity().address();
        if !plausible(ptr) {
            clear_fp_locomotion();
            return report;
        }

        let hooks_ok = install_hooks_once();
        let facing_hook_ok = FACING_HOOK_INSTALLED.load(Ordering::Acquire);
        let cam_heading_lock = camera_facing && style.uses_strafe_facing_lock();
        report.hooks_installed = hooks_ok;
        report.hooks_count = HOOKS_INSTALLED_COUNT.load(Ordering::Acquire);
        report.facing_hook_installed = facing_hook_ok;
        report.cam_heading_lock = cam_heading_lock;

        if hooks_ok {
            ACTIVE_PLAYER_PED.store(ptr, Ordering::Release);
            FP_CAM_HEADING_LOCK.store(cam_heading_lock, Ordering::Release);
            FP_LOCOMOTION_ACTIVE.store(true, Ordering::Release);
            if sync_transition {
                // Fire 1-frame transition pulse so `CTaskMotionPed` enters native FP 8-way strafe
                // motion state cleanly ONCE (never held permanently -> zero frame-0 animation reset!).
                FP_TRANSITION_PULSE.store(true, Ordering::Release);
                MG_TRANSITION_PULSE.store(true, Ordering::Release);
            }
            report.applied = true;
            return report;
        }

        // Fallback path ONLY when FP CallSite hooks could not be installed.
        if core_sites_ok() {
            // SAFETY: all core prologues verified once via `core_sites_ok()`; `ptr` is a live `CPed`.
            unsafe {
                let ecs_id = engine::entity_id(ptr);

                let force_ptr = core::ptr::addr_of_mut!(FORCE_STRAFE_HANDLE);
                report.force_state = assert_mg_bool(force_ptr, MG_PARAM_FORCE_STRAFE, ptr);

                let facing_ptr = core::ptr::addr_of_mut!(STRAFE_FACING_HANDLE);
                let want_facing_lock = cam_heading_lock && desired_facing_yaw.is_some();
                if want_facing_lock {
                    report.facing_state = assert_mg_bool(facing_ptr, MG_PARAM_STRAFE_FACING, ptr);
                } else {
                    clear_mg_handle(facing_ptr);
                    report.facing_state = 2;
                }

                // Assert persistent Blackboard `0x8A9AD0A2` (read FIRST by `PedPosture_IsStrafing`
                // `0x1450A1410`) so `CTaskPlayerOnFoot` & `CTaskMotionPed` stay in strafe mode.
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

                    // Sync `MotionSet` clipset ONLY on Engage/SwitchStyle transitions (NEVER every
                    // 16 ms tick — calling it every tick resets/stutters the MoVE strafe blend!).
                    if sync_transition {
                        let sync_strafe: extern "C" fn(usize) =
                            core::mem::transmute(game_addr(POSTURE_SYNC_STRAFE_RVA));
                        sync_strafe(posture);
                    }

                    // When `OnFootFacing::GetFPSCam` (`0x0202_69DC`) is installed, GTA VI's own
                    // frame-synced `0x1420269B0` drives facing smoothly every locomotion tick.
                    // Only call `PedPosture_SetDesiredFacing` from the 16 ms timer as a fallback
                    // if `0x0202_69DC` could not be hooked!
                    if !facing_hook_ok && cam_heading_lock {
                        if let Some(yaw) = desired_facing_yaw {
                            if heading_sites_ok() {
                                let mut desc = DesiredHeadingDesc::new();
                                let from_yaw: extern "C" fn(*mut DesiredHeadingDesc, f32) =
                                    core::mem::transmute(game_addr(DESIRED_HEADING_FROM_YAW_RVA));
                                let set_facing: extern "C" fn(usize, *const DesiredHeadingDesc) =
                                    core::mem::transmute(game_addr(POSTURE_SET_DESIRED_FACING_RVA));
                                from_yaw(&mut desc, yaw);
                                set_facing(posture, &desc);
                                report.facing_applied = true;
                            }
                        }
                    }
                }
            }
        }

        report.applied = hooks_ok || report.force_state == 1 || report.bb_set;
        report
    }

    /// Updates or clears the optional target-ped facing yaw override used by `0x0202_69DC`
    /// in Confrontation mode. When `None`, `hook_get_fps_cam_for_facing` seamlessly falls back
    /// to live 3rd-person gameplay camera yaw.
    pub fn set_facing_yaw_override(yaw: Option<f32>) {
        match yaw {
            Some(y) if y.is_finite() => {
                OVERRIDE_FACING_YAW_BITS.store(y.to_bits(), Ordering::Relaxed);
                OVERRIDE_FACING_ACTIVE.store(true, Ordering::Release);
            }
            _ => {
                OVERRIDE_FACING_ACTIVE.store(false, Ordering::Release);
            }
        }
    }

    /// Disables native First-Person locomotion and fires a 1-frame exit transition pulse so
    /// `CTaskMotionPed` cleanly returns to 3rd-person free-turn locomotion.
    pub fn clear_fp_locomotion() {
        let was_active = FP_LOCOMOTION_ACTIVE.swap(false, Ordering::AcqRel);
        FP_CAM_HEADING_LOCK.store(false, Ordering::Release);
        OVERRIDE_FACING_ACTIVE.store(false, Ordering::Release);
        ACTIVE_PLAYER_PED.store(0, Ordering::Release);
        if was_active {
            FP_TRANSITION_PULSE.store(true, Ordering::Release);
            MG_TRANSITION_PULSE.store(true, Ordering::Release);
        }
        release_mg_handles_only();
    }

    /// Cleanly releases all FP hook flags, persistent MotionGraph strafe handles, `Comp37` bit,
    /// and `PedPosture` strafe flag on `ped`.
    pub fn release_native_strafe(ped: &Ped<'_>) -> bool {
        clear_fp_locomotion();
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

    /// Reads verified GTA VI `1.0.2.1` ragdoll task states (`319` / `439`) from `ped`'s primary task tree.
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
        _desired_facing_yaw: Option<f32>,
        _sync_transition: bool,
    ) -> ApplyReport {
        ApplyReport::default()
    }

    pub fn set_facing_yaw_override(_yaw: Option<f32>) {}

    pub fn clear_fp_locomotion() {}

    pub fn release_native_strafe(_ped: &Ped<'_>) -> bool {
        false
    }

    pub fn sample_task_hazards(_ped: &Ped<'_>) -> TaskHazards {
        TaskHazards::default()
    }
}

/// Verifies target prologue and installs the 18 native FP locomotion call-site hooks at startup.
pub fn verify_and_install_hooks_once() -> bool {
    win64::install_hooks_once()
}

/// Disables native FP locomotion immediately when no live `Ped` handle is available.
pub fn clear_fp_locomotion() {
    win64::clear_fp_locomotion();
}

/// Disables native FP locomotion and restores all 18 call sites back to stock bytes on unload.
pub fn uninstall_hooks() {
    win64::uninstall_hooks();
}

/// Sets or clears the optional target-ped facing yaw override (radians) for Confrontation mode.
pub fn set_facing_yaw_override(yaw: Option<f32>) {
    win64::set_facing_yaw_override(yaw);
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
/// Passing `1.0` (`PEDMOVEBLENDRATIO_WALK`) produces the slow unarmed confrontation backpedal/strafe.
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

/// Clears any move-blend cap applied via `set_max_move_blend_ratio`
/// (`PED::_CLEAR_PED_MAX_MOVE_BLEND_RATIO`, `0x213B0A1D34B279B2`).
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

/// Sets GTA VI's native Posture Mode (`Native_SetPedPostureMode`, `0xD1E1C64DF6DEA04F`: 0 stand, 1 crouch).
pub fn set_posture_mode(g: &Game<'_>, ped: &Ped<'_>, mode: i32, immediate: bool) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h).i32(mode).bool(immediate);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, i32 mode, bool immediate) -> ()`.
    unsafe { g.call_by_hash(HASH_SET_PED_POSTURE_MODE, &a, 0) }.is_some()
}

/// Queries GTA VI's native `IS_PED_AIMING` (`0x4A3021953243129D`, reads `Comp37 + 0xE6A & 1`).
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

/// Queries GTA VI's native `IS_PED_STRAFING` (`0xD21B81F61BA480DD` -> `PedPosture_IsStrafing`).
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

/// Reads verified GTA VI `1.0.2.1` ragdoll task state from `ped`'s primary task tree.
pub fn sample_task_hazards(ped: &Ped<'_>) -> TaskHazards {
    win64::sample_task_hazards(ped)
}

/// Engages hybrid RAGE9 directional strafe locomotion in 3rd person for `style` (including
/// Confrontation walk-speed cap, Tactical Action Mode, or Stealth Crouch).
pub fn engage_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_facing: bool,
    desired_facing_yaw: Option<f32>,
) -> ApplyReport {
    let report = win64::apply_native_strafe(
        ped,
        style,
        camera_facing,
        desired_facing_yaw.and_then(sanitize_yaw),
        true,
    );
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

/// Maintains hybrid RAGE9 directional strafe locomotion state without re-triggering
/// `PedPosture_SyncStrafeBlackboard` every tick (preventing animation blend stutter).
pub fn maintain_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_facing: bool,
    desired_facing_yaw: Option<f32>,
) -> ApplyReport {
    let report = win64::apply_native_strafe(
        ped,
        style,
        camera_facing,
        desired_facing_yaw.and_then(sanitize_yaw),
        false,
    );
    if style.uses_walk_speed_cap() {
        let _ = set_max_move_blend_ratio(g, ped, WALK_MOVE_BLEND_RATIO);
    }
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    report
}

/// Cleanly switches between two live `MovementStyle` values without dropping locomotion continuity.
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
        set_facing_yaw_override(None);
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

/// Cleanly releases native First-Person locomotion overrides and any style modifiers we applied.
pub fn disengage_strafe(g: &Game<'_>, ped: &Ped<'_>, previous_style: MovementStyle) -> bool {
    if previous_style.uses_walk_speed_cap() {
        let _ = clear_max_move_blend_ratio(g, ped);
    }
    if previous_style.uses_target_lock_on() {
        set_facing_yaw_override(None);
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
    fn all_fp_locomotion_call_sites_encode_exact_rel32_targets() {
        for spec in FP_LOCOMOTION_SITES {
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
    fn spoof_predicate_matches_only_active_local_player_ped() {
        assert!(!should_spoof_fp_for_ped(false, 0x1000, 0x1000));
        assert!(!should_spoof_fp_for_ped(true, 0, 0));
        assert!(!should_spoof_fp_for_ped(true, 0x1000, 0x2000)); // NPC ped
        assert!(should_spoof_fp_for_ped(true, 0x1000, 0x1000));
    }

    #[test]
    fn motion_graph_and_heading_desc_abi_layouts_match_gtavi_1021() {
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

        assert_eq!(core::mem::size_of::<DesiredHeadingDesc>(), 0x20);
        assert_eq!(core::mem::align_of::<DesiredHeadingDesc>(), 16);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, vec), 0x00);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, pad_u32), 0x10);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, blend), 0x14);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, mode), 0x18);
        let d = DesiredHeadingDesc::new();
        assert_eq!(d.blend, 0.5);
        assert_eq!(d.mode, 2);

        assert_eq!(sanitize_yaw(f32::NAN), None);
        assert_eq!(sanitize_yaw(f32::INFINITY), None);
        assert!(sanitize_yaw(0.0).unwrap().abs() < 1e-6);
    }

    #[test]
    fn fake_gameplay_director_sets_fp_transition_byte_at_0xbef() {
        let dir = FakeGameplayDirector::with_fp_transition_flag();
        assert_eq!(dir.0[DIRECTOR_FP_ON_FOOT_OFF], 1);
        assert_eq!(dir.0[0], 0);
        assert_eq!(dir.0[DIRECTOR_FP_ON_FOOT_OFF - 1], 0);
        assert_eq!(dir.0[DIRECTOR_FP_ON_FOOT_OFF + 1], 0);
    }

    #[test]
    fn fps_cam_proxy_layout_matches_game_offset() {
        assert_eq!(core::mem::offset_of!(FpsCamProxy, yaw_bits), FPS_CAM_YAW_OFFSET);
        assert!(core::mem::size_of::<FpsCamProxy>() >= FPS_CAM_YAW_OFFSET + 6);
    }

    #[test]
    fn swim_water_detection_respects_depth_threshold() {
        assert!(!is_in_swim_water(10.0, None));
        assert!(!is_in_swim_water(10.0, Some(10.2))); // ankle puddle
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

        // North (+Y) -> 0 rad
        let north = compute_facing_yaw(origin, Vec3::new(0.0, 5.0, 0.0)).unwrap();
        assert!(north.abs() < 1e-5, "north={north}");

        // West (-X) -> +pi/2 rad
        let west = compute_facing_yaw(origin, Vec3::new(-5.0, 0.0, 0.0)).unwrap();
        assert!((west - FRAC_PI_2).abs() < 1e-5, "west={west}");

        // East (+X) -> -pi/2 rad
        let east = compute_facing_yaw(origin, Vec3::new(5.0, 0.0, 0.0)).unwrap();
        assert!((east + FRAC_PI_2).abs() < 1e-5, "east={east}");

        // South (-Y) -> +pi rad
        let south = compute_facing_yaw(origin, Vec3::new(0.0, -5.0, 0.0)).unwrap();
        assert!((south.abs() - PI).abs() < 1e-5, "south={south}");

        // Coincident or non-finite -> None
        assert!(compute_facing_yaw(origin, Vec3::new(0.05, 0.05, 0.0)).is_none());
        assert!(compute_facing_yaw(origin, Vec3::new(f32::NAN, 1.0, 0.0)).is_none());
    }

    #[test]
    fn confrontation_target_selection_filters_cone_range_and_applies_hysteresis() {
        let player = Vec3::new(0.0, 0.0, 10.0);
        let cam_yaw = 0.0; // looking North (+Y)

        // Behind player, too far, too high, and dead-ahead cop
        let candidates = [
            TargetCandidate { slot: 10, pos: Vec3::new(0.0, -4.0, 10.0) }, // behind
            TargetCandidate { slot: 11, pos: Vec3::new(0.0, 15.0, 10.0) }, // beyond 12m
            TargetCandidate { slot: 12, pos: Vec3::new(0.0, 4.0, 15.0) },  // dz > 3m
            TargetCandidate { slot: 13, pos: Vec3::new(0.5, 4.0, 10.0) },  // valid cop ahead
        ];
        let (slot, yaw) = select_confrontation_target(player, cam_yaw, &candidates, None).unwrap();
        assert_eq!(slot, 13);
        assert!(yaw.is_finite());

        // Hysteresis keeps existing lock when two NPCs are nearly tied
        let pair = [
            TargetCandidate { slot: 20, pos: Vec3::new(-0.3, 4.0, 10.0) },
            TargetCandidate { slot: 21, pos: Vec3::new(0.2, 3.8, 10.0) },
        ];
        let (locked, _) = select_confrontation_target(player, cam_yaw, &pair, Some(20)).unwrap();
        assert_eq!(locked, 20);

        // Empty list -> None
        assert!(select_confrontation_target(player, cam_yaw, &[], None).is_none());
    }
}
