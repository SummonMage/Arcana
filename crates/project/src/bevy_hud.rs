//! One screen-space overlay per scene, drawn in item order.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyHud";
pub const DESCRIBE: &str = r#"BevyHud (one per scene): {"items":[{"anchor":"top_left","offset":[16,16],"width":240,"padding":12,"background":[0.04,0.07,0.12,0.9],"radius":8,"text":"Health 75/100","font_size":18,"bold":true,"progress":{"value":0.75,"fill":[0.1,0.9,0.5,1]}}]}
1-32 items, later items on top. Supply text (1-512 bytes), progress, or a background with min_height. Optional fields: anchor top_left|top_center|top_right|center_left|center|center_right|bottom_left|bottom_center|bottom_right (default top_left), offset [x,y] ±4096 inward from edges or right/down from center, width 16-4096 (240), min_height 0-4096, padding 0-128 (< half width), radius 0-256, background, color, font_size 8-128, bold bool, align left|center|right. Progress requires value 0-1; optional height 1-128, fill, track. All sizes in logical pixels, colors [r,g,b,a] each 0-1."#;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hud {
    pub items: Vec<Item>,
}

#[derive(Debug, Default, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    #[default]
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

#[derive(Debug, Default, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Item {
    pub anchor: Anchor,
    pub offset: [f32; 2],
    pub width: f32,
    pub min_height: f32,
    pub padding: f32,
    pub radius: f32,
    pub background: [f32; 4],
    pub text: String,
    pub color: [f32; 4],
    pub font_size: f32,
    pub bold: bool,
    pub align: Align,
    pub progress: Option<Progress>,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            anchor: Anchor::default(),
            offset: [0.0; 2],
            width: 240.0,
            min_height: 0.0,
            padding: 0.0,
            radius: 0.0,
            background: [0.0; 4],
            text: String::new(),
            color: [1.0; 4],
            font_size: 18.0,
            bold: false,
            align: Align::default(),
            progress: None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub value: f32,
    #[serde(default = "bar_height")]
    pub height: f32,
    #[serde(default = "fill")]
    pub fill: [f32; 4],
    #[serde(default = "track")]
    pub track: [f32; 4],
}

fn bar_height() -> f32 {
    10.0
}

fn fill() -> [f32; 4] {
    [0.18, 0.8, 0.55, 1.0]
}

fn track() -> [f32; 4] {
    [0.1, 0.12, 0.16, 0.9]
}

fn color(channels: [f32; 4]) -> bool {
    channels.into_iter().all(|v| (0.0..=1.0).contains(&v))
}

impl Item {
    fn valid(&self) -> bool {
        (!self.text.is_empty()
            || self.progress.is_some()
            || (self.min_height > 0.0 && self.background[3] > 0.0))
            && self.offset.iter().all(|v| v.abs() <= 4096.0)
            && (16.0..=4096.0).contains(&self.width)
            && (0.0..=4096.0).contains(&self.min_height)
            && (0.0..=128.0).contains(&self.padding)
            && self.padding * 2.0 < self.width
            && (0.0..=256.0).contains(&self.radius)
            && (8.0..=128.0).contains(&self.font_size)
            && color(self.background)
            && color(self.color)
            && self.progress.as_ref().is_none_or(|bar| {
                (0.0..=1.0).contains(&bar.value)
                    && (1.0..=128.0).contains(&bar.height)
                    && color(bar.fill)
                    && color(bar.track)
            })
    }
}

impl Hud {
    pub fn from_data(data: &Value) -> Option<Self> {
        // Bound allocations before deserializing. Serde structs also accept
        // positional arrays, but the authoring format requires named fields.
        let items = data.get("items")?.as_array()?;
        if !(1..=32).contains(&items.len()) {
            return None;
        }
        for item in items {
            let fields = item.as_object()?;
            if let Some(text) = fields.get("text") {
                let text = text.as_str()?;
                if text.len() > 512 || text.trim().is_empty() {
                    return None;
                }
            }
            if let Some(bar) = fields.get("progress") {
                bar.as_object()?;
            }
        }
        let hud = Self::deserialize(data).ok()?;
        hud.items.iter().all(Item::valid).then_some(hud)
    }
}

pub fn valid(data: &Value) -> bool {
    Hud::from_data(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bevy_hud_example_and_standalone_widgets() {
        let (_, example) = DESCRIBE.lines().next().unwrap().split_once(": ").unwrap();
        assert!(valid(&serde_json::from_str(example).unwrap()));
        assert!(valid(&json!({"items":[
            {"min_height":90,"background":[0,0,0,0.5]},
            {"text":"Score\n1200","anchor":"top_right","align":"right"},
            {"progress":{"value":0}},
            {"anchor":"bottom_center","progress":{"value":1,"height":4}}
        ]})));
    }

    #[test]
    fn bevy_hud_rejects_invalid_shapes_and_out_of_bounds_styles() {
        for bad in [
            json!({}),
            json!({"items":[]}),
            json!({"items":vec![json!({"text":"a"});33]}),
            json!({"items":[{"text":"a"}],"extra":true}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
        for bad in [
            json!({}),
            json!({"text":"  "}),
            json!({"text":"a".repeat(513)}),
            json!({"text":"a","anchor":"left"}),
            json!({"text":"a","font_size":1e100}),
            json!({"text":"a","bold":1}),
            json!({"text":"a","width":40,"padding":20}),
            json!({"text":"a","offset":[-4097,0]}),
            json!({"text":"a","color":[0,0,0]}),
            json!({"text":"a","background":[0,0,0,1.1]}),
            json!({"text":"a","unknown":true}),
            json!({"text":"a","progress":null}),
            json!({"progress":{}}),
            json!({"progress":{"value":1.01}}),
            json!({"progress":{"value":0.5,"height":-1}}),
            json!({"progress":{"value":0.5,"fill":[-1,0,0,1]}}),
            json!({"progress":{"value":0.5,"extra":1}}),
        ] {
            assert!(!valid(&json!({"items":[bad]})), "{bad}");
        }
    }
}
