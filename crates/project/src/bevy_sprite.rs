//! Screen-space sprites, independent of the engine and world-space Transform.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevySprite";
pub const DESCRIBE: &str = r#"BevySprite: {"shape":"rectangle","size":[96,64],"position":[0,0],"color":[1,0,0,1],"gradient":[0,0,1,1],"velocity":[140,90],"bounce":true,"spin":45,"scale":1,"pulse":{"amplitude":0.2,"hz":1}}
Screen space, independent of Transform. Supply at least one field. shape rectangle (default), square or circle (equal sides). size [width,height] 1..8192 UI px (default [64,64]). position [x,y] ±100000 from viewport center, right/down positive. color (default white) and optional horizontal gradient end color are sRGBA [r,g,b,a] in 0..1. velocity [x,y] ±10000 px/s; bounce:true reflects moving sprites at viewport edges. rotation and spin clockwise degrees and degrees/s (±3600). scale 0.01..100; optional sinusoidal pulse amplitude 0.001..0.99 of scale, hz 0.01..20. cursor none (default), follow (position offsets the cursor, no velocity) or rotate (right edge faces cursor, rotation offsets aim, no spin).
Optional x_range [min,max] (increasing, ±100000) reverses nonzero horizontal velocity after the center crosses a limit, keeping overshoot. Use instead of bounce.
Optional texture "branding/icon.png": local PNG under Bevy's assets directory, rendered at native size by default. texture_flip_x and texture_flip_y mirror it. texture_tint multiplies sRGBA. texture_frame {"border":5,"padding":10} fits the image in the authored size with a white border and padding (UI px, nonnegative, leave a positive interior). Rectangle only, no gradient or flipbook. size and color supply the fallback when unavailable.
Optional texture_scale instead of texture_frame or texture_strip: stretch distorts to size, fit_start/fit_center/fit_end preserve the entire image within size, fill_start/fill_center/fill_end crop to cover it. Start is top/left, end is bottom/right.
Instead of texture, texture_atlas {"paths":["a.png","b.png"],"padding":6,"sampler":"nearest","index":1} packs 2..32 individual local PNGs. Padding 0..64 source pixels (default 0), sampler linear (default) or nearest. Omit index to view the sheet; otherwise select by zero-based paths order. Fits within size. Scaling and atlas examples use generated test patterns for missing files.
Optional texture_strip {"cells":7,"first":1,"last":6,"fps":10}: nearest-filtered horizontal PNG strip of equal cells. Indices are zero-based and inclusive. Loops unless trigger "left" or "right" selects one-shot playback on an arrow key. Cannot combine with texture_frame.
Optional cursor_grid {"columns":20,"rows":10,"tile":64,"gap":5,"fps":4} uses texture as an animated player window cursor, not a scene quad. T toggles the grid, X/Y mirror the cursor, C cycles through quadrants. Author only one cursor per scene.
Optional gamepad on stationary solid shapes: left_stick or right_stick moves the indicator by up to 100 px per axis. Button names (south, east, west, north, d_pad_up/down/left/right, start, select, left_thumb, right_thumb, left_trigger, right_trigger, left_trigger2, right_trigger2) blend the fill toward purple with pressure.
Pixel art: {"size":[96,96],"flipbook":{"palette":[[1,0.5,0,1],[1,1,1,1]],"frames":[{"rows":[".0.","010",".0."],"ms":120},{"rows":[".1.","101",".1."],"ms":240}]}}
flipbook replaces fill (no circle or gradient); color tints. 1..10 sRGBA palette entries; 1..32 frames of equal dimensions (1..64 pixels per side), top to bottom, '.' transparent, digits index palette from 0. Each ms is 1..60000 integer milliseconds. Optional flipbook booleans: flip_x, flip_y, paused (hold first frame) default false; repeat defaults true (false holds last frame). Optional atlas_index selects a fixed zero-based frame instead of playing. Optional image_mode: {"kind":"stretch"} (default), {"kind":"tile","scale":4} to repeat both axes at 0.01..100 times source size, or {"kind":"slice","border":2,"scale":4} for nine-slicing. border is a positive integer in source pixels, less than half either dimension. scale limits slice corner magnification."#;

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

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub rows: Vec<String>,
    pub ms: u16,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ImageMode {
    #[default]
    Stretch,
    Tile {
        scale: f32,
    },
    Slice {
        border: u8,
        scale: f32,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flipbook {
    pub palette: Vec<[f32; 4]>,
    pub frames: Vec<Frame>,
    #[serde(default = "repeat_by_default")]
    pub repeat: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    pub atlas_index: Option<usize>,
    #[serde(default)]
    pub image_mode: ImageMode,
}

fn repeat_by_default() -> bool {
    true
}

fn rgba(color: [f32; 4]) -> bool {
    color.iter().all(|v| (0.0..=1.0).contains(v))
}

impl Flipbook {
    fn valid(&self, data: &Value) -> bool {
        let Some(first) = self.frames.first() else {
            return false;
        };
        let width = first.rows.first().map_or(0, String::len);
        let height = first.rows.len();
        let valid_mode = match self.image_mode {
            ImageMode::Stretch => true,
            ImageMode::Tile { scale } => (0.01..=100.0).contains(&scale),
            ImageMode::Slice { border, scale } => {
                border > 0
                    && usize::from(border) * 2 < width.min(height)
                    && (0.01..=100.0).contains(&scale)
            }
        };
        (1..=10).contains(&self.palette.len())
            && valid_mode
            && !data.get("atlas_index").is_some_and(Value::is_null)
            && self.atlas_index.is_none_or(|i| i < self.frames.len())
            && self.palette.iter().copied().all(rgba)
            && self.frames.len() <= 32
            && (1..=64).contains(&width)
            && (1..=64).contains(&height)
            && self.frames.iter().enumerate().all(|(i, frame)| {
                data["frames"][i].is_object()
                    && (1..=60_000).contains(&frame.ms)
                    && frame.rows.len() == height
                    && frame.rows.iter().all(|row| {
                        row.len() == width
                            && row.bytes().all(|p| {
                                p == b'.' || (b'0'..b'0' + self.palette.len() as u8).contains(&p)
                            })
                    })
            })
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureFrame {
    pub border: f32,
    pub padding: f32,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CursorGrid {
    pub columns: u16,
    pub rows: u16,
    pub tile: u16,
    pub gap: u16,
    pub fps: u8,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StripTrigger {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadIndicator {
    LeftStick, RightStick,
    South, East, West, North,
    DPadUp, DPadDown, DPadLeft, DPadRight,
    Start, Select, LeftThumb, RightThumb,
    LeftTrigger, RightTrigger, LeftTrigger2, RightTrigger2,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureStrip {
    pub cells: u16,
    pub first: u16,
    pub last: u16,
    pub fps: u8,
    pub trigger: Option<StripTrigger>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextureScale {
    Stretch,
    FitStart,
    FitCenter,
    FitEnd,
    FillStart,
    FillCenter,
    FillEnd,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AtlasSampler {
    #[default]
    Linear,
    Nearest,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Atlas {
    pub paths: Vec<String>,
    #[serde(default)]
    pub padding: u8,
    #[serde(default)]
    pub sampler: AtlasSampler,
    pub index: Option<usize>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sprite {
    pub shape: Shape,
    pub size: [f32; 2],
    pub position: [f32; 2],
    pub color: [f32; 4],
    pub gradient: Option<[f32; 4]>,
    pub texture: Option<String>,
    pub texture_flip_x: bool,
    pub texture_flip_y: bool,
    pub texture_tint: Option<[f32; 4]>,
    pub texture_frame: Option<TextureFrame>,
    pub texture_strip: Option<TextureStrip>,
    pub texture_scale: Option<TextureScale>,
    pub texture_atlas: Option<Atlas>,
    pub cursor_grid: Option<CursorGrid>,
    pub gamepad: Option<PadIndicator>,
    pub flipbook: Option<Flipbook>,
    pub velocity: [f32; 2],
    pub x_range: Option<[f32; 2]>,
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
            texture: None,
            texture_flip_x: false,
            texture_flip_y: false,
            texture_tint: None,
            texture_frame: None,
            texture_strip: None,
            texture_scale: None,
            texture_atlas: None,
            cursor_grid: None,
            gamepad: None,
            flipbook: None,
            velocity: [0.0; 2],
            x_range: None,
            bounce: false,
            rotation: 0.0,
            spin: 0.0,
            scale: 1.0,
            pulse: None,
            cursor: Cursor::None,
        }
    }
}

fn png_path(path: &str) -> bool {
    path.len() <= 255
        && path.ends_with(".png")
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
}

pub fn parse(data: &Value) -> Option<Sprite> {
    let fields = data.as_object()?;
    if fields.is_empty() || fields.values().any(Value::is_null) {
        return None;
    }
    let sprite = Sprite::deserialize(data).ok()?;
    let moving = sprite.velocity != [0.0; 2];
    (sprite.size.iter().all(|v| (1.0..=8192.0).contains(v))
        && (sprite.shape == Shape::Rectangle || sprite.size[0] == sprite.size[1])
        && sprite.position.iter().all(|v| v.abs() <= 100_000.0)
        && sprite.velocity.iter().all(|v| v.abs() <= 10_000.0)
        && sprite.x_range.is_none_or(|[min, max]| {
            -100_000.0 <= min
                && min < max
                && max <= 100_000.0
                && sprite.velocity[0] != 0.0
                && !sprite.bounce
        })
        && rgba(sprite.color)
        && sprite.gradient.is_none_or(rgba)
        && sprite.cursor_grid.is_none_or(|grid| {
            fields.keys().all(|k| matches!(k.as_str(), "texture" | "cursor_grid"))
                && sprite.texture.is_some()
                && fields["cursor_grid"].is_object()
                && (1..=64).contains(&grid.columns) && (1..=64).contains(&grid.rows)
                && (2..=128).contains(&grid.tile) && grid.tile % 2 == 0
                && grid.gap <= 64 && grid.fps > 0
        })
        && sprite.gamepad.is_none_or(|_| {
            !moving && sprite.cursor == Cursor::None && sprite.spin == 0.0
                && sprite.pulse.is_none() && sprite.texture.is_none() && sprite.texture_atlas.is_none()
                && sprite.gradient.is_none() && sprite.flipbook.is_none()
        })
        && (sprite.texture.is_some()
            || (!sprite.texture_flip_x && !sprite.texture_flip_y
                && sprite.texture_tint.is_none() && sprite.texture_frame.is_none()))
        && sprite.texture_tint.is_none_or(rgba)
        && sprite.texture_strip.is_none_or(|strip| {
            sprite.texture.is_some()
                && sprite.texture_frame.is_none()
                && data["texture_strip"].is_object()
                && !data["texture_strip"].get("trigger").is_some_and(Value::is_null)
                && strip.first < strip.last
                && strip.last < strip.cells
                && strip.fps > 0
        })
        && sprite.texture_frame.is_none_or(|frame| {
            data["texture_frame"].is_object() && frame.border >= 0. && frame.padding >= 0.
                && sprite.size.iter().all(|s| *s > 2. * (frame.padding + frame.border))
        })
        && sprite.texture_scale.is_none_or(|_| {
            sprite.texture.is_some()
                && sprite.texture_frame.is_none()
                && sprite.texture_strip.is_none()
                && sprite.cursor_grid.is_none()
        })
        && sprite.texture_atlas.as_ref().is_none_or(|atlas| {
            data["texture_atlas"].is_object()
                && !data["texture_atlas"].get("index").is_some_and(Value::is_null)
                && sprite.texture.is_none()
                && (2..=32).contains(&atlas.paths.len())
                && atlas.paths.iter().all(|path| png_path(path))
                && atlas.padding <= 64
                && atlas.index.is_none_or(|i| i < atlas.paths.len())
        })
        && sprite.texture.as_ref().is_none_or(|path| png_path(path))
        && ((sprite.texture.is_none() && sprite.texture_atlas.is_none())
            || (sprite.shape == Shape::Rectangle
                && sprite.gradient.is_none()
                && sprite.flipbook.is_none()))
        && sprite.flipbook.as_ref().is_none_or(|book| {
            sprite.shape != Shape::Circle
                && sprite.gradient.is_none()
                && book.valid(&fields["flipbook"])
        })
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
        assert_eq!(sprite.x_range, None);
        let ranged = parse(&json!({"velocity":[150,0], "x_range":[-200,200]})).unwrap();
        assert_eq!(ranged.x_range, Some([-200.0, 200.0]));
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
    fn bevy_sprite_texture_is_a_local_png_not_an_asset_source_or_traversal() {
        assert!(valid(&json!({"texture":"branding/icon.png"})));
        assert!(valid(&json!({"texture":"bird.png","texture_flip_x":true,"texture_flip_y":true})));
        assert!(!valid(&json!({"texture_flip_x":true})));
        assert!(!valid(&json!({"texture":"bird.png","texture_flip_y":"yes"})));
        assert!(valid(&json!({"texture":"bird.png","texture_frame":{"border":2,"padding":3}})));
        assert!(!valid(&json!({"texture":"bird.png","texture_frame":{"border":2,"padding":30}})));
        assert!(!valid(&json!({"texture":"bird.png","texture_tint":[0,1,1,1.1]})));
        assert!(!valid(&json!({"texture_frame":{"border":2,"padding":3}})));
        let mut strip = json!({"cells":7,"first":1,"last":6,"fps":10,"trigger":"left"});
        assert!(valid(&json!({"texture":"run.png","texture_strip":strip})));
        assert!(!valid(&json!({"texture_strip":strip})));
        for (key, value) in [("first",json!(6)), ("last",json!(7)), ("fps",json!(0)),
            ("trigger",json!("other")), ("trigger",Value::Null)] {
            let old = strip[key].take();
            strip[key] = value;
            assert!(!valid(&json!({"texture":"run.png","texture_strip":strip})));
            strip[key] = old;
        }
        for bad in [
            "../icon.png",
            "/icon.png",
            "assets/../icon.png",
            "a//icon.png",
            "a\\icon.png",
            "https://example.org/a.png",
            "other://icon.png",
            "file#label.png",
            "icon.jpg",
        ] {
            assert!(!valid(&json!({"texture":bad})), "{bad}");
        }
        assert!(!valid(&json!({"texture":"icon.png","shape":"circle"})));
        assert!(!valid(&json!({"texture":"icon.png","gradient":[1,1,1,1]})));
    }

    #[test]
    fn cursor_grid_rejects_invalid_atlases_and_scene_motion() {
        let mut spec = json!({"texture":"pointer.png","cursor_grid":{
            "columns":20,"rows":10,"gap":5,"tile":64,"fps":4
        }});
        assert!(valid(&spec));
        for (key, value) in [("rows",0),("tile",1),("tile",65),("gap",90),("fps",0),("columns",65)] {
            let mut invalid = spec.clone();
            invalid["cursor_grid"][key] = json!(value);
            assert!(!valid(&invalid));
        }
        spec["cursor"] = json!("follow");
        assert!(!valid(&spec));
    }

    #[test]
    fn gamepad_indicators_need_a_stationary_fill() {
        assert!(valid(&json!({"gamepad":"d_pad_up"})));
        assert!(valid(&json!({"gamepad":"left_stick"})));
        assert!(!valid(&json!({"gamepad":"right_stick","velocity":[1,0]})));
        assert!(!valid(&json!({"gamepad":"north","texture":"icon.png"})));
        assert!(!valid(&json!({"gamepad":"unknown"})));
    }

    #[test]
    fn bevy_sprite_flipbook_example_and_limits() {
        let example = DESCRIBE
            .lines()
            .find_map(|line| line.strip_prefix("Pixel art: "))
            .unwrap();
        let data: Value = serde_json::from_str(example).unwrap();
        let book = parse(&data).unwrap().flipbook.unwrap();
        assert!(book.repeat && !book.paused && !book.flip_x && !book.flip_y);
        assert_eq!(book.frames[1].ms, 240);

        let frame = json!({"rows": vec!["9".repeat(64); 64], "ms":60000});
        assert!(valid(&json!({"flipbook":{
            "frames":vec![frame; 32], "palette":vec![[1; 4]; 10],
            "paused":true, "repeat":false, "flip_x":true, "flip_y":true
        }})));
        for (key, bad) in [
            ("palette", json!([])),
            ("palette", json!([[1, 1, 1, 1]])),
            ("palette", json!([[1, 1, 1, 1], [1, 1, 1, 1.1]])),
            ("palette", json!(vec![[1; 4]; 11])),
            ("frames", json!([])),
            ("frames", json!(vec![json!({"rows":["0"],"ms":1}); 33])),
            ("frames", json!([{"rows":[],"ms":1}])),
            ("frames", json!([{"rows":[""],"ms":1}])),
            ("frames", json!([{"rows":["0".repeat(65)],"ms":1}])),
            ("frames", json!([{"rows":vec!["0"; 65],"ms":1}])),
            ("frames", json!([{"rows":["0",".."],"ms":1}])),
            (
                "frames",
                json!([{"rows":["0"],"ms":1},{"rows":["0","0"],"ms":1}]),
            ),
            ("frames", json!([{"rows":["é"],"ms":1}])),
            ("frames", json!([{"rows":["0"],"ms":0}])),
            ("frames", json!([{"rows":["0"],"ms":60001}])),
            ("frames", json!([{"rows":["0"],"ms":1.5}])),
            ("frames", json!([[["0"], 1]])),
            ("frames", json!([{"rows":["0"],"ms":1,"other":true}])),
            ("flip_x", json!(1)),
            ("other", json!(true)),
        ] {
            let mut invalid = data.clone();
            invalid["flipbook"][key] = bad;
            assert!(!valid(&invalid), "{invalid}");
        }
        assert!(!valid(
            &json!({"shape":"circle", "flipbook":data["flipbook"]})
        ));
        assert!(!valid(
            &json!({"gradient":[1,1,1,1], "flipbook":data["flipbook"]})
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
            json!({"velocity":[1,0],"x_range":[1,1]}),
            json!({"velocity":[1,0],"x_range":[2,1]}),
            json!({"velocity":[1,0],"x_range":[0,100001]}),
            json!({"velocity":[0,1],"x_range":[-1,1]}),
            json!({"velocity":[1,0],"x_range":[-1,1],"bounce":true}),
            json!({"cursor":"follow","velocity":[1,0]}),
            json!({"cursor":"rotate","spin":1}),
            json!({"cursor":"none","unknown":true}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
    }
}
