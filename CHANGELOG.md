# Changelog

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
