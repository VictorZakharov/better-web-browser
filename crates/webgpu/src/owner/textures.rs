//! Textures, views, samplers, query sets and image imports.
use super::convert::{extent, swizzle};
use super::objects::{Object, TextureInfo};
use super::{Handled, Owner};
use crate::external_images;
use crate::ledger;
use crate::protocol::{Id, label, textures};
use wgpu_core::resource::{ExternalTextureDescriptor, SamplerDescriptor, TextureViewDescriptor};
use wgpu_types as wgt;

impl Owner {
    pub(super) fn create_texture(&mut self, desc: &textures::Texture) -> Handled {
        let device = self.objects.device(desc.device)?;
        let native = wgt::TextureDescriptor {
            label: label(&desc.label),
            size: extent(desc.size),
            mip_level_count: desc.mip_level_count,
            sample_count: desc.sample_count,
            dimension: desc.dimension,
            format: desc.format,
            usage: wgt::TextureUsages::from_bits_retain(desc.usage),
            view_formats: desc.view_formats.clone(),
            texture_binding_view_dimension: desc.texture_binding_view_dimension,
        };
        let allowed = wgt::TextureUsages::COPY_SRC
            | wgt::TextureUsages::COPY_DST
            | wgt::TextureUsages::TEXTURE_BINDING
            | wgt::TextureUsages::STORAGE_BINDING
            | wgt::TextureUsages::RENDER_ATTACHMENT
            | wgt::TextureUsages::TRANSIENT_ATTACHMENT;
        let bytes = ledger::texture_bytes(&native.map_label_and_view_formats(|_| (), |_| ()));
        // Descriptor errors take precedence over memory pressure, and only a
        // plausible extent has a meaningful size to admit.
        let plausible = desc
            .size
            .iter()
            .all(|side| *side <= device.native.limits().max_texture_dimension_2d);
        let texture = if !allowed.contains(native.usage) {
            device.validation_error(format!("invalid texture usage {:#x}", desc.usage));
            device.native.create_texture_error(&native)
        } else if plausible && !ledger::admits(bytes) {
            device.out_of_memory("GPU texture exceeds this renderer's memory budget");
            device.native.create_texture_error(&native)
        } else {
            let texture = device.native.create_texture(&native);
            if plausible {
                ledger::charge_texture(&texture, bytes);
            }
            texture
        };
        let info = TextureInfo {
            device: desc.device,
            format: desc.format,
            usage: native.usage,
            destroyed: false,
        };
        self.objects.insert(desc.id, Object::Texture(texture, info));
        Ok(())
    }

    pub(super) fn create_view(&mut self, desc: &textures::View) -> Handled {
        let texture = self.objects.texture(desc.texture)?;
        let (swizzle, mip_level_count) = match swizzle(&desc.swizzle) {
            Ok(swizzle) => (swizzle, desc.mip_level_count),
            Err(error) => {
                let device = self.objects.texture_info(desc.texture)?.device;
                self.objects.device(device)?.validation_error(error);
                // An empty mip range makes the view itself invalid as well.
                (Default::default(), Some(0))
            }
        };
        let native = TextureViewDescriptor {
            label: label(&desc.label),
            format: desc.format,
            dimension: desc.dimension,
            usage: (desc.usage != 0).then(|| wgt::TextureUsages::from_bits_retain(desc.usage)),
            range: wgt::ImageSubresourceRange {
                aspect: desc.aspect,
                base_mip_level: desc.base_mip_level,
                mip_level_count,
                base_array_layer: desc.base_array_layer,
                array_layer_count: desc.array_layer_count,
            },
            swizzle,
        };
        let info = self.objects.texture_info(desc.texture)?;
        // Viewing a destroyed texture is no error yet; only using the view is.
        let view = if info.destroyed {
            let device = self.objects.device(info.device)?;
            device.silently(|| texture.create_view(&native))
        } else {
            texture.create_view(&native)
        };
        self.objects.insert(desc.id, Object::View(view));
        Ok(())
    }

    pub(super) fn create_sampler(&mut self, desc: &textures::Sampler) -> Handled {
        let device = self.objects.device(desc.device)?;
        let sampler = device.native.create_sampler(&SamplerDescriptor {
            label: label(&desc.label),
            address_modes: [
                desc.address_mode_u,
                desc.address_mode_v,
                desc.address_mode_w,
            ],
            mag_filter: desc.mag_filter,
            min_filter: desc.min_filter,
            mipmap_filter: desc.mipmap_filter,
            lod_min_clamp: desc.lod_min_clamp,
            lod_max_clamp: desc.lod_max_clamp,
            compare: desc.compare,
            anisotropy_clamp: desc.max_anisotropy,
            border_color: None,
        });
        self.objects.insert(desc.id, Object::Sampler(sampler));
        Ok(())
    }

    pub(super) fn create_query_set(
        &mut self,
        device: Id,
        id: Id,
        name: &str,
        kind: &str,
        count: u32,
    ) -> Handled {
        let device = self.objects.device(device)?;
        let ty = match kind {
            "occlusion" => wgt::QueryType::Occlusion,
            "timestamp" => wgt::QueryType::Timestamp,
            _ => return Err(format!("unknown query type \"{kind}\"")),
        };
        let queries = device.native.create_query_set(&wgt::QuerySetDescriptor {
            label: label(name),
            ty,
            // WebGPU allows an empty set, which has no valid query to use.
            count: count.max(1),
        });
        self.objects.insert(id, Object::QuerySet(queries));
        Ok(())
    }

    /// Upload one decoded video frame. The import is a copy, so later decoder
    /// progress cannot change a texture that a submitted frame still samples.
    pub(super) fn import_external_texture(
        &mut self,
        desc: &textures::ExternalTexture,
        pixels: &[u8],
    ) -> Handled {
        let device = self.objects.device(desc.device)?;
        let mut rgba = pixels.to_vec();
        external_images::premultiply(&mut rgba);
        let size = extent([desc.width, desc.height, 1]);
        let native = wgt::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgt::TextureDimension::D2,
            format: wgt::TextureFormat::Rgba8Unorm,
            usage: wgt::TextureUsages::TEXTURE_BINDING | wgt::TextureUsages::COPY_DST,
            view_formats: Vec::new(),
            texture_binding_view_dimension: None,
        };
        let bytes = rgba.len() as u64;
        let plane = if ledger::admits(bytes) {
            let plane = device.native.create_texture(&native);
            ledger::charge_texture(&plane, bytes);
            plane
        } else {
            device.out_of_memory("video frame exceeds this renderer's memory budget");
            device.native.create_texture_error(&native)
        };
        device.queue.write_texture(
            wgt::TexelCopyTextureInfo {
                texture: plane.clone(),
                mip_level: 0,
                origin: wgt::Origin3d::ZERO,
                aspect: wgt::TextureAspect::All,
            },
            &rgba,
            &wgt::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(desc.width * 4),
                rows_per_image: None,
            },
            &size,
        );
        const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let linear = wgt::ExternalTextureTransferFunction::default();
        let external = device.native.create_external_texture(
            &ExternalTextureDescriptor {
                label: label(&desc.label),
                width: desc.width,
                height: desc.height,
                format: wgt::ExternalTextureFormat::Rgba,
                yuv_conversion_matrix: [
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                ],
                gamut_conversion_matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                src_transfer_function: linear,
                dst_transfer_function: linear,
                sample_transform: IDENTITY,
                load_transform: IDENTITY,
            },
            &[plane.create_view(&Default::default())],
        );
        self.objects
            .insert(desc.id, Object::ExternalTexture(external, plane));
        Ok(())
    }

    pub(super) fn copy_external_image(
        &mut self,
        desc: &textures::ExternalImage,
        pixels: &[u8],
    ) -> Handled {
        let device = self.objects.device(desc.device)?;
        let target = self.copy_target(&desc.destination)?;
        let native = self.objects.texture_info(desc.destination.texture)?;
        let required = wgt::TextureUsages::COPY_DST | wgt::TextureUsages::RENDER_ATTACHMENT;
        if !native.usage.contains(required) {
            device.validation_error(
                "copyExternalImageToTexture needs COPY_DST and RENDER_ATTACHMENT usage".into(),
            );
            return Ok(());
        }
        let Some(format) = external_images::Format::of(native.format) else {
            device.validation_error(format!(
                "{:?} is not a copyExternalImageToTexture destination format",
                native.format
            ));
            return Ok(());
        };
        let (bytes, bytes_per_row) = external_images::convert(desc, pixels, format)?;
        device.queue.write_texture(
            target,
            &bytes,
            &wgt::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(desc.size[1]),
            },
            &extent(desc.size),
        );
        Ok(())
    }
}
