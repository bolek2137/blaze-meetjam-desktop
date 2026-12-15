//! Platform-independent push-to-talk logic.
//!
//! The desktop shell feeds normalized event tokens (`mouse:1`, `key:F8`, ...)
//! into [`PttState`]. Keeping this crate free of `rdev` and Tauri lets the
//! press/release edge handling be unit tested on any host.

use std::fmt;

/// Binding used when the user has not chosen one: the first mouse side button.
pub const DEFAULT_BINDING: &str = "mouse:1";

const MAX_NAME_LEN: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingError {
    Empty,
    MissingSeparator,
    UnknownKind,
    EmptyName,
    NameTooLong,
    InvalidCharacter,
}

impl fmt::Display for BindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            BindingError::Empty => "binding is empty",
            BindingError::MissingSeparator => "binding must look like mouse:1 or key:F8",
            BindingError::UnknownKind => "binding kind must be mouse or key",
            BindingError::EmptyName => "binding name is empty",
            BindingError::NameTooLong => "binding name is too long",
            BindingError::InvalidCharacter => "binding name contains invalid characters",
        };
        f.write_str(message)
    }
}

impl std::error::Error for BindingError {}

/// A normalized push-to-talk binding token.
fn canonical_key_name(name: &str) -> String {
    if ["ctrl", "control", "controlleft", "controlright"]
        .iter()
        .any(|alias| name.eq_ignore_ascii_case(alias))
    {
        "Ctrl".to_string()
    } else {
        name.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding(String);

impl Binding {
    pub fn parse(raw: &str) -> Result<Self, BindingError> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(BindingError::Empty);
        }
        let (kind, name) = raw.split_once(':').ok_or(BindingError::MissingSeparator)?;
        let kind = kind.trim().to_ascii_lowercase();
        let name = name.trim();
        if kind != "mouse" && kind != "key" {
            return Err(BindingError::UnknownKind);
        }
        if name.is_empty() {
            return Err(BindingError::EmptyName);
        }
        if name.len() > MAX_NAME_LEN {
            return Err(BindingError::NameTooLong);
        }
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
        {
            return Err(BindingError::InvalidCharacter);
        }
        let name = if kind == "mouse" {
            name.to_ascii_lowercase()
        } else {
            canonical_key_name(name)
        };
        Ok(Binding(format!("{kind}:{name}")))
    }

    /// Parse, falling back to the default binding when the value is invalid.
    pub fn parse_or_default(raw: &str) -> Self {
        Self::parse(raw).unwrap_or_else(|_| Self::default())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_mouse(&self) -> bool {
        self.0.starts_with("mouse:")
    }

    /// True for numbered side buttons (`mouse:1`, `mouse:2`, ...), which
    /// Windows can hide from the WebView. Left/right/middle must stay usable as
    /// normal clicks even if someone binds them.
    pub fn is_extra_mouse_button(&self) -> bool {
        self.0
            .strip_prefix("mouse:")
            .is_some_and(|name| name.parse::<u16>().is_ok())
    }

    pub fn label(&self) -> String {
        let (kind, name) = self.0.split_once(':').unwrap_or(("mouse", "1"));
        match kind {
            "mouse" => match name {
                "1" => "Mouse side button 1".to_string(),
                "2" => "Mouse side button 2".to_string(),
                "left" => "Left mouse button".to_string(),
                "right" => "Right mouse button".to_string(),
                "middle" => "Middle mouse button".to_string(),
                other => format!("Mouse button {other}"),
            },
            _ => match name {
                "Ctrl" => "Ctrl".to_string(),
                _ => format!("Key {name}"),
            },
        }
    }
}

impl Default for Binding {
    fn default() -> Self {
        Binding(DEFAULT_BINDING.to_string())
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The action the shell should perform after an input event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    Pressed,
    Released,
    None,
}

/// Edge detector that turns raw input events into press/release transitions.
///
/// Keyboard auto-repeat arrives as repeated press events without a release, so
/// only the first press is reported. A release that does not follow a press is
/// ignored.
#[derive(Debug, Default)]
pub struct PttState {
    pressed: bool,
}

impl PttState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_pressed(&self) -> bool {
        self.pressed
    }

    pub fn on_event(&mut self, is_binding: bool, is_press: bool) -> Transition {
        if !is_binding {
            return Transition::None;
        }
        if is_press {
            if self.pressed {
                Transition::None
            } else {
                self.pressed = true;
                Transition::Pressed
            }
        } else if self.pressed {
            self.pressed = false;
            Transition::Released
        } else {
            Transition::None
        }
    }

    /// Emit a release if the microphone is currently held. Used when the window
    /// loses focus, the binding changes, or the app is shutting down.
    pub fn force_release(&mut self) -> Transition {
        if self.pressed {
            self.pressed = false;
            Transition::Released
        } else {
            Transition::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_binding_is_first_mouse_side_button() {
        assert_eq!(Binding::default().as_str(), "mouse:1");
    }

    #[test]
    fn parses_valid_bindings() {
        assert_eq!(Binding::parse("mouse:1").unwrap().as_str(), "mouse:1");
        assert_eq!(Binding::parse(" MOUSE:X1 ").unwrap().as_str(), "mouse:x1");
        assert_eq!(Binding::parse("key:F8").unwrap().as_str(), "key:F8");
        assert_eq!(Binding::parse("key:ControlLeft").unwrap().as_str(), "key:Ctrl");
        assert_eq!(Binding::parse("key:ControlRight").unwrap().as_str(), "key:Ctrl");
    }

    #[test]
    fn rejects_invalid_bindings() {
        for raw in ["", "mouse", "joystick:1", "mouse:", "key:", "key:F 8", "key:;"] {
            assert!(Binding::parse(raw).is_err(), "{raw} should be rejected");
        }
        assert!(Binding::parse(&format!("key:{}", "a".repeat(MAX_NAME_LEN + 1))).is_err());
    }

    #[test]
    fn invalid_setting_falls_back_to_default() {
        assert_eq!(Binding::parse_or_default("nonsense").as_str(), DEFAULT_BINDING);
        assert_eq!(Binding::parse_or_default("key:F8").as_str(), "key:F8");
    }

    #[test]
    fn labels_are_human_readable() {
        assert_eq!(Binding::default().label(), "Mouse side button 1");
        assert_eq!(Binding::parse("mouse:2").unwrap().label(), "Mouse side button 2");
        assert_eq!(Binding::parse("key:F8").unwrap().label(), "Key F8");
        assert_eq!(Binding::parse("key:ControlLeft").unwrap().label(), "Ctrl");
    }

    #[test]
    fn extra_mouse_buttons_are_numbered_side_buttons() {
        assert!(Binding::parse("mouse:1").unwrap().is_extra_mouse_button());
        assert!(Binding::parse("mouse:2").unwrap().is_extra_mouse_button());
        assert!(!Binding::parse("mouse:left").unwrap().is_extra_mouse_button());
        assert!(!Binding::parse("mouse:right").unwrap().is_extra_mouse_button());
        assert!(!Binding::parse("mouse:middle").unwrap().is_extra_mouse_button());
        assert!(!Binding::parse("key:F8").unwrap().is_extra_mouse_button());
    }

    #[test]
    fn press_and_release_edges_are_emitted_once() {
        let mut state = PttState::new();
        assert_eq!(state.on_event(false, true), Transition::None);
        assert_eq!(state.on_event(true, true), Transition::Pressed);
        assert_eq!(state.on_event(true, true), Transition::None);
        assert!(state.is_pressed());
        assert_eq!(state.on_event(true, false), Transition::Released);
        assert_eq!(state.on_event(true, false), Transition::None);
        assert!(!state.is_pressed());
    }

    #[test]
    fn force_release_only_fires_while_held() {
        let mut state = PttState::new();
        assert_eq!(state.force_release(), Transition::None);
        state.on_event(true, true);
        assert_eq!(state.force_release(), Transition::Released);
        assert_eq!(state.force_release(), Transition::None);
    }

    #[test]
    fn other_input_does_not_interrupt_hold() {
        let mut state = PttState::new();
        state.on_event(true, true);
        assert_eq!(state.on_event(false, true), Transition::None);
        assert_eq!(state.on_event(false, false), Transition::None);
        assert!(state.is_pressed());
        assert_eq!(state.on_event(true, false), Transition::Released);
    }
}
