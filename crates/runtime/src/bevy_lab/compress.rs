//! Lossless storage in a PNG mip atlas; the GPU samples ordinary sRGB RGBA.
use bevy::{
    asset::{saver::{AssetSaver, SavedAsset}, uuid::Uuid},
    image::{CompressedImageFormats, ImageSampler, ImageSaver, ImageType},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    tasks::block_on,
};

const SIDE: u32 = 256;

#[derive(Component)]
struct Png(Vec<u8>);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, export);
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "compressed_image_saver" {
        return false;
    }
    commands.queue(move |world: &mut World| {
        let Some(&UiTargetCamera(camera)) = world.get::<UiTargetCamera>(root) else {
            return;
        };
        let Some(&view) = world.get::<Transform>(camera) else {
            return;
        };
        if !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<StandardMaterial>>()
            || !world.contains_resource::<Assets<Image>>()
        {
            return;
        }
        let result = encode(pattern()).and_then(|png| reload(&png).map(|image| (png, image)));
        let (png, image) = match result {
            Ok(pair) => pair,
            Err(error) => {
                warn!("PNG mip round trip failed: {error}");
                return;
            }
        };
        let status = format!(
            "{} mip levels · {} bytes PNG in memory · F8: save atlas to temp",
            image.texture_descriptor.mip_level_count, png.len()
        );
        let texture = world.resource_mut::<Assets<Image>>().add(image);
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color_texture: Some(texture),
            unlit: true,
            ..default()
        });
        let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::from_length(2.3));
        world.spawn((
            ChildOf(root),
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_translation(view.translation + view.rotation * Vec3::NEG_Z * 6.)
                .with_rotation(view.rotation * Quat::from_euler(EulerRot::XYZ, 0.38, 0.6, 0.)),
        ));
        world.spawn((
            ChildOf(root),
            Png(png),
            Text::new(status),
            TextFont::from_font_size(16.),
            Node {
                position_type: PositionType::Absolute,
                left: percent(6),
                bottom: percent(5),
                ..default()
            },
            Pickable::IGNORE,
        ));
    });
    true
}

fn pattern() -> Image {
    let mut pixels = Vec::new();
    for y in 0..SIDE {
        for x in 0..SIDE {
            let radius = x.abs_diff(SIDE / 2) + y.abs_diff(SIDE / 2);
            let color = match (radius / 16) % 4 {
                0 => [250, 175, 48, 255],
                1 => [19, 41, 74, 255],
                2 => [33, 209, 190, 255],
                _ if (x + y) % 4 < 2 => [235, 249, 255, 255],
                _ => [32, 67, 112, 255],
            };
            pixels.extend(color);
        }
    }
    Image::new(
        Extent3d { width: SIDE, height: SIDE, ..default() },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    )
}

// Full image on the left; stack the smaller squares down the right edge.
fn levels() -> impl Iterator<Item = (u32, u32, u32)> {
    (0..=SIDE.ilog2()).map(|i| {
        let side = SIDE >> i;
        if i == 0 { (0, 0, side) } else { (SIDE, SIDE - 2 * side, side) }
    })
}

fn encode(source: Image) -> Result<Vec<u8>, String> {
    let mut mip = source.try_into_dynamic().map_err(|e| format!("{e:?}"))?;
    let width = SIDE + SIDE / 2;
    let mut pixels = vec![0; (width * SIDE * 4) as usize];
    for (x, y, side) in levels() {
        if side != SIDE {
            mip = mip.thumbnail_exact(side, side);
        }
        for (row, bytes) in mip.as_bytes().chunks_exact(side as usize * 4).enumerate() {
            let start = (((y + row as u32) * width + x) * 4) as usize;
            pixels[start..start + bytes.len()].copy_from_slice(bytes);
        }
    }
    let atlas = Image::new(
        Extent3d { width, height: SIDE, ..default() },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    let mut png = Vec::new();
    block_on(ImageSaver.save(
        &mut png,
        SavedAsset::from_asset(&atlas),
        &default(),
        "mips.png".into(),
    )).map_err(|e| format!("{e:?}"))?;
    Ok(png)
}

fn reload(png: &[u8]) -> Result<Image, String> {
    let atlas = Image::from_buffer(
        png,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        true,
        ImageSampler::linear(),
        default(),
    ).map_err(|e| format!("{e:?}"))?;
    if atlas.width() != SIDE + SIDE / 2 || atlas.height() != SIDE {
        return Err("unexpected mip atlas size".into());
    }
    let atlas = atlas.try_into_dynamic().map_err(|e| format!("{e:?}"))?;
    let mut image = Image::from_dynamic(atlas.crop_imm(0, 0, SIDE, SIDE), true, default());
    image.sampler = ImageSampler::linear();
    let data = image.data.as_mut().ok_or("missing decoded pixels")?;
    for (x, y, side) in levels().skip(1) {
        data.extend(atlas.crop_imm(x, y, side, side).into_bytes());
        image.texture_descriptor.mip_level_count += 1;
    }
    Ok(image)
}

fn export(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    mut previews: Query<(&Png, &mut Text)>,
) {
    if blocked.is_some_and(|b| b.0) || !keys.is_some_and(|k| k.just_pressed(KeyCode::F8)) {
        return;
    }
    for (png, mut text) in &mut previews {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("arcana-mips-{}.png", Uuid::new_v4()));
        text.0 = match std::fs::File::create_new(&path).and_then(|mut f| f.write_all(&png.0)) {
            Ok(()) => format!("Saved mip atlas: {}", path.display()),
            Err(e) => format!("Could not save PNG: {e}"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trip_preserves_every_mip_in_upload_order() {
        let source = pattern();
        let mut expected = source.clone().try_into_dynamic().unwrap();
        let png = encode(source).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() < expected.as_bytes().len());
        let image = reload(&png).unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, SIDE.ilog2() + 1);
        let mut bytes = image.data.as_deref().unwrap();
        for i in 0..=SIDE.ilog2() {
            let (level, rest) = bytes.split_at(expected.as_bytes().len());
            assert_eq!(level, expected.as_bytes(), "mip {i}");
            bytes = rest;
            if i < SIDE.ilog2() {
                let next = SIDE >> (i + 1);
                expected = expected.thumbnail_exact(next, next);
            }
        }
        assert!(bytes.is_empty());
        assert!(reload(&png[..8]).is_err());
    }
}
