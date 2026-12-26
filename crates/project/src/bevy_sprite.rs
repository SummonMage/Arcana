//! Screen-space sprites, independent of the engine and world-space Transform.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevySprite";
pub const DESCRIBE: &str = r#"BevySprite: {"shape":"rectangle","size":[96,64],"position":[0,0],"color":[1,0,0,1],"gradient":[0,0,1,1],"velocity":[140,90],"bounce":true,"spin":45,"scale":1,"pulse":{"amplitude":0.2,"hz":1}}
Screen space, independent of Transform. Supply at least one field. shape rectangle (default), square or circle (equal sides). size [width,height] 1..8192 UI px (default [64,64]). position [x,y] ±100000 from viewport center, right/down positive. color (default white) and optional horizontal gradient end color are sRGBA [r,g,b,a] in 0..1. velocity [x,y] ±10000 px/s; bounce:true reflects moving sprites at viewport edges. rotation and spin clockwise degrees and degrees/s (±3600). scale 0.01..100; optional sinusoidal pulse amplitude 0.001..0.99 of scale, hz 0.01..20. cursor none (default), follow (position offsets the cursor, no velocity) or rotate (right edge faces cursor, rotation offsets aim, no spin)."#;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Rectangle,
    Square,
    Circle,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Cursor {
    #[default]
    None,
    Follow,
    Rotate,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pulse {
    pub amplitude: f32,
    pub hz: f32,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sprite {
    pub shape: Shape,
    pub size: [f32; 2],
    pub position: [f32; 2],
    pub color: [f32; 4],
    pub gradient: Option<[f32; 4]>,
    pub velocity: [f32; 2],
    pub bounce: bool,
    pub rotation: f32,
    pub spin: f32,
    pub scale: f32,
    pub pulse: Option<Pulse>,
    pub cursor: Cursor,
}

impl Default for Sprite {
    fn default() -> Self {
        Self {
            shape: Shape::Rectangle,
            size: [64.0; 2],
            position: [0.0; 2],
            color: [1.0; 4],
            gradient: None,
            velocity: [0.0; 2],
            bounce: false,
            rotation: 0.0,
            spin: 0.0,
            scale: 1.0,
            pulse: None,
            cursor: Cursor::None,
        }
    }
}

pub fn parse(data: &Value) -> Option<Sprite> {
    let fields = data.as_object()?;
    if fields.is_empty() || fields.values().any(Value::is_null) {
        return None;
    }
    let sprite = Sprite::deserialize(data).ok()?;
    let moving = sprite.velocity != [0.0; 2];
    let rgba = |color: [f32; 4]| color.iter().all(|v| (0.0..=1.0).contains(v));
    (sprite.size.iter().all(|v| (1.0..=8192.0).contains(v))
        && (sprite.shape == Shape::Rectangle || sprite.size[0] == sprite.size[1])
        && sprite.position.iter().all(|v| v.abs() <= 100_000.0)
        && sprite.velocity.iter().all(|v| v.abs() <= 10_000.0)
        && rgba(sprite.color)
        && sprite.gradient.is_none_or(rgba)
        && (!sprite.bounce || moving)
        && sprite.rotation.abs() <= 3600.0
        && sprite.spin.abs() <= 3600.0
        && (0.01..=100.0).contains(&sprite.scale)
        && sprite.pulse.is_none_or(|pulse| {
            fields["pulse"].is_object()
                && (0.001..=0.99).contains(&pulse.amplitude)
                && (0.01..=20.0).contains(&pulse.hz)
        })
        && (sprite.cursor != Cursor::Follow || !moving)
        && (sprite.cursor != Cursor::Rotate || sprite.spin == 0.0))
        .then_some(sprite)
}

pub fn valid(data: &Value) -> bool {
    parse(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bevy_sprite_defaults_and_description() {
        let (_, example) = DESCRIBE.lines().next().unwrap().split_once(": ").unwrap();
        let sprite = parse(&serde_json::from_str(example).unwrap()).unwrap();
        assert!(sprite.bounce);
        assert_eq!(sprite.gradient, Some([0.0, 0.0, 1.0, 1.0]));
        assert_eq!(sprite.pulse.unwrap().hz, 1.0);
        let circle = parse(&json!({"shape":"circle","cursor":"follow"})).unwrap();
        assert_eq!(circle.size, [64.0; 2]);
        assert_eq!(circle.color, [1.0; 4]);
        assert_eq!(circle.scale, 1.0);
        assert!(valid(
            &json!({"shape":"square","cursor":"rotate","rotation":-90})
        ));
    }

    #[test]
    fn bevy_sprite_rejects_invalid_or_conflicting_fields() {
        for bad in [
            json!({}),
            json!({"shape":"cube"}),
            json!({"shape":"circle","size":[10,20]}),
            json!({"shape":"square","size":[10,20]}),
            json!({"size":[0,100]}),
            json!({"position":[100001,0]}),
            json!({"velocity":[0,1e40]}),
            json!({"color":[1,0,0]}),
            json!({"gradient":[1,0,0,-0.1]}),
            json!({"gradient":null}),
            json!({"scale":0}),
            json!({"pulse":{"amplitude":1,"hz":1}}),
            json!({"pulse":{"amplitude":0.5,"hz":0}}),
            json!({"pulse":[0.5,1]}),
            json!({"bounce":true}),
            json!({"cursor":"follow","velocity":[1,0]}),
            json!({"cursor":"rotate","spin":1}),
            json!({"cursor":"none","unknown":true}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
    }
}
