use std::path::PathBuf;

use bevy::prelude::{KeyCode, MouseButton, Resource};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Resource, Serialize)]
#[serde(default)]
pub(super) struct InteractionPreferences {
    pub navigation: NavigationPreset,
    pub wheel_zoom: bool,
    pub capture_mouse: bool,
    pub dismiss_chat_on_click_away: bool,
    pub chat_starts_open: bool,
    pub inspector_starts_open: bool,
    pub input: InputBindings,
}

impl Default for InteractionPreferences {
    fn default() -> Self {
        Self {
            navigation: NavigationPreset::default(),
            wheel_zoom: true,
            capture_mouse: true,
            dismiss_chat_on_click_away: true,
            chat_starts_open: true,
            inspector_starts_open: false,
            input: InputBindings::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum NavigationPreset {
    #[default]
    Blender,
    IndustryCompatible,
}

impl NavigationPreset {
    pub const OPTIONS: [(Self, &'static str); 2] = [
        (Self::Blender, "Blender"),
        (Self::IndustryCompatible, "Industry Compatible"),
    ];
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub(super) struct InputBindings {
    pub forward: KeyCode,
    pub backward: KeyCode,
    pub left: KeyCode,
    pub right: KeyCode,
    pub restart: KeyCode,
    pub switch_camera: KeyCode,
    pub orbit: MouseButton,
}

impl Default for InputBindings {
    fn default() -> Self {
        Self {
            forward: KeyCode::KeyW,
            backward: KeyCode::KeyS,
            left: KeyCode::KeyA,
            right: KeyCode::KeyD,
            restart: KeyCode::KeyR,
            switch_camera: KeyCode::F2,
            orbit: MouseButton::Right,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    Forward,
    Backward,
    Left,
    Right,
    Orbit,
    Restart,
    SwitchCamera,
}

impl Binding {
    pub const OPTIONS: [(Self, &'static str); 7] = [
        (Self::Forward, "Move forward"),
        (Self::Backward, "Move backward"),
        (Self::Left, "Move left"),
        (Self::Right, "Move right"),
        (Self::Orbit, "Live Play look (hold)"),
        (Self::Restart, "Restart at spawn"),
        (Self::SwitchCamera, "Switch Live Play / editor camera"),
    ];

    fn key_mut(self, input: &mut InputBindings) -> Option<&mut KeyCode> {
        Some(match self {
            Self::Forward => &mut input.forward,
            Self::Backward => &mut input.backward,
            Self::Left => &mut input.left,
            Self::Right => &mut input.right,
            Self::Restart => &mut input.restart,
            Self::SwitchCamera => &mut input.switch_camera,
            Self::Orbit => return None,
        })
    }

    pub fn label(self, mut input: InputBindings) -> String {
        if self == Self::Orbit {
            return format!("{:?} mouse", input.orbit);
        }
        let key = format!("{:?}", self.key_mut(&mut input).unwrap());
        key.strip_prefix("Key").unwrap_or(&key).to_owned()
    }

    pub fn rebind_key(self, input: &mut InputBindings, key: KeyCode) {
        if let Some(current) = self.key_mut(input) {
            let old = std::mem::replace(current, key);
            if let Some(other) = Self::OPTIONS
                .into_iter()
                .map(|(binding, _)| binding)
                .filter(|&binding| binding != self)
                .find(|&binding| binding.key_mut(input).is_some_and(|value| *value == key))
            {
                *other.key_mut(input).unwrap() = old;
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Preference {
    WheelZoom,
    CaptureMouse,
    DismissChat,
    ChatStartsOpen,
    InspectorStartsOpen,
}

impl Preference {
    pub const OPTIONS: [(Self, &'static str); 5] = [
        (Self::WheelZoom, "Scroll wheel zooms in Live Play"),
        (Self::CaptureMouse, "Capture mouse during camera drags"),
        (Self::DismissChat, "Clicking outside minimizes MAGE"),
        (Self::ChatStartsOpen, "Start with MAGE open"),
        (Self::InspectorStartsOpen, "Start with Inspector open"),
    ];

    fn value_mut(self, prefs: &mut InteractionPreferences) -> &mut bool {
        match self {
            Self::WheelZoom => &mut prefs.wheel_zoom,
            Self::CaptureMouse => &mut prefs.capture_mouse,
            Self::DismissChat => &mut prefs.dismiss_chat_on_click_away,
            Self::ChatStartsOpen => &mut prefs.chat_starts_open,
            Self::InspectorStartsOpen => &mut prefs.inspector_starts_open,
        }
    }

    pub fn value(self, mut prefs: InteractionPreferences) -> bool {
        *self.value_mut(&mut prefs)
    }

    pub fn toggle(self, prefs: &mut InteractionPreferences) {
        let value = self.value_mut(prefs);
        *value = !*value;
    }
}

impl InteractionPreferences {
    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("arcana").join("studio.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "No user config directory")
        })?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, serde_json::to_vec_pretty(&self)?)?;
        std::fs::rename(temp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebinding_a_taken_key_swaps_actions() {
        let mut input = InputBindings::default();
        Binding::Forward.rebind_key(&mut input, KeyCode::KeyS);
        assert_eq!(input.forward, KeyCode::KeyS);
        assert_eq!(input.backward, KeyCode::KeyW);
        assert_eq!(Binding::Forward.label(input), "S");
    }

    #[test]
    fn missing_preferences_keep_defaults_and_overrides_round_trip() {
        let muted: InteractionPreferences =
            serde_json::from_str(r#"{"capture_mouse":false}"#).unwrap();
        assert_eq!(muted.navigation, NavigationPreset::Blender);
        assert_eq!(
            muted,
            InteractionPreferences {
                capture_mouse: false,
                ..InteractionPreferences::default()
            }
        );
        let mut prefs = muted;
        prefs.navigation = NavigationPreset::IndustryCompatible;
        for (option, _) in Preference::OPTIONS {
            option.toggle(&mut prefs);
            assert_ne!(option.value(prefs), option.value(muted));
        }
        let bytes = serde_json::to_vec(&prefs).unwrap();
        assert_eq!(
            serde_json::from_slice::<InteractionPreferences>(&bytes).unwrap(),
            prefs
        );
    }
}
