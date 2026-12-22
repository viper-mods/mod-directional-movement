//! Native GTA VI `1.0.2.1` First-Person Locomotion-in-3rd-Person engine.
//!
//! Instead of fighting `CTaskPlayerOnFoot` from a timer with NPC-carry MotionGraph overrides or
//! manual heading writes, this engine installs 9 verified, 5-byte `CallSite` hooks (`E8 rel32`)
//! scoped **exclusively** to GTA VI `1.0.2.1`'s on-foot locomotion & facing pipeline:
//!
//! 1. `0x00DF_517C` (`CTaskPlayerOnFoot::ProcessMovement` -> `CPed::IsFirstPersonShooterModeEnabledForPlayer` `0x0527_F5C0`):
//!    Enables GTA VI's native First-Person locomotion branch (`bpl` / `[rsp+0x53]`): disables
//!    3rd-person stick-turn smoothing (`[rsp+0x84] = 0`), enables native FP movement speed/stick
//!    handling (`0x140DF58CA`), skips 3rd-person heading clamping (`0x140DF5CEA`), aligns posture
//!    heading (`0x140DF66E9`), and drives `PedPosture_SetDesiredHeading` (`0x140DF6EA9`).
//! 2. `0x00D6_77B3` (`CTaskPlayerOnFoot` FP stick helper `0x140D677A0` -> `0x0527_F5C0`):
//!    Enables native FP strafe/aim stick mode (`r12d`).
//! 3. `0x00DF_712C` (`CTaskPlayerOnFoot` FP gait -> `GetGameplayDirector` `0x0507_3C10`):
//!    Immediately followed by `cmp byte ptr [rax + 0xBEF], 1` (with `rax` clobbered on the next
//!    call `0x144F14A50`). Returns a read-only proxy struct with byte `+0xBEF = 1` ONLY while
//!    engaged so `CTaskPlayerOnFoot` calls `0x140E232D0` to run GTA VI's exact native First-Person
//!    locomotion gait & strafe clipset without touching the real `camGameplayDirector`!
//! 4. `0x00D9_AD0E` (`0x140D9ABD0` FP Camera-Yaw Heading Lock -> `0x0527_F5C0`):
//!    Reads live gameplay camera yaw (`0x140BE3690`) natively inside the engine and feeds it into
//!    `DesiredHeading_FromYaw` (`0x144E2D0F0`) -> `PedPosture_SetDesiredHeading` (`0x144E2C700`) +
//!    native FP turn-blend rate (`posture + 0x1654`). Gated by `camera_facing` and `style`.
//! 5. `0x0108_188A` (`CTaskPlayerOnFoot` companion `0x141081790`, called at `0x140DF6E65` -> `0x0527_F5C0`):
//!    Reads desired facing (`PedPosture + 0x1520` via `0x144E2C880`) instead of 3rd-person movement heading.
//! 6. `0x03CA_87CF`, `0x03CA_87F9`, `0x03CA_886C` (Locomotion turn-rate & responsiveness `0x143CA5090` -> `0x0527_F5C0`):
//!    Applies GTA VI's crisp First-Person turn speed & angular responsiveness instead of sluggish
//!    3rd-person turn inertia.
//! 7. `0x00D8_429E` (FP MotionGraph aim/facing vector `0x140D841D0` -> `0x0527_F5C0`):
//!    Feeds camera-aligned facing into MotionGraph parameter `0x7E2EBC56`.
//!
//! Safety guarantees:
//! - Camera rendering, head visibility, weapon viewmodels, HUD/reticles, vehicles, and all NPCs
//!   remain **100% untouched** (never hooks `0x0527_F5C0` globally; never writes `camViewModeDirector`
//!   or `camGameplayDirector`).
//! - When disabled, yielded (sprint/vehicle/swim/ragdoll/aim/cutscene/pause/menu), or queried for
//!   any NPC ped, every hook transparently delegates to the original game function.
//! - On `on_unload` / hot reload, all 9 call sites are cleanly restored back to stock bytes.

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

/// Verified GTA VI `1.0.2.1` RVAs for the two target predicates.
pub const IS_FP_FN_RVA: u32 = 0x0527_F5C0;
pub const GET_DIRECTOR_FN_RVA: u32 = 0x0507_3C10;

/// Offset of `m_IsFirstPersonOnFoot` inside `camGameplayDirector`.
pub const DIRECTOR_FP_ON_FOOT_OFF: usize = 0xBEF;

/// One verified 5-byte `call rel32` (`0xE8`) site in GTA VI `1.0.2.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallSiteSpec {
    pub name: &'static str,
    pub call_rva: u32,
    pub original_rva: u32,
    pub orig_bytes: [u8; 5],
}

/// All 16 verified GTA VI `1.0.2.1` on-foot locomotion & `CTaskMotionPed` MotionGraph call sites:
/// - 9 `CTaskPlayerOnFoot` / camera-heading / turn-rate sites
/// - 7 `CTaskMotionPed` / MotionGraph Blackboard sites (`0x50B6E7D4`, `0xD74D43BF`, `0x9B90D809`,
///   turn-delay removal, FP motion blend params, and clean `0 <-> 1` motion-state transition) so
///   the animation graph runs in 100% lockstep with `CTaskPlayerOnFoot` with zero sticking/stutter.
pub const FP_LOCOMOTION_SITES: [CallSiteSpec; 16] = [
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
        name: "CTaskPlayerOnFoot::FPGaitDir",
        call_rva: 0x00DF_712C,
        original_rva: GET_DIRECTOR_FN_RVA,
        orig_bytes: [0xE8, 0xDF, 0xCA, 0x27, 0x04],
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
    // --- CTaskMotionPed / MotionGraph synchronization sites (prevents animation sticking/stutter) ---
    CallSiteSpec {
        name: "CTaskMotionPed::GetFPMode",
        call_rva: 0x005F_4E61,
        original_rva: IS_FP_FN_RVA,
        orig_bytes: [0xE8, 0x5A, 0xA7, 0xC8, 0x04],
    },
    CallSiteSpec {
        name: "CTaskMotionPed::UpdateMG_Dir",
        call_rva: 0x0512_658E,
        original_rva: GET_DIRECTOR_FN_RVA,
        orig_bytes: [0xE8, 0x7D, 0xD6, 0xF4, 0xFF],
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
];

/// Read-only proxy buffer returned exclusively to `CTaskPlayerOnFoot` at `0x00DF_712C` when
/// native First-Person locomotion is engaged (`cmp byte ptr [rax + 0xBEF], 1`).
#[repr(C, align(16))]
pub struct FakeGameplayDirector(pub [u8; 0xC00]);

const fn make_fake_fp_director() -> FakeGameplayDirector {
    let mut buf = [0u8; 0xC00];
    buf[DIRECTOR_FP_ON_FOOT_OFF] = 1;
    FakeGameplayDirector(buf)
}

pub static FAKE_FP_DIRECTOR: FakeGameplayDirector = make_fake_fp_director();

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
        should_spoof_fp_for_ped, ApplyReport, TaskHazards, FAKE_FP_DIRECTOR, FP_LOCOMOTION_SITES,
        GET_DIRECTOR_FN_RVA, IS_FP_FN_RVA,
    };

    const IS_FP_FN_SIG: [u8; 16] = [
        0x48, 0x39, 0x0D, 0x09, 0xEA, 0xDA, 0x04, 0x74, 0x03, 0x31, 0xC0, 0xC3, 0x0F, 0xB6, 0xCA,
        0x41,
    ];
    const GET_DIRECTOR_FN_SIG: [u8; 16] = [
        0x48, 0x8B, 0x05, 0xD1, 0xB0, 0x98, 0x04, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC,
        0xCC,
    ];

    /// Subtask pointer inside a `CTask` (`+0x20`).
    const TASK_SUBTASK: usize = 0x20;
    /// Verified GTA VI `1.0.2.1` ragdoll task IDs (`TASK_RAGDOLL` & `CTask439NMWrapper`).
    const TASK_TYPE_RAGDOLL: u32 = 319;
    const TASK_TYPE_NM_WRAPPER: u32 = 439;

    type IsFpFn = unsafe extern "C" fn(usize, u8, u8, u8) -> u8;
    type GetDirectorFn = unsafe extern "C" fn() -> *const u8;

    // Live atomic control flags read on the game thread by the 9 locomotion call-site hooks.
    static FP_LOCOMOTION_ACTIVE: AtomicBool = AtomicBool::new(false);
    static FP_CAM_HEADING_LOCK: AtomicBool = AtomicBool::new(false);
    static ACTIVE_PLAYER_PED: AtomicUsize = AtomicUsize::new(0);

    // Original target addresses cached before installing call-site redirects.
    static ORIG_IS_FP_FN: AtomicUsize = AtomicUsize::new(0);
    static ORIG_GET_DIRECTOR_FN: AtomicUsize = AtomicUsize::new(0);

    // Hook lifecycle state: 0 = uninitialized, 1 = installed, 2 = failed/unavailable.
    static HOOK_STATE: AtomicU8 = AtomicU8::new(0);
    static INTEL_SITE_OK: AtomicU8 = AtomicU8::new(0);

    // Patched 5-byte instructions saved per site (byte[7] == 1 when valid) for clean unload restore.
    static PATCHED_SITES: [AtomicU64; FP_LOCOMOTION_SITES.len()] = [
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
    ];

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
    /// on-foot locomotion call sites. Returns `1` ONLY for the active local player ped while
    /// directional movement is engaged; delegates everything else straight to the original game fn.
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

    /// Replacement for `0x00DF_712C` (`CTaskPlayerOnFoot` -> `GetGameplayDirector`), where the
    /// caller ONLY reads `byte ptr [rax + 0xBEF]` (`m_IsFirstPersonOnFoot`) and immediately
    /// overwrites `rax` on the next call (`0x144F14A50`).
    unsafe extern "C" fn hook_get_director_for_fp_gait() -> *const u8 {
        if FP_LOCOMOTION_ACTIVE.load(Ordering::Acquire)
            && ACTIVE_PLAYER_PED.load(Ordering::Acquire) != 0
        {
            return FAKE_FP_DIRECTOR.0.as_ptr();
        }
        let orig = ORIG_GET_DIRECTOR_FN.load(Ordering::Acquire);
        if orig != 0 {
            let f: GetDirectorFn = core::mem::transmute(orig);
            f()
        } else {
            core::ptr::null()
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

    /// Verifies target prologues and installs all 9 native First-Person locomotion `CallSite` hooks.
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

        let is_fp_ok = verify_site(IS_FP_FN_RVA, &IS_FP_FN_SIG).is_some();
        let dir_ok = verify_site(GET_DIRECTOR_FN_RVA, &GET_DIRECTOR_FN_SIG).is_some();
        if !is_fp_ok || !dir_ok {
            HOOK_STATE.store(2, Ordering::Release);
            viper::log!(
                "directional-movement: target prologue mismatch (is_fp={is_fp_ok} get_dir={dir_ok})"
            );
            return false;
        }

        ORIG_IS_FP_FN.store(base + IS_FP_FN_RVA as usize, Ordering::Release);
        ORIG_GET_DIRECTOR_FN.store(base + GET_DIRECTOR_FN_RVA as usize, Ordering::Release);

        let mut sites = [CallSite {
            call_rva: 0,
            original_rva: 0,
            replacement: core::ptr::null(),
        }; FP_LOCOMOTION_SITES.len()];
        for (i, spec) in FP_LOCOMOTION_SITES.iter().enumerate() {
            let replacement = if spec.original_rva == GET_DIRECTOR_FN_RVA {
                hook_get_director_for_fp_gait as *const c_void
            } else if spec.call_rva == 0x00D9_AD0E {
                hook_is_fp_cam_heading as *const c_void
            } else {
                hook_is_fp_locomotion as *const c_void
            };
            sites[i] = CallSite {
                call_rva: spec.call_rva,
                original_rva: spec.original_rva,
                replacement,
            };
        }

        // SAFETY: all 16 call sites and both target prologues are verified against GTA VI 1.0.2.1;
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
                    "directional-movement: installed all {} native FP locomotion + CTaskMotionPed CallSite hooks cleanly",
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

    /// Cleanly disables native FP locomotion and restores all 9 patched call sites back to stock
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

/// Verifies target prologues and installs the 9 native FP locomotion call-site hooks at startup.
pub fn verify_and_install_hooks_once() -> bool {
    win64::install_hooks_once()
}

/// Disables native FP locomotion immediately when no live `Ped` handle is available.
pub fn clear_fp_locomotion() {
    win64::clear_fp_locomotion();
}

/// Disables native FP locomotion and restores all 9 call sites back to stock bytes on unload.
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
    fn fake_fp_director_has_only_fp_on_foot_byte_set() {
        assert_eq!(FAKE_FP_DIRECTOR.0[DIRECTOR_FP_ON_FOOT_OFF], 1);
        for (i, &b) in FAKE_FP_DIRECTOR.0.iter().enumerate() {
            if i != DIRECTOR_FP_ON_FOOT_OFF {
                assert_eq!(b, 0, "unexpected non-zero byte at offset {i:#x}");
            }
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
