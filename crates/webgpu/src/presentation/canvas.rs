//! One configured `GPUCanvasContext`.
//!
//! The author's current texture and Breeze's own reads need different usages,
//! and the author's texture must expire after presentation while its image
//! stays readable. Both therefore wrap one Direct3D 12 resource, handing it
//! over in the `COMMON` state at the end of every submission that uses it.
use super::convert::{self, Conversion};
use super::export::Exporter;
use crate::ledger;
use crate::owner::device::Device;
use crate::owner::objects::{Object, TextureInfo};
use crate::owner::{Handled, Owner};
use crate::protocol::{Id, textures};
use std::rc::Rc;
use std::sync::Arc;
use wgpu_core::resource::{Texture, TextureView};
use wgpu_types as wgt;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

pub(super) struct DrawingBuffer {
    raw: ID3D12Resource,
    /// Breeze's wrapper; authors never see it or its extra usages.
    pub(super) private: Arc<Texture>,
    pub(super) view: Arc<TextureView>,
    _charge: Arc<()>,
}

pub(crate) struct Canvas {
    pub(super) desc: textures::Canvas,
    pub(super) device: Rc<Device>,
    pub(super) buffer: Option<DrawingBuffer>,
    current: Option<Arc<Texture>>,
    /// The object the page names that texture by.
    current_id: Id,
    pub(super) exporter: Option<Exporter>,
    pub(super) export_failed: bool,
    lost: bool,
}

impl Canvas {
    pub(crate) fn device(&self) -> Id {
        self.device.id
    }

    pub(crate) fn lose_device(&mut self) {
        self.lost = true;
        self.current = None;
        self.exporter = None;
        self.buffer = None;
    }

    fn texture_desc(
        &self,
        usage: wgt::TextureUsages,
    ) -> wgpu_core::resource::TextureDescriptor<'static> {
        wgt::TextureDescriptor {
            label: None,
            size: wgt::Extent3d {
                width: self.desc.width,
                height: self.desc.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgt::TextureDimension::D2,
            format: self.desc.format,
            usage,
            view_formats: self.desc.view_formats.clone(),
            texture_binding_view_dimension: None,
        }
    }

    fn author_usage(&self) -> wgt::TextureUsages {
        wgt::TextureUsages::from_bits_retain(self.desc.usage)
    }

    pub(super) fn conversion(&self, target: wgt::TextureFormat) -> Conversion {
        Conversion {
            target,
            opaque: self.desc.opaque,
            display_p3: self.desc.display_p3,
        }
    }

    /// Wrap a raw resource that is in `COMMON` state and fully initialized.
    fn wrap(
        &self,
        raw: &ID3D12Resource,
        usage: wgt::TextureUsages,
    ) -> Result<Arc<Texture>, String> {
        let desc = self.texture_desc(usage);
        // SAFETY: `raw` came from this device with these exact dimensions, and
        // every user returns it to `COMMON` before another wrapper uses it.
        let (texture, error) = unsafe {
            let hal = wgpu_hal::dx12::Device::texture_from_raw(
                raw.clone(),
                desc.format,
                desc.dimension,
                desc.size,
                1,
                1,
                None,
            );
            self.device.native.create_texture_from_hal(
                Box::new(hal),
                &desc,
                wgt::TextureUses::PRESENT,
                true,
            )
        };
        match error {
            None => Ok(texture),
            Some(error) => Err(error.to_string()),
        }
    }

    /// Apply `createTexture()`'s rules to the drawing buffer. The first frame
    /// decides for all of them; the storage then exists.
    fn check(&self) -> Result<(), String> {
        if self.buffer.is_some() || self.lost {
            return Ok(());
        }
        let mut desc = self.texture_desc(self.author_usage());
        let limit = self.device.native.limits().max_texture_dimension_2d;
        // One texel has the same usage and format rules as a full image.
        for side in [&mut desc.size.width, &mut desc.size.height] {
            if *side <= limit {
                *side = (*side).min(1);
            }
        }
        self.device
            .privately(|| self.device.native.create_texture(&desc).destroy())
    }

    fn resource_format(&self) -> Result<DXGI_FORMAT, String> {
        // An sRGB view of a unorm texture needs a typeless allocation.
        Ok(
            match (self.desc.format, self.desc.view_formats.is_empty()) {
                (wgt::TextureFormat::Bgra8Unorm, true) => DXGI_FORMAT_B8G8R8A8_UNORM,
                (wgt::TextureFormat::Bgra8Unorm, false) => DXGI_FORMAT_B8G8R8A8_TYPELESS,
                (wgt::TextureFormat::Rgba8Unorm, true) => DXGI_FORMAT_R8G8B8A8_UNORM,
                (wgt::TextureFormat::Rgba8Unorm, false) => DXGI_FORMAT_R8G8B8A8_TYPELESS,
                (wgt::TextureFormat::Rgba16Float, _) => DXGI_FORMAT_R16G16B16A16_FLOAT,
                _ => return Err("unsupported canvas format".into()),
            },
        )
    }

    fn allocate(&self) -> Result<DrawingBuffer, String> {
        let bytes = u64::from(self.desc.width)
            * u64::from(self.desc.height)
            * u64::from(self.desc.format.block_copy_size(None).unwrap_or(8));
        if !ledger::admits(bytes) {
            return Err("canvas drawing buffer exceeds this renderer's memory budget".into());
        }
        let mut flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        if self
            .author_usage()
            .contains(wgt::TextureUsages::STORAGE_BINDING)
        {
            flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        }
        let format = self.resource_format()?;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(self.desc.width),
            Height: self.desc.height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: flags,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let mut raw: Option<ID3D12Resource> = None;
        // SAFETY: the descriptors are live and `raw` receives an owned resource.
        unsafe {
            self.device.raw_device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut raw,
            )
        }
        .map_err(|error| error.to_string())?;
        let raw = raw.ok_or("Direct3D 12 returned no drawing buffer")?;
        let private = self.wrap(
            &raw,
            wgt::TextureUsages::RENDER_ATTACHMENT | wgt::TextureUsages::TEXTURE_BINDING,
        )?;
        let view = private.create_view(&Default::default());
        Ok(DrawingBuffer {
            raw,
            private,
            view,
            _charge: ledger::charge_surface(bytes),
        })
    }

    /// Clear the drawing buffer and expose it as a new author texture.
    /// <https://gpuweb.github.io/gpuweb/#dom-gpucanvascontext-getcurrenttexture>
    fn begin_frame(&mut self) -> Result<Arc<Texture>, String> {
        if self.lost {
            return Err("the canvas device is lost".into());
        }
        if self.buffer.is_none() {
            self.buffer = Some(self.allocate()?);
        }
        let buffer = self.buffer.as_ref().unwrap();
        let device = self.device.clone();
        device.privately(|| {
            let encoder = device.native.create_command_encoder(&Default::default());
            convert::begin(&encoder, &buffer.view).end();
            convert::hand_over(&encoder, &buffer.private);
            device.queue.submit(&[encoder.finish(&Default::default())]);
        })?;
        let texture = self.wrap(&buffer.raw, self.author_usage())?;
        self.current = Some(texture.clone());
        Ok(texture)
    }

    /// Return the author's texture to `COMMON`, so private reads may follow.
    /// The author can keep drawing: its own tracker saw the same transition.
    pub(super) fn settle_current(&mut self) -> Result<(), String> {
        let Some(current) = self.current.clone() else {
            return Ok(());
        };
        let device = self.device.clone();
        let settled = device.privately(|| {
            let encoder = device.native.create_command_encoder(&Default::default());
            convert::hand_over(&encoder, &current);
            device.queue.submit(&[encoder.finish(&Default::default())]);
        });
        if settled.is_err() {
            // The author destroyed the texture, so its final native state is
            // unknown. Start over with fresh storage instead of guessing.
            self.current = None;
            self.buffer = None;
        }
        settled
    }

    /// End the frame. Later author uses of its texture are validation errors.
    fn expire_current(&mut self) -> Result<(), String> {
        let settled = self.settle_current();
        if let Some(current) = self.current.take() {
            current.destroy();
        }
        settled
    }
}

impl Owner {
    pub(crate) fn configure_canvas(&mut self, desc: textures::Canvas) -> Handled {
        let device = self.objects.device(desc.device)?;
        let id = desc.canvas;
        let mut canvas = Canvas {
            desc,
            device,
            buffer: None,
            current: None,
            current_id: 0,
            exporter: None,
            export_failed: false,
            lost: false,
        };
        if let Some(previous) = self.canvases.remove(&id) {
            if let Some(current) = previous.current {
                current.destroy();
            }
            // Same-device surfaces survive reconfiguration and resizing, so the
            // compositor keeps the last frame until a new one is ready.
            if previous.device.id == canvas.device.id {
                canvas.exporter = previous.exporter;
                canvas.export_failed = previous.export_failed;
            }
        }
        if canvas.device.is_lost() {
            canvas.lose_device();
        }
        self.canvases.insert(id, canvas);
        Ok(())
    }

    pub(crate) fn current_texture(&mut self, canvas: Id, id: Id) -> Handled {
        let canvas = self
            .canvases
            .get_mut(&canvas)
            .ok_or("current texture of an unconfigured canvas")?;
        let begun = match canvas.check() {
            Ok(()) => canvas.begin_frame().map_err(|error| (error, false)),
            Err(error) => Err((error, true)),
        };
        let texture = match begun {
            Ok(texture) => texture,
            Err((error, invalid)) => {
                let device = canvas.device.clone();
                if invalid {
                    device.validation_error(error);
                } else if !device.is_lost() {
                    device.out_of_memory(&error);
                }
                device
                    .native
                    .create_texture_error(&canvas.texture_desc(canvas.author_usage()))
            }
        };
        canvas.current_id = id;
        canvas.device.touch();
        let info = TextureInfo {
            device: canvas.device.id,
            format: canvas.desc.format,
            usage: canvas.author_usage(),
        };
        self.objects.insert(id, Object::Texture(texture, info));
        Ok(())
    }

    pub(crate) fn present_canvas(&mut self, id: Id) -> Handled {
        let canvas = self
            .canvases
            .get_mut(&id)
            .ok_or("presentation of an unconfigured canvas")?;
        let device = canvas.device.clone();
        let settled = canvas.expire_current();
        let finish = settled
            .and_then(|()| canvas.export())
            .unwrap_or(super::export::Submitted::Nothing);
        match finish {
            super::export::Submitted::Fence(fence, value) => {
                if !self.wait_frame(fence, value, id) {
                    self.frames.finished(id);
                }
            }
            super::export::Submitted::Nothing => self.frames.finished(id),
        }
        self.publish_frame(id);
        device.touch();
        self.poll(&device);
        Ok(())
    }

    /// A presentation fence of this canvas completed.
    pub(crate) fn frame_ready(&mut self, id: Id) {
        self.frames.finished(id);
        self.publish_frame(id);
    }

    pub(crate) fn publish_frame(&mut self, id: Id) {
        if let Some(canvas) = self.canvases.get_mut(&id) {
            let export = canvas.poll_export();
            let copy = canvas.started_copy();
            self.frames.publish(id, export);
            if let Some((fence, value)) = copy {
                self.wait_copy(fence, value, id);
            }
        }
    }
}
