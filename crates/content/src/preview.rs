use crate::{formats, invalid, ContentError, ContentFormat, ValidatedAsset};

const WIDTH: usize = 160;
const HEIGHT: usize = 112;
const INK: [u8; 4] = [112, 215, 200, 255];
const GRID: [u8; 4] = [65, 81, 104, 255];

/// Produces a small transparent image thumbnail, waveform, or orthographic
/// mesh wireframe as PNG. This work requires no renderer or external assets.
pub fn thumbnail(asset: &ValidatedAsset) -> Result<Option<Vec<u8>>, ContentError> {
    asset.format.check_size(asset.bytes.len() as u64)?;
    let mut canvas = Canvas::new();
    match asset.format {
        ContentFormat::Png => {
            let (_, pixels) = formats::png(&asset.bytes)?;
            canvas.picture(pixels);
        }
        ContentFormat::Wav => {
            let wav = formats::wav(&asset.bytes)?;
            canvas.waveform(&wav);
        }
        ContentFormat::Glb => {
            let (glb, _) = formats::glb(&asset.bytes)?;
            if !canvas.mesh(&glb) {
                return Ok(None);
            }
        }
    }
    canvas.png().map(Some)
}

struct Canvas(Vec<u8>);

impl Canvas {
    fn new() -> Self {
        Self(vec![0; WIDTH * HEIGHT * 4])
    }

    fn png(self) -> Result<Vec<u8>, ContentError> {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, WIDTH as u32, HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgba);
        let err = |e: png::EncodingError| invalid("preview PNG", e.to_string());
        let mut writer = encoder.write_header().map_err(err)?;
        writer.write_image_data(&self.0).map_err(err)?;
        writer.finish().map_err(err)?;
        Ok(png)
    }

    fn picture(&mut self, pixels: formats::Pixels) {
        let (w, h) = (pixels.width as usize, pixels.height as usize);
        let shrink = (WIDTH as f64 / w as f64)
            .min(HEIGHT as f64 / h as f64)
            .min(1.0);
        let tw = ((w as f64 * shrink).round() as usize).max(1);
        let th = ((h as f64 * shrink).round() as usize).max(1);
        let center_x = (WIDTH - tw) / 2;
        let center_y = (HEIGHT - th) / 2;
        for ty in 0..th {
            for tx in 0..tw {
                let x = tx * w / tw;
                let y = ty * h / th;
                let i = (y * w + x) * pixels.channels;
                let p = match &pixels.bytes[i..i + pixels.channels] {
                    &[v] => [v, v, v, 255],
                    &[v, a] => [v, v, v, a],
                    &[r, g, b] => [r, g, b, 255],
                    &[r, g, b, a] => [r, g, b, a],
                    _ => unreachable!("normalized PNG samples"),
                };
                self.pixel((center_x + tx) as i32, (center_y + ty) as i32, p);
            }
        }
    }

    fn waveform(&mut self, wav: &formats::Wav<'_>) {
        let mut ranges = [(0.0f32, 0.0f32); WIDTH];
        let mut samples = wav.samples();
        for frame in 0..wav.frames as usize {
            let x = frame * WIDTH / wav.frames as usize;
            for value in samples.by_ref().take(usize::from(wav.channels)) {
                ranges[x].0 = ranges[x].0.min(value);
                ranges[x].1 = ranges[x].1.max(value);
            }
        }
        let mid = (HEIGHT / 2) as i32;
        self.line([0, mid], [WIDTH as i32 - 1, mid], GRID);
        for (x, (low, high)) in ranges.into_iter().enumerate() {
            if low != high {
                let y = |value: f32| mid - (value * (mid - 4) as f32).round() as i32;
                self.line([x as i32, y(low)], [x as i32, y(high)], INK);
            }
        }
    }

    fn mesh(&mut self, glb: &gltf::Gltf) -> bool {
        let scenes = glb.default_scene().into_iter().chain(glb.scenes());
        for scene in scenes {
            if self.render_scene(scene, glb.blob.as_deref().unwrap_or_default()) {
                return true;
            }
        }
        false
    }

    fn render_scene(&mut self, scene: gltf::Scene<'_>, bin: &[u8]) -> bool {
        // At most ~2000 evenly sampled triangles are rasterized. The full
        // geometry still contributes to the framing of the thumbnail.
        let identity = gltf::scene::Transform::Decomposed {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
        .matrix()
        .map(|column| column.map(f64::from));
        let instance_roots = scene
            .nodes()
            .map(|node| (node, identity))
            .collect::<Vec<_>>();
        let mut stack = instance_roots;
        let mut layers = Vec::new();
        let mut count = 0usize;
        while let Some((node, parent)) = stack.pop() {
            let local = node
                .transform()
                .matrix()
                .map(|column| column.map(f64::from));
            let world = std::array::from_fn::<_, 4, _>(|column| mat_vec(parent, local[column]));
            if let Some(mesh) = node.mesh() {
                for primitive in mesh.primitives() {
                    let element_count = primitive
                        .indices()
                        .or_else(|| primitive.get(&gltf::Semantic::Positions))
                        .map_or(0, |accessor| accessor.count());
                    count += element_count / 3;
                    layers.push((primitive, world));
                }
            }
            stack.extend(node.children().map(|child| (child, world)));
        }
        let stride = count.div_ceil(2048).max(1);
        let mut edges = Vec::new();
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        let mut triangle_id = 0usize;
        for (primitive, world) in layers {
            let reader = primitive.reader(|_| Some(bin));
            let Some(positions) = reader.read_positions() else {
                continue;
            };
            let points = positions
                .map(|[x, y, z]| {
                    let [x, y, z, _] =
                        mat_vec(world, [f64::from(x), f64::from(y), f64::from(z), 1.0]);
                    let p = [x - z * 0.65, -y + (x * 0.65 + z) * 0.4];
                    for i in 0..2 {
                        low[i] = low[i].min(p[i]);
                        high[i] = high[i].max(p[i]);
                    }
                    p
                })
                .collect::<Vec<_>>();
            let trailing = reader.read_indices();
            let mut indices: Box<dyn Iterator<Item = usize>> = match trailing {
                Some(i) => Box::new(i.into_u32().map(|i| i as usize)),
                None => Box::new(0..points.len()),
            };
            while let (Some(a), Some(b), Some(c)) = (indices.next(), indices.next(), indices.next())
            {
                if triangle_id % stride == 0 {
                    edges.push([points[a], points[b], points[c]]);
                }
                triangle_id += 1;
            }
        }
        if edges.is_empty() {
            return false;
        }
        let span = [high[0] - low[0], high[1] - low[1]];
        let scale = ((WIDTH - 12) as f64 / span[0]).min((HEIGHT - 12) as f64 / span[1]);
        let scale = if scale.is_finite() { scale } else { 1.0 };
        let center = [(WIDTH / 2) as f64, (HEIGHT / 2) as f64];
        let screen = |p: [f64; 2]| {
            std::array::from_fn(|i| {
                (center[i] + ((p[i] - low[i]) - span[i] / 2.0) * scale).round() as i32
            })
        };
        for [a, b, c] in edges {
            self.line(screen(a), screen(b), INK);
            self.line(screen(b), screen(c), INK);
            self.line(screen(c), screen(a), INK);
        }
        true
    }

    fn line(&mut self, [mut x, mut y]: [i32; 2], [x1, y1]: [i32; 2], ink: [u8; 4]) {
        let dx = (x1 - x).abs();
        let dy = -(y1 - y).abs();
        let sx = if x < x1 { 1 } else { -1 };
        let sy = if y < y1 { 1 } else { -1 };
        let mut error = dx + dy;
        loop {
            self.pixel(x, y, ink);
            if x == x1 && y == y1 {
                break;
            }
            let twice = 2 * error;
            if twice >= dy {
                error += dy;
                x += sx;
            }
            if twice <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    fn pixel(&mut self, x: i32, y: i32, rgba: [u8; 4]) {
        if (0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y) {
            let offset = (y as usize * WIDTH + x as usize) * 4;
            self.0[offset..offset + 4].copy_from_slice(&rgba);
        }
    }
}

fn mat_vec(matrix: [[f64; 4]; 4], vector: [f64; 4]) -> [f64; 4] {
    std::array::from_fn(|row| (0..4).map(|col| matrix[col][row] * vector[col]).sum())
}
