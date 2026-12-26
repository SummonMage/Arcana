use bevy::{
    ecs::system::{lifetimeless::SRes, SystemParamItem},
    prelude::*,
    render::{
        material_bind_groups::FallbackBuffer,
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{sampler, texture_2d},
            *,
        },
        renderer::RenderDevice,
        storage::GpuShaderBuffer,
        texture::GpuImage,
    },
    shader::ShaderRef,
};
use std::num::NonZeroU32;

#[derive(Asset, TypePath, Debug, Clone)]
pub(super) struct Swatches(pub [Handle<Image>; 4]);

impl Material for Swatches {
    fn fragment_shader() -> ShaderRef {
        super::shader(3).into()
    }
}

impl AsBindGroup for Swatches {
    type Data = ();
    type Param = SRes<RenderAssets<GpuImage>>;

    fn bind_group_data(&self) {}

    fn label() -> &'static str {
        "Arcana texture array"
    }

    fn as_bind_group(
        &self,
        layout: &BindGroupLayoutDescriptor,
        device: &RenderDevice,
        cache: &PipelineCache,
        _: &FallbackBuffer,
        _: &RenderAssets<GpuShaderBuffer>,
        images: &mut SystemParamItem<'_, '_, Self::Param>,
    ) -> Result<PreparedBindGroup, AsBindGroupError> {
        let ready = self.0.iter()
            .map(|image| images.get(image).ok_or(AsBindGroupError::RetryNextUpdate))
            .collect::<Result<Vec<_>, _>>()?;
        let views: Vec<_> = ready.iter().map(|image| &*image.texture_view).collect();
        let bind_group = device.create_bind_group(
            Self::label(),
            &cache.get_bind_group_layout(layout),
            &BindGroupEntries::sequential((&views[..], &ready[0].sampler)),
        );
        Ok(PreparedBindGroup { bind_group, bindings: BindingResources(vec![]) })
    }

    fn build_bind_group(
        &self,
        _: &BindGroupLayout,
        _: &RenderDevice,
        _: &mut SystemParamItem<'_, '_, Self::Param>,
        _: bool,
        _: &mut BindGroupBuilder,
    ) -> Result<(), AsBindGroupError> {
        Err(AsBindGroupError::CreateBindGroupDirectly)
    }

    fn bind_group_layout_entries(_: &RenderDevice, _: bool) -> Vec<BindGroupLayoutEntry> {
        BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true })
                    .count(NonZeroU32::new(4).unwrap()),
                sampler(SamplerBindingType::Filtering),
            ),
        ).to_vec()
    }
}
