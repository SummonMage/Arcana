use arcana::runtime::player_visual::spawn_player_visual;
use arcana::runtime::scene::{
    BoxMesh, PlacedContentModel, PlayerAppearance, PlayerAppearanceChoices,
};
pub(super) use arcana::runtime::walking::WalkingRace;
use arcana::runtime::walking::{
    FollowCameraZoom, RaceStatus, Walker, WalkingCameraMouse, CAMERA_WALK_SPEED, MAX_MOVEMENT_DELTA,
};
use arcana::runtime::{ControlledCube, PlatformCollider, DEFAULT_PASSAGE_RADIUS};
use arcana_runtime::terrain::TerrainGround;
use bevy::prelude::*;

const EYE_HEIGHT: f32 = 1.65;
const LOOK_SENSITIVITY: f32 = 0.0025;

/// The host opts into a writable slot outside the immutable project/bundle.
#[derive(Resource)]
pub(super) struct SaveSlot {
    pub(super) path: std::path::PathBuf,
    pub(super) scene: String,
}

impl SaveSlot {
    fn save(&self, player: &Walker, race: Option<&WalkingRace>) -> Result<(), String> {
        use std::io::Write;
        let bytes = player.save_walk(&self.scene, race)?;
        let mut tmp = self.path.as_os_str().to_owned();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let mut file = std::fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
        let written = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        written.and_then(|_| std::fs::rename(&tmp, &self.path)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }

    fn load(&self, player: &mut Walker, race: Option<&mut WalkingRace>) -> Result<(), String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(&self.path)
            .and_then(|file| file.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err("Walking save exceeds 4 MiB".into());
        }
        player.load_walk(&self.scene, race, &bytes)
    }
}

#[derive(Component, Default)]
pub(super) struct FollowCube {
    zoom: FollowCameraZoom,
    yaw: f32,
    elevation_delta: f32,
}

fn race_hud(race: &WalkingRace) -> String {
    let status = match race.status() {
        RaceStatus::NoRace => unreachable!("a walking race always has a route"),
        RaceStatus::Ready => "Move to start",
        RaceStatus::Running => "Race in progress",
        RaceStatus::Finished => "Finished!",
        RaceStatus::TimedOut => "Time expired",
    };
    let count = race.checkpoints().len();
    let next = race
        .checkpoints()
        .get(race.next())
        .map_or(String::new(), |(id, _)| {
            format!("\nNext ({}/{}): {}", race.next() + 1, count, id.0)
        });
    let limit = race.limit().map_or(String::new(), |limit| {
        format!(" / {:.3}s", limit.as_secs_f64())
    });
    format!(
        "{status}   {:.3}s{limit}\nCheckpoints: {}/{count}{next}\nR: restart",
        race.elapsed().as_secs_f64(),
        race.next(),
    )
}

#[derive(Component)]
pub(super) struct RaceHud;

pub(super) fn setup(
    mut commands: Commands,
    platforms: Query<(Entity, &PlatformCollider)>,
    cubes: Query<(
        Entity,
        &ControlledCube,
        Option<&PlayerAppearance>,
        Option<&PlayerAppearanceChoices>,
        Has<PlacedContentModel>,
    )>,
    boxes: Query<
        Entity,
        (
            With<BoxMesh>,
            With<Transform>,
            Without<PlatformCollider>,
            Without<ControlledCube>,
        ),
    >,
    race: Option<Res<WalkingRace>>,
    terrain: Option<Res<TerrainGround>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if let Some((entity, ControlledCube(player), appearance, choices, has_content_model)) =
        cubes.iter().next()
    {
        let spawn = Vec3::from_array(player.spawn);
        let center = Vec3::from_array(player.center());
        commands
            .entity(entity)
            .insert((Visibility::Inherited, Walker::new(spawn, player.speed)));
        // The authored GLB takes precedence over both saved appearance settings.
        match (has_content_model, choices) {
            (true, _) => {}
            (false, Some(choices)) => crate::walking_customization::setup(
                &mut commands,
                entity,
                *player,
                &choices.0,
                &mut meshes,
                &mut materials,
            ),
            (false, None) => {
                commands.entity(entity).with_children(|children| {
                    spawn_player_visual(
                        children,
                        &mut meshes,
                        &mut materials,
                        *player,
                        appearance.map(|appearance| &appearance.0),
                    );
                });
            }
        }
        let offset = camera_offset(player.size);
        commands.spawn((
            Camera3d::default(),
            Transform::from_translation(center + offset).looking_at(center, Vec3::Y),
            FollowCube::default(),
        ));
    } else if let Some(spawn) = platforms
        .iter()
        .next()
        .map(|(_, first)| Vec3::from_array(first.0.top))
        .or_else(|| terrain.as_deref().map(TerrainGround::walking_spawn))
    {
        commands.spawn((
            Camera3d::default(),
            Transform::from_translation(spawn + Vec3::Y * EYE_HEIGHT)
                .with_rotation(Quat::from_rotation_x(-0.35)),
            Walker::new(spawn, CAMERA_WALK_SPEED),
        ));
    }
    if let Some(terrain) = terrain {
        let material = materials.add(terrain.render_material());
        for mesh in terrain.render_chunks() {
            commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material.clone())));
        }
        let water = materials.add(arcana_runtime::terrain::water_material());
        for surface in terrain.water_surfaces() {
            commands.spawn((
                Mesh3d(
                    meshes.add(
                        Plane3d::default()
                            .mesh()
                            .size(surface.size.x, surface.size.y),
                    ),
                ),
                MeshMaterial3d(water.clone()),
                Transform::from_translation(surface.center),
            ));
        }
        for placement in terrain.scatter_instances() {
            commands.spawn((
                arcana_runtime::scene::PlacedContentModel(placement.asset.0.clone()),
                Transform::from_translation(placement.position)
                    .with_rotation(Quat::from_rotation_y(placement.yaw_radians)),
            ));
        }
    }
    let material = materials.add(Color::srgb(0.30, 0.49, 0.60));
    for (entity, platform) in &platforms {
        commands.entity(entity).insert((
            Mesh3d(meshes.add(Cuboid::from_size(Vec3::from_array(platform.0.dimensions())))),
            MeshMaterial3d(material.clone()),
        ));
    }
    if !boxes.is_empty() {
        let mesh = meshes.add(Cuboid::from_size(Vec3::ONE));
        let material = materials.add(Color::srgb(0.64, 0.68, 0.78));
        for entity in &boxes {
            commands
                .entity(entity)
                .insert((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
        }
    }
    if let Some(race) = race {
        commands.spawn((
            RaceHud,
            Text::new(race_hud(&race)),
            TextFont::from_font_size(19.0),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(12.0),
                left: Val::Px(12.0),
                padding: UiRect::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.90)),
        ));
    }
}

fn camera_offset(size: f32) -> Vec3 {
    Vec3::new(0.0, 4.0, 7.0) * size.max(1.0)
}

pub(super) fn draw_grid(platforms: Query<&PlatformCollider>, mut gizmos: Gizmos) {
    for platform in &platforms {
        let [x, y, z] = platform.0.top;
        let [width, depth] = platform.0.size;
        let color = Color::srgb(0.20, 0.30, 0.38);
        let y = y + 0.01;
        for step in 0..=width.min(100.0) as u32 {
            let line_x = x - width / 2.0 + step as f32;
            gizmos.line(
                Vec3::new(line_x, y, z - depth / 2.0),
                Vec3::new(line_x, y, z + depth / 2.0),
                color,
            );
        }
        for step in 0..=depth.min(100.0) as u32 {
            let line_z = z - depth / 2.0 + step as f32;
            gizmos.line(
                Vec3::new(x - width / 2.0, y, line_z),
                Vec3::new(x + width / 2.0, y, line_z),
                color,
            );
        }
    }
}

pub(super) fn update_race_hud(
    race: Option<Res<WalkingRace>>,
    mut hud: Query<&mut Text, With<RaceHud>>,
) {
    let Some(race) = race else { return };
    if let Ok(mut text) = hud.single_mut() {
        let value = race_hud(&race);
        if **text != value {
            **text = value;
        }
    }
}

pub(super) fn draw_route(race: Option<Res<WalkingRace>>, mut gizmos: Gizmos) {
    let Some(race) = race else { return };
    for (index, (_, position)) in race.checkpoints().iter().enumerate() {
        let color = if index < race.next() {
            Color::srgb(0.32, 0.88, 0.60)
        } else if index == race.next() {
            Color::srgb(1.0, 0.84, 0.20)
        } else {
            Color::srgb(0.55, 0.70, 0.88)
        };
        let base = *position + Vec3::Y * 0.025;
        gizmos.circle(
            Isometry3d::new(base, Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)),
            DEFAULT_PASSAGE_RADIUS,
            color,
        );
        let top = base + Vec3::Y * 2.0;
        gizmos.line(base, top, color);
        gizmos.line(top, top + Vec3::X * 0.6, color);
    }
}

pub(super) fn walk(
    mut walker: Query<(&mut Transform, &mut Walker, Option<&ControlledCube>)>,
    mut camera: Query<(&mut Transform, &mut FollowCube), Without<Walker>>,
    platforms: Query<&PlatformCollider>,
    terrain: Option<Res<TerrainGround>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut race: Option<ResMut<WalkingRace>>,
    mut mouse: WalkingCameraMouse,
    slot: Option<Res<SaveSlot>>,
) {
    let Ok((mut transform, mut state, cube)) = walker.single_mut() else {
        mouse.sample(false, MouseButton::Right, true, true, |_| false);
        return;
    };
    let pointer = mouse.sample(true, MouseButton::Right, true, cube.is_some(), |_| true);
    let dt = time.delta_secs().min(MAX_MOVEMENT_DELTA);
    let axis = |positive, negative| {
        i32::from(keys.pressed(positive)) as f32 - i32::from(keys.pressed(negative)) as f32
    };
    if let Some(slot) = slot.as_deref().filter(|_| keys.just_pressed(KeyCode::F9)) {
        if let Err(e) = slot.load(&mut state, race.as_deref_mut()) {
            error!("Load walking save: {e}");
        }
    } else if keys.just_pressed(KeyCode::KeyR) {
        state.restart(race.as_deref_mut());
        if race.is_some() && cube.is_none() {
            transform.rotation = Quat::from_rotation_x(-0.35);
        }
    } else {
        if cube.is_none() {
            let yaw = axis(KeyCode::ArrowLeft, KeyCode::ArrowRight) * dt * 1.5
                - pointer.look.x * LOOK_SENSITIVITY;
            transform.rotate_y(yaw);
            if pointer.look.y != 0.0 {
                let pitch = transform.forward().y.clamp(-1.0, 1.0).asin();
                let new_pitch = (pitch - pointer.look.y * LOOK_SENSITIVITY).clamp(-1.5, 1.5);
                transform.rotate_local_x(new_pitch - pitch);
            }
        }
        let forward = Vec3::from(transform.forward())
            .with_y(0.0)
            .normalize_or_zero();
        let right = forward.cross(Vec3::Y);
        let direction = forward * axis(KeyCode::KeyW, KeyCode::KeyS)
            + right * axis(KeyCode::KeyD, KeyCode::KeyA);
        state.advance_with_terrain(
            direction,
            time.delta(),
            platforms.iter(),
            terrain.as_deref(),
            race.as_deref_mut(),
        );
    }
    if let Some(slot) = slot.as_deref().filter(|_| keys.just_pressed(KeyCode::F5)) {
        if let Err(e) = slot.save(&state, race.as_deref()) {
            error!("Write walking save: {e}");
        }
    }
    if let Some(ControlledCube(player)) = cube {
        transform.translation = state.feet() + Vec3::Y * (player.size / 2.0);
        if let Ok((mut camera, mut follow)) = camera.single_mut() {
            follow.zoom.scroll(pointer.zoom_lines);
            follow.yaw =
                (follow.yaw - pointer.look.x * LOOK_SENSITIVITY).rem_euclid(std::f32::consts::TAU);
            let baseline = 4.0_f32.atan2(7.0);
            follow.elevation_delta = (follow.elevation_delta + pointer.look.y * LOOK_SENSITIVITY)
                .clamp(0.05 - baseline, 1.25 - baseline);
            let orbit =
                Quat::from_rotation_y(follow.yaw) * Quat::from_rotation_x(-follow.elevation_delta);
            let offset = orbit * camera_offset(player.size) * follow.zoom.distance_scale();
            *camera = Transform::from_translation(transform.translation + offset)
                .looking_at(transform.translation, Vec3::Y);
        }
    } else {
        transform.translation = state.feet() + Vec3::Y * EYE_HEIGHT;
    }
}

/// Headless Player runs the same gravity/grounding simulation without input or visuals.
pub(super) fn setup_headless(
    mut commands: Commands,
    terrain: Res<TerrainGround>,
    cubes: Query<(Entity, &ControlledCube)>,
    platforms: Query<&PlatformCollider>,
) {
    if let Some((entity, ControlledCube(player))) = cubes.iter().next() {
        commands
            .entity(entity)
            .insert(Walker::new(Vec3::from_array(player.spawn), player.speed));
    } else {
        let spawn = platforms
            .iter()
            .next()
            .map(|platform| Vec3::from_array(platform.0.top))
            .unwrap_or_else(|| terrain.walking_spawn());
        commands.spawn((
            Walker::new(spawn, CAMERA_WALK_SPEED),
            Transform::from_translation(spawn),
        ));
    }
}

pub(super) fn walk_headless(
    time: Res<Time>,
    terrain: Res<TerrainGround>,
    platforms: Query<&PlatformCollider>,
    mut walkers: Query<(&mut Walker, &mut Transform, Option<&ControlledCube>)>,
) {
    for (mut walker, mut transform, cube) in &mut walkers {
        walker.advance_with_terrain(
            Vec3::ZERO,
            time.delta(),
            platforms.iter(),
            Some(&terrain),
            None,
        );
        let center_offset = cube.map_or(0.0, |cube| cube.0.size / 2.0);
        transform.translation = walker.feet() + Vec3::Y * center_offset;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::{EntityId, Race};
    use bevy::input::mouse::{AccumulatedMouseMotion, MouseWheel};
    use bevy::window::WindowEvent;
    use std::time::Duration;

    #[test]
    fn walking_race_inputs_time_and_complete_the_saved_route_in_order() {
        let scene = serde_json::from_value(serde_json::json!({
            "name": "playtest",
            "entities": [
                {"id":"floor","components":[{"kind":"WalkablePlatform","data":{
                    "top":[0,-0.41,0],"size":[40,40]
                }}]},
                {"id":"player-cube","components":[{"kind":"PlayerController","data":{
                    "spawn":[0,-0.41,0],"size":3,"speed":7
                }}]},
                {"id":"east","components":[
                    {"kind":"Transform","data":{"translation":[4.4,-0.41,0]}},
                    {"kind":"BoxMesh","data":{}}
                ]},
                {"id":"west","components":[
                    {"kind":"Transform","data":{"translation":[-4.4,-0.41,0]}},
                    {"kind":"BoxMesh","data":{}}
                ]},
                {"id":"north","components":[
                    {"kind":"Transform","data":{"translation":[0,-0.41,-4.4]}},
                    {"kind":"BoxMesh","data":{}}
                ]}
            ]
        }))
        .unwrap();
        let rules = Race {
            checkpoints: ["west", "east", "north"]
                .map(|id| EntityId(id.into()))
                .to_vec(),
            time_limit_ms: Some(3_450),
            ..default()
        };
        let mut app = App::new();
        app.add_message::<WindowEvent>()
            .add_message::<MouseWheel>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Time>()
            .insert_resource(WalkingRace::from_scene(&rules, &scene).unwrap())
            .add_systems(Startup, setup)
            .add_systems(Update, (walk, update_race_hud).chain());
        arcana::runtime::spawn_scene(app.world_mut(), &scene);

        fn ticks(app: &mut App, key: Option<KeyCode>, count: usize) {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            if let Some(key) = key {
                keys.press(key);
            }
            for _ in 0..count {
                app.world_mut()
                    .resource_mut::<Time>()
                    .advance_by(Duration::from_millis(50));
                app.update();
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .clear();
            }
        }

        fn hud(app: &mut App) -> String {
            app.world_mut()
                .query_filtered::<&Text, With<RaceHud>>()
                .single(app.world())
                .unwrap()
                .0
                .clone()
        }

        ticks(&mut app, None, 12);
        assert!(hud(&mut app).contains("Move to start   0.000s / 3.450s"));
        assert_eq!(
            app.world_mut()
                .query_filtered::<&Mesh3d, With<BoxMesh>>()
                .iter(app.world())
                .count(),
            3,
        );
        ticks(&mut app, Some(KeyCode::KeyD), 1);
        assert!(hud(&mut app).contains("Race in progress   0.000s"));
        ticks(&mut app, Some(KeyCode::KeyD), 9);
        assert!(hud(&mut app).contains("Checkpoints: 0/3\nNext (1/3): west"));
        ticks(&mut app, Some(KeyCode::KeyA), 20);
        assert!(hud(&mut app).contains("Checkpoints: 1/3\nNext (2/3): east"));
        let path = std::env::temp_dir().join(format!("arcana-race-{}.json", std::process::id()));
        assert!(!path.exists());
        app.insert_resource(SaveSlot {
            scene: "test:race".into(),
            path: path.clone(),
        });
        ticks(&mut app, Some(KeyCode::F5), 1);
        let saved = hud(&mut app);
        assert!(path.is_file());
        ticks(&mut app, Some(KeyCode::KeyR), 1);
        assert!(hud(&mut app).contains("Checkpoints: 0/3"));
        ticks(&mut app, Some(KeyCode::F9), 1);
        std::fs::remove_file(path).unwrap();
        assert_eq!(hud(&mut app), saved);
        // Return to the exact race tick before the save key consumed a frame.
        ticks(&mut app, Some(KeyCode::KeyR), 1);
        ticks(&mut app, Some(KeyCode::KeyD), 10);
        ticks(&mut app, Some(KeyCode::KeyA), 20);
        ticks(&mut app, Some(KeyCode::KeyD), 20);
        assert!(hud(&mut app).contains("Checkpoints: 2/3\nNext (3/3): north"));
        ticks(&mut app, Some(KeyCode::KeyA), 10);
        ticks(&mut app, Some(KeyCode::KeyW), 10);
        assert!(hud(&mut app).contains("Finished!   3.450s / 3.450s\nCheckpoints: 3/3"));
        ticks(&mut app, None, 5);
        assert!(hud(&mut app).contains("Finished!   3.450s"));

        ticks(&mut app, Some(KeyCode::KeyR), 1);
        let walker = app
            .world_mut()
            .query::<&Walker>()
            .single(app.world())
            .unwrap();
        assert_eq!(walker.feet(), walker.spawn());
        assert!(hud(&mut app).contains("Move to start   0.000s / 3.450s\nCheckpoints: 0/3"));
        ticks(&mut app, Some(KeyCode::KeyD), 1);
        ticks(&mut app, None, 69);
        assert!(hud(&mut app).contains("Time expired   3.450s / 3.450s\nCheckpoints: 0/3"));
        ticks(&mut app, Some(KeyCode::KeyA), 13);
        assert!(hud(&mut app).contains("Time expired   3.450s / 3.450s\nCheckpoints: 0/3"));
    }

    #[test]
    fn saved_controller_drives_cube_on_floor_and_resets() {
        use std::time::Duration;

        let scene = serde_json::from_value(serde_json::json!({
            "name": "test",
            "entities": [
                {"id":"floor","components":[{"kind":"WalkablePlatform","data":{
                    "top":[0,-0.41,0],"size":[40,40]
                }}]},
                {"id":"player-cube","components":[{"kind":"PlayerController","data":{
                    "spawn":[0,-0.41,0],"size":2,"speed":7
                }},{"kind":"PlayerVisual","data":{"mode":"preset","preset":"cube"}}]}
            ]
        }))
        .unwrap();
        let mut app = App::new();
        app.add_message::<WindowEvent>()
            .add_message::<MouseWheel>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(Time::<()>::default())
            .add_systems(Startup, setup)
            .add_systems(Update, walk);
        arcana::runtime::spawn_scene(app.world_mut(), &scene);
        app.update();

        let mut cube = app
            .world_mut()
            .query_filtered::<(&Transform, &Walker, &Children), With<ControlledCube>>();
        let (initial, walker, visual) = cube.single(app.world()).unwrap();
        assert_eq!(visual.len(), 1);
        let initial = initial.translation;
        assert_eq!(walker.feet().y, -0.41);
        assert!((initial.y - 0.59).abs() < 0.001);
        let mut camera = app
            .world_mut()
            .query_filtered::<&Transform, With<FollowCube>>();
        let initial_camera = camera.single(app.world()).unwrap().translation;

        for (key, direction) in [
            (KeyCode::KeyW, Vec3::NEG_Z),
            (KeyCode::KeyA, Vec3::NEG_X),
            (KeyCode::KeyS, Vec3::Z),
            (KeyCode::KeyD, Vec3::X),
        ] {
            let start = cube.single(app.world()).unwrap().0.translation;
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(20));
            app.update();
            let actual = cube.single(app.world()).unwrap().0.translation;
            assert!(actual.distance(start + direction * 0.14) < 0.001);
            assert!(
                (camera.single(app.world()).unwrap().translation - initial_camera)
                    .distance(actual - initial)
                    < 0.001
            );
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyD);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyD);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyR);
        app.update();
        assert_eq!(cube.single(app.world()).unwrap().0.translation, initial);
    }

    #[test]
    fn player_can_walk_across_the_floor_and_falls_off_the_edge() {
        let scene: arcana_project::Scene = serde_json::from_str(include_str!(
            "../../../examples/scene-plugin/project/scenes/main.scene.json"
        ))
        .unwrap();
        assert!(arcana_project::validate_scene(&scene).is_valid());
        let controller = scene
            .entities
            .iter()
            .find_map(arcana_project::PlayerController::from_entity)
            .unwrap();
        let mut world = World::new();
        arcana::runtime::spawn_scene(&mut world, &scene);
        let platforms: Vec<_> = world
            .query::<&PlatformCollider>()
            .iter(&world)
            .copied()
            .collect();
        let spawn = Vec3::from_array(controller.spawn);
        let mut walker = Walker::new(spawn, controller.speed);
        for _ in 0..240 {
            walker.step(Vec3::X, 0.02, platforms.iter());
        }
        assert!(walker.feet().x > 19.0);
        assert_eq!(walker.feet().y, spawn.y);
        for _ in 0..30 {
            walker.step(Vec3::X, 0.02, platforms.iter());
        }
        assert!(walker.feet().x > 20.0);
        assert!(walker.feet().y < spawn.y);
    }
}
