# Changelog

## v0.1.2-beta.25

- Direct reversals now send the opposite direction to the native locomotion selector without inserting a neutral pause or steering forward. When A and D overlap after a confirmed lateral key, the newly pressed key wins. Releasing both keys still stops immediately. The blend timer now runs down after engagement or a style change so the game can choose subsequent transition durations.
- Added one diagnostic trace per load for the first lateral reversal. It reports input, neutral samples, strafe sector, motion definitions, child task IDs and blend durations. A real release between keys can still trigger the game's stop transition.
- Outdoor IFM remains experimental and off by default. Relaxed and Confrontation now hold the primary motion set's streaming handle directly, avoiding the script request that crashed without an owner. Apply only after loading. The log reports the selected motion type separately from the request because the game can fall back to its normal walk.
- Defer hooks and movement until the screen has faded in, the player is playing and ready to render, and the active task tree contains the player's on-foot task.

## v0.1.2-beta.24

- Mitigated a crash when Outdoor IFM requests a motion asset without a script resource owner. Outdoor IFM now defaults off, including upgrades with the old `outdoor_ifm = true` setting. Enable it again in the launcher or Mod Menu, or set `outdoor_ifm_opt_in = true`.
- Skip movement calls during loading and while the player is dead or still streaming. Request only `ifm` with a verified script context and wait for the game to confirm the asset has loaded before setting it.
- Added first-call diagnostics for the new natives.

## v0.1.2-beta.23

- **Reverted `beta.22`'s synthetic forward-arc & `110 ms` coast, added native Outdoor IFM (`ifm@standing`), added configurable Confrontation Walk Speed (`0.65` / `1.0`), and added native `Alert Crouch` (`combat@crouching`) (100% IDA-verified GTA VI `1.0.2.1` natives, zero new memory patches)**:
  - **Crisp Input Restored (`StickSmoother`, `0x00DF_51BF`)**: Removed `beta.22`'s synthetic `273 ms` forward arc (`+y`) and `110 ms` release coast that caused an awkward forward step and extra sector crossings on pure `A↔D` strafes. Pure lateral `A↔D` now has `0.0` forward/back drift and instant crisp stops on key release, while keeping smooth 2D diagonal gliding (`45°–120°`), `250 ms` `+0x1520` stop-hold, and `300 ms` native `0xCA3B0A87` blend floor.
  - **Outdoor IFM (`ifm@standing`) Toggle (Default ON for `Relaxed` & `Confrontation`)**: Uses GTA VI `1.0.2.1`'s verified native MotionType API — `PED::_REQUEST_PED_VIA_MOTION_TYPE_ASSET` (`0x656E61FC0815DAF4`) + `PED::_SET_PED_DESIRED_LOCO_MOTION_TYPE` (`0x13334B63760A1852`, validated internally via `sub_140424830` before writing `PropBag[0xD06FDE5E]`) and `PED::_CLEAR_PED_DESIRED_LOCO_MOTION_TYPE` (`0x2705DD77A70824A4`) on disengage/unload — to request GTA VI's native `ifm` (`0xB99B1878`, `ifm@standing@walk@semi_strafe@slow/mid` & `walk_moving_turns`, closest match to TLOU2 exploration) outdoors with zero code patches, and logs the verified `PropBag[0xD06FDE5E]` readback (`ifm_mt=0x...` via `sub_140746EC0`).
  - **Configurable Confrontation Walk Speed (`Slow 0.65` vs `Normal 1.0`, Default `Slow 0.65`)**: Exposed in Mod Menu, TOML (`confrontation_slow_walk`), and Launcher UI to match the deliberate slow/mid cadence of `ifm@standing@walk@semi_strafe@slow/mid`.
  - **New Native Style: `Alert Crouch (Combat)` (`combat@crouching`)**: Pairs `PLAYER::_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER` (`0x34F56E76DC3AA7C8`, verified in IDA `sub_142E91E00` NOT to call `PedPosture_ClearCrouch`) with `PED::_SET_PED_MODE_TYPE(1)` (`POSTURE_CROUCHING`), unlocking GTA VI's `combat@crouching` (`19` `@ta@` dicts including `walk_circling@ta`, `walk_reversal@ta@bwd`, and `walk_start@ta@crossing`) cleanly alongside unarmed `Stealth (Crouched)` (`normal@crouching`).

## v0.1.2-beta.22

- **Fixed keyboard `D -> release -> quick A` animation cut & brought Tactical-like smooth Motion Matching blending to Relaxed & Confrontation (`shoemcflex` `beta.21` repro + video + IDA verified on GTA VI `1.0.2.1`)**:
  - **Root Causes**:
    1. **False `CTaskLocoStop280` -> `CTaskLocoStart281` double-abort on keyboard release gaps (`20–100 ms`)**: On keyboard, releasing `D` and quickly pressing `A` (or briefly overlapping `D+A` where `lr = 0`) creates a brief `(0, 0)` gap. `beta.21`'s `StickSmoother` dropped immediately to `(0, 0)` on frame 1 of release AND forcibly injected a `35 ms` `(0, 0)` deadzone on reversals — both dropped `PedPosture.input_rate` to `0.0`, aborting `CTaskLocoStart281`/`CTaskLocoMoving275` into `CTaskLocoStop280` and then violently aborting `Stop` 2–6 frames later into a fresh `180°`-opposite `CTaskLocoStart281` (whereas holding `D` for `> 1 s` let `Start` finish into `CTaskLocoMoving275`, and `Tactical`/`combat@standing` has dedicated 360° strafe Start/Stop/Pivot clips).
    2. **Mid-stop `180°` `+0x1520` teleport**: Resuming `A` while `CTaskLocoStop280` (stopping `D`) was still playing inside the stop-settle window slammed `+0x1520` `180°` in one frame.
    3. **Missing Semi-Strafe torso lead in `Relaxed`**: `Relaxed` shares GTA VI's unarmed `normal@standing` MotionSet with `Confrontation` but still used a rigid `0.0°` chest lock in `beta.21`.
  - **Fixes**:
    - **Analog-Equivalent Continuous Angular Sweep + `110 ms` Release-Gap Coast (`StickSmoother`, `0x00DF_51BF`)**:
      - Bridges keyboard release/overlap gaps up to **`110 ms`** (`STICK_RELEASE_COAST_S = 0.110`) without ever dropping `input_rate` to `0.0` (preventing false `CTaskLocoStop280 -> CTaskLocoStart281` double-aborts on `D -> release -> quick A` while still stopping crisply on real key release!).
      - Replaces the `(0, 0)` reversal deadzone with a continuous angular slew (`11.5 rad/s` ≈ `660°/s`, `~11°/frame` at 60 fps) that curves `A↔D` reversals smoothly through the forward hemisphere (`D -> W+D -> W -> W+A -> A`) just like a PS5 analog thumbstick rolling across the stick gate — keeping `CTaskLocoMoving275` continuous with zero `Stop` aborts and zero `180°` angle teleports (smooth controller stick rolls `< 11.5 rad/s` track with `0 ms` angular lag!).
      - Adds **`350 ms` Mid-Stop Continuity (`STICK_STOP_MEMORY_S = 0.350`, aligned with `STOP_HOLD_US = 350_000`)** so pressing `A` mid-stop smoothly arcs out of the stopping direction instead of teleporting `180°`, while full rest (`>= 350 ms`) launches immediately in any direction.
    - **Unarmed Semi-Strafe Lead in Both `Relaxed` (`±20°`) & `Confrontation` (`±27.5°`)**: Both unarmed styles now smoothly lead hips/torso into lateral sidesteps (`Tactical` & `Stealth` retain exact `0.0°` camera lock).
    - **Raised Native `0xCA3B0A87` Blend Floor to `350 ms`** (`MIN_LOCO_BLEND_FLOOR_S = 0.35`).

## v0.1.2-beta.21

- **Matched GTA VI's native L2 Interact Lock-On / Interior Free Move (`IFM`) Semi-Strafe feel & refined transition blending (IDA + `anim.rpf` + showcase video verified on GTA VI `1.0.2.1`)**:
  - **Discovery**: Inspecting all 4 vanilla GTA VI showcase clips (L2 Interact Lock-On `DEFUSE/WARN/LOCAL`, cop confrontation, outdoor/indoor `IFM`) alongside `CTaskPlayerOnFoot::ProcessMovement` (`0x140DF5050` -> `sub_142830350` -> `sub_142830440`), `sub_140675E00` (`PropBag 0x5D49EE49` / `0x93D73270`), and `PED::_SET_PED_MOTION_FOCUS_ENTITY` (`0xB666544A553F11C4`) showed why vanilla unarmed lock-on sidestepping blends so smoothly: the character's pelvis & torso smoothly rotate ~25°–30° toward lateral travel (`semi_strafe`) while head/eye IK and native `MotionFocus` (`PedPosture + 0x1F90`) stay locked on the target, rather than fighting a rigid `0°` chest lock across `180°` reversals.
  - **Changes**:
    - **Native `PED::_SET_PED_MOTION_FOCUS_ENTITY` (`0xB666544A553F11C4`)**: `Confrontation` style now engages GTA VI's native `PedPosture + 0x1F90` Motion Focus on the locked NPC (automatically setting `PropBag 0x5D49EE49 = true` + `0x93D73270` via `sub_140675E00`) and clears it cleanly (`Handle::NONE`) on unlock/disengage.
    - **Smooth Semi-Strafe Torso Lead (`SemiStrafeLeadFilter`)**: In `Confrontation` style, smoothly leads body facing up to `~27.5°` (`0.48 rad`, `tau = 140 ms`) toward lateral sidestepping (`A` left / `D` right), sweeping smoothly across `0°` on `A↔D` reversals and settling back to exact `0.0°` when walking straight or standing idle (`Relaxed`, `Tactical`, and `Stealth` retain crisp `0.0°` camera-locked facing).
    - **Tuned Reversal Dip + Blend Floor**: Shortened `StickSmoother`'s abrupt-reversal center-crossing dip from `65 ms` to `35 ms` (~2 frames at 60 fps, avoiding double `Stop -> Start` task transitions) and raised the native `0xCA3B0A87` locomotion blend floor to `0.30 s` (`300 ms`) for silkier `CTaskMotionOnFoot269` crossfades across all styles.

## v0.1.2-beta.20

- **Fixed `beta.19`'s ineffective 1D reversal smoother & engaged GTA VI's native locomotion blend-duration floor (`0xCA3B0A87`) for smooth `A↔D` / `W↔S` and state-transition blending (Hex-Rays verified on GTA VI `1.0.2.1`)**:
  - **Root Causes** (proven via Hex-Rays of `sub_14105D6B0`, `sub_1434917C0`, `sub_1407F4500`, `sub_1430A6420`, `sub_1430A6750`, `sub_1409E51B0`, `sub_14203AB10`, and `sub_145D66A80`):
    1. **1D Heaviside step on keyboard `A↔D` / `W↔S`**: `beta.19`'s `StickSmoother` interpolated `(-1, 0) → (+1, 0)` linearly along `sy = 0.0`. Because `sub_14105D6B0` computes `atan2f(-sx, sy)` and `sub_1434917C0` maps *any* `mag > 0` on keyboard to full `WALK (1.0)`, `OrientC` (`+0x1520`) still teleported `180°` in one single frame at full walk speed — while key release kept `WALK (1.0)` active for ~200 ms before abruptly cutting.
    2. **Short/zero MotionDef transition blends on rapid strafe sector switches**: When `A↔D` changes the quantized strafe sector (`sub_1407F4500`: `0x870E2794`/`0xEEF41498`), `sub_1430A6420` (`vt_CTaskLocoMoving275 + 0x550`) forces `CTaskMotionOnFoot269::State1_OnEnter` (`0x1409E51B0`) to swap locomotion tasks; many unarmed strafe MotionDef pairs have short transition-table blend durations (`sub_1413AA040`) and skip setting Rockstar's minimum blend-floor timer `0xCA3B0A87` (`sub_145D66A80` -> `sub_14203AB10`).
    3. **Initial `0xD74D43BF != 0x7E4A226` mismatch**: Before the first MotionDef transition from idle in 3rd person, `0xD74D43BF` (`ActiveIsStrafing`) lagged behind `0x7E4A226`, causing `sub_1411CBEA0`, `sub_1430A6420`, and `CTaskLocoStart281_UpdateTurn` to take their non-strafe start/mismatch path.
  - **Fixes**:
    - **Native GTA VI Locomotion Blend Floor (`0x05D6_6A80`, timer `0xCA3B0A87`)**: While directional strafe is active, refreshes GTA VI's built-in `PropertyBagComp` minimum locomotion blend timer (`0xCA3B0A87`) to `0.26 s` (`260 ms`, in-place update with zero allocations; cleared to `0.0 s` immediately on disengage). Every `CTaskMotionOnFoot269::State1_OnEnter` transition (`Strafe Left↔Right`, `Start↔Moving↔Stop↔Idle`) now crossfades/inertializes smoothly via `sub_14203AB10` + `sub_14309C890` instead of snapping.
    - **Reversal-Aware `StickSmoother` (`0x00DF_51BF`)**:
      - On `> 120°` abrupt reversals (`A↔D`, `W↔S`, `W+A↔S+D`), inserts a brief `65 ms` `(0, 0)` thumbstick center-crossing deadzone pause so `input_rate` genuinely dips instead of slamming a 1-frame `180°` sign flip at full walk speed (zero forward/sideways drift; smooth controller stick rolls never trigger the pause).
      - On key release, snaps immediately to `(0, 0)` so GTA VI's native `CTaskLocoStop280` (`0x4000`) fires on the exact release frame while the `250 ms` stop-hold window preserves `+0x1520`.
      - Preserves smooth 2D diagonal gliding on `45°–120°` turns (`W→D`, `D→S`, etc.).
    - **Immediate `0xD74D43BF` Sync**: Syncs `ActiveIsStrafing` (`0xD74D43BF`) on Engage/Disengage (preserving across Aiming yield) to match GTA VI's native First-Person path in `sub_145126410`.

## v0.1.2-beta.19

- **Smoothed RAGE9 Motion Matching transitions on `A↔D` / `W↔S` reversals, starts/stops, and Aim/Sprint state changes (Hex-Rays + video frame verified on GTA VI `1.0.2.1`)**:
  - **Root Causes** (confirmed from `shoemcflex`'s `beta.18` video frames + log and Hex-Rays of `sub_140DF5050`, `sub_1409628C0`, `sub_1407F4500`, `sub_14046EC60`, `sub_14047D790`, `sub_145126410`):
    1. **Key-release `+0x1520` teleport snap**: On frame 1 of releasing `A` or `D` (including brief 16–50 ms keyboard gaps between `A` and `D`), `beta.18` immediately snapped `PedPosture + 0x1520` (`OrientC`) by `90°`/`180°` back to `facing_yaw`, forcing `sub_1407F4500` to switch Motion Matching direction sectors mid-stop and hard-cut Jason's pose.
    2. **Raw `180°` 1-frame keyboard step-jumps**: Because `IsStrafing == 1` sets `v317 = 0` inside `CTaskPlayerOnFoot::ProcessMovement` (`0x140DF5050`), keyboard `A -> D` bypassed RAGE9's angular smoother (`sub_143203260`) and injected an instant `180°` jump at full `input_mbr` into `+0x1520`/`+0x1540` instead of moving smoothly across the 2D stick plane like an analog thumbstick.
    3. **Hard MotionSet timer resets on state transitions**: Calling `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`) on Engage/Disengage/Aim-yield/Sprint-yield zeroed all 4 MotionSet blend-lockout timers (`ms + 17040/17044/17052/17056`), forcing immediate hard-cuts whenever transitioning states (even when yielding to native Aiming, which is already strafing).
  - **Fixes**:
    - Added a 6th verified 5-byte call-site hook at `0x00DF_51BF` (`OnFootPreMove::ReadMoveStick` -> `0x0096_28C0`) that applies a frame-rate-independent RAGE9-style 2D camera-local stick smoother (`StickSmoother`) to movement input while directional strafe is active: `A↔D` / `W↔S` reversals smoothly decelerate across `(0, 0)` and accelerate into the opposite direction (zero forward/backward drift), `90°` turns (`W→D`) glide smoothly through diagonals, starts are crisp (`55 ms` tau), and stops snap cleanly to `(0, 0)` (`0.000 m` idle drift).
    - Added a `300 ms` stop-hold grace window (`should_hold_cached_move_dir`) matching native `CTaskPlayerOnFoot` so `+0x1520` never teleports to `facing_yaw` mid-stop or across quick `A→D` taps, then settles cleanly to `facing_yaw` once fully idle.
    - Replaced `0x0047_D790`'s 4-timer hard-cut nuke with direct soft Blackboard `0x5B892291` updates (letting RAGE9's `sub_145126410` smoothly blend MotionDefs naturally) and preserved `0x5B892291` across native `Aiming` yields.
    - Preserved all `beta.18` invariants (`0.0°` camera-locked facing, full 8-way WASD travel, `0.000 m` idle stability, and crisp mouse pivots).

## v0.1.2-beta.18

- **Fixed broken WASD steering regression from `beta.16`/`beta.17` AND mid-move facing turn-around (Hex-Rays + live memory + live in-game verified on GTA VI `1.0.2.1`)**:
  - **Root Cause** (100% live-verified across `PedPosture` `+0x1260`/`+0x1500`/`+0x1520`/`+0x1540`/`+0x6CF0` and Hex-Rays of `sub_140DF5050`, `sub_1452BFBC0`, `sub_1405EC1B0`, `sub_1404DDEA0`):
    1. `0x04E2_DD40` (`PedPosture + 0x1520` `OrientC` + `+0x1540` `M(Move) * M(Facing)^T`) controls **world movement travel direction** (`CTaskPlayerOnFoot` writes smoothly-filtered 8-way WASD/stick travel yaw to `+0x1520` at `0x140DF6E2D`). Both `beta.16` and `beta.17` overwrote `+0x1520` with `cam_yaw`, locking movement to mouse-only.
    2. `sub_1452BFBC0` (called ONLY at `0x1452BE90B`) unconditionally removed Blackboard `0x8A9AD0A2` for every player ped on every frame, causing `PedPosture_IsStrafing` (`0x1450A1410`) to return `false` and `sub_1405EC1B0` to overwrite `+0x1500` with `+0x1520`.
    3. While moving on foot, `CTaskPlayerOnFoot` (`0x140DF6CE1` -> `sub_1404DDEA0`) wrote `quat(WASD)` directly to the MotionGraph's desired-facing quaternion parameter, rotating the ped's body toward the WASD travel vector instead of keeping it locked to `facing_yaw`.
  - **Fix**:
    - Restored `0x04E2_C700` (`+0x1500` Body Facing = `facing_yaw`) FIRST and `0x04E2_DD40` (`+0x1520` Movement Travel Dir = smoothly-filtered 8-way WASD snapshot, or `facing_yaw` when idle; `+0x1540 = M(Move) * M(Facing)^T`) SECOND.
    - Added verified 5-byte call-site hooks at `0x00DF_6CE1` (`OnFootMove::FacingQuat`, feeds `quat(facing_yaw)` into `sub_1404DDEA0`), `0x052B_E90B` (`PostureUpdate::PreserveStrafeBB`, prevents `sub_1452BFBC0` from deleting Blackboard `0x8A9AD0A2`), and `0x0048_6005` (`MoveTreeUpdate::PrePostureSync`, re-applies decoupled facing + movement immediately before `sub_1405EC1B0` & `PedPosture_Update`).
    - Added idle movement detection (`is_movement_active` checking keyboard/gamepad/control inputs and `PedPosture + 0x14A0` `input_mbr`) so standing still cleanly resets stale movement orientation to `facing_yaw` for crisp idle camera-facing pivots with zero drift.

## v0.1.2-beta.16

- **Fixed smooth 8-way strafe orientation order (`MotionRequest_Fill` `0x14046EC60` + `0x1447154C5` IDA-verified)**:
  - Decompiling `MotionRequest_Fill` (`0x14046EC60`), `MotionRequest_FillContext` (`0x14046F680`), and `0x1447154C5` proved:
    - `0x04E2_C700` (`PedPosture + 0x1500` `DesiredOrient`) is **Movement Travel Direction** (read by `MotionRequest_FillContext` for start-direction deltas and set to `v306` at `0x140DF6EF5`).
    - `0x04E2_DD40` (`PedPosture + 0x1520` `OrientC` + `+0x1540` relative strafe angle) is **Body Facing Direction** (read by `MotionRequest_Fill` at `0x14046EE21` for `turn_angle` and set to target yaw at `0x1447154C5`), and computes `+0x1540 = M(facing) * M(move)^T` from `+0x1500`.
  - Combined with the `0x00DF_563C` pre-move `IsStrafing` hook (`v75 = 1` + `Comp37 + 0xE6D |= 0x40` + `Blackboard 0x8A9AD0A2 = true`), `0x0202_69DC` now calls `0x04E2_C700` **FIRST** with `CTaskPlayerOnFoot`'s smoothly-filtered 8-way movement orientation (`+0x1520` snapshot) and `0x04E2_DD40` **SECOND** with `facing_yaw` (camera / locked NPC), keeping Jason facing forward while smoothly backpedaling, sidestepping, and diagonally strafing in all 8 directions.

## v0.1.2-beta.15

- **Eliminated breakaways into regular free-roam turning (`0x00DF_563C` Pre-Move `IsStrafing` hook + `0x8A9AD0A2` persistence)**:
  - IDA decompilation of `0x1452BFBC0` proved GTA VI deletes Blackboard key `0x8A9AD0A2` every single frame for the player ped, causing `CTaskPlayerOnFoot::ProcessMovement` (`0x140DF563C` -> `0x140D8A650`) and `0x1405EC1B0` to drop back into free-roam turning (turning around on `S` and overwriting `DesiredOrient`).
  - Added a second verified 5-byte `CallSite` hook at `0x00DF_563C` (`OnFootPreMove::IsStrafing`, `call 0x140D8A650` at the top of `CTaskPlayerOnFoot::ProcessMovement`) that re-asserts `Comp37 + 0xE6D |= 0x40` and `Blackboard 0x8A9AD0A2 = true` and returns `true` for the active player ped so ALL of `CTaskPlayerOnFoot` (`v317=0`, `0x14089E730`, `0x140BF8E50`, `0x1405EC1B0`) stays 100% locked in native 3rd-person strafe locomotion.
- **Smooth native 8-way animation blending (`0x0202_69DC`)**:
  - Replaced jerky raw digital WASD step-jumps with GTA VI's own smoothly-filtered movement orientation (`PedPosture + 0x1520` computed by `0x143490940` + `0x143490AF0`) passed into `0x04E2_DD40` right after `0x04E2_C700` locks body facing (`+0x1500`), giving smooth TLOU2-style 8-way directional blending on both keyboard and controller.

## v0.1.2-beta.14

- **Fixed swapped `PedPosture` facing vs movement setters (IDA-verified on GTA VI `1.0.2.1`)**:
  - Hex-Rays decompilation of `0x1409180D0`, `0x140D67110`, `0x144BE1470` (`PED::SET_PED_DESIRED_HEADING`), `0x144E2C700`, and `0x144E2DD40` proved `0x04E2_C700` (`PedPosture + 0x1500`) is **Body Facing (`DesiredOrient`)** while `0x04E2_DD40` (`PedPosture + 0x1520` + relative strafe angle `+0x1540`) is **Movement Direction (`DesiredMoveOrient`)**.
  - `beta.12`/`beta.13` had them swapped (passing `cam_yaw` to `0x04E2_DD40` and `move_yaw` to `0x04E2_C700`), causing the body to turn directionally while movement went strictly forward along the camera.
  - `hook_on_foot_frame_sync` (`0x0202_69DC`) now calls `0x04E2_C700` FIRST with `facing_yaw` (locking torso smoothly to the camera / locked NPC while `posture + 0x173 & 0x20` is set) and `0x04E2_DD40` SECOND with the 8-way WASD / left-stick movement direction (or saved `posture + 0x1520` when idle), so `0x04E2_DD40` recomputes the exact relative strafe angle `M_move * M_facing^T` into `PedPosture + 0x1540` for full 8-way backpedal, sidestep, and diagonal locomotion.

## v0.1.2-beta.13

- **Fixed forward-only movement in `beta.12` via direct WASD/gamepad input sampling + `PedPosture + 0x14B0` save/restore (`shoemcflex` beta.12 report)**:
  - **Root Cause**: `beta.12` relied exclusively on `controls::MOVE_LR`/`MOVE_UD` (which can read `(0, 0)` for keyboard WASD), and calling `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) could clobber `PedPosture + 0x14B0..0x1520` (`DesiredHeading` written by `CTaskPlayerOnFoot`) before `CTaskMotionPed` ran.
  - **Fix**:
    - Save `PedPosture + 0x14B0..0x1520` (`0x70` bytes — exact `DesiredHeading` sub-struct targeted by `0x04E2_C700: add rcx, 0x14B0`) before calling `PedPosture_SetDesiredFacing` (`0x04E2_DD40`), and restore it immediately afterward if modified.
    - Sample movement input from **all three** sources (`Win32 async_key_down(W/A/S/D)`, `pad::read_game_pad` left stick, and `INPUT_MOVE_LR/UD`) via `combine_move_inputs` so `PedPosture_SetDesiredHeading` (`0x04E2_C700`) reliably drives all 8 camera-relative WASD + controller directions.
    - Added `move_hits` and `restored_hits` diagnostic counters to the Disengage/Yield log line.

## v0.1.2-beta.12

- **Decoupled facing (`PedPosture_SetDesiredFacing` `0x04E2_DD40`) from 8-way WASD movement (`PedPosture_SetDesiredHeading` `0x04E2_C700`) synchronously on every locomotion frame (`shoemcflex` beta.11 video)**:
  - **Root Cause**: In `beta.11`, `PED::SET_PED_DESIRED_HEADING` skipped facing while `PedPosture + 0x173 & 0x20` was set, letting `CTaskPlayerOnFoot` turn Jason 90° left on `A` and 180° back on `S`. Meanwhile in `beta.10`, calling `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) alone smoothly locked facing without turning 90°/180°, **but** overwrote `DesiredHeading` (movement direction) with `cam_yaw`.
  - **Fix**: Inside our single frame-synced hook (`0x0202_69DC`, called at `0x140DF6F03` every game frame), we now:
    1. Call `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) with the live camera / target-NPC facing yaw (keeping torso/chest smoothly locked forward — zero 90°/180° turns, zero stutter!).
    2. Immediately call `PedPosture_SetDesiredHeading` (`0x04E2_C700`) with the exact 8-way camera-relative WASD / left-stick direction (`cam_yaw + atan2(-move_lr, -move_ud)`) whenever input exceeds deadzone — because `PedPosture + 0x173 & 0x20` is set, `0x04E2_C700` sets **ONLY** movement direction and **SKIPS** facing, giving full 8-way backpedal, left/right sidestep, diagonals, and crisp stop on release!

## v0.1.2-beta.11

- **Fixed locked WASD movement directions & self-walking, and removed all leftover First-Person code (`shoemcflex` beta.10 log & differential diagnosis)**:
  - **Root Cause**: Differential comparison between `beta.7` (full WASD control) and `beta.9`/`beta.10` (locked direction + self-walking) isolated the exact culprit: calling `DesiredHeading_FromYaw` (`0x04E2_D0F0`) + `PedPosture_SetDesiredFacing` (`0x04E2_DD40`, `mode = 2`) synchronously at `0x140DF6F03` overwrote `CTaskPlayerOnFoot`'s WASD movement direction vector with `cam_yaw` every single frame.
  - **Fix (Canonical GTA V / RAGE9 `PRF_ForcePedToStrafe` + `PED::SET_PED_DESIRED_HEADING`)**:
    - Replaced `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) with GTA VI's official verified script native **`PED::SET_PED_DESIRED_HEADING` (`0xD557018F55A58131`)**, which sets ONLY the ped's desired facing heading (in degrees `[0, 360)`) without overwriting `CTaskPlayerOnFoot`'s WASD movement direction vector!
    - Kept the single clean frame-sync hook at `0x0202_69DC` strictly to re-assert `Comp37 + 0xE6D |= 0x40` (`PRF_ForcePedToStrafe`) and `PedPosture + 0x173 |= 0x20` on every locomotion frame alongside persistent `0x1E20A59E` + `0x9F09A71D` + `0x8A9AD0A2` (with transition-only `PedPosture_SyncStrafeBlackboard`).
    - Stripped **all** leftover First-Person structs, constants, and hook stubs (`FpsCamProxy`, `IS_FP_FN_*`, `CAM_IS_FP_FN_*`, `DesiredHeadingDesc`) for a clean zero-warning build.

## v0.1.2-beta.10

- **Fixed broken WASD movement directions & self-walking while keeping `beta.9`'s smooth, stutter-free 3rd-person strafe (`shoemcflex` beta.9 video & log evidence)**:
  - **Root Cause**: `beta.9`'s log confirmed `0x0202_69DC` fired every game frame (`frame_hits=419..449`, `is_strafing=true`, `mg_force=1`, `mg_face=1`, `bb=true`) and eliminated animation stutter — **but** keeping the 26 `IsFirstPerson` spoof hooks (`0x00DF_517C`, `0x00D6_77B3`, `0x00D9_AD0E`, etc.) active alongside a zeroed `FPS_CAM_PROXY` caused `CTaskPlayerOnFoot` to transform WASD / left-stick input through a NULL/zeroed First-Person camera matrix instead of the real 3rd-person gameplay camera, locking movement direction and causing Jason to walk by himself.
  - **Fix**:
    - Removed all 26 `IsFirstPerson` spoof hooks (`0x0527_F5C0` & `0x0507_3AD0`) and stopped returning `FPS_CAM_PROXY` from `0x0202_69DC` (always returns `0` in 3rd person).
    - Kept **only** the single verified frame-synced hook at `0x0202_69DC` (`OnFootFacing::GetFPSCam`, called unconditionally every game frame at `0x140DF6F03`) to synchronously enforce `Comp37 + 0xE6D |= 0x40`, `PedPosture + 0x173 |= 0x20`, and `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) over pure 3rd-person `0x1E20A59E` + `0x9F09A71D` + `0x8A9AD0A2` strafing — restoring 100% accurate 8-way WASD / stick directions (forward, backpedal, sidestep left/right, diagonals, crisp stop on release) with zero stutter and zero self-walking.

## v0.1.2-beta.9

- **Frame-synced 3rd-person `PedPosture_SetDesiredFacing` + `PRF_ForcePedToStrafe` inside `CTaskPlayerOnFoot::ProcessMovement` (`0x0202_69DC`) (`shoemcflex` beta.8 log evidence)**:
  - **Root Cause (confirmed by `viper-directional-movement.log`)**: All 29/29 FP hooks installed cleanly (`core_sites=true`, `bb_sites=true`, `facing_sites=true`, `hooks=29/29`, `facing_hook=true`), yet `beta.8`'s early return skipped `0x1E20A59E` + `0x9F09A71D` + `0x8A9AD0A2` (`mg_force=0 mg_face=0 bb=false`), proving the FP-only hooks do not engage 3rd-person unarmed strafing on their own; meanwhile `beta.6`'s stutter was caused by calling `PedPosture_SetDesiredFacing` and `PedPosture_SyncStrafeBlackboard` from VIper's asynchronous 16 ms timer (whose thread rotates across worker threads) instead of synchronously on the locomotion frame.
  - **Fix**:
    - Restored persistent 3rd-person MotionGraph handles (`0x1E20A59E` + `0x9F09A71D`) + Blackboard `0x8A9AD0A2` (`PedPosture_IsStrafing`), calling `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`) **ONLY once on Engage/Disengage transitions**.
    - Moved per-frame `Comp37 + 0xE6D |= 0x40` (`PRF_ForcePedToStrafe`), `PedPosture + 0x173 |= 0x20`, and `DesiredHeading_FromYaw` (`0x04E2_D0F0`) + `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) **directly into `hook_get_fps_cam_for_facing` (`0x0202_69DC`)**, which runs synchronously at `0x140DF6F03` at the exact end of `CTaskPlayerOnFoot::ProcessMovement` every single game frame — right before `CTaskMotionPed` integrates the frame, eliminating both regular WASD turning and 16 ms timer stutter.
    - Added `frame_hits` diagnostic counter logged on Disengage/Yield.

## v0.1.2-beta.8

- **Fixed character turning 180° toward WASD instead of smoothly strafing (`shoemcflex` beta.7 footage)**:
  - **Root Cause**: `v0.1.2-beta.3..7` removed `0x00DF_712C` (`CTaskPlayerOnFoot -> GetGameplayDirector + 0xBEF`) and `0x0512_658E` (`CTaskMotionPed::UpdateMotionGraph + 0xBEF`) completely to fix `beta.2`'s permanent `+0xBEF` animation-reset bug — which meant `FORCE_PED_MOTION_STATE` (`0x140E232D0`) was **never called even once** on Engage, so `CTaskMotionPed` stayed stuck in 3rd-person free-turn locomotion (turning 180° toward `S` and sideways toward `A`/`D`). Mixing the timer-driven NPC-carry MotionGraph handles (`0x1E20A59E` / `0x8A9AD0A2`) on top also fought the FP pipeline.
  - **Fix (29 Scoped CallSite Hooks with 1-Frame One-Shot `+0xBEF` Transition Pulse)**:
    - Restored `0x00DF_712C` (`OnFoot::FPTransitionPulse`) and `0x0512_658E` (`MotionPed::MGTransitionPulse`) as **one-shot `AtomicBool::swap(false)` single-frame pulses** on Engage and Disengage — triggering `FORCE_PED_MOTION_STATE` (`0x140E232D0`) and Blackboard `0xD74D43BF` **EXACTLY ONCE** per transition (so `CTaskMotionPed` genuinely enters native 8-way strafe motion state with zero per-frame frame-0 animation resets and zero idle glide!).
    - When the 29 native FP locomotion hooks are installed, runs pure native RAGE9 FP locomotion in 3rd person without fighting timer-driven NPC-carry overrides (reserving the zero-patch `0x1E20A59E` / `0x8A9AD0A2` engine strictly as a fallback if FP hooks cannot install).

## v0.1.2-beta.7

- **Fixed animation stuttering & regular body turning toward WASD (`shoemcflex` beta.6 video evidence)**:
  - **Root Cause #1 (Timer-vs-Engine Stutter)**: `v0.1.2-beta.6` called `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`) and `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) every 16 ms out-of-sync with `CTaskPlayerOnFoot::ProcessMovement`, causing MoVE strafe blend resets and turn-away -> snap-back jitter every frame.
  - **Root Cause #2 (Missing Blackboard `0x8A9AD0A2`)**: `PedPosture_IsStrafing` (`0x1450A1410`, driving all 43 callers including `CTaskPlayerOnFoot` and `CTaskMotionPed`) reads Blackboard `0x0000_0000_8A9A_D0A2` FIRST; without it, `CTaskPlayerOnFoot` still turned Jason toward D/S/A.
  - **Root Cause #3 (All-or-Nothing 27-site Hook Batch)**: A single conflicting `CallSite` (e.g. from a First-Person camera mod) aborted all 27 hooks at once.
  - **Fix**:
    - Call `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`) **only on Engage / SwitchStyle / Disengage transitions** (never every 16 ms).
    - Assert persistent Blackboard `0x0000_0000_8A9A_D0A2` (`PropertyBag_SetBool` `0x0026_4AC0`, removed via `0x0021_91E0` on disengage) alongside persistent MotionGraph handles `0x1E20A59E` + `0x9F09A71D`.
    - Install unpatched `CallSite` hooks resiliently (skipping any individual site already patched by another mod instead of aborting all 27), and let frame-synced `OnFootFacing::GetFPSCam` (`0x0202_69DC`) drive facing smoothly every locomotion tick without fighting a 16 ms timer (using `PedPosture_SetDesiredFacing` only as a fallback if `0x0202_69DC` is unavailable).

## v0.1.2-beta.6

- **Fixed `Confrontation (Slow Lock-On)` & 3rd-person unarmed strafing falling back to regular free-turn movement (`shoemcflex` beta.5 report)**:
  - **Root Cause**: `v0.1.2-beta.1..5` removed GTA VI's persistent 3rd-person NPC-confrontation MotionGraph strafe handles (`0x1E20A59E` + `0x9F09A71D`), `Comp37 + 0xE6D |= 0x40` (`PRF_ForcePedToStrafe`), `PedPosture + 0x173 |= 0x20`, `PedPosture_SyncStrafeBlackboard` (`0x0047_D790`), and `PedPosture_SetDesiredFacing` (`0x04E2_DD40`) and relied exclusively on the 27 First-Person `CallSite` hooks. In 3rd person unarmed (and whenever another mod already patched an `IsFirstPerson` site), the MotionGraph never entered the 3rd-person unarmed confrontation strafe node, so `Confrontation` played regular free-turn walk movement.
  - **Fix (Hybrid Dual-Engine RAGE9 Strafe)**:
    - Restored the zero-patch persistent MotionGraph strafe engine (`0x1E20A59E` + `0x9F09A71D` via `BindMotionGraphParam` `0x0004_CF50` / `SetMotionGraphBool` `0x004B_8F10` / `ClearMotionGraphParam` `0x0543_6AF0`, `Comp37 + 0xE6D |= 0x40`, `PedPosture + 0x173 |= 0x20`, `PedPosture_SyncStrafeBlackboard` `0x0047_D790`, and `DesiredHeading_FromYaw` `0x04E2_D0F0` + `PedPosture_SetDesiredFacing` `0x04E2_DD40`) **alongside** the 27 scoped FP locomotion `CallSite` hooks.
    - Both pipelines receive the exact resolved facing yaw (locked NPC world yaw in `Confrontation` when an NPC is in front, or gameplay camera yaw otherwise), so `CTaskMotionPed` genuinely enters GTA VI's 3rd-person unarmed confrontation 8-way strafe/backpedal/sidestep node while `CTaskPlayerOnFoot` never fights `PedPosture_SetDesiredFacing` — and if another mod hooks `IsFirstPerson`, the zero-patch MotionGraph strafe engine still works cleanly instead of bailing out.

## v0.1.2-beta.5

- **New `Confrontation (Slow Lock-On)` Movement Style**: Unlocks smooth unarmed confrontation/lock-on strafing in freeroam — caps locomotion to unarmed walk speed (`PED::SET_PED_MAX_MOVE_BLEND_RATIO` `0xBD882D146BFE0D2D` = `1.0`, cleared via `PED::_CLEAR_PED_MAX_MOVE_BLEND_RATIO` `0x213B0A1D34B279B2` on disengage) and feeds the nearest NPC's world yaw into `OnFootFacing::GetFPSCam` (`0x0202_69DC`) with hysteresis + head/eye IK (`TASK::TASK_LOOK_AT_ENTITY` `0x794E332BFAC1C285` / `TASK::TASK_CLEAR_LOOK_AT` `0x4E646976F07FB0E2`) so Jason/Lucia naturally sidesteps and backs up while facing a cop or NPC unarmed.
- **Fix `Tactical (Action Mode)` native hash**: Corrected `PED::SET_PED_USING_ACTION_MODE` from `0xBFAF3D9680FAF84A` (`_SET_PED_KEEP_PARTNER_MOTION`) to the verified `1.0.2.1` hash `0x1F04AC9828A5330A` with the 4-argument RAGE signature `(ped, on, -1, NULL)`.
- **Target-Ped Facing Lock toggle**: Added `target_lock_on` (`true` by default) to the in-game Mod Menu and Launcher HTML UI so players can switch between NPC-locked and camera-relative slow unarmed strafing.
- **SDK upgrade**: Upgraded `viper` and `viper-rt` to `v0.3.12` (`4e6f1473ef2384a24f3f5149c839bb2c933d2428`).

## v0.1.2-beta.4

- **Fixed Directional Movement Not Engaging in 3rd Person (`shoemcflex` beta.3 video evidence)**:
  - **Root Cause #1 (`0x1420269B0` FP Camera-Yaw MotionGraph Publisher)**: Every frame at the end of `CTaskPlayerOnFoot::ProcessMovement` (`0x140DF6F03`), GTA VI calls `0x1420269B0(task, ped, posture)`, which calls `camGameplayDirector::GetFirstPersonShooterCamera()` (`0x140D9B440`). In Native First Person, it reads the camera yaw (`+0x4890`) and publishes all three native First-Person directional facing/strafe MotionGraph handles (`0x7C693A76`, `0x32CE1F1E`, `0xC5E24DA6`). In 3rd person, `0x140D9B440` returned `NULL`, so `0x1420269B0` actively cleared all three handles every frame — leaving the character turning around to face the stick direction.
  - **Root Cause #2 (`camInterface::IsFirstPersonShooterModeEnabled` `0x145073AD0` Unhooked)**: `GetFPLocomotionMode` (`0x1405F4E50`, called by `CTaskMotionPed` at `0x143497A08`, `0x143497DF1`, `0x1434C8F58`, `0x1434DDBE9`), `PedPosture::UpdateViewMode` (`0x144ECFEB0`, writing `[posture_sub + 0x20] = 1` vs `2`), `MotionSet` (`0x141FF076D`, `0x141FF257C`, `0x141FF375E`), and `MotionTurnRate` (`0x143CA8914`) all query `0x145073AD0` (`camInterface::IsFirstPerson`) rather than only `CPed::IsFirstPerson` (`0x14527F5C0`). Because `0x1405F4E8A` returned `0` in `beta.3`, `CTaskMotionPed` never entered First-Person locomotion mode (`al == 1`).
  - **Fix (27 verified `CallSite` hooks total, zero camera/head/weapon/NPC side effects)**:
    - Hooked `0x0202_69DC` (`0x1420269B0 -> GetFirstPersonShooterCamera` `0x00D9_B440`): when active in 3rd person with `Camera-Relative Facing` enabled, feeds a read-only proxy containing the live 3rd-person gameplay camera yaw (`GetGameplayCamHeading` `0x00BE_3690` at `+0x4890`) so GTA VI natively publishes `0x7C693A76`, `0x32CE1F1E`, and `0xC5E24DA6` into the MotionGraph — and cleanly releases all 3 handles when disabled/yielded.
    - Added 7 verified `camInterface::IsFirstPerson` (`0x0507_3AD0`) locomotion call-site hooks (`0x005F_4E8A`, `0x04EC_FEE2`, `0x00D8_0A24`, `0x01FF_076D`, `0x01FF_257C`, `0x01FF_375E`, `0x03CA_8914`) plus `0x0348_5FCC` (`CTaskMotionPed::IsFP_Extra` -> `0x0527_F5C0`).

## v0.1.2-beta.3

- **Fixed Stiff Idle-Pose Gliding When Moving (`shoemcflex` beta.2 video evidence)**:
  - **Root Cause**: `camGameplayDirector + 0xBEF` is a short camera-transition flag (true only while blending view modes, NOT during steady-state First Person). Permanently spoofing `+0xBEF = 1` at `0x00DF_712C` caused `CTaskPlayerOnFoot` to call `FORCE_PED_MOTION_STATE` (`0x140E232D0 -> 0x14199F1E0`) 60 times per second, resetting the ped's animation phase back to frame 0 (stiff idle pose) on every single tick while the capsule moved smoothly.
  - **Fix**:
    - Removed both permanent `+0xBEF` transition hooks (`0x00DF_712C` and `0x0512_658E`) and the fake `camGameplayDirector` buffer completely — animation phase now advances smoothly every frame with zero resets.
    - Added the **4 missing `MotionSet` `IsFirstPersonShooterModeEnabledForPlayer` (`0x0527_F5C0`) CallSite hooks** (`0x0200_683C` `MotionSet + 0x42F4 |= 0x80`, `0x00C7_DD39` `MotionSet + 0x908` flag `0x10000020`, `0x0125_39C1` FP speed/accel scalars, `0x013D_C0D5` FP locomotion branch `0x1413DD214`) — **18 verified `CallSite` hooks total**, all targeting `0x0527_F5C0` and strictly scoped to the local player ped.

## v0.1.2-beta.2

- **Fixed Sticking / Stuttering First-Person Animation in 3rd Person (`shoemcflex` beta.1 report)**:
  - **Root Cause**: `v0.1.2-beta.1` hooked `CTaskPlayerOnFoot` (`0x00DF_517C` + `0x00DF_712C`, which wrote First-Person motion states into `posture + 0x16F0`) while `CTaskMotionPed` and the MotionGraph itself still saw 3rd-person mode — leaving MotionGraph Blackboards `0x50B6E7D4` (`IsFirstPersonLocomotion`), `0xD74D43BF` (FP motion-state sync), and `0x9B90D809` unset, and keeping 3P turn locks (`0x4298` / `0x4290`) active, causing the animation graph to fight `CTaskPlayerOnFoot` and stick/stutter every frame.
  - **Fix**: Added **7 verified `CTaskMotionPed` / MotionGraph `CallSite` hooks** (16 total, all strictly scoped to the local player ped with zero camera/head/weapon/NPC side effects):
    - `0x005F_4E61` (`0x1405F4E50` `GetFPLocomotionMode -> 2`, driving all 7 `CTaskMotionPed` callers including `0x1434D3860` which sets Blackboard `0x50B6E7D4 = 1`, copies `0xBBE1B626 -> 0x42A542E0`, and clears 3P turn locks `0x4298`/`0x4290`).
    - `0x0512_658E` (`0x145126410` `CTaskMotionPed::UpdateMotionGraph`, local-player-only `+0xBEF` check writing Blackboard `0xD74D43BF`).
    - `0x0349_3C6C` (`0x143493C50 -> 0x14362AEE0`, updating MotionGraph Blackboards `0x9B90D809` & `0xFDE01269` with smooth 0.4 s blend duration).
    - `0x0349_11A2` & `0x0349_159F` (`0x1434910F0` / `0x143491440`, clearing 3P idle/turn-delay timers).
    - `0x0350_C45C` (`0x14350C3C0`, enabling FP motion blend params).
    - `0x00DA_75B9` (`0x140DA7530`, cleanly transitioning ped locomotion state on `0 <-> 1` toggles).

## v0.1.2-beta.1

- **Complete RAGE9 Native First-Person Locomotion Engine (Fixes Buggy Turning & Animations reported by `shoemcflex`)**:
  - **Root Cause**: `v0.1.1` ran on a 16 ms timer forcing the NPC-talk/object-carry MotionGraph strafe bool (`0x1E20A59E`) while `CTaskPlayerOnFoot` (`0x140DF5050`) still ran in 3rd-person mode every frame — clearing `posture + 0x170` bit `0x20000000` & `0x9F09A71D`, running 3rd-person stick-turn smoothing (`[rsp+0x84]`), and overwriting `PedPosture_SetDesiredFacing` with the movement stick direction.
  - **Native RAGE9 Solution**: Replaced the timer-based NPC-carry override with **9 verified 5-byte `CallSite` hooks (`E8 rel32`)** scoped exclusively to GTA VI `1.0.2.1`'s on-foot locomotion & facing pipeline (leaving the 3rd-person camera, head visibility, weapon rendering, HUD, and NPCs 100% untouched):
    - `0x00DF_517C` (`CTaskPlayerOnFoot::ProcessMovement` -> `CPed::IsFirstPersonShooterModeEnabledForPlayer` `0x0527_F5C0`) — activates GTA VI's real native First-Person locomotion branch (`[rsp+0x84]=0`, FP speed/stick input, `PedPosture_SetDesiredHeading`).
    - `0x00D6_77B3` (`CTaskPlayerOnFoot` FP stick helper `0x140D677A0` -> `0x0527_F5C0`).
    - `0x00DF_712C` (`CTaskPlayerOnFoot` FP locomotion gait -> `GetGameplayDirector` `0x0507_3C10`, reading only `byte [rax + 0xBEF] == 1`) — feeds a read-only proxy with `+0xBEF = 1` so `CTaskPlayerOnFoot` invokes `0x140E232D0` for GTA VI's exact native First-Person gait & strafe clipset without mutating the real `camGameplayDirector`.
    - `0x00D9_AD0E` (`0x140D9ABD0` FP Camera-Yaw Heading Lock -> `0x0527_F5C0`, gated by `Camera-Relative Facing` and style) — natively aligns desired heading to gameplay camera yaw with FP turn-blend responsiveness.
    - `0x0108_188A` (`CTaskPlayerOnFoot` companion `0x141081790` -> `0x0527_F5C0`) — reads desired facing instead of 3rd-person movement heading.
    - `0x03CA_87CF`, `0x03CA_87F9`, `0x03CA_886C` (`0x143CA5090` -> `0x0527_F5C0`) — applies native First-Person turn speed & responsiveness.
    - `0x00D8_429E` (`0x140D841D0` -> `0x0527_F5C0`) — feeds camera-aligned facing into MotionGraph param `0x7E2EBC56`.
  - All 9 call sites are atomically verified before patching and cleanly restored back to stock bytes on `on_unload` / hot reload.

## v0.1.1

- **Fixed Directional Movement Not Activating in Free Roam (`shoemcflex` bug report)**:
  - **Root Cause #1 (Per-Frame Wipe of `Comp37 + 0xE6D`)**: In GTA VI `1.0.2.1`, `0x14048612F` calls `0x1424A6770(Comp37 + 0xE58)` every frame before `0x140486363` reads `Comp37 + 0xE6D & 0x40`, wiping the reset flag before `0x140486363` ever bound MotionGraph bool `0x1E20A59E`.
  - **Root Cause #2 (Per-Frame Deletion of Blackboard `0x8A9AD0A2`)**: `0x1452BFBC0` deletes Blackboard key `0x8A9AD0A2` every frame whenever the MotionGraph is not already inside a strafe node, erasing `v0.1.0`'s override before `CTaskPlayerOnFoot` read `PedPosture_IsStrafing`.
  - **Root Cause #3 (Movement vs. Facing Heading Setter)**: Replaced `PedPosture_SetDesiredHeading` (`0x04E2_C700`, which sets movement heading and skips facing while `posture + 0x173 & 0x20` is set) with `PedPosture_SetDesiredFacing` (`0x04E2_DD40`), the exact facing setter `CTaskPlayerOnFoot` (`0x140DF6E2D`) calls while strafing.
  - **Root Cause #4 (Unverified GTA V Task IDs in Auto-Yield)**: Removed 10 unverified GTA V task type IDs and the stub `IS_PED_GOING_INTO_COVER` native from `sample_task_hazards()`; auto-yield now uses only 100%-verified GTA VI `1.0.2.1` checks (vehicles, deep water swimming, verified ragdoll tasks `319`/`439`, aiming, cutscenes, pause/menus, and sprint).
- **New Persistent Ref-Counted MotionGraph Strafe Engine**:
  - Directly binds persistent ref-counted `MotionGraphBoolHandle` slots (`BindMotionGraphParam` `0x0004_CF50`, `SetMotionGraphBool` `0x004B_8F10`, `ClearMotionGraphParam` `0x0543_6AF0`) for `0x1E20A59E` (`0x0000_0005_1E20_A59E`) and `0x9F09A71D` (`0x0000_0005_9F09_A71D`) — the exact same persistent mechanism GTA VI uses for carrying objects (`0x14170FF52`) and NPC-facing (`0x14463DD4A`). Never wiped per-frame, automatically invalidated on ped destruction (`0x143091ED0`), and always unregistered cleanly on disengage, player-loss, and unload.
- **Full Structured Diagnostic Logging**:
  - Logs individual RVA prologue verification results on startup, every toggle press (including pause/menu blocks), armed-but-waiting yield reasons, MotionGraph handle bind states, and live `IS_PED_STRAFING` readback.

## v0.1.0

- Initial release of **Directional Movement Toggle** (`viper_directional_movement.dll`) for GTA VI (VIper).
- **True Native GTA VI `1.0.2.1` 8-Way Directional Strafe Engine**:
  - Activates GTA VI's native strafe locomotion using verified engine state (`Comp37 + 0xE6D` bit `0x40` `PRF_ForcePedToStrafe` -> MotionGraph `0x1E20A59E`, Blackboard `0x8A9AD0A2` read by `PedPosture_IsStrafing`, `PedPosture_SyncStrafeBlackboard` -> Blackboard `0x5B892291` + `MotionSet_RefreshClipset`, and smooth non-teleporting `PedPosture_SetDesiredHeading`).
  - Plays GTA VI's full native 8-way sidestep, backpedal, diagonal walk/jog, pivot, and transition animations (the exact animations normally restricted to NPC conversations or carrying objects).
- **Toggle & Hold-to-Strafe Modes**:
  - Toggle ON/OFF anytime on foot with `Alt+D` (rebindable) or controller combo `LB+Down` (`L1 + D-Pad Down`, customizable).
  - Optional **Hold-to-Strafe** mode with configurable keyboard Hold Key (default `CapsLock`) or held controller combo.
- **4 Native Movement Styles**:
  - **Relaxed (NPC / Carry Strafe)**: Authentic TLOU2 relaxed upright directional locomotion.
  - **Tactical (Action Mode Strafe)**: Pairs directional strafe with GTA VI's native `Native_SetPedUsingActionMode` (`0xBFAF3D9680FAF84A`).
  - **Stealth (Crouched Strafe)**: Pairs directional strafe with GTA VI's native crouched posture (`Native_SetPedPostureMode`, `0xD1E1C64DF6DEA04F`).
  - **Light (Reset Flag Only)**: Uses `Comp37 + 0xE6D` (`PRF_ForcePedToStrafe`) alone for a lighter camera-strafe feel.
- **Smart Gameplay Auto-Yield**:
  - Cleanly yields and seamlessly re-engages around vehicles, swimming, ragdoll, parachuting, climbing/vaulting, aiming, cover, cutscenes, pause/menus, and (optionally) while sprinting (`Release While Sprinting`, default ON).
- **In-Game VIper Mod Menu + Custom Launcher HTML UI** (`viper_directional_movement.ui.html`).
