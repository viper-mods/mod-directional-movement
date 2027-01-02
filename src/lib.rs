//! Directional Movement Toggle (`viper_directional_movement`) for GTA VI (VIper).
//!
//! Unlocks GTA VI's built-in TLOU2-style 8-way camera-relative directional strafe locomotion
//! (the exact sidestep, backpedal, diagonal walk/jog, and foot-pivot animation system normally
//! restricted to NPC conversations and carrying objects) anytime on foot in free roam.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code))]

extern crate alloc;

mod config;
mod state;
mod strafe_engine;

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use core::cell::RefCell;

use viper::controls;
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::pad;
use viper::{Flow, Game, Key, Mod, Ped, Result};
use viper_rt::command::Handle;

use crate::config::{
    default_toggle_chord, ActivationMode, ModConfig, DEFAULT_TOGGLE_KEY_LABEL, HOLD_KEY_CHOICES,
    MovementStyle, PAD_COMBO_CHOICES, SETTING_ACTIVATION_MODE, SETTING_ACTIVE, SETTING_CAMERA_FACING,
    SETTING_CONFRONTATION_SLOW_WALK, SETTING_HOLD_KEY, SETTING_HUD_TOASTS, SETTING_OUTDOOR_IFM,
    SETTING_PAD_COMBO, SETTING_RELEASE_ON_SPRINT, SETTING_STYLE, SETTING_TARGET_LOCK_ON,
};
use crate::state::{GameplayContext, PauseWatch, StrafeEffect, StrafeMachine, YieldReason};
use crate::strafe_engine::{
    clear_look_at, clear_strafe_state, combine_move_inputs, disengage_strafe, engage_strafe, find_confrontation_target, frame_hook_hits,
    heading_clobber_restored_hits, is_in_swim_water, is_ped_aiming, is_ped_strafing, maintain_strafe, move_heading_applied_hits,
    ready_player, set_facing_yaw_override, set_move_input, set_ped_motion_focus_entity, stick_smooth_hits, switch_style,
    task_look_at_entity, uninstall_hooks, OutdoorIfm, StyleOptions, TaskHazards,
};

const MOD_VERSION: &str = env!("CARGO_PKG_VERSION");
const TICK_INTERVAL_MS: u64 = 16;
const LOOK_AT_REFRESH_MS: u64 = 500;
const LOOK_AT_DURATION_MS: i32 = 1500;

const PAGE_MAIN: u32 = 0;

// Menu row indices on PAGE_MAIN
const ROW_ACTIVE: usize = 0;
const ROW_ACTIVATION_MODE: usize = 1;
const ROW_STYLE: usize = 2;
const ROW_RELEASE_SPRINT: usize = 3;
const ROW_CAMERA_FACING: usize = 4;
const ROW_TARGET_LOCK_ON: usize = 5;
const ROW_CONFRONTATION_SLOW_WALK: usize = 6;
const ROW_OUTDOOR_IFM: usize = 7;
const ROW_HUD_TOASTS: usize = 8;
const ROW_HOLD_KEY: usize = 9;
const ROW_PAD_COMBO: usize = 10;

// Win32 virtual keys for modifier guard on single hold keys & direct WASD movement sampling.
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_W: i32 = 0x57;
const VK_A: i32 = 0x41;
const VK_S: i32 = 0x53;
const VK_D: i32 = 0x44;

#[derive(Default)]
struct InputEdges {
    prev_pad_combo_down: bool,
    last_logged_wait: Option<YieldReason>,
    locked_target_slot: Option<u32>,
    last_look_at_ms: u64,
}

struct ModState {
    config: ModConfig,
    toggle_key_label: String,
    machine: StrafeMachine,
    ifm: OutdoorIfm,
    trace: strafe_engine::ReversalTrace,
    last_player: Option<Handle>,
    deferred_release: Option<MovementStyle>,
    pause_watch: PauseWatch,
    edges: InputEdges,
}

impl ModState {
    /// Release only our previous ped's overrides after a loading gap. Forced action mode
    /// belongs to the player and needs releasing even if respawn replaced the ped.
    fn release_when_ready(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        let current = me.handle().ok();
        if let Some(style) = self.deferred_release.take() {
            self.ifm.sync(g, me, false);
            if current.is_some() && current == self.last_player {
                let _ = disengage_strafe(g, me, style, false);
            } else if style.uses_forced_action_mode() {
                let _ = strafe_engine::set_player_action_mode_forced(g, false);
            }
        }
        self.last_player = current;
    }

    fn new(config: ModConfig, toggle_key_label: String) -> Self {
        Self {
            config,
            toggle_key_label,
            machine: StrafeMachine::default(),
            ifm: OutdoorIfm::default(),
            trace: Default::default(),
            last_player: None,
            deferred_release: None,
            pause_watch: PauseWatch::default(),
            edges: InputEdges::default(),
        }
    }
}

viper::register!(register);

fn register(m: &mut Mod) {
    m.author("VIper Community")
        .description("Toggle TLOU2-style 8-way directional strafe movement in GTA VI free roam")
        .url("https://viper-mods.com");

    let mut initial = ModConfig::default();
    initial.apply_lookup(|k| m.setting(k));

    let toggle_key_label = m
        .key_setting("toggle")
        .map(|s| s.to_string())
        .unwrap_or_else(|| DEFAULT_TOGGLE_KEY_LABEL.to_string());

    let state = Rc::new(RefCell::new(ModState::new(initial, toggle_key_label)));

    // Primary toggle action (default `Alt+D`, collision-free across all VIper store mods).
    {
        let st = Rc::clone(&state);
        m.action("toggle", default_toggle_chord(), move |g| {
            handle_toggle_action(g, &st, "hotkey")
        });
    }

    // Optional unbound action to cycle between the 4 native Movement Styles.
    {
        let st = Rc::clone(&state);
        m.unbound_action("cycle_style", move |g| {
            let (next_style, hud_toasts) = {
                let mut s = st.borrow_mut();
                s.config.style = s.config.style.next();
                (s.config.style, s.config.hud_toasts)
            };
            save_config(g, &st.borrow().config);
            viper::log!(
                "directional-movement: cycled style -> {}",
                next_style.key_name()
            );
            if hud_toasts {
                let _ = g.notify(&format!(
                    "Directional Style: {}",
                    next_style.display_name()
                ));
            }
            Ok(())
        });
    }

    // Standardized Mod Menu (auto-assigned F5-F12 in VIper Launcher's Key Bindings tab).
    m.mod_menu(DirectionalMenu {
        state: Rc::clone(&state),
    });

    // Start the 60 Hz locomotion controller once the player enters the world.
    {
        let st = Rc::clone(&state);
        m.on_start(move |g| {
            // apply_native_strafe installs hooks only on the first eligible engagement.
            let summary = {
                let s = st.borrow();
                format!(
                    "hooks=deferred active={} mode={} style={} slow_conf={} outdoor_ifm={} sprint_yield={} cam_face={} toggle_key={} hold={} pad={}",
                    s.config.active,
                    s.config.activation_mode.key_name(),
                    s.config.style.key_name(),
                    s.config.confrontation_slow_walk,
                    s.config.outdoor_ifm,
                    s.config.release_on_sprint,
                    s.config.camera_facing,
                    s.toggle_key_label,
                    s.config.hold_key_name(),
                    s.config.pad_combo_str
                )
            };
            viper::log!("directional-movement v{MOD_VERSION}: started ({summary})");

            let tick_st = Rc::clone(&st);
            g.every(TICK_INTERVAL_MS, move |g| {
                on_tick(g, &tick_st);
                Ok(Flow::Continue)
            });
            Ok(())
        });
    }

    // Cleanly disable native directional strafe and restore all call sites on hot reload / unload.
    {
        let st = Rc::clone(&state);
        m.on_unload(move |g| {
            let mut s = st.borrow_mut();
            if let Some(style) = s.machine.force_disengage() {
                s.deferred_release = Some(style);
            }
            if let Some((me, _)) = ready_player(g) {
                s.release_when_ready(g, &me);
            }
            s.ifm = OutdoorIfm::default();
            uninstall_hooks();
            viper::log!("directional-movement v{MOD_VERSION}: unloaded cleanly");
            Ok(())
        });
    }
}

/// Persists all settings to `mods/viper-directional-movement/settings.toml`.
fn save_config(g: &Game<'_>, cfg: &ModConfig) {
    let settings = g.settings();
    let _ = settings.set(SETTING_ACTIVE, cfg.active);
    let _ = settings.set(SETTING_ACTIVATION_MODE, cfg.activation_mode.key_name());
    let _ = settings.set(SETTING_STYLE, cfg.style.key_name());
    let _ = settings.set(SETTING_RELEASE_ON_SPRINT, cfg.release_on_sprint);
    let _ = settings.set(SETTING_CAMERA_FACING, cfg.camera_facing);
    let _ = settings.set(SETTING_TARGET_LOCK_ON, cfg.target_lock_on);
    let _ = settings.set(
        SETTING_CONFRONTATION_SLOW_WALK,
        cfg.confrontation_slow_walk,
    );
    let _ = settings.set(SETTING_OUTDOOR_IFM, cfg.outdoor_ifm);
    let _ = settings.set(SETTING_HUD_TOASTS, cfg.hud_toasts);
    let _ = settings.set(SETTING_HOLD_KEY, cfg.hold_key_name());
    let _ = settings.set(SETTING_PAD_COMBO, &cfg.pad_combo_str);
    let _ = settings.save();
}

/// Handles a toggle hotkey or controller-combo press.
fn handle_toggle_action(
    g: &Game<'_>,
    state: &Rc<RefCell<ModState>>,
    source: &'static str,
) -> Result<()> {
    let now = g.now_ms();
    let is_paused = state
        .borrow_mut()
        .pause_watch
        .update(viper::commands::game_timer(g), now);
    let menu_blocking = viper::host::any_menu_blocking();
    if is_paused || menu_blocking {
        viper::log!(
            "directional-movement: toggle ({source}) ignored (paused={is_paused} menu={menu_blocking})"
        );
        return Ok(());
    }

    let (mode, now_active, style, hud_toasts, key_label, current_yield) = {
        let mut s = state.borrow_mut();
        if s.config.activation_mode == ActivationMode::Hold {
            // If in Hold mode and the player presses the Toggle hotkey, switch to Toggle ON
            // so the hotkey always feels immediately responsive.
            s.config.activation_mode = ActivationMode::Toggle;
            s.config.active = true;
        } else {
            s.config.active = !s.config.active;
        }
        s.edges.last_logged_wait = None;
        (
            s.config.activation_mode,
            s.config.active,
            s.config.style,
            s.config.hud_toasts,
            s.toggle_key_label.clone(),
            s.machine.last_yield(),
        )
    };

    save_config(g, &state.borrow().config);
    viper::log!(
        "directional-movement: toggle ({source}) -> active={} mode={} style={}",
        now_active,
        mode.key_name(),
        style.key_name()
    );

    if hud_toasts {
        let msg = if now_active {
            if let Some(why) = current_yield {
                format!(
                    "Directional Movement ON ({}, waiting: {}). Press {key_label} to turn off.",
                    style.display_name(),
                    why.label()
                )
            } else {
                format!(
                    "Directional Movement ON ({}). Press {key_label} to turn off.",
                    style.display_name()
                )
            }
        } else {
            format!("Directional Movement OFF. Press {key_label} to turn on.")
        };
        let _ = g.notify(&msg);
    }
    Ok(())
}

/// Polls whether the configured Hold-to-Strafe keyboard key is currently held.
fn is_hold_key_down(key: Option<Key>) -> bool {
    let Some(k) = key else {
        return false;
    };
    let vk = k.vk();
    if vk == 0 {
        return false;
    }
    // If the user explicitly bound `Alt`, allow Alt without the modifier guard.
    if k != Key::Alt
        && (viper::host::async_key_down(VK_CONTROL) || viper::host::async_key_down(VK_MENU))
    {
        return false;
    }
    viper::host::async_key_down(vk as i32)
}

/// Samples verified GTA VI `1.0.2.1` gameplay guards for the current player ped.
fn sample_gameplay_context(g: &Game<'_>, me: &Ped<'_>, game_paused: bool, tasks: TaskHazards) -> GameplayContext {
    let in_vehicle = me.vehicle().ok().flatten().is_some();
    let cutscene_active = g.cutscene_active();
    let menu_open = viper::host::any_menu_blocking();
    let swimming = me
        .position()
        .ok()
        .is_some_and(|pos| is_in_swim_water(pos.z, g.water_height(pos).ok().flatten()));
    let aiming = g.is_aiming() || is_ped_aiming(g, me) || controls::pressed(g, controls::AIM);
    let sprinting = controls::pressed(g, controls::SPRINT);

    GameplayContext {
        ped_slot: me.entity().slot(),
        ped_alive: true, // ready_player checked this before any task sampling.
        in_vehicle,
        swimming,
        ragdolled: tasks.ragdolled,
        parachuting: false,
        climbing: false,
        aiming,
        in_cover: false,
        cutscene_active,
        game_paused,
        menu_open,
        sprinting,
    }
}

/// Updates or clears the Confrontation target-ped facing lock + head/eye look-at IK +
/// native Motion Focus (`PED::_SET_PED_MOTION_FOCUS_ENTITY`, `0xB666544A553F11C4`),
/// returning the locked target's world facing yaw (radians) when locked onto an NPC.
fn sync_confrontation_target(
    g: &Game<'_>,
    me: &Ped<'_>,
    state: &Rc<RefCell<ModState>>,
    enabled: bool,
    now: u64,
) -> Option<f32> {
    if !enabled {
        let had_lock = {
            let mut s = state.borrow_mut();
            s.edges.locked_target_slot.take().is_some()
        };
        set_facing_yaw_override(None);
        if had_lock {
            let _ = clear_look_at(g, me);
            let _ = set_ped_motion_focus_entity(g, me, None);
        }
        return None;
    }

    let current_slot = state.borrow().edges.locked_target_slot;
    match find_confrontation_target(g, me, current_slot) {
        Some((slot, handle, yaw)) => {
            set_facing_yaw_override(Some(yaw));
            let (changed, should_refresh_ik) = {
                let mut s = state.borrow_mut();
                let changed = s.edges.locked_target_slot != Some(slot);
                let stale = now.saturating_sub(s.edges.last_look_at_ms) >= LOOK_AT_REFRESH_MS;
                if changed || stale {
                    s.edges.locked_target_slot = Some(slot);
                    s.edges.last_look_at_ms = now;
                    (changed, true)
                } else {
                    (false, false)
                }
            };
            if changed {
                let _ = set_ped_motion_focus_entity(g, me, Some(handle));
            }
            if should_refresh_ik {
                let _ = task_look_at_entity(g, me, handle, LOOK_AT_DURATION_MS);
            }
            Some(yaw)
        }
        None => {
            let had_lock = {
                let mut s = state.borrow_mut();
                s.edges.locked_target_slot.take().is_some()
            };
            set_facing_yaw_override(None);
            if had_lock {
                let _ = clear_look_at(g, me);
                let _ = set_ped_motion_focus_entity(g, me, None);
            }
            None
        }
    }
}

/// Resolves the desired facing yaw (radians) for the active tick:
/// target NPC yaw when locked in Confrontation mode, else gameplay camera yaw when `camera_facing` is ON.
fn resolve_facing_yaw(g: &Game<'_>, camera_facing: bool, locked_yaw: Option<f32>) -> Option<f32> {
    if !camera_facing {
        return None;
    }
    locked_yaw.or_else(|| Some(g.gameplay_camera().rotation.yaw))
}

/// 60 Hz main tick: handles controller combos, Hold-mode polling, smart auto-yield, and native strafe updates.
fn on_tick(g: &Game<'_>, state: &Rc<RefCell<ModState>>) {
    let now = g.now_ms();
    let game_paused = state
        .borrow_mut()
        .pause_watch
        .update(viper::commands::game_timer(g), now);

    let Some((me, tasks)) = ready_player(g) else {
        let mut s = state.borrow_mut();
        if let Some(style) = s.machine.force_disengage() {
            s.deferred_release = Some(style);
            s.edges.locked_target_slot = None;
            s.trace = Default::default();
            clear_strafe_state();
            viper::log!("directional-movement: player ped unavailable, cleared strafe state");
        }
        return;
    };

    state.borrow_mut().release_when_ready(g, &me);
    strafe_engine::trace_tick(&mut state.borrow_mut().trace, &me);
    let ctx = sample_gameplay_context(g, &me, game_paused, tasks);
    let pad_state = pad::read_game_pad(now);

    let (cfg, pad_combo_down) = {
        let s = state.borrow();
        let down = s.config.pad_combo_mask != 0
            && pad_state.connected
            && (pad_state.buttons & s.config.pad_combo_mask) == s.config.pad_combo_mask;
        (s.config.clone(), down)
    };

    let pad_combo_just_pressed = {
        let mut s = state.borrow_mut();
        let edge = pad_combo_down && !s.edges.prev_pad_combo_down;
        s.edges.prev_pad_combo_down = pad_combo_down;
        edge
    };

    // In Toggle mode, pressing the controller combo toggles directional movement ON/OFF.
    if cfg.activation_mode == ActivationMode::Toggle
        && pad_combo_just_pressed
        && !ctx.menu_open
        && !ctx.game_paused
    {
        let _ = handle_toggle_action(g, state, "gamepad");
    }

    // Re-read config in case the controller combo just toggled `active`.
    let cfg = state.borrow().config.clone();

    let hold_down = !ctx.menu_open
        && !ctx.game_paused
        && (is_hold_key_down(cfg.hold_key) || pad_combo_down);

    let (effect, wait_reason) = {
        let mut s = state.borrow_mut();
        let eff = s.machine.step(&cfg, ctx, hold_down, now);
        let wait = if !s.machine.is_engaged() {
            s.machine.last_yield()
        } else {
            None
        };
        let log_wait = if wait != s.edges.last_logged_wait {
            s.edges.last_logged_wait = wait;
            wait
        } else {
            None
        };
        (eff, log_wait)
    };

    if let Some(why) = wait_reason {
        viper::log!(
            "directional-movement: armed but waiting ({}, ped_slot={})",
            why.label(),
            ctx.ped_slot
        );
    }

    // Feed live WASD (Win32 keyboard) + gamepad left stick + native `INPUT_MOVE_LR/UD` into
    // the frame-synced hook so `PedPosture_SetDesiredHeading` (`0x04E2_C700`) ALWAYS receives
    // exact 8-way camera-relative input even when `INPUT_MOVE_LR/UD` returns 0 on keyboard.
    let kb_lr = (if viper::host::async_key_down(VK_D) { 1.0 } else { 0.0 })
        - (if viper::host::async_key_down(VK_A) { 1.0 } else { 0.0 });
    let kb_ud = (if viper::host::async_key_down(VK_S) { 1.0 } else { 0.0 })
        - (if viper::host::async_key_down(VK_W) { 1.0 } else { 0.0 });
    let pad_vec = if pad_state.connected {
        (
            (pad_state.left_stick_x as f32) / 32767.0,
            -(pad_state.left_stick_y as f32) / 32767.0,
        )
    } else {
        (0.0, 0.0)
    };
    let ctrl_vec = (
        controls::value(g, controls::MOVE_LR),
        controls::value(g, controls::MOVE_UD),
    );
    let (move_lr, move_ud) = combine_move_inputs((kb_lr, kb_ud), pad_vec, ctrl_vec);
    set_move_input(move_lr, move_ud);

    let style_opts = StyleOptions {
        confrontation_slow_walk: cfg.confrontation_slow_walk,
    };
    let ifm_motion_type = if cfg.outdoor_ifm && effect != StrafeEffect::Idle {
        let wanted = cfg.style.supports_outdoor_ifm()
            && !matches!(effect, StrafeEffect::Disengage { .. });
        state.borrow_mut().ifm.sync(g, &me, wanted)
    } else {
        0
    };

    match effect {
        StrafeEffect::Idle => {}
        StrafeEffect::Engage { style } => {
            let locked_yaw = sync_confrontation_target(
                g,
                &me,
                state,
                style.uses_target_lock_on() && cfg.target_lock_on && cfg.camera_facing,
                now,
            );
            let facing_yaw = resolve_facing_yaw(g, cfg.camera_facing, locked_yaw);
            let rep = engage_strafe(g, &me, style, cfg.camera_facing, facing_yaw, style_opts);
            let native_strafing = is_ped_strafing(g, &me);
            viper::log!(
                "directional-movement: engaged style={} cam_face={} target_lock={} slow_conf={} outdoor_ifm={} ifm_mt=0x{:08X} applied={} frame_hook={} heading_ok={} mg_force={} mg_face={} bb={} is_strafing={}",
                style.key_name(),
                cfg.camera_facing,
                locked_yaw.is_some(),
                cfg.confrontation_slow_walk,
                cfg.outdoor_ifm,
                ifm_motion_type,
                rep.applied,
                rep.frame_hook_installed,
                rep.heading_applied,
                rep.force_state,
                rep.facing_state,
                rep.bb_set,
                native_strafing
            );
        }
        StrafeEffect::Maintain { style } => {
            let locked_yaw = sync_confrontation_target(
                g,
                &me,
                state,
                style.uses_target_lock_on() && cfg.target_lock_on && cfg.camera_facing,
                now,
            );
            let facing_yaw = resolve_facing_yaw(g, cfg.camera_facing, locked_yaw);
            let _ = maintain_strafe(g, &me, style, cfg.camera_facing, facing_yaw, style_opts);
        }
        StrafeEffect::SwitchStyle { from, to } => {
            let locked_yaw = sync_confrontation_target(
                g,
                &me,
                state,
                to.uses_target_lock_on() && cfg.target_lock_on && cfg.camera_facing,
                now,
            );
            let facing_yaw = resolve_facing_yaw(g, cfg.camera_facing, locked_yaw);
            let rep = switch_style(g, &me, from, to, cfg.camera_facing, facing_yaw, style_opts);
            let native_strafing = is_ped_strafing(g, &me);
            viper::log!(
                "directional-movement: switched style {} -> {} slow_conf={} outdoor_ifm={} ifm_mt=0x{:08X} applied={} frame_hook={} heading_ok={} mg_force={} mg_face={} bb={} is_strafing={}",
                from.key_name(),
                to.key_name(),
                cfg.confrontation_slow_walk,
                cfg.outdoor_ifm,
                ifm_motion_type,
                rep.applied,
                rep.frame_hook_installed,
                rep.heading_applied,
                rep.force_state,
                rep.facing_state,
                rep.bb_set,
                native_strafing
            );
        }
        StrafeEffect::Disengage {
            previous_style,
            reason,
        } => {
            state.borrow_mut().edges.locked_target_slot = None;
            let hits = frame_hook_hits();
            let move_hits = move_heading_applied_hits();
            let clobber_hits = heading_clobber_restored_hits();
            let smooth_hits = stick_smooth_hits();
            // When yielding for native Aiming, keep Blackboard `0x5B892291` intact because
            // native aiming is already strafing — avoids an abrupt MotionSet pose pop.
            let keep_strafe_sync_bb = matches!(reason, Some(YieldReason::Aiming));
            let ok = disengage_strafe(g, &me, previous_style, keep_strafe_sync_bb);
            if let Some(why) = reason {
                viper::log!(
                    "directional-movement: yielded ({}) from {} ok={} frame_hits={hits} move_hits={move_hits} restored_hits={clobber_hits} smooth_hits={smooth_hits}",
                    why.label(),
                    previous_style.key_name(),
                    ok
                );
            } else {
                viper::log!(
                    "directional-movement: disengaged from {} ok={} frame_hits={hits} move_hits={move_hits} restored_hits={clobber_hits} smooth_hits={smooth_hits}",
                    previous_style.key_name(),
                    ok
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// In-game VIper Mod Menu
// ---------------------------------------------------------------------------

struct DirectionalMenu {
    state: Rc<RefCell<ModState>>,
}

impl DirectionalMenu {
    fn build_main_page(&self) -> Page {
        let s = self.state.borrow();
        let cfg = &s.config;
        let hotkey = s.toggle_key_label.as_str();

        let hold_key_label = HOLD_KEY_CHOICES
            .get(cfg.hold_key_choice_index())
            .map(|&(label, _)| label)
            .unwrap_or_else(|| cfg.hold_key_name());

        let pad_combo_label = PAD_COMBO_CHOICES
            .get(cfg.pad_combo_choice_index())
            .map(|&(label, _)| label)
            .unwrap_or(cfg.pad_combo_str.as_str());

        let live_status = if s.machine.is_engaged() {
            "Active"
        } else if let Some(why) = s.machine.last_yield() {
            why.label()
        } else if cfg.activation_mode == ActivationMode::Hold {
            "Hold Key"
        } else if cfg.active {
            "Armed"
        } else {
            "Off"
        };

        let rows = vec![
            Row::toggle("Directional Movement", cfg.active).description(format!(
                "Status: {live_status}. Toggle TLOU2-style 8-way directional strafe ({hotkey} / {}).",
                cfg.pad_combo_str
            )),
            Row::action("Activation Mode")
                .detail(cfg.activation_mode.display_name())
                .description(format!(
                    "{} (Select to switch)",
                    cfg.activation_mode.short_description()
                )),
            Row::action("Movement Style")
                .detail(cfg.style.display_name())
                .description(format!(
                    "{} (Select to cycle)",
                    cfg.style.short_description()
                )),
            Row::toggle("Release While Sprinting", cfg.release_on_sprint).description(
                "Auto-yields while holding Sprint so you can sprint freely and seamlessly resume strafing on release.",
            ),
            Row::toggle("Camera-Relative Facing", cfg.camera_facing).description(
                "Smoothly aligns your character's desired facing to look where the camera points using native foot pivots.",
            ),
            Row::toggle("Target-Ped Facing Lock", cfg.target_lock_on).description(
                "In Confrontation style, smoothly locks facing & head IK onto the closest NPC in front while backing up or sidestepping unarmed.",
            ),
            Row::action("Confrontation Walk Speed")
                .detail(if cfg.confrontation_slow_walk {
                    "Slow (0.65)"
                } else {
                    "Normal (1.0)"
                })
                .description(
                    "Walk speed cap in Confrontation style: Slow (0.65) matches GTA VI's native ifm@standing slow/mid semi-strafe cadence; Normal (1.0) uses brisk outdoor walk.",
                ),
            Row::toggle("Outdoor IFM (ifm@standing)", cfg.outdoor_ifm).description(
                "Experimental. Requests the indoor walk outdoors in Relaxed and Confrontation. The game may keep its normal walk even after loading IFM.",
            ),
            Row::toggle("HUD Status Toasts", cfg.hud_toasts).description(
                "Show a brief notification when toggling Directional Movement or cycling styles.",
            ),
            Row::action("Hold Keyboard Key")
                .detail(hold_key_label)
                .description(
                    "Keyboard key held to strafe when Activation Mode is set to Hold to Strafe.",
                ),
            Row::action("Controller Combo")
                .detail(pad_combo_label)
                .description(
                    "Gamepad combo to toggle (in Toggle mode) or hold (in Hold mode) directional movement.",
                ),
        ];

        Page::new(PAGE_MAIN, "Directional Movement", rows)
    }

    fn refresh_main_page(&self, menu: &mut Menu) {
        let fresh = self.build_main_page();
        if let Some(p) = menu.page_mut() {
            p.set_rows(fresh.rows);
        }
    }
}

impl MenuHandler for DirectionalMenu {
    fn open(&mut self, _g: &Game<'_>) -> Result<Page> {
        Ok(self.build_main_page())
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        let mut changed = false;

        match event {
            Event::Toggled {
                page: PAGE_MAIN,
                row,
                on,
            } => match row {
                ROW_ACTIVE => {
                    let mut s = self.state.borrow_mut();
                    s.config.active = on;
                    if on && s.config.activation_mode == ActivationMode::Hold {
                        s.config.activation_mode = ActivationMode::Toggle;
                    }
                    s.edges.last_logged_wait = None;
                    viper::log!(
                        "directional-movement: menu toggled active={} style={}",
                        on,
                        s.config.style.key_name()
                    );
                    changed = true;
                }
                ROW_RELEASE_SPRINT => {
                    self.state.borrow_mut().config.release_on_sprint = on;
                    changed = true;
                }
                ROW_CAMERA_FACING => {
                    self.state.borrow_mut().config.camera_facing = on;
                    changed = true;
                }
                ROW_TARGET_LOCK_ON => {
                    self.state.borrow_mut().config.target_lock_on = on;
                    changed = true;
                }
                ROW_OUTDOOR_IFM => {
                    let mut s = self.state.borrow_mut();
                    if s.config.outdoor_ifm && !on {
                        if let Some((me, _)) = ready_player(g) {
                            s.ifm.sync(g, &me, false);
                        }
                    }
                    s.config.outdoor_ifm = on;
                    viper::log!("directional-movement: menu toggled outdoor_ifm={on}");
                    changed = true;
                }
                ROW_HUD_TOASTS => {
                    self.state.borrow_mut().config.hud_toasts = on;
                    changed = true;
                }
                _ => {}
            },
            Event::Selected {
                page: PAGE_MAIN,
                row,
            } => match row {
                ROW_ACTIVATION_MODE => {
                    let mut s = self.state.borrow_mut();
                    s.config.activation_mode = s.config.activation_mode.toggle_next();
                    changed = true;
                }
                ROW_STYLE => {
                    let mut s = self.state.borrow_mut();
                    s.config.style = s.config.style.next();
                    changed = true;
                }
                ROW_CONFRONTATION_SLOW_WALK => {
                    let mut s = self.state.borrow_mut();
                    s.config.confrontation_slow_walk = !s.config.confrontation_slow_walk;
                    viper::log!(
                        "directional-movement: menu toggled confrontation_slow_walk={}",
                        s.config.confrontation_slow_walk
                    );
                    changed = true;
                }
                ROW_HOLD_KEY => {
                    let next_idx = (self.state.borrow().config.hold_key_choice_index() + 1)
                        % HOLD_KEY_CHOICES.len();
                    self.state.borrow_mut().config.hold_key = HOLD_KEY_CHOICES[next_idx].1;
                    changed = true;
                }
                ROW_PAD_COMBO => {
                    let next_idx = (self.state.borrow().config.pad_combo_choice_index() + 1)
                        % PAD_COMBO_CHOICES.len();
                    self.state
                        .borrow_mut()
                        .config
                        .set_pad_combo_str(PAD_COMBO_CHOICES[next_idx].1);
                    changed = true;
                }
                _ => {}
            },
            _ => {}
        }

        if changed {
            let cfg = self.state.borrow().config.clone();
            save_config(g, &cfg);
            self.refresh_main_page(menu);
        }
        Ok(())
    }
}
