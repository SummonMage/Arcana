//! Shared character geometry for the walking player and Studio.

use arcana_project::{
    PlayerController, PlayerVisual, PlayerVisualPart, PlayerVisualPreset, PlayerVisualShape,
};
use bevy::prelude::*;

/// Resolve a preset into editable world-space parts as used by the renderer.
pub fn resolved_parts(
    player: PlayerController,
    visual: Option<&PlayerVisual>,
) -> Vec<PlayerVisualPart> {
    use PlayerVisualShape::{Box, Cylinder, Icosphere};
    let legacy_color = [0.96, 0.55, 0.23];
    let default = PlayerVisual::default();
    let (preset, primary, accent) = match visual.unwrap_or(&default) {
        PlayerVisual::Parts { parts } => return parts.clone(),
        PlayerVisual::Preset {
            preset,
            primary,
            accent,
        } => (preset, primary, accent),
    };
    let part = |shape, offset, size, color| PlayerVisualPart {
        shape,
        offset: <[f32; 3]>::map(offset, |v| v * player.size),
        size: <[f32; 3]>::map(size, |v| v * player.size),
        rotation: [0.0; 3],
        color,
    };
    match preset {
        PlayerVisualPreset::Cube => vec![part(
            Box,
            [0.0, 0.5, 0.0],
            [1.0; 3],
            primary.unwrap_or(legacy_color),
        )],
        PlayerVisualPreset::Robot => {
            let primary = primary.unwrap_or([0.16, 0.52, 0.67]);
            let accent = accent.unwrap_or([0.62, 0.94, 0.87]);
            let dark = [0.11, 0.14, 0.19];
            let mut parts = vec![
                part(Box, [0.0, 0.99, 0.0], [0.62, 0.61, 0.41], primary),
                part(Box, [0.0, 1.56, 0.0], [0.51, 0.43, 0.44], primary),
                part(Box, [0.0, 1.59, -0.23], [0.40, 0.13, 0.04], accent),
                part(Box, [0.0, 1.08, -0.22], [0.22, 0.16, 0.04], accent),
            ];
            for side in [-1.0, 1.0] {
                parts.extend([
                    part(Box, [side * 0.42, 0.97, 0.0], [0.17, 0.51, 0.24], primary),
                    part(Box, [side * 0.19, 0.41, 0.0], [0.21, 0.53, 0.23], dark),
                    part(Box, [side * 0.19, 0.08, -0.06], [0.25, 0.16, 0.37], primary),
                ]);
            }
            parts
        }
        PlayerVisualPreset::Explorer => {
            let primary = primary.unwrap_or([0.68, 0.35, 0.13]);
            let accent = accent.unwrap_or([0.32, 0.66, 0.48]);
            let skin = [0.79, 0.60, 0.42];
            let boots = [0.17, 0.13, 0.11];
            let mut parts = vec![
                part(Box, [0.0, 0.93, 0.0], [0.54, 0.58, 0.37], primary),
                part(Icosphere, [0.0, 1.43, 0.0], [0.44, 0.44, 0.44], skin),
                part(Cylinder, [0.0, 1.60, 0.0], [0.68, 0.07, 0.68], accent),
                part(Cylinder, [0.0, 1.68, 0.0], [0.44, 0.16, 0.44], accent),
                part(Box, [0.0, 0.97, 0.25], [0.46, 0.47, 0.23], accent),
            ];
            for side in [-1.0, 1.0] {
                parts.extend([
                    part(Box, [side * 0.35, 0.92, 0.0], [0.15, 0.45, 0.20], primary),
                    part(Box, [side * 0.15, 0.36, 0.0], [0.19, 0.53, 0.23], accent),
                    part(Box, [side * 0.15, 0.08, -0.05], [0.23, 0.16, 0.32], boots),
                ]);
            }
            parts
        }
    }
}

/// Attach render-only children to a player centered at `feet + size / 2 * Y`.
/// The parent must have unit scale; authored dimensions never change the walker.
pub fn spawn_player_visual(
    children: &mut ChildSpawnerCommands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    player: PlayerController,
    visual: Option<&PlayerVisual>,
) {
    use PlayerVisualShape::{Box, Cylinder, Icosphere};
    let mut shapes = [None, None, None];
    let mut colors = Vec::new();
    for part in resolved_parts(player, visual) {
        let mesh = shapes[part.shape as usize].get_or_insert_with(|| {
            meshes.add(match part.shape {
                Box => Mesh::from(Cuboid::default()),
                Cylinder => bevy::prelude::Cylinder::new(0.5, 1.0)
                    .mesh()
                    .resolution(8)
                    .build(),
                Icosphere => Sphere::new(0.5).mesh().ico(0).expect("fixed subdivision"),
            })
        });
        let material = match colors.iter().find(|(color, _)| *color == part.color) {
            Some((_, handle)) => Handle::clone(handle),
            None => {
                let [r, g, b] = part.color;
                let handle = materials.add(Color::srgb(r, g, b));
                colors.push((part.color, handle.clone()));
                handle
            }
        };
        let [x, y, z] = part.rotation.map(f32::to_radians);
        children.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(
                Vec3::from_array(part.offset) - Vec3::Y * player.size / 2.0,
            )
            .with_rotation(Quat::from_euler(EulerRot::XYZ, x, y, z))
            .with_scale(Vec3::from_array(part.size)),
        ));
    }
}
