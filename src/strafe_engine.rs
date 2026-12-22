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

use viper::{Game, Ped};
use viper_rt::command::Args;

use crate::config::MovementStyle;

/// Verified GTA VI `1.0.2.1` native hashes.
pub const HASH_SET_PED_USING_ACTION_MODE: u64 = 0xBFAF_3D96_80FA_F84A;
pub const HASH_SET_PED_POSTURE_MODE: u64 = 0xD1E1_C64D_F6DE_A04F;
pub const HASH_IS_PED_AIMING: u64 = 0x4A30_2195_3243_129D;
pub const HASH_IS_PED_STRAFING: u64 = 0xD21B_81F6_1BA4_80DD;

/// Posture mode values accepted by `Native_SetPedPostureMode` (`0xD1E1_C64D_F6DE_A04F`).
pub const POSTURE_STANDING: i32 = 0;
pub const POSTURE_CROUCHING: i32 = 1;

/// Minimum water depth (m) above the ped's root Z that counts as swimming / wading deep enough
/// to auto-yield directional strafe.
pub const SWIM_WATER_DEPTH_M: f32 = 0.60;

/// Verified GTA VI `1.0.2.1` RVAs for the hooked native First-Person locomotion query targets.
pub const IS_FP_FN_RVA: u32 = 0x0527_F5C0;
pub const CAM_IS_FP_FN_RVA: u32 = 0x0507_3AD0;
pub const GET_FPS_CAM_FN_RVA: u32 = 0x00D9_B440;
pub const GET_GAMEPLAY_CAM_HEADING_RVA: u32 = 0x00BE_3690;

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

/// All 27 verified GTA VI `1.0.2.1` First-Person locomotion call sites across
/// `CTaskPlayerOnFoot`, `CTaskMotionPed`, `PedPosture`, and `MotionSet`.
pub const FP_LOCOMOTION_SITES: [CallSiteSpec; 27] = [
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
];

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

/// Diagnostic snapshot returned by `engage_strafe` / `maintain_strafe` for logging & verification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied: bool,
    pub hooks_installed: bool,
    pub cam_heading_lock: bool,
}

/// Verified GTA VI `1.0.2.1` task hazards sampled from primary task tree (`INTEL_TREE +0x650`).
///
/// Only 100%-verified GTA VI `1.0.2.1` task type IDs are included (`319 = TASK_RAGDOLL`,
/// `439 = CTask439NMWrapper`) — unverified GTA V IDs are never used to avoid false-positive yields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskHazards {
    pub ragdolled: bool,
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
    use core::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
    use viper::Ped;
    use viper_rt::engine;
    use viper_rt::hooks::{self, CallSite, HookStatus};
    use viper_rt::layout::game::{self as gl, task_tree as tt};
    use viper_rt::link::game_addr;
    use viper_rt::sys;

    use crate::config::MovementStyle;
    use crate::strafe_engine::{
        should_spoof_fp_for_ped, ApplyReport, FpsCamProxy, TaskHazards, CAM_IS_FP_FN_RVA,
        FP_LOCOMOTION_SITES, GET_FPS_CAM_FN_RVA, GET_GAMEPLAY_CAM_HEADING_RVA, IS_FP_FN_RVA,
    };

    const IS_FP_FN_SIG: [u8; 16] = [
        0x48, 0x39, 0x0D, 0x09, 0xEA, 0xDA, 0x04, 0x74, 0x03, 0x31, 0xC0, 0xC3, 0x0F, 0xB6, 0xCA,
        0x41,
    ];
    const CAM_IS_FP_FN_SIG: [u8; 16] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x44, 0x89, 0xC3, 0x89, 0xCE, 0x84, 0xD2, 0x74,
        0x44,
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
    type GetFpsCamFn = unsafe extern "C" fn(usize) -> usize;
    type GetGameplayCamHeadingFn = unsafe extern "C" fn() -> f32;

    // Live atomic control flags read on the game thread by the 27 locomotion call-site hooks.
    static FP_LOCOMOTION_ACTIVE: AtomicBool = AtomicBool::new(false);
    static FP_CAM_HEADING_LOCK: AtomicBool = AtomicBool::new(false);
    static ACTIVE_PLAYER_PED: AtomicUsize = AtomicUsize::new(0);

    // Original target addresses cached before installing call-site redirects.
    static ORIG_IS_FP_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_CAM_IS_FP_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_GET_FPS_CAM_FN: AtomicUsize = AtomicUsize::new(0);
    static GAMEPLAY_CAM_HEADING_FN: AtomicUsize = AtomicUsize::new(0);

    // Read-only FP camera proxy populated with live 3P gameplay camera yaw for `0x1420269B0`.
    static FPS_CAM_PROXY: FpsCamProxy = FpsCamProxy::new();

    // Hook lifecycle state: 0 = uninitialized, 1 = installed, 2 = failed/unavailable.
    static HOOK_STATE: AtomicU8 = AtomicU8::new(0);
    static INTEL_SITE_OK: AtomicU8 = AtomicU8::new(0);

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

    /// Verifies target prologue and installs all 18 native First-Person locomotion `CallSite` hooks.
    pub fn install_hooks_once() -> bool {
        match HOOK_STATE.load(Ordering::Acquire) {
            1 => return true,
            2 => return false,
            _ => {}
        }

        let _ = intel_site_ok();

        let base = hooks::game_base();
        let size = hooks::game_size();
        if base == 0 || size == 0 {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: game image base unavailable");
            return false;
        }

        if verify_site(IS_FP_FN_RVA, &IS_FP_FN_SIG).is_none() {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: IsFirstPersonShooterModeEnabledForPlayer prologue mismatch");
            return false;
        }
        if verify_site(CAM_IS_FP_FN_RVA, &CAM_IS_FP_FN_SIG).is_none() {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: camInterface::IsFirstPerson prologue mismatch");
            return false;
        }
        if verify_site(GET_FPS_CAM_FN_RVA, &GET_FPS_CAM_FN_SIG).is_none() {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: GetFirstPersonShooterCamera prologue mismatch");
            return false;
        }
        if verify_site(GET_GAMEPLAY_CAM_HEADING_RVA, &GET_GAMEPLAY_CAM_HEADING_SIG).is_none() {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!("directional-movement: GetGameplayCamHeading prologue mismatch");
            return false;
        }

        ORIG_IS_FP_FN.store(base + IS_FP_FN_RVA as usize, Ordering::Release);
        ORIG_CAM_IS_FP_FN.store(base + CAM_IS_FP_FN_RVA as usize, Ordering::Release);
        ORIG_GET_FPS_CAM_FN.store(base + GET_FPS_CAM_FN_RVA as usize, Ordering::Release);
        GAMEPLAY_CAM_HEADING_FN.store(
            base + GET_GAMEPLAY_CAM_HEADING_RVA as usize,
            Ordering::Release,
        );

        let mut sites = [CallSite {
            call_rva: 0,
            original_rva: 0,
            replacement: core::ptr::null(),
        }; FP_LOCOMOTION_SITES.len()];
        for (i, spec) in FP_LOCOMOTION_SITES.iter().enumerate() {
            let replacement = if spec.call_rva == 0x00D9_AD0E {
                hook_is_fp_cam_heading as *const c_void
            } else if spec.original_rva == CAM_IS_FP_FN_RVA {
                hook_cam_is_fp_locomotion as *const c_void
            } else if spec.original_rva == GET_FPS_CAM_FN_RVA {
                hook_get_fps_cam_for_facing as *const c_void
            } else {
                hook_is_fp_locomotion as *const c_void
            };
            sites[i] = CallSite {
                call_rva: spec.call_rva,
                original_rva: spec.original_rva,
                replacement,
            };
        }

        // SAFETY: all 18 call sites and the target prologue are verified against GTA VI 1.0.2.1;
        // `redirect_with_tail_jumps` re-verifies every 5-byte `E8` instruction before writing.
        match unsafe { hooks::redirect_with_tail_jumps(base, size, &sites, &[]) } {
            Ok(HookStatus::Installed) => {
                for (i, spec) in FP_LOCOMOTION_SITES.iter().enumerate() {
                    let site_ptr = (base + spec.call_rva as usize) as *const u8;
                    let mut patched = [0u8; 8];
                    unsafe {
                        core::ptr::copy_nonoverlapping(site_ptr, patched.as_mut_ptr(), 5);
                    }
                    patched[7] = 1;
                    PATCHED_SITES[i].store(u64::from_le_bytes(patched), Ordering::Release);
                }
                HOOK_STATE.store(1, Ordering::Release);
                viper::log!(
                    "directional-movement: installed all {} native FP locomotion + CTaskMotionPed + MotionSet CallSite hooks cleanly",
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

    /// Activates or updates native First-Person locomotion for `ped` (while keeping 3rd-person camera).
    pub fn apply_native_strafe(
        ped: &Ped<'_>,
        style: MovementStyle,
        camera_facing: bool,
    ) -> ApplyReport {
        let ptr = ped.entity().address();
        if !plausible(ptr) || !install_hooks_once() {
            clear_fp_locomotion();
            return ApplyReport::default();
        }
        let cam_heading_lock = camera_facing && style.uses_strafe_facing_lock();
        ACTIVE_PLAYER_PED.store(ptr, Ordering::Release);
        FP_CAM_HEADING_LOCK.store(cam_heading_lock, Ordering::Release);
        FP_LOCOMOTION_ACTIVE.store(true, Ordering::Release);

        ApplyReport {
            applied: true,
            hooks_installed: true,
            cam_heading_lock,
        }
    }

    /// Disables native First-Person locomotion immediately without needing a live `Ped` handle.
    pub fn clear_fp_locomotion() {
        FP_LOCOMOTION_ACTIVE.store(false, Ordering::Release);
        FP_CAM_HEADING_LOCK.store(false, Ordering::Release);
        ACTIVE_PLAYER_PED.store(0, Ordering::Release);
    }

    /// Cleanly releases native First-Person locomotion overrides on `ped`.
    pub fn release_native_strafe(_ped: &Ped<'_>) -> bool {
        clear_fp_locomotion();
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
    ) -> ApplyReport {
        ApplyReport::default()
    }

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

/// Sets or clears GTA VI's native Action Mode (`Native_SetPedUsingActionMode`, `0xBFAF3D9680FAF84A`).
pub fn set_action_mode(g: &Game<'_>, ped: &Ped<'_>, on: bool) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h).bool(on);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped, bool on) -> ()`.
    unsafe { g.call_by_hash(HASH_SET_PED_USING_ACTION_MODE, &a, 0) }.is_some()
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

/// Engages native First-Person locomotion in 3rd person for `style` (including Tactical Action Mode
/// or Stealth Crouch).
pub fn engage_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_facing: bool,
) -> ApplyReport {
    let report = win64::apply_native_strafe(ped, style, camera_facing);
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    if style.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_CROUCHING, false);
    }
    report
}

/// Maintains native First-Person locomotion state (keeps active ped pointer & camera-facing flag
/// synced, and maintains Action Mode for Tactical style).
pub fn maintain_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_facing: bool,
) -> ApplyReport {
    let report = win64::apply_native_strafe(ped, style, camera_facing);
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
) -> ApplyReport {
    if from.uses_action_mode() && !to.uses_action_mode() {
        let _ = set_action_mode(g, ped, false);
    }
    if from.uses_stealth_crouch() && !to.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_STANDING, false);
    }
    engage_strafe(g, ped, to, camera_facing)
}

/// Cleanly releases native First-Person locomotion overrides and any style modifiers we applied.
pub fn disengage_strafe(g: &Game<'_>, ped: &Ped<'_>, previous_style: MovementStyle) -> bool {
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
}
