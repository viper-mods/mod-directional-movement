//! Configuration, activation modes, native movement styles, and TOML/settings parsing
//! for Directional Movement Toggle (`viper_directional_movement`).

use alloc::string::{String, ToString};
use viper::{Chord, Key};
use viper_rt::pad;

/// Default keyboard hotkey for toggling directional movement (`[keys] toggle`).
/// `Alt+D` ("Directional") is verified collision-free across all VIper store mods.
pub const DEFAULT_TOGGLE_KEY_LABEL: &str = "Alt+D";

/// Returns the default `Chord` for the `"toggle"` action (`Alt+D`).
pub fn default_toggle_chord() -> Chord {
    Chord::new(Key::D).alt()
}

/// Default hold key when Activation Mode is set to `Hold` (`[mod] hold_key`).
pub const DEFAULT_HOLD_KEY: Key = Key::CapsLock;

/// Default controller combo (`[mod] pad_combo`: `LB+Down` / `L1 + D-Pad Down`).
pub const DEFAULT_PAD_COMBO_STR: &str = "LB+Down";
pub const DEFAULT_PAD_COMBO_MASK: u16 = pad::BTN_LB | pad::BTN_DPAD_DOWN;

/// Settings keys inside `[mod]` (shared by `mods/viper_directional_movement.toml` and `g.settings()`).
pub const SETTING_ACTIVE: &str = "active";
pub const SETTING_ACTIVATION_MODE: &str = "activation_mode";
pub const SETTING_STYLE: &str = "style";
pub const SETTING_RELEASE_ON_SPRINT: &str = "release_on_sprint";
pub const SETTING_CAMERA_FACING: &str = "camera_facing";
pub const SETTING_TARGET_LOCK_ON: &str = "target_lock_on";
pub const SETTING_CONFRONTATION_SLOW_WALK: &str = "confrontation_slow_walk";
// beta.23 persisted its default `true`. Only a fresh opt-in enables script-owned requests.
pub const SETTING_OUTDOOR_IFM: &str = "outdoor_ifm_opt_in";
pub const SETTING_HUD_TOASTS: &str = "hud_toasts";
pub const SETTING_HOLD_KEY: &str = "hold_key";
pub const SETTING_PAD_COMBO: &str = "pad_combo";

/// Curated keyboard choices for Hold-to-Strafe mode in the in-game menu and launcher UI.
pub const HOLD_KEY_CHOICES: &[(&str, Option<Key>)] = &[
    ("CapsLock (Default)", Some(Key::CapsLock)),
    ("V", Some(Key::V)),
    ("B", Some(Key::B)),
    ("C", Some(Key::C)),
    ("Alt", Some(Key::Alt)),
    ("None (Controller Only)", None),
];

/// Curated controller combo choices for toggling or holding directional movement.
pub const PAD_COMBO_CHOICES: &[(&str, &str)] = &[
    ("LB + Down / L1 + Down", "LB+Down"),
    ("RB + Down / R1 + Down", "RB+Down"),
    ("L3 + R3", "L3+R3"),
    ("LB + RB / L1 + R1", "LB+RB"),
    ("None (Keyboard Only)", "None"),
];

/// How the player activates Directional Movement on foot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationMode {
    /// Press hotkey or controller combo to latch Directional Movement ON / OFF.
    Toggle,
    /// Strafe only while holding the Hold Key or controller combo; releases immediately on key-up.
    Hold,
}

impl ActivationMode {
    pub const fn toggle_next(self) -> Self {
        match self {
            Self::Toggle => Self::Hold,
            Self::Hold => Self::Toggle,
        }
    }

    pub const fn key_name(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Hold => "hold",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Toggle => "Toggle",
            Self::Hold => "Hold to Strafe",
        }
    }

    pub const fn short_description(self) -> &'static str {
        match self {
            Self::Toggle => "Press once to turn directional movement ON or OFF",
            Self::Hold => "Active only while holding your Hold Key or controller combo",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.eq_ignore_ascii_case("toggle") || s == "0" {
            Some(Self::Toggle)
        } else if s.eq_ignore_ascii_case("hold")
            || s.eq_ignore_ascii_case("hold_to_strafe")
            || s == "1"
        {
            Some(Self::Hold)
        } else {
            None
        }
    }
}

/// Native GTA VI `1.0.2.1` directional strafe locomotion styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovementStyle {
    /// Upright native GTA VI 8-way First-Person locomotion in 3rd person.
    Relaxed,
    /// Slow unarmed confrontation / lock-on strafing: caps movement to walk speed
    /// (`PED::SET_PED_MAX_MOVE_BLEND_RATIO = 1.0`) and smoothly faces the nearest NPC in front
    /// (with head/eye look-at IK) while sidestepping and backing up unarmed.
    Confrontation,
    /// Combines native directional strafe with GTA VI's `PED::SET_PED_USING_ACTION_MODE` (`0x1F04AC9828A5330A`).
    Tactical,
    /// Combines native directional strafe with GTA VI's crouched posture (`PED::_SET_PED_MODE_TYPE`, `0xD1E1C64DF6DEA04F`, `normal@crouching`).
    Stealth,
    /// Combines GTA VI's crouched posture with `PLAYER::_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER`
    /// (`0x34F56E76DC3AA7C8`), activating `combat@crouching` (`19` `@ta@` dicts including
    /// `walk_circling@ta`, `walk_reversal@ta@bwd`, and `walk_start@ta@crossing` — closest to TLOU2 crouched movement).
    AlertCrouch,
    /// Native directional strafe without standing camera-heading lock.
    Light,
}

impl MovementStyle {
    pub const ALL: [Self; 6] = [
        Self::Relaxed,
        Self::Confrontation,
        Self::Tactical,
        Self::Stealth,
        Self::AlertCrouch,
        Self::Light,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Relaxed => 0,
            Self::Confrontation => 1,
            Self::Tactical => 2,
            Self::Stealth => 3,
            Self::AlertCrouch => 4,
            Self::Light => 5,
        }
    }

    pub const fn from_index(i: usize) -> Self {
        match i {
            1 => Self::Confrontation,
            2 => Self::Tactical,
            3 => Self::Stealth,
            4 => Self::AlertCrouch,
            5 => Self::Light,
            _ => Self::Relaxed,
        }
    }

    pub const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }

    pub const fn key_name(self) -> &'static str {
        match self {
            Self::Relaxed => "relaxed",
            Self::Confrontation => "confrontation",
            Self::Tactical => "tactical",
            Self::Stealth => "stealth",
            Self::AlertCrouch => "alert_crouch",
            Self::Light => "light",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Relaxed => "First-Person (Natural)",
            Self::Confrontation => "Confrontation (Slow Lock-On)",
            Self::Tactical => "Tactical (Action Mode)",
            Self::Stealth => "Stealth (Crouched)",
            Self::AlertCrouch => "Alert Crouch (Combat)",
            Self::Light => "Light (No Heading Lock)",
        }
    }

    pub const fn short_description(self) -> &'static str {
        match self {
            Self::Relaxed => "Native GTA VI first-person locomotion & 8-way strafing in 3rd person",
            Self::Confrontation => {
                "Slow unarmed backpedal & sideways strafe facing nearby NPCs (cop/confrontation lock-on)"
            }
            Self::Tactical => "Native first-person locomotion paired with combat Action Mode posture",
            Self::Stealth => "Native first-person locomotion paired with unarmed crouched stealth posture",
            Self::AlertCrouch => {
                "Native combat@crouching posture with full circling, crossing & reversal crouch strafe"
            }
            Self::Light => "Native first-person locomotion without standing camera-heading lock",
        }
    }

    /// Whether this style also holds standing strafe-facing lock alongside 8-way directional strafing.
    pub const fn uses_strafe_facing_lock(self) -> bool {
        !matches!(self, Self::Light)
    }

    /// Whether this style caps movement to unarmed walk speed (`Slow 0.65` or `Normal 1.0`)
    /// for slow, deliberate confrontation backpedaling & sidestepping.
    pub const fn uses_walk_speed_cap(self) -> bool {
        matches!(self, Self::Confrontation)
    }

    /// Whether this style locks facing + look-at IK onto a nearby NPC in front of the player.
    pub const fn uses_target_lock_on(self) -> bool {
        matches!(self, Self::Confrontation)
    }

    /// Whether this style uses GTA VI's standing Action Mode (`PED::SET_PED_USING_ACTION_MODE`).
    pub const fn uses_action_mode(self) -> bool {
        matches!(self, Self::Tactical)
    }

    /// Whether this style uses non-stand-clearing forced player Action Mode
    /// (`PLAYER::_SET_IS_ACTION_MODE_FORCED_FOR_PLAYER`) so crouched `combat@crouching` stays active.
    pub const fn uses_forced_action_mode(self) -> bool {
        matches!(self, Self::AlertCrouch)
    }

    /// Whether this style pairs strafing with GTA VI's native Crouch posture.
    pub const fn uses_stealth_crouch(self) -> bool {
        matches!(self, Self::Stealth | Self::AlertCrouch)
    }

    /// Whether this unarmed standing style supports GTA VI's native Outdoor IFM (`ifm@standing`)
    /// MotionType (`PED::_SET_PED_DESIRED_LOCO_MOTION_TYPE`).
    pub const fn supports_outdoor_ifm(self) -> bool {
        matches!(self, Self::Relaxed | Self::Confrontation)
    }

    /// Maximum organic Semi-Strafe torso yaw lead (radians) toward lateral sidestepping.
    ///
    /// Enabled on `Confrontation` (`~27.5°`), matching vanilla GTA VI's L2 Interact Lock-On /
    /// `IFM` semi-strafe (`sub_142830440`), while `Relaxed`, `Tactical`, `Stealth`, and
    /// `AlertCrouch` keep exact `0.0°` camera-locked facing.
    pub const fn semi_strafe_max_lead_rad(self) -> f32 {
        match self {
            Self::Confrontation => 0.48, // ~27.5 deg
            Self::Relaxed
            | Self::Tactical
            | Self::Stealth
            | Self::AlertCrouch
            | Self::Light => 0.0,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.eq_ignore_ascii_case("relaxed")
            || s.eq_ignore_ascii_case("npc")
            || s.eq_ignore_ascii_case("carry")
            || s.eq_ignore_ascii_case("default")
            || s == "0"
        {
            Some(Self::Relaxed)
        } else if s.eq_ignore_ascii_case("confrontation")
            || s.eq_ignore_ascii_case("confront")
            || s.eq_ignore_ascii_case("lockon")
            || s.eq_ignore_ascii_case("lock_on")
            || s.eq_ignore_ascii_case("unarmed")
        {
            Some(Self::Confrontation)
        } else if s.eq_ignore_ascii_case("tactical")
            || s.eq_ignore_ascii_case("action")
            || s.eq_ignore_ascii_case("action_mode")
            || s == "1"
        {
            Some(Self::Tactical)
        } else if s.eq_ignore_ascii_case("stealth")
            || s.eq_ignore_ascii_case("crouch")
            || s.eq_ignore_ascii_case("crouched")
            || s == "2"
        {
            Some(Self::Stealth)
        } else if s.eq_ignore_ascii_case("alert_crouch")
            || s.eq_ignore_ascii_case("combat_crouch")
            || s.eq_ignore_ascii_case("tactical_crouch")
            || s.eq_ignore_ascii_case("alertcrouch")
            || s == "4"
        {
            Some(Self::AlertCrouch)
        } else if s.eq_ignore_ascii_case("light")
            || s.eq_ignore_ascii_case("reset_flag")
            || s.eq_ignore_ascii_case("fp")
            || s == "3"
        {
            Some(Self::Light)
        } else {
            None
        }
    }
}

/// Complete runtime configuration for Directional Movement Toggle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModConfig {
    /// Whether Toggle-mode directional movement is latched ON (defaults to OFF so installing
    /// the mod never hijacks vanilla free roam unexpectedly).
    pub active: bool,
    pub activation_mode: ActivationMode,
    pub style: MovementStyle,
    /// When true, automatically yields directional strafe while sprinting and resumes seamlessly on release.
    pub release_on_sprint: bool,
    /// When true, feeds the gameplay camera yaw smoothly into GTA VI's MotionGraph facing
    /// publisher so the ped stays facing where you look with native foot pivots and 8-way strafing.
    pub camera_facing: bool,
    /// When true (in Confrontation style), automatically locks facing & head IK onto the closest
    /// alive NPC in front of the player while strafing sideways and backing up unarmed.
    pub target_lock_on: bool,
    /// When true (default), Confrontation style caps walk speed to `0.65` (matching GTA VI's
    /// `ifm@standing@walk@semi_strafe@slow/mid` cadence) instead of full brisk walk (`1.0`).
    pub confrontation_slow_walk: bool,
    /// When explicitly enabled, requests GTA VI's native `ifm` (Interior Free Move / Interactive Focus)
    /// MotionType (`PED::_SET_PED_DESIRED_LOCO_MOTION_TYPE`) outdoors for unarmed standing styles
    /// (`Relaxed` & `Confrontation`), unlocking `ifm@standing@walk@semi_strafe@slow/mid` &
    /// `walk_moving_turns` (closest native match to TLOU2 indoor exploration).
    pub outdoor_ifm: bool,
    /// Show concise HUD notification toasts when toggling or cycling movement styles.
    pub hud_toasts: bool,
    /// Keyboard key held in `ActivationMode::Hold`.
    pub hold_key: Option<Key>,
    /// Controller combo string (e.g. `"LB+Down"`, `"L3+R3"`, `"None"`).
    pub pad_combo_str: String,
    /// Bitmask parsed from `pad_combo_str` (`0` = disabled).
    pub pad_combo_mask: u16,
}

impl Default for ModConfig {
    fn default() -> Self {
        Self {
            active: false,
            activation_mode: ActivationMode::Toggle,
            style: MovementStyle::Relaxed,
            release_on_sprint: true,
            camera_facing: true,
            target_lock_on: true,
            confrontation_slow_walk: true,
            outdoor_ifm: false,
            hud_toasts: true,
            hold_key: Some(DEFAULT_HOLD_KEY),
            pad_combo_str: DEFAULT_PAD_COMBO_STR.to_string(),
            pad_combo_mask: DEFAULT_PAD_COMBO_MASK,
        }
    }
}

impl ModConfig {
    /// Applies settings from any key->value lookup (such as `m.setting(k)`).
    pub fn apply_lookup<'a>(&mut self, mut get: impl FnMut(&str) -> Option<&'a str>) {
        if let Some(v) = get(SETTING_ACTIVE).and_then(parse_bool) {
            self.active = v;
        }
        if let Some(m) = get(SETTING_ACTIVATION_MODE).and_then(ActivationMode::parse) {
            self.activation_mode = m;
        }
        if let Some(st) = get(SETTING_STYLE).and_then(MovementStyle::parse) {
            self.style = st;
        }
        if let Some(v) = get(SETTING_RELEASE_ON_SPRINT).and_then(parse_bool) {
            self.release_on_sprint = v;
        }
        if let Some(v) = get(SETTING_CAMERA_FACING).and_then(parse_bool) {
            self.camera_facing = v;
        }
        if let Some(v) = get(SETTING_TARGET_LOCK_ON).and_then(parse_bool) {
            self.target_lock_on = v;
        }
        if let Some(v) = get(SETTING_CONFRONTATION_SLOW_WALK).and_then(parse_bool) {
            self.confrontation_slow_walk = v;
        }
        if let Some(v) = get(SETTING_OUTDOOR_IFM).and_then(parse_bool) {
            self.outdoor_ifm = v;
        }
        if let Some(v) = get(SETTING_HUD_TOASTS).and_then(parse_bool) {
            self.hud_toasts = v;
        }
        if let Some(raw) = get(SETTING_HOLD_KEY) {
            self.hold_key = parse_optional_key(raw);
        }
        if let Some(raw) = get(SETTING_PAD_COMBO) {
            self.set_pad_combo_str(raw);
        }
    }

    pub fn set_pad_combo_str(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("off")
        {
            self.pad_combo_str = "None".to_string();
            self.pad_combo_mask = 0;
            return;
        }
        let mask = parse_pad_combo(trimmed);
        if mask != 0 {
            self.pad_combo_str = trimmed.to_string();
            self.pad_combo_mask = mask;
        } else {
            self.pad_combo_str = "None".to_string();
            self.pad_combo_mask = 0;
        }
    }

    pub fn hold_key_name(&self) -> &'static str {
        self.hold_key.map(Key::name).unwrap_or("None")
    }

    pub fn hold_key_choice_index(&self) -> usize {
        HOLD_KEY_CHOICES
            .iter()
            .position(|&(_, k)| k == self.hold_key)
            .unwrap_or(0)
    }

    pub fn pad_combo_choice_index(&self) -> usize {
        PAD_COMBO_CHOICES
            .iter()
            .position(|&(_, raw)| parse_pad_combo(raw) == self.pad_combo_mask)
            .unwrap_or(0)
    }
}

pub fn parse_bool(raw: &str) -> Option<bool> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("true")
        || s == "1"
        || s.eq_ignore_ascii_case("yes")
        || s.eq_ignore_ascii_case("on")
    {
        Some(true)
    } else if s.eq_ignore_ascii_case("false")
        || s == "0"
        || s.eq_ignore_ascii_case("no")
        || s.eq_ignore_ascii_case("off")
    {
        Some(false)
    } else {
        None
    }
}

pub fn parse_optional_key(raw: &str) -> Option<Key> {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("off") {
        return None;
    }
    Key::from_name(s)
}

/// Parses a controller button combination like `"LB+Down"`, `"L1+DpadDown"`, `"L3+R3"`, `"RB+Down"`.
pub fn parse_pad_combo(raw: &str) -> u16 {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("off")
    {
        return 0;
    }
    let mut mask = 0u16;
    for part in trimmed.split('+') {
        let token = part.trim();
        let bit = if token.eq_ignore_ascii_case("lb") || token.eq_ignore_ascii_case("l1") {
            pad::BTN_LB
        } else if token.eq_ignore_ascii_case("rb") || token.eq_ignore_ascii_case("r1") {
            pad::BTN_RB
        } else if token.eq_ignore_ascii_case("a") || token.eq_ignore_ascii_case("cross") {
            pad::BTN_A
        } else if token.eq_ignore_ascii_case("b") || token.eq_ignore_ascii_case("circle") {
            pad::BTN_B
        } else if token.eq_ignore_ascii_case("x") || token.eq_ignore_ascii_case("square") {
            pad::BTN_X
        } else if token.eq_ignore_ascii_case("y") || token.eq_ignore_ascii_case("triangle") {
            pad::BTN_Y
        } else if token.eq_ignore_ascii_case("l3") || token.eq_ignore_ascii_case("ls") {
            pad::BTN_LEFT_THUMB
        } else if token.eq_ignore_ascii_case("r3") || token.eq_ignore_ascii_case("rs") {
            pad::BTN_RIGHT_THUMB
        } else if token.eq_ignore_ascii_case("up") || token.eq_ignore_ascii_case("dpad_up") {
            pad::BTN_DPAD_UP
        } else if token.eq_ignore_ascii_case("down") || token.eq_ignore_ascii_case("dpad_down") {
            pad::BTN_DPAD_DOWN
        } else if token.eq_ignore_ascii_case("left") || token.eq_ignore_ascii_case("dpad_left") {
            pad::BTN_DPAD_LEFT
        } else if token.eq_ignore_ascii_case("right") || token.eq_ignore_ascii_case("dpad_right") {
            pad::BTN_DPAD_RIGHT
        } else {
            0
        };
        if bit == 0 {
            return 0;
        }
        mask |= bit;
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe_and_non_intrusive() {
        let cfg = ModConfig::default();
        assert!(!cfg.active, "mod must default to OFF until player toggles it");
        assert_eq!(cfg.activation_mode, ActivationMode::Toggle);
        assert_eq!(cfg.style, MovementStyle::Relaxed);
        assert!(cfg.release_on_sprint);
        assert!(cfg.camera_facing);
        assert!(cfg.target_lock_on);
        assert!(cfg.confrontation_slow_walk);
        assert!(!cfg.outdoor_ifm);
        assert!(cfg.hud_toasts);
        assert_eq!(cfg.hold_key, Some(Key::CapsLock));
        assert_eq!(cfg.pad_combo_mask, pad::BTN_LB | pad::BTN_DPAD_DOWN);
        assert_eq!(default_toggle_chord(), Chord::new(Key::D).alt());
    }

    #[test]
    fn movement_style_roundtrip_and_flags() {
        for style in MovementStyle::ALL {
            assert_eq!(MovementStyle::parse(style.key_name()), Some(style));
            assert_eq!(MovementStyle::from_index(style.index()), style);
        }
        assert!(MovementStyle::Relaxed.uses_strafe_facing_lock());
        assert!(!MovementStyle::Relaxed.uses_walk_speed_cap());
        assert!(!MovementStyle::Relaxed.uses_target_lock_on());
        assert!(!MovementStyle::Relaxed.uses_action_mode());
        assert!(!MovementStyle::Relaxed.uses_stealth_crouch());

        assert!(MovementStyle::Confrontation.uses_strafe_facing_lock());
        assert!(MovementStyle::Confrontation.uses_walk_speed_cap());
        assert!(MovementStyle::Confrontation.uses_target_lock_on());
        assert!(!MovementStyle::Confrontation.uses_action_mode());
        assert!(!MovementStyle::Confrontation.uses_stealth_crouch());
        assert_eq!(MovementStyle::parse("lockon"), Some(MovementStyle::Confrontation));
        assert_eq!(MovementStyle::parse("confront"), Some(MovementStyle::Confrontation));

        assert!(MovementStyle::Tactical.uses_strafe_facing_lock());
        assert!(MovementStyle::Tactical.uses_action_mode());
        assert!(!MovementStyle::Tactical.uses_stealth_crouch());

        assert!(MovementStyle::Stealth.uses_strafe_facing_lock());
        assert!(!MovementStyle::Stealth.uses_action_mode());
        assert!(!MovementStyle::Stealth.uses_forced_action_mode());
        assert!(MovementStyle::Stealth.uses_stealth_crouch());
        assert!(!MovementStyle::Stealth.supports_outdoor_ifm());

        assert!(MovementStyle::AlertCrouch.uses_strafe_facing_lock());
        assert!(!MovementStyle::AlertCrouch.uses_action_mode());
        assert!(MovementStyle::AlertCrouch.uses_forced_action_mode());
        assert!(MovementStyle::AlertCrouch.uses_stealth_crouch());
        assert!(!MovementStyle::AlertCrouch.supports_outdoor_ifm());
        assert_eq!(MovementStyle::parse("alert_crouch"), Some(MovementStyle::AlertCrouch));
        assert_eq!(MovementStyle::parse("combat_crouch"), Some(MovementStyle::AlertCrouch));

        assert!(MovementStyle::Relaxed.supports_outdoor_ifm());
        assert!(MovementStyle::Confrontation.supports_outdoor_ifm());
        assert!(!MovementStyle::Tactical.supports_outdoor_ifm());

        assert!(!MovementStyle::Light.uses_strafe_facing_lock());
        assert!(!MovementStyle::Light.uses_action_mode());
        assert!(!MovementStyle::Light.uses_stealth_crouch());

        assert_eq!(MovementStyle::Relaxed.next(), MovementStyle::Confrontation);
        assert_eq!(MovementStyle::Confrontation.next(), MovementStyle::Tactical);
        assert_eq!(MovementStyle::Stealth.next(), MovementStyle::AlertCrouch);
        assert_eq!(MovementStyle::AlertCrouch.next(), MovementStyle::Light);
        assert_eq!(MovementStyle::Light.next(), MovementStyle::Relaxed);
    }

    #[test]
    fn activation_mode_parsing() {
        assert_eq!(ActivationMode::parse("toggle"), Some(ActivationMode::Toggle));
        assert_eq!(ActivationMode::parse("HOLD"), Some(ActivationMode::Hold));
        assert_eq!(ActivationMode::parse("hold_to_strafe"), Some(ActivationMode::Hold));
        assert_eq!(ActivationMode::parse("invalid"), None);
        assert_eq!(ActivationMode::Toggle.toggle_next(), ActivationMode::Hold);
        assert_eq!(ActivationMode::Hold.toggle_next(), ActivationMode::Toggle);
    }

    #[test]
    fn pad_combo_parsing_supports_xbox_and_ps_aliases() {
        assert_eq!(parse_pad_combo("LB+Down"), pad::BTN_LB | pad::BTN_DPAD_DOWN);
        assert_eq!(parse_pad_combo("L1 + dpad_down"), pad::BTN_LB | pad::BTN_DPAD_DOWN);
        assert_eq!(parse_pad_combo("RB+Down"), pad::BTN_RB | pad::BTN_DPAD_DOWN);
        assert_eq!(parse_pad_combo("L3+R3"), pad::BTN_LEFT_THUMB | pad::BTN_RIGHT_THUMB);
        assert_eq!(parse_pad_combo("LB+RB"), pad::BTN_LB | pad::BTN_RB);
        assert_eq!(parse_pad_combo("None"), 0);
        assert_eq!(parse_pad_combo("bogus"), 0);
    }

    #[test]
    fn old_ifm_default_cannot_enable_script_requests() {
        let mut cfg = ModConfig::default();
        cfg.apply_lookup(|k| (k == "outdoor_ifm").then_some("true"));
        assert!(!cfg.outdoor_ifm);
        cfg.apply_lookup(|k| (k == "outdoor_ifm_opt_in").then_some("true"));
        assert!(cfg.outdoor_ifm);
    }

    #[test]
    fn config_apply_lookup_overrides_every_field() {
        let mut cfg = ModConfig::default();
        cfg.apply_lookup(|k| match k {
            SETTING_ACTIVE => Some("true"),
            SETTING_ACTIVATION_MODE => Some("hold"),
            SETTING_STYLE => Some("stealth"),
            SETTING_RELEASE_ON_SPRINT => Some("false"),
            SETTING_CAMERA_FACING => Some("false"),
            SETTING_TARGET_LOCK_ON => Some("false"),
            SETTING_CONFRONTATION_SLOW_WALK => Some("false"),
            SETTING_OUTDOOR_IFM => Some("false"),
            SETTING_HUD_TOASTS => Some("false"),
            SETTING_HOLD_KEY => Some("V"),
            SETTING_PAD_COMBO => Some("L3+R3"),
            _ => None,
        });
        assert!(cfg.active);
        assert_eq!(cfg.activation_mode, ActivationMode::Hold);
        assert_eq!(cfg.style, MovementStyle::Stealth);
        assert!(!cfg.release_on_sprint);
        assert!(!cfg.camera_facing);
        assert!(!cfg.target_lock_on);
        assert!(!cfg.confrontation_slow_walk);
        assert!(!cfg.outdoor_ifm);
        assert!(!cfg.hud_toasts);
        assert_eq!(cfg.hold_key, Some(Key::V));
        assert_eq!(cfg.pad_combo_mask, pad::BTN_LEFT_THUMB | pad::BTN_RIGHT_THUMB);
    }
}
