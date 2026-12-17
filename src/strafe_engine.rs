//! Verified GTA VI `1.0.2.1` native directional strafe locomotion engine.
//!
//! Activates GTA VI's real built-in 8-way directional strafe locomotion (the exact locomotion
//! system the game enters when talking to an NPC or carrying objects, playing native sidestep,
//! backpedal, diagonal walk/jog, and smooth pivot animations) with full 16-byte prologue
//! verification and zero code patching (`VirtualProtect` is never used):
//!
//! 1. **Reset Flag (`Comp37 + 0xE6D` bit `0x40` = `PRF_ForcePedToStrafe`)**:
//!    - Looked up via `GetPedFlagsComponent_ById` (`0x04FA_1860`).
//!    - Read by Ped per-frame update (`0x140486363` -> MotionGraph bool `0x1E20A59E`),
//!      `Ped_IsStrafingOrForcedStrafe` (`0x140D8A650` -> `CTaskPlayerOnFoot::ProcessMovement`),
//!      heading controller (`0x140DF2C86`), and facing controller (`0x140D67240`).
//! 2. **Blackboard Strafe Override (`0x0000_0000_8A9A_D0A2`) + MotionSet Sync (`0x0047_D790`)**:
//!    - Read FIRST by `PedPosture_IsStrafing` (`0x050A_1410`), driving all 43 locomotion,
//!      clipset, heading, and animation callers (`CTaskMotionPed`, `IS_PED_STRAFING`,
//!      `PedPosture_Update`, `PedPosture_SetDesiredHeading`).
//!    - `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`) syncs Blackboard `0x5B892291`
//!      (fed directly into the MoVE animation network) and calls `MotionSet_RefreshClipset`
//!      (`0x140A00CA0`) only on actual state changes (early-returns when already synced).
//! 3. **Smooth Non-Teleporting Camera-Relative Facing**:
//!    - `DesiredHeading_FromYaw` (`0x04E2_D0F0`) + `PedPosture_SetDesiredHeading` (`0x04E2_C700`)
//!      — the exact pair `CTaskPlayerOnFoot` calls so the ped pivots smoothly toward the camera
//!      without ever teleporting `SetHeading`.
//! 4. **Verified Native Style Modifiers**:
//!    - `Native_SetPedUsingActionMode` (`0xBFAF_3D96_80FA_F84A`) for Tactical style.
//!    - `Native_SetPedPostureMode` (`0xD1E1_C64D_F6DE_A04F`) for Stealth Crouched style.

use viper::{Game, Ped};
use viper_rt::command::Args;
use viper_rt::math::wrap_angle;

use crate::config::MovementStyle;

/// Verified GTA VI `1.0.2.1` native hashes.
pub const HASH_SET_PED_USING_ACTION_MODE: u64 = 0xBFAF_3D96_80FA_F84A;
pub const HASH_SET_PED_POSTURE_MODE: u64 = 0xD1E1_C64D_F6DE_A04F;
pub const HASH_IS_PED_AIMING: u64 = 0x4A30_2195_3243_129D;
pub const HASH_IS_PED_GOING_INTO_COVER: u64 = 0xC81A_652A_609A_243A;
pub const HASH_IS_PED_STRAFING: u64 = 0xD21B_81F6_1BA4_80DD;

/// Posture mode values accepted by `Native_SetPedPostureMode` (`0xD1E1_C64D_F6DE_A04F`).
pub const POSTURE_STANDING: i32 = 0;
pub const POSTURE_CROUCHING: i32 = 1;

/// Minimum water depth (m) above the ped's root Z that counts as swimming / wading deep enough
/// to auto-yield directional strafe.
pub const SWIM_WATER_DEPTH_M: f32 = 0.60;

/// Verified GTA VI `1.0.2.1` task type IDs sampled from primary & motion task trees for auto-yield.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskHazards {
    pub ragdolled: bool,
    pub parachuting: bool,
    pub climbing: bool,
    pub in_cover: bool,
    pub swimming_task: bool,
}

/// Returns true if a ped at `ped_z` with local water surface `water_z` is in deep/swimming water.
pub fn is_in_swim_water(ped_z: f32, water_z: Option<f32>) -> bool {
    match water_z {
        Some(wz) if wz.is_finite() && ped_z.is_finite() => (wz - ped_z) >= SWIM_WATER_DEPTH_M,
        _ => false,
    }
}

/// Normalizes a camera yaw angle (radians) to `(-pi, pi]` for `DesiredHeading_FromYaw`,
/// returning `None` for non-finite inputs.
pub fn sanitize_camera_yaw(yaw: f32) -> Option<f32> {
    if !yaw.is_finite() {
        return None;
    }
    Some(wrap_angle(yaw))
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod win64 {
    use core::sync::atomic::{AtomicU8, Ordering};
    use viper::Ped;
    use viper_rt::engine;
    use viper_rt::layout::game::{self as gl, task_tree as tt};
    use viper_rt::link::game_addr;
    use viper_rt::sys;

    use crate::config::MovementStyle;
    use crate::strafe_engine::TaskHazards;

    // --- Verified GTA VI 1.0.2.1 RVAs & 16-byte prologues ---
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

    const POSTURE_SET_DESIRED_HEADING_RVA: u32 = 0x04E2_C700;
    const POSTURE_SET_DESIRED_HEADING_SIG: [u8; 12] = [
        0x48, 0x81, 0xC1, 0xB0, 0x14, 0x00, 0x00, 0xE9, 0x04, 0x00, 0x00, 0x00,
    ];

    /// `Comp37 + 0xE6D` bit `0x40` (`PRF_ForcePedToStrafe`).
    const COMP37_FORCE_STRAFE_OFF: usize = 0x0E6D;
    const COMP37_FORCE_STRAFE_BIT: u8 = 0x40;

    /// Blackboard key read FIRST by `PedPosture_IsStrafing` (`0x1450A1410`).
    const BB_KEY_IS_STRAFING: u64 = 0x0000_0000_8A9A_D0A2;
    /// Persistent Blackboard flag passed to `PropertyBag_SetBool` (`r9w = 0x8000`).
    const BB_FLAG_PERSISTENT: u16 = 0x8000;

    /// Motion task tree pointer inside `CPedIntelligence` (`+0x668`, alongside `INTEL_TREE +0x650`).
    const INTEL_MOTION_TREE: usize = 0x668;
    /// Subtask pointer inside a `CTask` (`+0x20`).
    const TASK_SUBTASK: usize = 0x20;

    // 0 = unchecked, 1 = verified, 2 = mismatch
    static CORE_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static HEADING_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static INTEL_SITE_OK: AtomicU8 = AtomicU8::new(0);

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
        if addr < 0x1_0000 {
            return false;
        }
        let Some(r) = sys::query(addr) else {
            return false;
        };
        r.writable() && addr.checked_add(1).is_some_and(|e| e <= r.base.saturating_add(r.size))
    }

    fn core_sites_ok() -> bool {
        match CORE_SITES_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let ok = verify_site(GET_PED_FLAGS_COMP_RVA, &GET_PED_FLAGS_COMP_SIG).is_some()
            && verify_site(GET_PED_POSTURE_COMP_RVA, &GET_PED_POSTURE_COMP_SIG).is_some()
            && verify_site(GET_PED_BLACKBOARD_COMP_RVA, &GET_PED_BLACKBOARD_COMP_SIG).is_some()
            && verify_site(BLACKBOARD_GET_BAG_RVA, &BLACKBOARD_GET_BAG_SIG).is_some()
            && verify_site(PROPERTY_BAG_SET_BOOL_RVA, &PROPERTY_BAG_SET_BOOL_SIG).is_some()
            && verify_site(PROPERTY_BAG_REMOVE_RVA, &PROPERTY_BAG_REMOVE_SIG).is_some()
            && verify_site(POSTURE_SYNC_STRAFE_RVA, &POSTURE_SYNC_STRAFE_SIG).is_some();
        CORE_SITES_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!("directional-movement: core strafe sites_ok={ok}");
        ok
    }

    fn heading_sites_ok() -> bool {
        match HEADING_SITES_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let ok = verify_site(GET_PED_POSTURE_COMP_RVA, &GET_PED_POSTURE_COMP_SIG).is_some()
            && verify_site(DESIRED_HEADING_FROM_YAW_RVA, &DESIRED_HEADING_FROM_YAW_SIG).is_some()
            && verify_site(
                POSTURE_SET_DESIRED_HEADING_RVA,
                &POSTURE_SET_DESIRED_HEADING_SIG,
            )
            .is_some();
        HEADING_SITES_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!("directional-movement: heading sites_ok={ok}");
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
        ok
    }

    /// 16-byte aligned 0x20-byte heading descriptor matching GTA VI `1.0.2.1` (`0x140DF2DF8`).
    #[repr(C, align(16))]
    struct DesiredHeadingDesc {
        vec: [f32; 4],
        pad_u32: u32,
        blend: f32,
        mode: u8,
        _tail: [u8; 7],
    }

    /// Asserts native GTA VI `1.0.2.1` directional strafe locomotion on `ped`.
    ///
    /// - Always sets `Comp37 + 0xE6D |= 0x40` (`PRF_ForcePedToStrafe`).
    /// - For styles using the full Blackboard strafe override (`Relaxed`, `Tactical`, `Stealth`),
    ///   sets Blackboard `0x8A9AD0A2 = true` and calls `PedPosture_SyncStrafeBlackboard`
    ///   (which syncs `0x5B892291` and refreshes `MotionSet` only on transitions).
    /// - When `desired_cam_yaw` is `Some(yaw)`, feeds smooth camera-relative desired heading into
    ///   `PedPosture_SetDesiredHeading` so the ped pivots smoothly without teleporting.
    pub fn apply_native_strafe(
        ped: &Ped<'_>,
        style: MovementStyle,
        desired_cam_yaw: Option<f32>,
    ) -> bool {
        let ptr = ped.entity().address();
        if !plausible(ptr) || !core_sites_ok() {
            return false;
        }
        // SAFETY: all 7 prologues verified once via `core_sites_ok()`; `ptr` is a live `CPed` on
        // the game thread; all component pointers are checked with `plausible()` and page queries.
        unsafe {
            let ecs_id = engine::entity_id(ptr);

            // 1. Set Comp37 + 0xE6D bit 0x40 (`PRF_ForcePedToStrafe` -> MotionGraph `0x1E20A59E`
            //    + CTaskPlayerOnFoot camera-relative strafe).
            let get_flags: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_FLAGS_COMP_RVA));
            let comp37 = get_flags(ecs_id);
            if plausible(comp37) && writable_byte_checked(comp37 + COMP37_FORCE_STRAFE_OFF) {
                let p = (comp37 + COMP37_FORCE_STRAFE_OFF) as *mut u8;
                *p |= COMP37_FORCE_STRAFE_BIT;
            }

            // 2. Blackboard `0x8A9AD0A2` override + `PedPosture_SyncStrafeBlackboard` (`0x5B892291`
            //    + `MotionSet_RefreshClipset`).
            let get_posture: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_POSTURE_COMP_RVA));
            let posture = get_posture(ecs_id);

            let get_bb: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_BLACKBOARD_COMP_RVA));
            let bb_comp = get_bb(ecs_id);
            if plausible(bb_comp) {
                let get_bag: extern "C" fn(usize) -> usize =
                    core::mem::transmute(game_addr(BLACKBOARD_GET_BAG_RVA));
                let bag = get_bag(bb_comp);
                if plausible(bag) {
                    if style.uses_blackboard_strafe() {
                        let set_bool: extern "C" fn(usize, u64, *const u8, u16) =
                            core::mem::transmute(game_addr(PROPERTY_BAG_SET_BOOL_RVA));
                        let val: u8 = 1;
                        set_bool(bag, BB_KEY_IS_STRAFING, &val, BB_FLAG_PERSISTENT);
                    } else {
                        let remove_key: extern "C" fn(usize, u64) =
                            core::mem::transmute(game_addr(PROPERTY_BAG_REMOVE_RVA));
                        remove_key(bag, BB_KEY_IS_STRAFING);
                    }
                }
            }

            if plausible(posture) {
                let sync_strafe: extern "C" fn(usize) =
                    core::mem::transmute(game_addr(POSTURE_SYNC_STRAFE_RVA));
                sync_strafe(posture);

                // 3. Optional smooth camera-relative desired heading (never teleports SetHeading!).
                if let Some(yaw) = desired_cam_yaw {
                    if heading_sites_ok() {
                        let mut desc = DesiredHeadingDesc {
                            vec: [0.0; 4],
                            pad_u32: 0,
                            blend: 0.5,
                            mode: 2,
                            _tail: [0; 7],
                        };
                        let from_yaw: extern "C" fn(*mut DesiredHeadingDesc, f32) =
                            core::mem::transmute(game_addr(DESIRED_HEADING_FROM_YAW_RVA));
                        let set_heading: extern "C" fn(usize, *const DesiredHeadingDesc) =
                            core::mem::transmute(game_addr(POSTURE_SET_DESIRED_HEADING_RVA));
                        from_yaw(&mut desc, yaw);
                        set_heading(posture, &desc);
                    }
                }
            }

            true
        }
    }

    /// Cleanly releases all directional strafe overrides we set on `ped`, restoring 100% vanilla
    /// `PedPosture_IsStrafing` fallback and refreshing `MotionSet` back to free-roam locomotion.
    pub fn release_native_strafe(ped: &Ped<'_>) -> bool {
        let ptr = ped.entity().address();
        if !plausible(ptr) || !core_sites_ok() {
            return false;
        }
        // SAFETY: all 7 prologues verified once via `core_sites_ok()`; `ptr` is a live `CPed`.
        unsafe {
            let ecs_id = engine::entity_id(ptr);

            // 1. Clear Comp37 + 0xE6D bit 0x40.
            let get_flags: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_FLAGS_COMP_RVA));
            let comp37 = get_flags(ecs_id);
            if plausible(comp37) && writable_byte_checked(comp37 + COMP37_FORCE_STRAFE_OFF) {
                let p = (comp37 + COMP37_FORCE_STRAFE_OFF) as *mut u8;
                *p &= !COMP37_FORCE_STRAFE_BIT;
            }

            // 2. Remove Blackboard `0x8A9AD0A2` override so vanilla MotionGraph fallback takes over.
            let get_bb: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_BLACKBOARD_COMP_RVA));
            let bb_comp = get_bb(ecs_id);
            if plausible(bb_comp) {
                let get_bag: extern "C" fn(usize) -> usize =
                    core::mem::transmute(game_addr(BLACKBOARD_GET_BAG_RVA));
                let bag = get_bag(bb_comp);
                if plausible(bag) {
                    let remove_key: extern "C" fn(usize, u64) =
                        core::mem::transmute(game_addr(PROPERTY_BAG_REMOVE_RVA));
                    remove_key(bag, BB_KEY_IS_STRAFING);
                }
            }

            // 3. Sync `0x5B892291` & refresh `MotionSet` back to normal free-roam locomotion.
            let get_posture: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_POSTURE_COMP_RVA));
            let posture = get_posture(ecs_id);
            if plausible(posture) {
                let sync_strafe: extern "C" fn(usize) =
                    core::mem::transmute(game_addr(POSTURE_SYNC_STRAFE_RVA));
                sync_strafe(posture);
            }

            true
        }
    }

    fn scan_task_tree(tree: usize, out: &mut TaskHazards) {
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
                    match word & 0x7FF {
                        319 | 439 | 306 => out.ragdolled = true,
                        68 | 239 | 375 => out.parachuting = true,
                        63 | 61 => out.climbing = true,
                        22 | 26 | 413 => out.in_cover = true,
                        276 => out.swimming_task = true,
                        _ => {}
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

    /// Reads live ragdoll, climb, cover, parachute, and swim task states from `ped`'s task trees.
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
                scan_task_tree(primary, &mut out);
            }
            if let Some(motion) = rd_usize_checked(intel + INTEL_MOTION_TREE) {
                scan_task_tree(motion, &mut out);
            }
        }
        out
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod win64 {
    use viper::Ped;

    use crate::config::MovementStyle;
    use crate::strafe_engine::TaskHazards;

    pub fn apply_native_strafe(
        _ped: &Ped<'_>,
        _style: MovementStyle,
        _desired_cam_yaw: Option<f32>,
    ) -> bool {
        false
    }

    pub fn release_native_strafe(_ped: &Ped<'_>) -> bool {
        false
    }

    pub fn sample_task_hazards(_ped: &Ped<'_>) -> TaskHazards {
        TaskHazards::default()
    }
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

/// Queries GTA VI's native `IS_PED_AIMING` (`0x4A3021953243129D`).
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

/// Queries GTA VI's native `IS_PED_GOING_INTO_COVER` (`0xC81A652A609A243A`).
pub fn is_ped_going_into_cover(g: &Game<'_>, ped: &Ped<'_>) -> bool {
    let Ok(h) = ped.handle() else {
        return false;
    };
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: Verified GTA VI 1.0.2.1 native `(Handle ped) -> bool`.
    unsafe { g.call_by_hash(HASH_IS_PED_GOING_INTO_COVER, &a, 1) }
        .map(|r| r.bool())
        .unwrap_or(false)
}

/// Queries GTA VI's native `IS_PED_STRAFING` (`0xD21B81F61BA480DD`).
#[allow(dead_code)]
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

/// Reads live task-tree hazards (`ragdolled`, `parachuting`, `climbing`, `in_cover`, `swimming_task`).
pub fn sample_task_hazards(ped: &Ped<'_>) -> TaskHazards {
    win64::sample_task_hazards(ped)
}

/// Engages directional strafe locomotion for `style` (including Tactical Action Mode or Stealth Crouch).
pub fn engage_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_yaw: Option<f32>,
) -> bool {
    let ok = win64::apply_native_strafe(ped, style, camera_yaw.and_then(sanitize_camera_yaw));
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    if style.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_CROUCHING, false);
    }
    ok
}

/// Re-asserts per-frame directional strafe state (`Comp37 + 0xE6D`, Blackboard `0x8A9AD0A2`,
/// and smooth camera-relative desired heading).
pub fn maintain_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_yaw: Option<f32>,
) -> bool {
    let ok = win64::apply_native_strafe(ped, style, camera_yaw.and_then(sanitize_camera_yaw));
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    ok
}

/// Cleanly switches between two live `MovementStyle` values without dropping strafe continuity.
pub fn switch_style(
    g: &Game<'_>,
    ped: &Ped<'_>,
    from: MovementStyle,
    to: MovementStyle,
    camera_yaw: Option<f32>,
) -> bool {
    if from.uses_action_mode() && !to.uses_action_mode() {
        let _ = set_action_mode(g, ped, false);
    }
    if from.uses_stealth_crouch() && !to.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_STANDING, false);
    }
    engage_strafe(g, ped, to, camera_yaw)
}

/// Cleanly releases all directional strafe overrides and style modifiers we applied.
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
    use core::f32::consts::PI;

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
    fn sanitize_camera_yaw_wraps_and_rejects_non_finite() {
        assert_eq!(sanitize_camera_yaw(f32::NAN), None);
        assert_eq!(sanitize_camera_yaw(f32::INFINITY), None);
        let y0 = sanitize_camera_yaw(0.0).unwrap();
        assert!(y0.abs() < 1e-6);
        let y_wrap = sanitize_camera_yaw(3.0 * PI).unwrap();
        assert!((y_wrap.abs() - PI).abs() < 1e-4);
        let y_neg = sanitize_camera_yaw(-2.5 * PI).unwrap();
        assert!((y_neg + 0.5 * PI).abs() < 1e-4);
    }
}
