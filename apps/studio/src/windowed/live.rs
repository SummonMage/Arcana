//! Walk the current scene in Studio's existing viewport camera.

use std::path::{Path, PathBuf};

use arcana_project::terrain::TerrainRef;
use arcana_project::{EntityId, PlayerController, Scene, WalkablePlatform};
use arcana_runtime::terrain::TerrainGround;
use arcana_runtime::walking::{
    FollowCameraZoom, Walker, WalkingCameraMotion, WalkingRace, CAMERA_WALK_SPEED,
};
use arcana_runtime::PlatformCollider;
use arcana_studio::input::camera::SceneCameraEntity;
use arcana_studio::session::{StudioError, StudioSession};
use bevy::prelude::*;

use super::{preferences::InteractionPreferences, settings, DockLayout, Editor};

const CAMERA_DISTANCE: f32 = 5.5;
const START_PITCH: f32 = -0.28;
const LOOK_SENSITIVITY: f32 = 0.0025;

#[derive(Default, Resource)]
pub(super) struct LiveWalk {
    edit_camera: bool,
    revision: Option<u64>,
    scene: Option<WalkScene>,
    terrain: Option<SavedTerrain>,
    pointer: WalkingCameraMotion,
    restart: bool,
}

impl LiveWalk {
    pub(super) fn is_walking(&self) -> bool {
        !self.edit_camera && self.scene.is_some()
    }

    pub(super) fn enter_edit_camera(&mut self) {
        self.edit_camera = true;
    }

    pub(super) fn player_pose(&self) -> Option<Transform> {
        let walk = self.scene.as_ref()?;
        Some(
            Transform::from_translation(walk.walker.feet() + Vec3::Y * (walk.size * 0.5))
                .with_scale(Vec3::splat(walk.size)),
        )
    }

    pub(super) fn needs_sync(&self, session: &StudioSession) -> bool {
        self.revision != Some(session.revision())
    }

    pub(super) fn toggle_camera(&mut self) {
        self.edit_camera = !self.edit_camera;
    }

    pub(super) fn has_scene(&self) -> bool {
        self.scene.is_some()
    }

    pub(super) fn request_restart(&mut self) {
        self.restart = true;
        self.edit_camera = false;
    }

    pub(super) fn set_pointer(&mut self, pointer: WalkingCameraMotion) {
        self.pointer = pointer;
    }

    pub(super) fn sync(&mut self, session: &StudioSession) {
        let revision = session.revision();
        if self.revision == Some(revision) {
            return;
        }
        self.revision = Some(revision);
        let Some(scene) = session.scene() else {
            self.scene = None;
            self.terrain = None;
            return;
        };
        let terrain_changed = match self.sync_terrain(session.project_root(), scene) {
            Ok(changed) => changed,
            Err(error) => {
                warn!("cannot walk on the saved terrain: {error}");
                self.scene = None;
                self.terrain = None;
                return;
            }
        };

        let mut platforms: Vec<_> = scene
            .entities
            .iter()
            .filter_map(WalkablePlatform::from_entity)
            .map(PlatformCollider)
            .collect();
        let player = scene
            .entities
            .iter()
            .find_map(PlayerController::from_entity);
        let (spawn, speed) = player.map_or_else(
            || {
                let spawn = platforms.first().map_or_else(
                    || {
                        self.ground()
                            .map_or(Vec3::ZERO, TerrainGround::walking_spawn)
                    },
                    |platform| Vec3::from_array(platform.0.top),
                );
                (spawn, CAMERA_WALK_SPEED)
            },
            |player| (Vec3::from_array(player.spawn), player.speed),
        );
        // Ordinary editor scenes have a ground grid but may not author a walkable surface.
        if platforms.is_empty() && self.terrain.is_none() {
            platforms.push(PlatformCollider(WalkablePlatform {
                top: spawn.to_array(),
                size: [1000.0; 2],
            }));
        }
        let race = session
            .race()
            .and_then(|race| WalkingRace::from_scene(race, scene));
        let size = player.map_or(1.0, |player| player.size);

        if let Some(walk) = &mut self.scene {
            walk.platforms = platforms;
            walk.walker.configure(spawn, speed);
            walk.size = size;
            // Don't reset the walker or a running race for unrelated scene edits.
            if walk.race.as_ref().map(race_route) != race.as_ref().map(race_route) {
                walk.race = race;
            }
            if terrain_changed {
                walk.walker.restart(walk.race.as_mut());
            }
        } else {
            self.scene = Some(WalkScene {
                walker: Walker::new(spawn, speed),
                platforms,
                race,
                size,
                yaw: 0.0,
                pitch: START_PITCH,
                zoom: FollowCameraZoom::default(),
            });
        }
    }

    fn ground(&self) -> Option<&TerrainGround> {
        self.terrain.as_ref().map(|saved| &saved.ground)
    }

    fn sync_terrain(&mut self, root: Option<&Path>, scene: &Scene) -> Result<bool, StudioError> {
        let Some(reference) = scene.terrain()? else {
            return Ok(self.terrain.take().is_some());
        };
        let root = root.ok_or(StudioError::NoProject)?;
        if self
            .terrain
            .as_ref()
            .is_some_and(|saved| saved.root == root && saved.reference == reference)
        {
            return Ok(false);
        }
        self.terrain = Some(SavedTerrain {
            root: root.to_path_buf(),
            ground: TerrainGround::load(root, &reference)?,
            reference,
        });
        Ok(true)
    }
}

fn race_route(race: &WalkingRace) -> (&[(EntityId, Vec3)], Option<std::time::Duration>) {
    (race.checkpoints(), race.limit())
}

struct SavedTerrain {
    root: PathBuf,
    reference: TerrainRef,
    ground: TerrainGround,
}

struct WalkScene {
    walker: Walker,
    platforms: Vec<PlatformCollider>,
    race: Option<WalkingRace>,
    size: f32,
    yaw: f32,
    pitch: f32,
    zoom: FollowCameraZoom,
}

impl WalkScene {
    fn restart(&mut self) {
        self.walker.restart(self.race.as_mut());
        self.yaw = 0.0;
        self.pitch = START_PITCH;
    }

    fn camera_transform(&self) -> Transform {
        let rotation = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch);
        // Aim at the feet so the cube appears above the bottom-aligned chat.
        let distance = CAMERA_DISTANCE.max(self.size * 3.5) * self.zoom.distance_scale();
        Transform::from_translation(self.walker.feet() + rotation * Vec3::Z * distance)
            .with_rotation(rotation)
    }
}

pub(super) fn drive(
    session: Res<StudioSession>,
    mut live: ResMut<LiveWalk>,
    editor: Res<Editor>,
    settings: Res<settings::SettingsView>,
    preferences: Res<InteractionPreferences>,
    layout: Res<DockLayout>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    time: Res<Time>,
    mut camera: Query<&mut Transform, With<SceneCameraEntity>>,
) {
    if live.needs_sync(&session) {
        live.sync(&session);
    }
    let accepts_input = windows.single().is_ok_and(|window| window.focused)
        && !editor.chat().chat_focus
        && !settings.is_open()
        && layout.drag.is_none();
    let live = live.bypass_change_detection();
    let pointer = std::mem::take(&mut live.pointer);
    let restart = std::mem::take(&mut live.restart);
    if !live.is_walking() {
        return;
    }
    let Some(walk) = &mut live.scene else {
        return;
    };

    walk.zoom.scroll(pointer.zoom_lines);
    let direction = if accepts_input {
        walk.yaw = (walk.yaw - pointer.look.x * LOOK_SENSITIVITY).rem_euclid(std::f32::consts::TAU);
        walk.pitch = (walk.pitch - pointer.look.y * LOOK_SENSITIVITY).clamp(-1.25, 0.55);
        let axis = |key| i8::from(keys.pressed(key)) as f32;
        let input = &preferences.input;
        Quat::from_rotation_y(walk.yaw)
            * Vec3::new(
                axis(input.right) - axis(input.left),
                0.0,
                axis(input.backward) - axis(input.forward),
            )
    } else {
        Vec3::ZERO
    };
    if restart {
        walk.restart();
    } else {
        walk.walker.advance_with_terrain(
            direction,
            time.delta(),
            walk.platforms.iter(),
            live.terrain.as_ref().map(|saved| &saved.ground),
            walk.race.as_mut(),
        );
    }

    if let Ok(mut transform) = camera.single_mut() {
        *transform = walk.camera_transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::{Entity, EntityId};

    #[test]
    fn restart_returns_the_visible_cube_and_camera_to_the_start() {
        let scene = arcana_project::Scene::from_json(include_str!(
            "../../../../examples/scene-plugin/project/scenes/main.scene.json"
        ))
        .unwrap();
        let session = StudioSession::from_scene(&scene).unwrap();
        let mut live = LiveWalk::default();
        live.sync(&session);
        let start = live.player_pose().unwrap();
        let walk = live.scene.as_mut().unwrap();
        let camera = walk.camera_transform();
        walk.walker.advance(
            Vec3::X,
            std::time::Duration::from_millis(100),
            walk.platforms.iter(),
            None,
        );
        walk.yaw = 1.0;
        assert_ne!(live.player_pose().unwrap(), start);
        live.scene.as_mut().unwrap().restart();
        assert_eq!(live.player_pose().unwrap(), start);
        assert_eq!(live.scene.as_ref().unwrap().camera_transform(), camera);
    }

    #[test]
    fn applied_changes_refresh_the_world_without_resetting_the_walker() {
        let mut session = StudioSession::new();
        session.set_scene("main").unwrap();
        let mut live = LiveWalk::default();
        live.sync(&session);
        let walk = live.scene.as_mut().unwrap();
        walk.walker.advance(
            Vec3::X,
            std::time::Duration::from_millis(25),
            walk.platforms.iter(),
            None,
        );
        let feet = walk.walker.feet();
        assert_ne!(feet, walk.walker.spawn());
        session
            .apply(
                ChangeProposal::new(
                    "live-edit",
                    session.revision(),
                    vec![Change::AddEntity {
                        entity: Entity {
                            id: EntityId("live-platform".into()),
                            prefab: None,
                            components: vec![arcana_studio::proposals::component(
                                WalkablePlatform::KIND,
                                serde_json::json!({"top": [20, 0, 0], "size": [2, 2]}),
                            )],
                        },
                    }],
                ),
                arcana_studio::edit_history::EditSource::Generated,
            )
            .unwrap();
        live.sync(&session);
        let walk = live.scene.as_ref().unwrap();
        assert_eq!(walk.walker.feet(), feet);
        assert_eq!(walk.platforms.len(), 1);
        assert_eq!(walk.platforms[0].0.top, [20.0, 0.0, 0.0]);
    }
}
