use bevy::{
    asset::{AsAssetId, AssetId},
    camera::visibility::ViewVisibility,
    core_pipeline::core_3d::Opaque3d,
    ecs::system::{lifetimeless::{SRes, SResMut}, SystemParamItem},
    material::{key::ErasedMeshPipelineKey, MaterialProperties},
    pbr::{
        MainPassOpaqueDrawFunction, MaterialFragmentShader, MeshPipelineKey,
        PreparedMaterial, RenderMaterialInstances, RenderMaterialInstance, DrawMaterial, base_specialize,
    },
    prelude::*,
    render::{
        camera::{DirtySpecializationSystems, DirtySpecializations},
        erased_render_asset::{ErasedRenderAsset, ErasedRenderAssetPlugin, PrepareAssetError},
        material_bind_groups::{
            MaterialBindGroupAllocator, MaterialBindGroupAllocators, RenderMaterialBindings,
        },
        render_asset::RenderAssets,
        render_phase::DrawFunctions,
        render_resource::{
            binding_types::{texture_2d, sampler},
            BindGroupBuilder, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Sampler,
            SamplerBindingType, SamplerDescriptor, ShaderStages, TextureSampleType,
            TextureViewDimension, UnpreparedBindingResource, UnpreparedBindingResources,
        },
        renderer::RenderDevice,
        texture::GpuImage,
        sync_world::MainEntity,
        Extract, RenderApp, RenderStartup,
    },
};
use std::{any::TypeId, sync::Arc};

#[derive(Asset, TypePath, Clone)]
pub(super) struct Paint(pub Handle<Image>);

#[derive(Component, Clone)]
pub(super) struct Coating(pub Handle<Paint>);

impl AsAssetId for Coating {
    type Asset = Paint;

    fn as_asset_id(&self) -> AssetId<Paint> {
        self.0.id()
    }
}

#[derive(Resource)]
pub(super) struct PaintLayout(BindGroupLayoutDescriptor, Sampler);

pub(super) fn install(app: &mut App) {
    app.init_asset::<Paint>()
        .add_plugins(ErasedRenderAssetPlugin::<Paint>::default());
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, prepare_layout)
        .add_systems(ExtractSchedule, extract.in_set(DirtySpecializationSystems::CheckForChanges));
}

// Only the lab's immutable paint uses this component. Keep the instance map
// in sync even when the whole lab root is removed in a single frame.
fn extract(
    objects: Extract<Query<(Entity, &ViewVisibility, &Coating)>>,
    mut previous: Local<Vec<MainEntity>>,
    mut instances: ResMut<RenderMaterialInstances>,
    mut dirty: ResMut<DirtySpecializations>,
) {
    let mut visible = Vec::new();
    for (entity, visibility, coating) in &objects {
        if visibility.get() {
            let key = MainEntity::from(entity);
            visible.push(key);
            if !previous.contains(&key) {
                let last_change_tick = instances.current_change_tick;
                instances.instances.insert(key, RenderMaterialInstance {
                    asset_id: coating.0.id().untyped(),
                    last_change_tick,
                });
                dirty.changed_renderables.insert(key);
            }
        }
    }
    for key in previous.drain(..) {
        if !visible.contains(&key) {
            instances.instances.remove(&key);
            dirty.removed_renderables.insert(key);
        }
    }
    *previous = visible;
}

fn prepare_layout(
    mut commands: Commands,
    device: Res<RenderDevice>,
    mut allocators: ResMut<MaterialBindGroupAllocators>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "Arcana manual paint",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let allocator = MaterialBindGroupAllocator::new(&device, "paint", None, layout.clone(), None);
    allocators.insert(TypeId::of::<Paint>(), allocator);
    commands.insert_resource(PaintLayout(layout, device.create_sampler(&SamplerDescriptor::default())));
}

impl ErasedRenderAsset for Paint {
    type SourceAsset = Self;
    type ErasedAsset = PreparedMaterial;
    type Param = (
        SRes<DrawFunctions<Opaque3d>>,
        SRes<PaintLayout>,
        SRes<RenderAssets<GpuImage>>,
        SResMut<MaterialBindGroupAllocators>,
        SResMut<RenderMaterialBindings>,
    );

    fn prepare_asset(
        paint: Paint,
        id: AssetId<Paint>,
        (draws, layout, images, allocators, bindings): &mut SystemParamItem<Self::Param>,
    ) -> std::result::Result<PreparedMaterial, PrepareAssetError<Paint>> {
        let Some(image) = images.get(&paint.0) else {
            return Err(PrepareAssetError::RetryNextUpdate(paint));
        };
        let mut group = BindGroupBuilder {
            binding_resources: UnpreparedBindingResources(vec![
                (0, UnpreparedBindingResource::TextureView(TextureViewDimension::D2, image.texture_view.clone())),
                (1, UnpreparedBindingResource::Sampler(SamplerBindingType::Filtering, layout.1.clone())),
            ]),
            data_buffer: vec![],
        };
        let allocator = allocators.get_mut(&TypeId::of::<Paint>()).unwrap();
        let binding = allocator.allocate_unprepared(&mut group, &layout.0);
        if let Some(old) = bindings.insert(id.untyped(), binding) {
            allocator.free(old);
        }
        let mut properties = MaterialProperties {
            material_layout: Some(layout.0.clone()),
            mesh_pipeline_key_bits: ErasedMeshPipelineKey::new(MeshPipelineKey::empty()),
            base_specialize: Some(base_specialize),
            ..default()
        };
        properties.add_draw_function(MainPassOpaqueDrawFunction, draws.read().id::<DrawMaterial>());
        properties.add_shader(MaterialFragmentShader, super::shader(2));
        Ok(PreparedMaterial { binding, properties: Arc::new(properties) })
    }

    fn unload_asset(
        id: AssetId<Paint>,
        (_, _, _, allocators, bindings): &mut SystemParamItem<Self::Param>,
    ) {
        if let Some(old) = bindings.remove(&id.untyped()) {
            allocators.get_mut(&TypeId::of::<Paint>()).unwrap().free(old);
        }
    }
}
