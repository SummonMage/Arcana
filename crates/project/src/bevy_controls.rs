//! Bounded, data-only keyboard and mouse bindings for a mesh. No engine input dependency.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyControls";
pub const DESCRIBE: &str = r#"BevyControls: {"bindings":[{"key":"KeyW","translate":[0,0,-3]},{"key":"MouseLeft","chord":["ShiftLeft"],"trigger":"pressed","rotate":[0,90,0]},{"key":"KeyE","scale":1},{"key":"Space","toggle_visibility":true}],"translation_bounds":{"min":[-5,-5,-5],"max":[5,5,5]},"scale_bounds":[0.1,10]}
Optional input monitor (shown on BevyHud): keyboard, keyboard_events, modifiers, characters, mouse, mouse_events, mouse_grab (Space locks, Escape releases), touch, touch_events, gamepad, gamepad_events, gamepad_rumble (face buttons request vibration). With input, bindings may be omitted.
Use 1..32 bindings. Physical inputs: KeyA..KeyZ, Digit0..Digit9, ArrowUp/Down/Left/Right, Space, Enter, ShiftLeft/Right, ControlLeft/Right, Minus, Equal, MouseLeft/Right/Middle/Back/Forward. Optional chord: 1..3 additional inputs that must all be down. Combine actions for the same key, chord and trigger. Matching bindings add together.
trigger held (default): translate [x,y,z] in world units/s (±10000), rotate [x,y,z] in local degrees/s (±3600), scale in doublings/s (±8; -1 halves in a second). trigger pressed or released: apply those amounts once per key press or release instead of per second. toggle_visibility:true fires once on press (on release for released). Optional translation_bounds default to ±1000000 per axis; optional scale_bounds default to [0.001,1000] per axis. Bounds must be within these limits. Only visibility-only bindings can coexist with BevyMotion."#;

pub const SCALE_LIMITS: [f32; 2] = [0.001, 1000.0];
const POSITION_LIMIT: f32 = 1e6;

// The runtime exhaustively maps these to Bevy's KeyCode and MouseButton variants.
#[rustfmt::skip]
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum Key {
    KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM,
    KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Space, Enter, ShiftLeft, ShiftRight,
    ControlLeft, ControlRight, Minus, Equal,
    MouseLeft, MouseRight, MouseMiddle, MouseBack, MouseForward,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    #[default]
    Held,
    Pressed,
    Released,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub key: Key,
    #[serde(default)]
    pub chord: Vec<Key>,
    #[serde(default)]
    pub trigger: Trigger,
    #[serde(default)]
    pub translate: [f32; 3],
    #[serde(default)]
    pub rotate: [f32; 3],
    #[serde(default)]
    pub scale: f32,
    #[serde(default)]
    pub toggle_visibility: bool,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Default for TranslationBounds {
    fn default() -> Self {
        Self {
            min: [-POSITION_LIMIT; 3],
            max: [POSITION_LIMIT; 3],
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Keyboard,
    KeyboardEvents,
    Modifiers,
    Characters,
    Mouse,
    MouseEvents,
    MouseGrab,
    Touch,
    TouchEvents,
    Gamepad,
    GamepadEvents,
    GamepadRumble,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    pub input: Option<Input>,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    pub translation_bounds: Option<TranslationBounds>,
    pub scale_bounds: Option<[f32; 2]>,
}

impl Binding {
    fn same_input(&self, other: &Self) -> bool {
        self.key == other.key
            && self.trigger == other.trigger
            && self.chord.len() == other.chord.len()
            && self.chord.iter().all(|key| other.chord.contains(key))
    }

    fn changes_transform(&self) -> bool {
        self.translate != [0.0; 3] || self.rotate != [0.0; 3] || self.scale != 0.0
    }

    fn valid(&self) -> bool {
        (self.changes_transform() || self.toggle_visibility)
            && self
                .chord
                .iter()
                .enumerate()
                .all(|(i, key)| *key != self.key && !self.chord[..i].contains(key))
            && self.translate.iter().all(|v| v.abs() <= 10_000.0)
            && self.rotate.iter().all(|v| v.abs() <= 3600.0)
            && self.scale.abs() <= 8.0
    }
}

impl Controls {
    pub fn changes_transform(&self) -> bool {
        self.bindings.iter().any(Binding::changes_transform)
    }

    pub fn changes_translation(&self) -> bool {
        self.bindings.iter().any(|b| b.translate != [0.0; 3])
    }

    pub fn from_data(data: &Value) -> Option<Self> {
        // Limit allocation and rule out serde's positional structs, tagged
        // unit variants and explicit nulls in the authoring format.
        if data.get("input").is_some_and(|value| !value.is_string()) {
            return None;
        }
        let bindings = match data.get("bindings") {
            Some(value) => value.as_array()?.as_slice(),
            None if data.get("input").is_some() => &[],
            None => return None,
        };
        if bindings.len() > 32
            || (bindings.is_empty() && data.get("bindings").is_some())
            || bindings.iter().any(|b| {
                !b["key"].is_string()
                    || b.get("trigger").is_some_and(|v| !v.is_string())
                    || b.get("chord").is_some_and(|v| {
                        !v.as_array().is_some_and(|keys| {
                            (1..=3).contains(&keys.len()) && keys.iter().all(Value::is_string)
                        })
                    })
            })
            || data
                .get("translation_bounds")
                .is_some_and(|v| !v.is_object())
            || data.get("scale_bounds").is_some_and(Value::is_null)
        {
            return None;
        }
        let controls = Self::deserialize(data).ok()?;
        for (i, binding) in controls.bindings.iter().enumerate() {
            if !binding.valid() || controls.bindings[..i].iter().any(|b| b.same_input(binding)) {
                return None;
            }
        }
        if let Some(bounds) = &controls.translation_bounds {
            if !controls.changes_translation()
                || !(0..3).all(|i| {
                    -POSITION_LIMIT <= bounds.min[i]
                        && bounds.min[i] <= bounds.max[i]
                        && bounds.max[i] <= POSITION_LIMIT
                })
            {
                return None;
            }
        }
        if let Some([min, max]) = controls.scale_bounds {
            if !controls.bindings.iter().any(|b| b.scale != 0.0)
                || !(SCALE_LIMITS[0] <= min && min < max && max <= SCALE_LIMITS[1])
            {
                return None;
            }
        }
        Some(controls)
    }
}

pub fn parse(data: &Value) -> Option<Controls> {
    Controls::from_data(data)
}

pub fn valid(data: &Value) -> bool {
    parse(data).is_some()
}

/// BevyMotion resamples the entire pose every frame, even for a single track.
pub fn conflicts_with_motion(data: &Value) -> bool {
    parse(data).is_some_and(|controls| controls.changes_transform())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bevy_controls_example_and_motion_conflicts() {
        let (_, example) = DESCRIBE.lines().next().unwrap().split_once(": ").unwrap();
        let data = serde_json::from_str(example).unwrap();
        assert!(parse(&data).unwrap().changes_translation());
        assert!(conflicts_with_motion(&data));
        let toggle = json!({"bindings":[{"key":"Space","toggle_visibility":true}]});
        assert!(valid(&toggle));
        assert!(!conflicts_with_motion(&toggle));
        for binding in [
            json!({"key":"ArrowUp","translate":[0,10000,0]}),
            json!({"key":"Digit0","rotate":[-3600,0,0]}),
            json!({"key":"Minus","scale":-8,"toggle_visibility":true}),
        ] {
            assert!(conflicts_with_motion(&json!({"bindings":[binding]})));
        }
    }

    #[test]
    fn bevy_controls_checks_chords_and_trigger_identity() {
        let press =
            json!({"key":"MouseLeft","chord":["ControlLeft","KeyA"],"trigger":"pressed","scale":1});
        let release = json!({"key":"MouseLeft","chord":["ControlLeft","KeyA"],"trigger":"released","scale":-1});
        assert!(valid(&json!({"bindings":[press,release]})));
        let reordered = json!({"key":"MouseLeft","chord":["KeyA","ControlLeft"],"trigger":"pressed","scale":-1});
        assert!(!valid(&json!({"bindings":[press,reordered]})));
        for chord in [
            json!(null),
            json!([]),
            json!(["MouseLeft"]),
            json!(["KeyA", "KeyA"]),
            json!(["KeyA", "KeyB", "KeyC", "KeyD"]),
            json!(["Unknown"]),
            json!([{"KeyA":null}]),
        ] {
            let mut bad = press.clone();
            bad["chord"] = chord;
            assert!(!valid(&json!({"bindings":[bad]})), "{bad}");
        }
    }

    #[test]
    fn bevy_controls_rejects_ambiguous_or_unusable_bindings() {
        let key = json!({"key":"KeyA","scale":1});
        for bad in [
            json!({}),
            json!({"bindings":[]}),
            json!({"bindings":[key,key]}),
            json!({"bindings":[key],"extra":true}),
            json!({"bindings":[key],"translation_bounds":null}),
            json!({"bindings":[key],"translation_bounds":{"min":[0,0,0],"max":[1,1,1]}}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
        for bad in [
            json!(["Space", [1, 0, 0]]),
            json!({"key":"W","scale":1}),
            json!({"key":{"KeyW":null},"scale":1}),
            json!({"key":"MouseOther","scale":1}),
            json!({"key":"MouseLeft","trigger":"repeat","scale":1}),
            json!({"key":"KeyW","trigger":{"pressed":null},"scale":1}),
            json!({"key":"KeyW","translate":[0,0,0]}),
            json!({"key":"KeyW","translate":[1,2]}),
            json!({"key":"KeyW","translate":[1e99,0,0]}),
            json!({"key":"KeyW","rotate":[0,3601,0]}),
            json!({"key":"KeyW","scale":-9}),
            json!({"key":"KeyW","toggle_visibility":false}),
            json!({"key":"KeyW","scale":1,"unknown":true}),
        ] {
            assert!(!valid(&json!({"bindings":[bad]})), "{bad}");
        }
    }

    #[test]
    fn bevy_controls_rejects_unsafe_or_malformed_bounds() {
        let key = json!({"key":"KeyW","translate":[1,0,0],"scale":1});
        for bounds in [
            json!([[0, 0, 0], [1, 1, 1]]),
            json!({"min":[0,0,0],"max":[1,-1,1]}),
            json!({"min":[-1e7,0,0],"max":[1,1,1]}),
        ] {
            assert!(!valid(
                &json!({"bindings":[key],"translation_bounds":bounds})
            ));
        }
        for bounds in [json!(null), json!([0, 1]), json!([2, 1]), json!([1, 1001])] {
            assert!(!valid(&json!({"bindings":[key],"scale_bounds":bounds})));
        }
    }
}
