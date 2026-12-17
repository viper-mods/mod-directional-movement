//! Verified GTA VI `1.0.2.1` persistent MotionGraph directional strafe locomotion engine.
//!
//! Activates GTA VI's real built-in 8-way directional strafe locomotion (the exact locomotion
//! system the game enters when talking to an NPC or carrying objects, playing native sidestep,
//! backpedal, diagonal walk/jog, and smooth foot-pivot animations) with full 16-byte prologue
//! verification and zero code patching (`VirtualProtect` is never used):
//!
//! 1. **Persistent Ref-Counted MotionGraph Parameter Handle `0x1E20A59E` (`0x0000_0005_1E20_A59E`)**:
//!    - Bound via `BindMotionGraphParam` (`0x0004_CF50`) and driven via `SetMotionGraphBool`
//!      (`0x004B_8F10`), the exact ref-counted MotionGraph handle API used by GTA VI's own
//!      carrying/interaction (`0x14170FF52`), NPC-facing (`0x14463DD4A`), and ped update
//!      (`0x140486383`) systems.
//!    - Unlike `Comp37 + 0xE6D` (wiped every frame by `0x1424A6770` before `0x140486363` reads it)
//!      or Blackboard `0x8A9AD0A2` (deleted every frame by `0x1452BFBC0` when the MotionGraph is
//!      outside a strafe node), a bound `MotionGraphBoolHandle` holds its own refcount inside
//!      `PedPosture + 0x67B0` and keeps Blackboard `0x0000_0005_1E20_A59E = true` (`r9w = 0x8000`)
//!      persistently across frames so the MotionGraph natively enters and stays in its strafe node!
//!    - On ped destruction, `0x14094A960 -> 0x143091ED0` cleanly invalidates our handle; on
//!      disengage, ped switch, or mod unload, `ClearMotionGraphParam` (`0x0543_6AF0`) cleanly
//!      unregisters it with zero dangling pointers.
//! 2. **Persistent Standing Strafe-Facing Handle `0x9F09A71D` (`0x0000_0005_9F09_A71D`)**:
//!    - Held for full directional styles (`Relaxed`, `Tactical`, `Stealth`) when `Camera-Relative
//!      Facing` is enabled, keeping smooth TLOU2-style in-place foot pivots alive even when the
//!      player stops moving (when `CTaskPlayerOnFoot` at `0x140DF6D6F` clears its own `posture+0xEB0`
//!      slot).
//! 3. **Smooth Non-Teleporting Camera-Relative Facing (`0x04E2_DD40`)**:
//!    - Calls `DesiredHeading_FromYaw` (`0x04E2_D0F0`) + `PedPosture_SetDesiredFacing` (`0x04E2_DD40`)
//!      — the exact pair `CTaskPlayerOnFoot` (`0x140DF6E2D`) and `0x1447154C5` call while strafing
//!      so the ped updates both relative strafe angle (`0x144E2DF80`) and facing (`0x144E2C790`)
//!      without corrupting movement direction or ever teleporting `SetHeading`.
//! 4. **Belt-and-Suspenders Sync + Verified Native Style Modifiers**:
//!    - Also mirrors `Comp37 + 0xE6D |= 0x40` and calls `PedPosture_SyncStrafeBlackboard`
//!      (`0x0047_D790`) to sync `0x5B892291` & refresh `MotionSet` on transitions.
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
pub const HASH_IS_PED_STRAFING: u64 = 0xD21B_81F6_1BA4_80DD;

/// Posture mode values accepted by `Native_SetPedPostureMode` (`0xD1E1_C64D_F6DE_A04F`).
pub const POSTURE_STANDING: i32 = 0;
pub const POSTURE_CROUCHING: i32 = 1;

/// Minimum water depth (m) above the ped's root Z that counts as swimming / wading deep enough
/// to auto-yield directional strafe.
pub const SWIM_WATER_DEPTH_M: f32 = 0.60;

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

/// Diagnostic snapshot returned by `apply_native_strafe` for logging & verification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied: bool,
    pub force_state: u32,
    pub facing_state: u32,
    pub has_posture: bool,
    pub has_comp37: bool,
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
    use crate::strafe_engine::{
        ApplyReport, DesiredHeadingDesc, MotionGraphBoolHandle, TaskHazards,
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

    /// MotionGraph force-strafe bool (`0x0000_0005_1E20_A59E`), set by `0x140486383`, `0x14170FF52`,
    /// and `0x14463DD4A`.
    const MG_PARAM_FORCE_STRAFE: u32 = 0x1E20_A59E;
    /// MotionGraph strafe-facing bool (`0x0000_0005_9F09_A71D`), set by `0x14047D55E`, `0x140DF6D31`,
    /// `0x14176874E`, and `0x144715470`.
    const MG_PARAM_STRAFE_FACING: u32 = 0x9F09_A71D;

    /// `Comp37 + 0xE6D` bit `0x40` (`PRF_ForcePedToStrafe`).
    const COMP37_FORCE_STRAFE_OFF: usize = 0x0E6D;
    const COMP37_FORCE_STRAFE_BIT: u8 = 0x40;

    /// `PedPosture + 0x173` bit `0x20` (`posture + 0x170` bit 29 = active strafe-facing flag).
    const POSTURE_STRAFE_FACING_OFF: usize = 0x0173;
    const POSTURE_STRAFE_FACING_BIT: u8 = 0x20;

    /// Subtask pointer inside a `CTask` (`+0x20`).
    const TASK_SUBTASK: usize = 0x20;
    /// Verified GTA VI `1.0.2.1` ragdoll task IDs (`TASK_RAGDOLL` & `CTask439NMWrapper`).
    const TASK_TYPE_RAGDOLL: u32 = 319;
    const TASK_TYPE_NM_WRAPPER: u32 = 439;

    // 0 = unchecked, 1 = verified, 2 = mismatch
    static CORE_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static HEADING_SITES_OK: AtomicU8 = AtomicU8::new(0);
    static INTEL_SITE_OK: AtomicU8 = AtomicU8::new(0);

    // Fixed-address persistent MotionGraph handles (game-thread only; always unregistered via
    // `ClearMotionGraphParam` on disengage, player-loss, and `on_unload`).
    static mut FORCE_STRAFE_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();
    static mut STRAFE_FACING_HANDLE: MotionGraphBoolHandle = MotionGraphBoolHandle::uninitialized();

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
        r.writable()
            && addr
                .checked_add(1)
                .is_some_and(|e| e <= r.base.saturating_add(r.size))
    }

    pub fn verify_all_sites_once() {
        let _ = core_sites_ok();
        let _ = heading_sites_ok();
        let _ = intel_site_ok();
    }

    fn core_sites_ok() -> bool {
        match CORE_SITES_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let bind_mg = verify_site(BIND_MOTION_GRAPH_PARAM_RVA, &BIND_MOTION_GRAPH_PARAM_SIG).is_some();
        let set_mg = verify_site(SET_MOTION_GRAPH_BOOL_RVA, &SET_MOTION_GRAPH_BOOL_SIG).is_some();
        let clear_mg = verify_site(CLEAR_MOTION_GRAPH_PARAM_RVA, &CLEAR_MOTION_GRAPH_PARAM_SIG).is_some();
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

    fn heading_sites_ok() -> bool {
        match HEADING_SITES_OK.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        let posture = verify_site(GET_PED_POSTURE_COMP_RVA, &GET_PED_POSTURE_COMP_SIG).is_some();
        let from_yaw = verify_site(DESIRED_HEADING_FROM_YAW_RVA, &DESIRED_HEADING_FROM_YAW_SIG).is_some();
        let set_facing = verify_site(POSTURE_SET_DESIRED_FACING_RVA, &POSTURE_SET_DESIRED_FACING_SIG).is_some();

        let ok = posture && from_yaw && set_facing;
        HEADING_SITES_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        viper::log!(
            "directional-movement: facing_sites ok={ok} (posture={posture} from_yaw={from_yaw} set_facing={set_facing})"
        );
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

    /// Ensures `handle` is bound to `(param_hash, ped_ptr)` and writes `true` (`1u8`) to the
    /// MotionGraph parameter stack (`0x0000_0005_0000_0000 | param_hash`).
    ///
    /// SAFETY: `core_sites_ok()` must be true, `ped_ptr` must be a live `CPed` on the game thread,
    /// and `handle` must live at a fixed address until unregistered via `clear_mg_handle`.
    unsafe fn assert_mg_bool(handle: *mut MotionGraphBoolHandle, param_hash: u32, ped_ptr: usize) -> u32 {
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
    /// Safe to call even if the game already destroyed the ped (entry dtor `0x143091ED0` zeroes
    /// `handle.entry`, making `0x145436AF0` a safe no-op).
    ///
    /// SAFETY: `core_sites_ok()` must be true; must run on the game thread.
    unsafe fn clear_mg_handle(handle: *mut MotionGraphBoolHandle) {
        if (*handle).entry != 0 || (*handle).state == 1 {
            let clear_fn: extern "C" fn(*mut MotionGraphBoolHandle) =
                core::mem::transmute(game_addr(CLEAR_MOTION_GRAPH_PARAM_RVA));
            clear_fn(handle);
        }
        *handle = MotionGraphBoolHandle::uninitialized();
    }

    /// Asserts persistent native GTA VI `1.0.2.1` directional strafe locomotion on `ped`.
    pub fn apply_native_strafe(
        ped: &Ped<'_>,
        style: MovementStyle,
        desired_cam_yaw: Option<f32>,
    ) -> ApplyReport {
        let mut report = ApplyReport::default();
        let ptr = ped.entity().address();
        if !plausible(ptr) || !core_sites_ok() {
            return report;
        }
        // SAFETY: all core prologues verified once via `core_sites_ok()`; `ptr` is a live `CPed` on
        // the game thread; handles live at static addresses and are always cleared on release/unload.
        unsafe {
            let ecs_id = engine::entity_id(ptr);

            // 1. Bind & assert persistent MotionGraph force-strafe handle (`0x1E20A59E` ->
            //    Blackboard `0x0000_0005_1E20_A59E = true`, refcount >= 1, never wiped per-frame).
            let force_ptr = core::ptr::addr_of_mut!(FORCE_STRAFE_HANDLE);
            report.force_state = assert_mg_bool(force_ptr, MG_PARAM_FORCE_STRAFE, ptr);

            // 2. Optionally bind & assert standing strafe-facing handle (`0x9F09A71D` ->
            //    Blackboard `0x0000_0005_9F09_A71D = true`) for full TLOU2 styles with camera facing.
            let facing_ptr = core::ptr::addr_of_mut!(STRAFE_FACING_HANDLE);
            let want_facing_lock = style.uses_strafe_facing_lock() && desired_cam_yaw.is_some();
            if want_facing_lock {
                report.facing_state = assert_mg_bool(facing_ptr, MG_PARAM_STRAFE_FACING, ptr);
            } else {
                clear_mg_handle(facing_ptr);
                report.facing_state = 2;
            }

            // 3. Belt-and-suspenders `Comp37 + 0xE6D |= 0x40` (`PRF_ForcePedToStrafe`) for same-frame
            //    callers before the next reset pass.
            let get_flags: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_FLAGS_COMP_RVA));
            let comp37 = get_flags(ecs_id);
            if plausible(comp37) && writable_byte_checked(comp37 + COMP37_FORCE_STRAFE_OFF) {
                let p = (comp37 + COMP37_FORCE_STRAFE_OFF) as *mut u8;
                *p |= COMP37_FORCE_STRAFE_BIT;
                report.has_comp37 = true;
            }

            // 4. Sync `PedPosture` strafe flag (`+0x173 |= 0x20`), Blackboard `0x5B892291` +
            //    `MotionSet_RefreshClipset` (`0x0047_D790`), and smooth camera-relative desired
            //    facing via `PedPosture_SetDesiredFacing` (`0x04E2_DD40`).
            let get_posture: extern "C" fn(u32) -> usize =
                core::mem::transmute(game_addr(GET_PED_POSTURE_COMP_RVA));
            let posture = get_posture(ecs_id);
            if plausible(posture) {
                report.has_posture = true;

                if want_facing_lock && writable_byte_checked(posture + POSTURE_STRAFE_FACING_OFF) {
                    let p = (posture + POSTURE_STRAFE_FACING_OFF) as *mut u8;
                    *p |= POSTURE_STRAFE_FACING_BIT;
                }

                let sync_strafe: extern "C" fn(usize) =
                    core::mem::transmute(game_addr(POSTURE_SYNC_STRAFE_RVA));
                sync_strafe(posture);

                if let Some(yaw) = desired_cam_yaw {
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

            report.applied = report.force_state == 1;
            report
        }
    }

    /// Unregisters both static `MotionGraphBoolHandle` slots without needing a live `Ped` handle.
    /// Must be called on player loss and mod unload so the game never retains pointers into our DLL.
    pub fn release_handles_only() {
        if !core_sites_ok() {
            return;
        }
        // SAFETY: `core_sites_ok()` verified; game thread only; `clear_mg_handle` is safe even if
        // the game already invalidated the handle on ped destruction.
        unsafe {
            clear_mg_handle(core::ptr::addr_of_mut!(FORCE_STRAFE_HANDLE));
            clear_mg_handle(core::ptr::addr_of_mut!(STRAFE_FACING_HANDLE));
        }
    }

    /// Cleanly releases all directional strafe overrides and handles on `ped`, restoring 100%
    /// vanilla free-roam locomotion and refreshing `MotionSet`.
    pub fn release_native_strafe(ped: &Ped<'_>) -> bool {
        if !core_sites_ok() {
            return false;
        }
        // Always unregister persistent MotionGraph handles first so refcounts drop cleanly.
        release_handles_only();

        let ptr = ped.entity().address();
        if !plausible(ptr) {
            return true;
        }
        // SAFETY: all core prologues verified once via `core_sites_ok()`; `ptr` is a live `CPed`.
        unsafe {
            let ecs_id = engine::entity_id(ptr);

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

            true
        }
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

    pub fn verify_all_sites_once() {}

    pub fn apply_native_strafe(
        _ped: &Ped<'_>,
        _style: MovementStyle,
        _desired_cam_yaw: Option<f32>,
    ) -> ApplyReport {
        ApplyReport::default()
    }

    pub fn release_handles_only() {}

    pub fn release_native_strafe(_ped: &Ped<'_>) -> bool {
        false
    }

    pub fn sample_task_hazards(_ped: &Ped<'_>) -> TaskHazards {
        TaskHazards::default()
    }
}

/// Runs and logs all one-time RVA prologue verifications at mod startup.
pub fn verify_all_sites_once() {
    win64::verify_all_sites_once();
}

/// Unregisters static MotionGraph handles safely when no live `Ped` handle is available.
pub fn release_handles_only() {
    win64::release_handles_only();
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

/// Engages persistent directional strafe locomotion for `style` (including Tactical Action Mode or
/// Stealth Crouch).
pub fn engage_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_yaw: Option<f32>,
) -> ApplyReport {
    let report = win64::apply_native_strafe(ped, style, camera_yaw.and_then(sanitize_camera_yaw));
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    if style.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_CROUCHING, false);
    }
    report
}

/// Maintains directional strafe state (`0x1E20A59E` / `0x9F09A71D` handle refresh, belt-and-suspenders
/// `Comp37 + 0xE6D`, and smooth camera-relative `PedPosture_SetDesiredFacing`).
pub fn maintain_strafe(
    g: &Game<'_>,
    ped: &Ped<'_>,
    style: MovementStyle,
    camera_yaw: Option<f32>,
) -> ApplyReport {
    let report = win64::apply_native_strafe(ped, style, camera_yaw.and_then(sanitize_camera_yaw));
    if style.uses_action_mode() {
        let _ = set_action_mode(g, ped, true);
    }
    report
}

/// Cleanly switches between two live `MovementStyle` values without dropping strafe continuity.
pub fn switch_style(
    g: &Game<'_>,
    ped: &Ped<'_>,
    from: MovementStyle,
    to: MovementStyle,
    camera_yaw: Option<f32>,
) -> ApplyReport {
    if from.uses_action_mode() && !to.uses_action_mode() {
        let _ = set_action_mode(g, ped, false);
    }
    if from.uses_stealth_crouch() && !to.uses_stealth_crouch() {
        let _ = set_posture_mode(g, ped, POSTURE_STANDING, false);
    }
    engage_strafe(g, ped, to, camera_yaw)
}

/// Cleanly releases all directional strafe handles, overrides, and style modifiers we applied.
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
    fn motion_graph_handle_matches_gtavi_1021_abi_layout() {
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
        assert!(!bound.is_bound_to(0x1000, 0x9F09_A71D));
    }

    #[test]
    fn desired_heading_desc_matches_gtavi_1021_abi_layout() {
        assert_eq!(core::mem::size_of::<DesiredHeadingDesc>(), 0x20);
        assert_eq!(core::mem::align_of::<DesiredHeadingDesc>(), 16);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, vec), 0x00);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, pad_u32), 0x10);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, blend), 0x14);
        assert_eq!(core::mem::offset_of!(DesiredHeadingDesc, mode), 0x18);
        let d = DesiredHeadingDesc::new();
        assert_eq!(d.blend, 0.5);
        assert_eq!(d.mode, 2);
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
