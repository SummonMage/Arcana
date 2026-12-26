//! Materialize the same native primitives as the editor, without requiring
//! render assets in headless simulations.
use crate::bevy_extra_mesh::{material, primitive};
use crate::scene::{BoxMesh, PlacedContentModel};
use arcana_project::bevy_mesh::{MeshSpec, KIND};
use bevy::prelude::*;
use std::collections::HashMap;

pub fn mesh_spec(entity: &arcana_project::Entity) -> Option<MeshSpec> {
    entity
        .components
        .iter()
        .rev()
        .find(|c| c.kind == KIND)
        .and_then(|c| MeshSpec::parse(&c.data))
}

#[derive(Component)]
#[require(Transform, Visibility)]
pub struct NativeMesh(pub MeshSpec);

pub(crate) fn attach(entity: &mut EntityWorldMut, def: &arcana_project::Entity) {
    if let Some(spec) = mesh_spec(def) {
        // An explicit native mesh replaces the generic box marker. Never
        // overwrite a real content model or a simulation-owned collider.
        if !entity.contains::<PlacedContentModel>()
            && !entity.contains::<crate::ControlledCube>()
            && !entity.contains::<crate::PlatformCollider>()
        {
            entity.remove::<BoxMesh>().insert(NativeMesh(spec));
        }
    }
}

pub fn materialize(
    mut commands: Commands,
    subjects: Query<(Entity, &NativeMesh), Without<Mesh3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mut shapes = HashMap::new();
    for (id, NativeMesh(spec)) in &subjects {
        let mesh = shapes
            .entry(spec.shape)
            .or_insert_with(|| meshes.add(primitive(spec.shape)));
        commands.entity(id).insert((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(materials.add(material(*spec))),
        ));
    }
}
