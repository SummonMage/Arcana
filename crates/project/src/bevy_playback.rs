//! Stateful scene playback. Unlike BevyMotion, these tracks depend on past frames.
use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyPlayback";
pub const DESCRIBE: &str = r#"BevyPlayback: one track per unparented BevyMesh, exclusive with BevyMotion and BevyControls. {"mode":"follow","target":"earlier-root-mesh","decay":2} (no follower chains), {"mode":"jump","seconds":2}, {"mode":"timer","seconds":1,"repeating":true}, {"mode":"physics","speed":2} (WASD, fixed step), or {"mode":"clock","source":"virtual"} (real|virtual|fixed|comparison). Jump and timer use the authored X as the left endpoint of a four-unit track. Space toggles virtual playback; Up/Down adjust speed."#;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Track {
    Follow { target: String, decay: f32 },
    Physics { speed: f32 },
    Jump { seconds: f32 },
    Timer { seconds: f32, repeating: bool },
    Clock { source: Clock },
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    Real,
    Virtual,
    Fixed,
    Comparison,
}

impl Track {
    pub fn target(&self) -> Option<&str> {
        match self {
            Self::Follow { target, .. } => Some(target),
            _ => None,
        }
    }
}

pub fn parse(data: &Value) -> Option<Track> {
    let track = serde_json::from_value(data.clone()).ok()?;
    let valid = match &track {
        Track::Follow { target, decay } => !target.trim().is_empty() && (0.01..=100.).contains(decay),
        Track::Jump { seconds } | Track::Timer { seconds, .. } => (0.01..=3600.).contains(seconds),
        Track::Physics { speed } => (0.01..=100.).contains(speed),
        Track::Clock { .. } => true,
    };
    valid.then_some(track)
}

pub fn valid(data: &Value) -> bool {
    parse(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{validate_scene, Scene};
    use serde_json::json;

    #[test]
    fn playback_rejects_invalid_values_and_unknown_options() {
        for bad in [
            json!({"mode":"timer","seconds":0,"repeating":true}),
            json!({"mode":"jump","seconds":-1}),
            json!({"mode":"follow","target":" ","decay":2}),
            json!({"mode":"follow","target":"ball","decay":0}),
            json!({"mode":"clock","source":"real","other":1}),
            json!({"mode":"physics","speed":1000}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
    }

    #[test]
    fn followers_require_an_earlier_root_target_and_one_pose_writer() {
        let mut scene: Scene = serde_json::from_value(json!({"name":"follow","entities":[
            {"id":"ball","components":[{"kind":"BevyMesh","data":{"shape":"sphere"}}]},
            {"id":"child","components":[{"kind":"BevyMesh","data":{"shape":"sphere"}},
                {"kind":KIND,"data":{"mode":"follow","target":"ball","decay":2}}]}
        ]})).unwrap();
        assert!(validate_scene(&scene).is_valid());
        scene.entities.swap(0, 1);
        assert!(!validate_scene(&scene).is_valid());
        scene.entities.swap(0, 1);
        let duplicate = scene.entities[1].components[1].clone();
        scene.entities[1].components.push(duplicate);
        assert!(!validate_scene(&scene).is_valid());
        scene.entities[1].components.pop();
        let mut chain = scene.entities[1].clone();
        chain.id.0 = "next".into();
        chain.components[1].data["target"] = json!("child");
        scene.entities.push(chain);
        assert!(!validate_scene(&scene).is_valid());
    }
}
