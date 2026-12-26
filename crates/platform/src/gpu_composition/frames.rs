use super::*;
use crate::gpu_frame::{GpuFrame, PresentedGpuCanvas, try_acquire};
use std::collections::HashMap;
use windows::Win32::Foundation::HANDLE;

struct Shared {
    frame: GpuFrame,
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    used: u64,
}
struct Front {
    frame: GpuFrame,
    texture: ID3D11Texture2D,
    bitmap: ID2D1Bitmap1,
}
impl Shared {
    fn open(device: &Device, frame: GpuFrame, used: u64) -> Result<Self, String> {
        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe {
            device
                .d3d
                .OpenSharedResource(HANDLE(frame.handle as usize as *mut _), &mut texture)
        }
        .map_err(|error| format!("open shared GPU Canvas: {error}"))?;
        let texture = texture.ok_or("D3D11 returned no shared Canvas texture")?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            texture.GetDesc(&mut desc);
        }
        if !is_canvas_texture(&desc, &frame) {
            return Err("shared GPU Canvas texture has an invalid descriptor".into());
        }
        let mutex = texture.cast().map_err(|error| error.to_string())?;
        Ok(Self {
            frame,
            texture,
            mutex,
            used,
        })
    }
}

fn is_canvas_texture(desc: &D3D11_TEXTURE2D_DESC, frame: &GpuFrame) -> bool {
    let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    let misc = D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32;
    (desc.Width, desc.Height) == (frame.width, frame.height)
        && (desc.MipLevels, desc.ArraySize) == (1, 1)
        && desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
        && (desc.SampleDesc.Count, desc.SampleDesc.Quality) == (1, 0)
        && desc.Usage == D3D11_USAGE_DEFAULT
        && (desc.CPUAccessFlags, desc.BindFlags, desc.MiscFlags) == (0, bind, misc)
}

fn frame_bytes(frame: &GpuFrame) -> usize {
    frame.width as usize * frame.height as usize * 4
}

fn check_request(values: &[PresentedGpuCanvas]) -> Result<(), String> {
    if values.len() > crate::limits::MAX_PRESENTED_CANVASES {
        return Err("GPU Canvas count exceeds limit".into());
    }
    if values.iter().any(|value| !value.frame.validate()) {
        return Err("invalid GPU Canvas descriptor".into());
    }
    let total: usize = values.iter().map(|value| frame_bytes(&value.frame)).sum();
    if total > MAX_BYTES {
        return Err("GPU Canvas fronts exceed the 64 MiB limit".into());
    }
    Ok(())
}

/// Copy a frame whose mutex is held, into a front of its size.
fn copy_to_front(
    fronts: &mut HashMap<String, Front>,
    device: &Device,
    value: &PresentedGpuCanvas,
    source: &ID3D11Texture2D,
) -> Result<(), String> {
    let frame = value.frame;
    if fronts
        .get(&value.url)
        .is_none_or(|front| (front.frame.width, front.frame.height) != (frame.width, frame.height))
    {
        let texture = device.texture(frame.width, frame.height)?;
        let bitmap = device.bitmap(&texture, false)?;
        fronts.insert(
            value.url.clone(),
            Front {
                frame,
                texture,
                bitmap,
            },
        );
    }
    let front = fronts.get_mut(&value.url).unwrap();
    unsafe {
        device.commands.CopyResource(&front.texture, source);
        device.commands.Flush();
    }
    front.frame = frame;
    Ok(())
}

#[derive(Default)]
pub struct Frames {
    shared: HashMap<u64, Shared>,
    fronts: HashMap<String, Front>,
    epoch: u64,
}

impl Frames {
    pub fn ready(&self, values: &[PresentedGpuCanvas]) -> bool {
        values.iter().all(|value| {
            self.fronts
                .get(&value.url)
                .is_some_and(|front| front.frame == value.frame)
        })
    }
    /// Whether every Canvas has a completed frame of its current size, if not its newest one.
    pub fn showable(&self, values: &[PresentedGpuCanvas]) -> bool {
        values.iter().all(|value| {
            self.fronts.get(&value.url).is_some_and(|front| {
                (front.frame.width, front.frame.height) == (value.frame.width, value.frame.height)
            })
        })
    }
    pub fn bitmap(&self, url: &str) -> Option<&ID2D1Bitmap1> {
        self.fronts.get(url).map(|front| &front.bitmap)
    }

    pub fn update(
        &mut self,
        device: &Device,
        values: &[PresentedGpuCanvas],
    ) -> Result<bool, String> {
        check_request(values)?;
        self.fronts
            .retain(|url, _| values.iter().any(|value| &value.url == url));
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or("GPU import epoch exhausted")?;
        let mut changed = false;
        for value in values {
            changed |= self.update_front(device, value)?;
        }
        Ok(changed)
    }

    /// Show the frame of one Canvas, unless it is shown already or its producer holds it.
    fn update_front(
        &mut self,
        device: &Device,
        value: &PresentedGpuCanvas,
    ) -> Result<bool, String> {
        let frame = value.frame;
        if !frame.validate()
            || (frame.adapter_low, frame.adapter_high) != (device.adapter_low, device.adapter_high)
        {
            return Err("GPU Canvas descriptor or adapter mismatch".into());
        }
        if self
            .fronts
            .get(&value.url)
            .is_some_and(|front| front.frame == frame)
        {
            return Ok(false);
        }
        if !self.shared.contains_key(&frame.surface) {
            self.trim_shared(frame_bytes(&frame));
            let shared = Shared::open(device, frame, self.epoch)?;
            self.shared.insert(frame.surface, shared);
        }
        let shared = self.shared.get_mut(&frame.surface).unwrap();
        if (shared.frame.handle, shared.frame.width, shared.frame.height)
            != (frame.handle, frame.width, frame.height)
        {
            return Err("GPU Canvas surface identity was redefined".into());
        }
        shared.used = self.epoch;
        if !try_acquire(&shared.mutex, frame.key)? {
            return Ok(false);
        }
        let copy = copy_to_front(&mut self.fronts, device, value, &shared.texture);
        let release = unsafe { shared.mutex.ReleaseSync(0) }.map_err(|error| error.to_string());
        copy?;
        release?;
        Ok(true)
    }

    fn trim_shared(&mut self, incoming: usize) {
        let mut bytes: usize = self
            .shared
            .values()
            .map(|shared| frame_bytes(&shared.frame))
            .sum();
        while bytes.saturating_add(incoming) > MAX_BYTES || self.shared.len() >= 192 {
            let Some(id) = self
                .shared
                .iter()
                .min_by_key(|(_, shared)| shared.used)
                .map(|(id, _)| *id)
            else {
                break;
            };
            if let Some(shared) = self.shared.remove(&id) {
                bytes -= frame_bytes(&shared.frame);
            }
        }
    }
}
