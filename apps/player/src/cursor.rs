//! A project can control its own player's cursor, never Studio's editor cursor.
use arcana_project::{
    bevy_sprite::{parse, CursorGrid, KIND},
    LoadedProject,
};
use bevy::{
    picking::cursor::{DefaultCursor, EntityCursor},
    prelude::*,
    window::{CursorIcon, CustomCursor, CustomCursorImage, PrimaryWindow},
};

#[derive(Component)]
pub(super) struct Pending(Handle<Image>, CursorGrid);

#[derive(Component)]
pub(super) struct Playback {
    image: CustomCursorImage,
    timer: Timer,
    cached: Option<TextureAtlas>,
    count: usize,
    quadrant: u32,
    half: u32,
}

pub(super) fn prepare(
    mut commands: Commands,
    project: Res<LoadedProject>,
    windows: Query<Entity, With<PrimaryWindow>>,
    assets: Res<AssetServer>,
) {
    let Some((path, grid)) = project.scene.entities.iter()
        .flat_map(|entity| &entity.components)
        .filter(|component| component.kind == KIND)
        .filter_map(|component| parse(&component.data))
        .find_map(|spec| Some((spec.texture?, spec.cursor_grid?)))
    else {
        return;
    };
    let Ok(window) = windows.single() else { return };
    let files = bevy::asset::io::file::FileAssetReader::new("assets");
    let Ok(root) = files.root_path().canonicalize() else { return };
    let Ok(file) = root.join(&path).canonicalize() else { return };
    if file.starts_with(root) && file.is_file() {
        commands.entity(window).insert(Pending(assets.load(path), grid));
    }
}

pub(super) fn install(
    mut commands: Commands,
    mut default_cursor: Option<ResMut<DefaultCursor>>,
    pending: Query<(Entity, &Pending)>,
    images: Res<Assets<Image>>,
    mut layouts: ResMut<Assets<TextureAtlasLayout>>,
) {
    for (entity, Pending(handle, grid)) in &pending {
        let Some(image) = images.get(handle) else { continue };
        commands.entity(entity).remove::<Pending>();
        let tile = u32::from(grid.tile);
        let gap = u32::from(grid.gap);
        let columns = u32::from(grid.columns);
        let rows = u32::from(grid.rows);
        let extent = UVec2::new(columns, rows) * (tile + gap) - UVec2::splat(gap);
        if !image.size().cmpge(extent).all() {
            warn!("cursor atlas exceeds its image; retaining system cursor");
            continue;
        }
        let layout = layouts.add(TextureAtlasLayout::from_grid(
            UVec2::splat(tile), columns, rows, Some(UVec2::splat(gap)), None,
        ));
        let icon = CustomCursorImage {
            handle: handle.clone(),
            texture_atlas: Some(TextureAtlas { layout, index: 0 }),
            hotspot: (grid.tile / 2, grid.tile / 2),
            ..default()
        };
        // Picking reapplies its default on every PreUpdate. Publish our
        // atlas there, without displacing the cursor of a hovered widget.
        let cursor = EntityCursor::Custom(CustomCursor::Image(icon.clone()));
        if let Some(default) = default_cursor.as_mut() {
            default.0 = cursor.clone();
        }
        commands.entity(entity).insert((
            cursor.to_cursor_icon(),
            Playback {
                image: icon,
                timer: Timer::from_seconds(1. / f32::from(grid.fps), TimerMode::Once),
                cached: None,
                count: (columns * rows) as usize,
                quadrant: 0,
                half: tile / 2,
            },
        ));
    }
}

pub(super) fn animate(
    time: Res<Time>,
    input: Res<ButtonInput<KeyCode>>,
    mut default_cursor: Option<ResMut<DefaultCursor>>,
    mut windows: Query<(&mut Playback, &mut CursorIcon)>,
) {
    for (mut player, mut cursor) in &mut windows {
        let tick = player.timer.tick(time.delta()).just_finished();
        if tick {
            player.timer.reset();
        }
        if !tick && !input.any_just_pressed([KeyCode::KeyT, KeyCode::KeyX, KeyCode::KeyY, KeyCode::KeyC]) {
            continue;
        }
        let player = &mut *player;
        let image = &mut player.image;
        if tick {
            if let Some(atlas) = &mut image.texture_atlas {
                atlas.index = (atlas.index + 1) % player.count;
            }
        }
        if input.just_pressed(KeyCode::KeyT) {
            std::mem::swap(&mut player.cached, &mut image.texture_atlas);
        }
        image.flip_x ^= input.just_pressed(KeyCode::KeyX);
        image.flip_y ^= input.just_pressed(KeyCode::KeyY);
        if input.just_pressed(KeyCode::KeyC) {
            player.quadrant = (player.quadrant + 1) % 5;
            // Winit rejects a hotspot equal to the cropped image's width or height.
            let center = if player.quadrant == 0 { player.half } else { player.half / 2 };
            image.hotspot = (center as u16, center as u16);
            image.rect = player.quadrant.checked_sub(1).map(|q| {
                let min = UVec2::new(q % 2, q / 2) * player.half;
                URect { min, max: min + UVec2::splat(player.half) }
            });
        }
        let frame = EntityCursor::Custom(CustomCursor::Image(image.clone()));
        if let Some(default) = default_cursor.as_mut() {
            let showing_default = default.0.eq_cursor_icon(&cursor);
            default.0 = frame.clone();
            if !showing_default {
                continue;
            }
        }
        *cursor = frame.to_cursor_icon();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_cursor_uses_padded_cells_wraps_and_restores_the_current_frame() {
        let mut app = App::new();
        app.add_plugins(bevy::picking::cursor::CursorIconPlugin)
            .init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<TextureAtlasLayout>>()
            .add_systems(Update, (install, animate).chain());
        let mut image = Image::default();
        image.texture_descriptor.size.width = 1375;
        image.texture_descriptor.size.height = 685;
        let handle = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        let grid = CursorGrid { columns: 20, rows: 10, tile: 64, gap: 5, fps: 4 };
        let invalid = app.world_mut().spawn(Pending(handle.clone(), CursorGrid { rows: 11, ..grid })).id();
        let window = app.world_mut().spawn((Window::default(), Pending(handle, grid))).id();
        let frame = |app: &mut App, keys: &[KeyCode], millis| {
            let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            input.reset_all();
            for &key in keys { input.press(key); }
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(millis));
            app.update();
            let CursorIcon::Custom(CustomCursor::Image(icon)) = app.world().get::<CursorIcon>(window).unwrap() else { panic!() };
            icon.clone()
        };
        let initial = frame(&mut app, &[], 0);
        assert_eq!(frame(&mut app, &[], 0), initial);
        assert!(app.world().get::<CursorIcon>(invalid).is_none());
        assert_eq!(initial.hotspot, (32, 32));
        let atlas = initial.texture_atlas.unwrap();
        let layouts = app.world().resource::<Assets<TextureAtlasLayout>>();
        assert_eq!(layouts.get(&atlas.layout).unwrap().textures[21].min, UVec2::splat(69));
        for expected in 1..=200 {
            assert_eq!(frame(&mut app, &[], 250).texture_atlas.unwrap().index, expected % 200);
            assert_eq!(frame(&mut app, &[], 0).texture_atlas.unwrap().index, expected % 200);
        }
        let hidden = frame(&mut app, &[KeyCode::KeyT, KeyCode::KeyX], 250);
        assert!(hidden.texture_atlas.is_none() && hidden.flip_x && !hidden.flip_y);
        let restored = frame(&mut app, &[KeyCode::KeyT, KeyCode::KeyY], 250);
        assert_eq!(restored.texture_atlas.unwrap().index, 1);
        assert!(restored.flip_x && restored.flip_y);
        for min in [UVec2::ZERO, UVec2::new(32, 0), UVec2::new(0, 32), UVec2::splat(32)] {
            let icon = frame(&mut app, &[KeyCode::KeyC], 0);
            assert_eq!(icon.hotspot, (16, 16));
            let rect = icon.rect.unwrap();
            assert_eq!(rect.min, min);
            assert_eq!(rect.size(), UVec2::splat(32));
        }
        let full = frame(&mut app, &[KeyCode::KeyC], 0);
        assert!(full.rect.is_none());
        assert_eq!(full.hotspot, (32, 32));
    }
}
