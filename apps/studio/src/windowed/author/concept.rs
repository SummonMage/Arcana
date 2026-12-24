//! Draw a deliberately small SVG subset; no resource loader, CSS, fonts or XML DTDs.
use std::path::Path;

use roxmltree::{Document, Node, ParsingOptions};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};

const SIZE: u32 = 512;
const MAX_BYTES: usize = 16 * 1024;
const SVG: &str = "http://www.w3.org/2000/svg";

pub(super) fn save(svg: &str, path: &Path) -> Result<(), String> {
    draw(svg)?
        .save_png(path)
        .map_err(|e| format!("Could not save local concept image: {e}"))
}

fn draw(svg: &str) -> Result<Pixmap, String> {
    if svg.len() > MAX_BYTES {
        return Err("Concept SVG exceeds 16 KiB.".into());
    }
    let doc = Document::parse_with_options(
        svg,
        ParsingOptions {
            nodes_limit: 256,
            ..Default::default()
        },
    )
    .map_err(|_| "Concept must be valid SVG with at most 256 XML nodes and no DTD.")?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg"
        || !matches!(root.tag_name().namespace(), None | Some(SVG))
        || root.attribute("viewBox") != Some("0 0 512 512")
    {
        return Err("Use <svg viewBox=\"0 0 512 512\"> as the concept root.".into());
    }
    allowed(root, &["viewBox"])?;
    if doc
        .root()
        .descendants()
        .any(|node| node.is_pi() || node.text().is_some_and(|text| !text.trim().is_empty()))
    {
        return Err("Concepts cannot contain text or processing instructions.".into());
    }
    let mut pixmap = Pixmap::new(SIZE, SIZE).expect("fixed 512px canvas");
    for shape in root.children().filter(Node::is_element) {
        if shape.tag_name().namespace() != root.tag_name().namespace()
            || shape.children().any(|n| n.is_element())
        {
            return Err("Use flat SVG shape elements only, with no nesting.".into());
        }
        let geometry = match shape.tag_name().name() {
            "rect" => {
                allowed(shape, &["x", "y", "width", "height", "fill"])?;
                Rect::from_xywh(
                    attr(shape, "x")?,
                    attr(shape, "y")?,
                    attr(shape, "width")?,
                    attr(shape, "height")?,
                )
                .map(PathBuilder::from_rect)
            }
            "ellipse" | "circle" => {
                let circle = shape.tag_name().name() == "circle";
                allowed(
                    shape,
                    if circle {
                        &["cx", "cy", "r", "fill"]
                    } else {
                        &["cx", "cy", "rx", "ry", "fill"]
                    },
                )?;
                let x = attr(shape, "cx")?;
                let y = attr(shape, "cy")?;
                let (rx, ry) = if circle {
                    let r = attr(shape, "r")?;
                    (r, r)
                } else {
                    (attr(shape, "rx")?, attr(shape, "ry")?)
                };
                Rect::from_xywh(x - rx, y - ry, rx * 2.0, ry * 2.0).and_then(PathBuilder::from_oval)
            }
            "polygon" => {
                allowed(shape, &["points", "fill"])?;
                let values = tokens(shape.attribute("points").unwrap_or_default())
                    .map(number)
                    .collect::<Result<Vec<_>, _>>()?;
                if values.len() < 6 || !values.len().is_multiple_of(2) {
                    return Err("A polygon needs at least three coordinate pairs.".into());
                }
                let mut path = PathBuilder::new();
                path.move_to(values[0], values[1]);
                for pair in values[2..].chunks_exact(2) {
                    path.line_to(pair[0], pair[1]);
                }
                path.close();
                path.finish()
            }
            "path" => {
                allowed(shape, &["d", "fill"])?;
                path(shape.attribute("d").unwrap_or_default())?
            }
            _ => return Err("Use rect, ellipse, circle, polygon or path shapes only.".into()),
        }
        .ok_or_else(|| "Concept shape has no area.".to_owned())?;
        let mut paint = Paint::default();
        paint.set_color(color(shape.attribute("fill").unwrap_or("#000000"))?);
        pixmap.fill_path(
            &geometry,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let visible = pixmap
        .pixels()
        .iter()
        .filter(|pixel| pixel.alpha() > 127)
        .count();
    if !(1024..(SIZE * SIZE) as usize).contains(&visible) {
        return Err("Draw a clearly visible isolated subject on the transparent canvas.".into());
    }
    Ok(pixmap)
}

fn allowed(node: Node<'_, '_>, names: &[&str]) -> Result<(), String> {
    if node
        .attributes()
        .any(|attr| attr.namespace().is_some() || !names.contains(&attr.name()))
    {
        return Err("Concept SVG contains an unsupported attribute.".into());
    }
    Ok(())
}

fn attr(node: Node<'_, '_>, name: &str) -> Result<f32, String> {
    number(node.attribute(name).unwrap_or_default())
}

fn number(text: &str) -> Result<f32, String> {
    text.parse()
        .ok()
        .filter(|v| (-1024.0..=1024.0).contains(v))
        .ok_or_else(|| "Use finite SVG coordinates between -1024 and 1024.".to_owned())
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|token| !token.is_empty())
}

fn path(data: &str) -> Result<Option<tiny_skia::Path>, String> {
    let mut path = PathBuilder::new();
    let mut tokens = tokens(data);
    let mut moved = false;
    while let Some(command) = tokens.next() {
        let mut n = || number(tokens.next().unwrap_or_default());
        match command {
            "M" => {
                path.move_to(n()?, n()?);
                moved = true;
            }
            "L" if moved => path.line_to(n()?, n()?),
            "Q" if moved => path.quad_to(n()?, n()?, n()?, n()?),
            "C" if moved => path.cubic_to(n()?, n()?, n()?, n()?, n()?, n()?),
            "Z" if moved => path.close(),
            _ => {
                return Err("Paths support explicit M L Q C Z commands separated by spaces.".into())
            }
        }
    }
    Ok(path.finish())
}

fn color(fill: &str) -> Result<Color, String> {
    let hex = fill
        .strip_prefix('#')
        .filter(|s| s.len() == 6 && s.is_ascii());
    if let Some(rgb) = hex.and_then(|s| u32::from_str_radix(s, 16).ok()) {
        return Ok(Color::from_rgba8(
            (rgb >> 16) as u8,
            (rgb >> 8) as u8,
            rgb as u8,
            255,
        ));
    }
    Err("Use literal #RRGGBB colors only.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_concept_produces_visible_pixels_on_transparent_background() {
        let raster = draw(r##"<svg viewBox="0 0 512 512"><path d="M 40 460 L 40 100 Q 256 10 470 100 L 470 460 Z" fill="#805020"/></svg>"##).unwrap();
        assert_eq!(raster.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(raster.pixel(256, 256).unwrap().red(), 128);
    }

    #[test]
    fn concept_rejects_external_or_unbounded_features() {
        for shape in [
            r#"<image href="file:///etc/passwd"/>"#,
            r#"<use href="https://example.com/a.svg#id"/>"#,
            r#"<circle cx="256" cy="256" r="100" fill="url(file:///etc/passwd)"/>"#,
            r#"<rect x="0" y="0" width="512" height="512"/>"#,
            r#"<circle cx="NaN" cy="256" r="100"/>"#,
            r#"<g><circle cx="256" cy="256" r="100"/></g>"#,
        ] {
            let svg = format!(r#"<svg viewBox="0 0 512 512">{shape}</svg>"#);
            assert!(draw(&svg).is_err(), "accepted {shape}");
        }
        assert!(draw(&" ".repeat(MAX_BYTES + 1)).is_err());
        assert!(draw(r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg viewBox="0 0 512 512">&x;</svg>"#).is_err());
    }
}
