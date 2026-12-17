//! Pure state machine, pause watcher, and smart gameplay auto-yield controller
//! for Directional Movement Toggle.

use crate::config::{ActivationMode, ModConfig, MovementStyle};

/// Real-time ms the game timer must stand still before we consider the game paused.
pub const PAUSED_AFTER_MS: u64 = 300;
/// Short settle window (ms) after releasing Sprint before re-engaging directional strafe,
/// preventing rapid flicker on sprint tap-taps while keeping transitions crisp.
pub const SPRINT_RESUME_DEBOUNCE_MS: u64 = 120;

/// Watches GTA VI's `GET_GAME_TIMER` (which freezes during pause menu / map / loading).
#[derive(Clone, Copy, Debug, Default)]
pub struct PauseWatch {
    last_game_ms: Option<u32>,
    unchanged_since_ms: u64,
}

impl PauseWatch {
    pub fn update(&mut self, game_ms: u32, now_ms: u64) -> bool {
        if self.last_game_ms != Some(game_ms) {
            self.last_game_ms = Some(game_ms);
            self.unchanged_since_ms = now_ms;
            return false;
        }
        now_ms.saturating_sub(self.unchanged_since_ms) >= PAUSED_AFTER_MS
    }
}

/// Live gameplay conditions sampled each tick to decide whether directional movement should run
/// or yield cleanly back to the game engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameplayContext {
    pub ped_slot: u32,
    pub ped_alive: bool,
    pub in_vehicle: bool,
    pub swimming: bool,
    pub ragdolled: bool,
    pub parachuting: bool,
    pub climbing: bool,
    pub aiming: bool,
    pub in_cover: bool,
    pub cutscene_active: bool,
    pub game_paused: bool,
    pub menu_open: bool,
    pub sprinting: bool,
}

impl Default for GameplayContext {
    fn default() -> Self {
        Self {
            ped_slot: 1,
            ped_alive: true,
            in_vehicle: false,
            swimming: false,
            ragdolled: false,
            parachuting: false,
            climbing: false,
            aiming: false,
            in_cover: false,
            cutscene_active: false,
            game_paused: false,
            menu_open: false,
            sprinting: false,
        }
    }
}

/// Specific reason directional movement is currently yielding to vanilla gameplay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YieldReason {
    Paused,
    MenuOpen,
    Cutscene,
    DeadOrDowned,
    InVehicle,
    Swimming,
    Ragdolled,
    Parachuting,
    Climbing,
    Aiming,
    InCover,
    Sprinting,
}

impl YieldReason {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Paused => "Paused",
            Self::MenuOpen => "Menu",
            Self::Cutscene => "Cutscene",
            Self::DeadOrDowned => "Downed",
            Self::InVehicle => "Vehicle",
            Self::Swimming => "Swimming",
            Self::Ragdolled => "Ragdoll",
            Self::Parachuting => "Parachute",
            Self::Climbing => "Climbing",
            Self::Aiming => "Aiming",
            Self::InCover => "Cover",
            Self::Sprinting => "Sprinting",
        }
    }
}

/// Checks whether directional movement must yield for the current gameplay state.
pub fn check_yield(ctx: GameplayContext, release_on_sprint: bool) -> Option<YieldReason> {
    if ctx.game_paused {
        return Some(YieldReason::Paused);
    }
    if ctx.menu_open {
        return Some(YieldReason::MenuOpen);
    }
    if ctx.cutscene_active {
        return Some(YieldReason::Cutscene);
    }
    if !ctx.ped_alive {
        return Some(YieldReason::DeadOrDowned);
    }
    if ctx.in_vehicle {
        return Some(YieldReason::InVehicle);
    }
    if ctx.swimming {
        return Some(YieldReason::Swimming);
    }
    if ctx.ragdolled {
        return Some(YieldReason::Ragdolled);
    }
    if ctx.parachuting {
        return Some(YieldReason::Parachuting);
    }
    if ctx.climbing {
        return Some(YieldReason::Climbing);
    }
    if ctx.aiming {
        return Some(YieldReason::Aiming);
    }
    if ctx.in_cover {
        return Some(YieldReason::InCover);
    }
    if release_on_sprint && ctx.sprinting {
        return Some(YieldReason::Sprinting);
    }
    None
}

/// Engine action emitted by [`StrafeMachine::step`] each tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrafeEffect {
    /// Directional movement is inactive and engine state is already clean (do NOT touch engine flags!).
    Idle,
    /// Transitioning from inactive/yielded -> active (apply engine strafe flags + sync MotionSet).
    Engage { style: MovementStyle },
    /// Already active on the same ped and style (re-assert per-frame reset flag + optional camera facing).
    Maintain { style: MovementStyle },
    /// Active style changed while engaged (cleanly clear old style extras, then apply new style).
    SwitchStyle {
        from: MovementStyle,
        to: MovementStyle,
    },
    /// Transitioning from active -> inactive or yielded (cleanly release all our engine writes!).
    Disengage {
        previous_style: MovementStyle,
        reason: Option<YieldReason>,
    },
}

/// Pure deterministic state machine governing engage / maintain / style-switch / yield / release edges.
#[derive(Clone, Copy, Debug, Default)]
pub struct StrafeMachine {
    engaged: bool,
    engaged_ped_slot: Option<u32>,
    engaged_style: Option<MovementStyle>,
    last_yield: Option<YieldReason>,
    last_sprint_ms: Option<u64>,
}

impl StrafeMachine {
    pub const fn is_engaged(&self) -> bool {
        self.engaged
    }

    pub const fn last_yield(&self) -> Option<YieldReason> {
        self.last_yield
    }

    /// Computes whether the user currently wants directional movement active based on mode + hold state.
    pub fn wants_active(cfg: &ModConfig, hold_down: bool) -> bool {
        match cfg.activation_mode {
            ActivationMode::Toggle => cfg.active,
            ActivationMode::Hold => hold_down,
        }
    }

    /// Advances the state machine by one tick and returns the exact engine transition to execute.
    pub fn step(
        &mut self,
        cfg: &ModConfig,
        ctx: GameplayContext,
        hold_down: bool,
        now_ms: u64,
    ) -> StrafeEffect {
        let wants = Self::wants_active(cfg, hold_down);

        if ctx.sprinting && cfg.release_on_sprint {
            self.last_sprint_ms = Some(now_ms);
        }

        // Determine yield reason (including short post-sprint settle window).
        let mut yield_reason = check_yield(ctx, cfg.release_on_sprint);
        if yield_reason.is_none() && cfg.release_on_sprint {
            if let Some(sprint_ms) = self.last_sprint_ms {
                if now_ms.saturating_sub(sprint_ms) < SPRINT_RESUME_DEBOUNCE_MS {
                    yield_reason = Some(YieldReason::Sprinting);
                }
            }
        }

        self.last_yield = if wants { yield_reason } else { None };

        if !wants || yield_reason.is_some() {
            if self.engaged {
                let prev = self.engaged_style.unwrap_or(cfg.style);
                self.engaged = false;
                self.engaged_ped_slot = None;
                self.engaged_style = None;
                return StrafeEffect::Disengage {
                    previous_style: prev,
                    reason: if wants { yield_reason } else { None },
                };
            }
            return StrafeEffect::Idle;
        }

        // Wants active and all gameplay guards pass!
        if !self.engaged {
            self.engaged = true;
            self.engaged_ped_slot = Some(ctx.ped_slot);
            self.engaged_style = Some(cfg.style);
            return StrafeEffect::Engage { style: cfg.style };
        }

        // Detect player ped swap (character switch, respawn, model swap) -> re-engage cleanly.
        if self.engaged_ped_slot != Some(ctx.ped_slot) {
            self.engaged_ped_slot = Some(ctx.ped_slot);
            self.engaged_style = Some(cfg.style);
            return StrafeEffect::Engage { style: cfg.style };
        }

        // Detect live MovementStyle change -> cleanly swap style-specific native states.
        if let Some(prev) = self.engaged_style {
            if prev != cfg.style {
                self.engaged_style = Some(cfg.style);
                return StrafeEffect::SwitchStyle {
                    from: prev,
                    to: cfg.style,
                };
            }
        }

        StrafeEffect::Maintain { style: cfg.style }
    }

    /// Forces immediate disengage (e.g. on mod unload / hot reload) and returns the style to restore.
    pub fn force_disengage(&mut self) -> Option<MovementStyle> {
        if !self.engaged {
            return None;
        }
        self.engaged = false;
        self.engaged_ped_slot = None;
        self.last_yield = None;
        self.engaged_style.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_foot() -> GameplayContext {
        GameplayContext::default()
    }

    #[test]
    fn toggle_mode_engages_maintains_and_disengages_cleanly() {
        let mut cfg = ModConfig::default();
        let mut sm = StrafeMachine::default();

        // Off by default -> Idle (never touches game state)
        assert_eq!(sm.step(&cfg, on_foot(), false, 1000), StrafeEffect::Idle);
        assert!(!sm.is_engaged());

        // Turn ON -> Engage
        cfg.active = true;
        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1016),
            StrafeEffect::Engage {
                style: MovementStyle::Relaxed
            }
        );
        assert!(sm.is_engaged());

        // Next frame -> Maintain
        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1032),
            StrafeEffect::Maintain {
                style: MovementStyle::Relaxed
            }
        );

        // Turn OFF -> Disengage once, then Idle
        cfg.active = false;
        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1048),
            StrafeEffect::Disengage {
                previous_style: MovementStyle::Relaxed,
                reason: None
            }
        );
        assert!(!sm.is_engaged());
        assert_eq!(sm.step(&cfg, on_foot(), false, 1064), StrafeEffect::Idle);
    }

    #[test]
    fn hold_mode_tracks_key_hold_and_release() {
        let mut cfg = ModConfig::default();
        cfg.activation_mode = ActivationMode::Hold;
        cfg.active = true; // ignored in Hold mode!
        let mut sm = StrafeMachine::default();

        assert_eq!(sm.step(&cfg, on_foot(), false, 1000), StrafeEffect::Idle);
        assert_eq!(
            sm.step(&cfg, on_foot(), true, 1016),
            StrafeEffect::Engage {
                style: MovementStyle::Relaxed
            }
        );
        assert_eq!(
            sm.step(&cfg, on_foot(), true, 1032),
            StrafeEffect::Maintain {
                style: MovementStyle::Relaxed
            }
        );
        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1048),
            StrafeEffect::Disengage {
                previous_style: MovementStyle::Relaxed,
                reason: None
            }
        );
    }

    #[test]
    fn sprint_auto_yields_and_resumes_after_debounce() {
        let mut cfg = ModConfig::default();
        cfg.active = true;
        cfg.release_on_sprint = true;
        let mut sm = StrafeMachine::default();

        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1000),
            StrafeEffect::Engage {
                style: MovementStyle::Relaxed
            }
        );

        // Start sprinting -> cleanly disengage with YieldReason::Sprinting
        let mut sprinting = on_foot();
        sprinting.sprinting = true;
        assert_eq!(
            sm.step(&cfg, sprinting, false, 1050),
            StrafeEffect::Disengage {
                previous_style: MovementStyle::Relaxed,
                reason: Some(YieldReason::Sprinting)
            }
        );
        assert_eq!(sm.last_yield(), Some(YieldReason::Sprinting));

        // Let go of sprint -> still debouncing for SPRINT_RESUME_DEBOUNCE_MS
        assert_eq!(sm.step(&cfg, on_foot(), false, 1100), StrafeEffect::Idle);
        assert_eq!(sm.last_yield(), Some(YieldReason::Sprinting));

        // Past debounce -> seamlessly re-engages!
        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1200),
            StrafeEffect::Engage {
                style: MovementStyle::Relaxed
            }
        );
        assert_eq!(sm.last_yield(), None);
    }

    #[test]
    fn disabling_release_on_sprint_keeps_strafing_while_sprinting() {
        let mut cfg = ModConfig::default();
        cfg.active = true;
        cfg.release_on_sprint = false;
        let mut sm = StrafeMachine::default();

        let mut sprinting = on_foot();
        sprinting.sprinting = true;
        assert_eq!(
            sm.step(&cfg, sprinting, false, 1000),
            StrafeEffect::Engage {
                style: MovementStyle::Relaxed
            }
        );
    }

    #[test]
    fn all_gameplay_hazards_yield_cleanly() {
        let mut cfg = ModConfig::default();
        cfg.active = true;

        let cases: &[(fn(&mut GameplayContext), YieldReason)] = &[
            (|c| c.in_vehicle = true, YieldReason::InVehicle),
            (|c| c.swimming = true, YieldReason::Swimming),
            (|c| c.ragdolled = true, YieldReason::Ragdolled),
            (|c| c.parachuting = true, YieldReason::Parachuting),
            (|c| c.climbing = true, YieldReason::Climbing),
            (|c| c.aiming = true, YieldReason::Aiming),
            (|c| c.in_cover = true, YieldReason::InCover),
            (|c| c.cutscene_active = true, YieldReason::Cutscene),
            (|c| c.game_paused = true, YieldReason::Paused),
            (|c| c.menu_open = true, YieldReason::MenuOpen),
            (|c| c.ped_alive = false, YieldReason::DeadOrDowned),
        ];

        for &(mutate, expected) in cases {
            let mut sm = StrafeMachine::default();
            assert_eq!(
                sm.step(&cfg, on_foot(), false, 1000),
                StrafeEffect::Engage {
                    style: MovementStyle::Relaxed
                }
            );
            let mut ctx = on_foot();
            mutate(&mut ctx);
            assert_eq!(
                sm.step(&cfg, ctx, false, 1016),
                StrafeEffect::Disengage {
                    previous_style: MovementStyle::Relaxed,
                    reason: Some(expected)
                }
            );
            // Back to normal on-foot -> automatically resumes
            assert_eq!(
                sm.step(&cfg, on_foot(), false, 1032),
                StrafeEffect::Engage {
                    style: MovementStyle::Relaxed
                }
            );
        }
    }

    #[test]
    fn style_switch_and_ped_swap_emit_exact_transitions() {
        let mut cfg = ModConfig::default();
        cfg.active = true;
        let mut sm = StrafeMachine::default();

        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1000),
            StrafeEffect::Engage {
                style: MovementStyle::Relaxed
            }
        );

        // Live style switch Relaxed -> Tactical
        cfg.style = MovementStyle::Tactical;
        assert_eq!(
            sm.step(&cfg, on_foot(), false, 1016),
            StrafeEffect::SwitchStyle {
                from: MovementStyle::Relaxed,
                to: MovementStyle::Tactical
            }
        );

        // Character switch (ped_slot 1 -> 2) -> re-engage cleanly on new ped
        let mut new_ped = on_foot();
        new_ped.ped_slot = 2;
        assert_eq!(
            sm.step(&cfg, new_ped, false, 1032),
            StrafeEffect::Engage {
                style: MovementStyle::Tactical
            }
        );

        // Unload forces disengage
        assert_eq!(sm.force_disengage(), Some(MovementStyle::Tactical));
        assert!(!sm.is_engaged());
        assert_eq!(sm.force_disengage(), None);
    }

    #[test]
    fn pause_watch_detects_frozen_game_timer() {
        let mut pw = PauseWatch::default();
        assert!(!pw.update(1000, 0));
        assert!(!pw.update(1000, 299));
        assert!(pw.update(1000, 300));
        assert!(!pw.update(1016, 316));
    }
}
