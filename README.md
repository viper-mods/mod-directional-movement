# Directional Movement Toggle (GTA VI / VIper)

Toggle **The Last of Us Part II**-style 8-way camera-relative directional movement anytime on foot in GTA VI free roam!

GTA VI already has gorgeous built-in 8-way directional locomotion animations (sidestep, backpedal, diagonal walk/jog, smooth foot pivots), but vanilla gameplay normally restricts them to talking to NPCs or carrying certain objects. **Directional Movement Toggle** unlocks that exact native strafe locomotion system in free roam whenever you want.

## Features

- **True Native GTA VI `1.0.2.1` Directional Locomotion**: Uses verified native engine strafe flags and posture desired-heading (never hacky teleport rotation), so all built-in sidestep, backpedal, diagonal, and pivot animations blend naturally.
- **Toggle & Hold Modes**:
  - **Toggle Mode (Default)**: Press `Alt+D` (or `LB + D-Pad Down` / `L1 + Down` on controller) to toggle Directional Movement ON/OFF anytime on foot.
  - **Hold-to-Strafe Mode**: Switch Activation Mode to `Hold` to strafe smoothly while holding your Hold Key (default `CapsLock`) or controller combo, returning to normal movement the moment you let go.
- **4 Movement Styles**:
  - **Relaxed (NPC / Carry Strafe)** — Upright TLOU2-style directional locomotion (default).
  - **Tactical (Action Mode Strafe)** — Combines directional strafe with GTA VI's native Action Mode posture.
  - **Stealth (Crouched Strafe)** — Crouched TLOU2-style stealth directional movement.
  - **Light (Reset Flag Only)** — Lightweight native `PRF_ForcePedToStrafe` reset flag without the Blackboard override.
- **Smart Auto-Yield**: Automatically yields while driving, swimming, ragdolled, climbing/vaulting, parachuting, aiming, in cover, in cutscenes, paused/in menus, or while sprinting (`Release While Sprinting`, enabled by default) — and seamlessly re-engages once you're back on foot!
- **In-Game Mod Menu & Custom VIper Launcher Settings UI**: Full live configuration in-game (auto-assigned `F5`–`F12` in VIper Key Bindings) and inside the VIper Launcher's Installed Mods tab (`viper_directional_movement.ui.html`).

## Building

```sh
cargo test
cargo build --release --target x86_64-pc-windows-msvc
```
