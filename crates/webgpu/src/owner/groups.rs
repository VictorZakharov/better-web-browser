//! Bind group layouts, pipeline layouts and bind groups.
use super::convert::{binding_type, shader_stages};
use super::objects::Object;
use super::{Handled, Owner};
use crate::protocol::{bindings, label};
use wgpu_core::binding_model::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor, BindingResource, BufferBinding,
    PipelineLayoutDescriptor,
};
use wgpu_types as wgt;

impl Owner {
    pub(super) fn create_bind_group_layout(
        &mut self,
        desc: &bindings::BindGroupLayout,
    ) -> Handled {
        let device = self.objects.device(desc.device)?;
        let mut entries = Vec::with_capacity(desc.entries.len());
        let mut invalid = None;
        for entry in &desc.entries {
            match (binding_type(entry), shader_stages(entry.visibility)) {
                (Ok(ty), Ok(visibility)) => entries.push(wgt::BindGroupLayoutEntry {
                    binding: entry.binding,
                    visibility,
                    ty,
                    count: None,
                }),
                (Err(error), _) | (_, Err(error)) => {
                    invalid = Some(error);
                    break;
                }
            }
        }
        let failed = invalid.is_some();
        if let Some(error) = invalid {
            device.validation_error(error);
            // Duplicate bindings are always invalid. Creating one inside a
            // discarded scope yields wgpu-core's own contagious invalid object.
            let entry = wgt::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgt::ShaderStages::empty(),
                ty: wgt::BindingType::Sampler(wgt::SamplerBindingType::Filtering),
                count: None,
            };
            entries = vec![entry, entry];
            device
                .native
                .push_error_scope(wgt::error::ErrorFilter::Validation);
        }
        let layout = device
            .native
            .create_bind_group_layout(&BindGroupLayoutDescriptor {
                label: label(&desc.label),
                entries: entries.into(),
            });
        if failed {
            let _ = device.native.pop_error_scope();
        }
        self.objects
            .insert(desc.id, Object::BindGroupLayout(layout));
        Ok(())
    }

    pub(super) fn create_pipeline_layout(&mut self, desc: &bindings::PipelineLayout) -> Handled {
        let device = self.objects.device(desc.device)?;
        let layouts = desc
            .bind_group_layouts
            .iter()
            .map(|id| id.map(|id| self.objects.bind_group_layout(id)).transpose())
            .collect::<Result<Vec<_>, _>>()?;
        let layout = device
            .native
            .create_pipeline_layout(&PipelineLayoutDescriptor {
                label: label(&desc.label),
                bind_group_layouts: layouts.into(),
                immediate_size: desc.immediate_size,
            });
        self.objects.insert(desc.id, Object::PipelineLayout(layout));
        Ok(())
    }

    pub(super) fn create_bind_group(&mut self, desc: &bindings::BindGroup) -> Handled {
        let device = self.objects.device(desc.device)?;
        let layout = self.objects.bind_group_layout(desc.layout)?;
        let entries = desc
            .entries
            .iter()
            .map(|entry| {
                let resource = match self.objects.get(entry.resource) {
                    Some(Object::Buffer(buffer)) => BindingResource::Buffer(BufferBinding {
                        buffer: buffer.clone(),
                        offset: entry.offset,
                        size: entry.size,
                    }),
                    Some(Object::Sampler(sampler)) => BindingResource::Sampler(sampler.clone()),
                    Some(Object::ExternalTexture(texture, _)) => {
                        BindingResource::ExternalTexture(texture.clone())
                    }
                    _ => BindingResource::TextureView(self.objects.view(entry.resource)?),
                };
                Ok(BindGroupEntry {
                    binding: entry.binding,
                    resource,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let group = device.native.create_bind_group(&BindGroupDescriptor {
            label: label(&desc.label),
            layout,
            entries: entries.into(),
        });
        self.objects.insert(desc.id, Object::BindGroup(group));
        Ok(())
    }
}
