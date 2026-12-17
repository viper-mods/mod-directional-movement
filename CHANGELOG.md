# Changelog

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
