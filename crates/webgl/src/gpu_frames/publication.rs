use super::*;

/// A completed frame and independent producer status. Pending is not a request
/// for a synchronous readback; a valid previous bitmap remains on screen.
#[derive(Default)]
pub struct Export {
    pub frame: Option<GpuFrame>,
    pub pending: bool,
    pub submitted: bool,
    pub supported: bool,
}

impl Pool {
    fn frame(&self) -> Option<GpuFrame> {
        let slot = &self.slots[self.latest?];
        Some(GpuFrame {
            surface: slot.id,
            handle: slot.surface.handle().0 as usize as u64,
            key: slot.key,
            width: self.width,
            height: self.height,
            adapter_low: self.adapter_low,
            adapter_high: self.adapter_high,
        })
    }

    pub(super) fn complete_ready(&mut self) -> Result<(), String> {
        for index in 0..self.slots.len() {
            let slot = &mut self.slots[index];
            let Some(completion) = slot.completion.as_ref() else {
                continue;
            };
            if !self.copy.poll(completion)? {
                continue;
            }
            // Keep the write mutex until the fence proves that all bytes exist.
            unsafe { slot.surface.mutex.ReleaseSync(completion.key) }
                .map_err(|error| error.to_string())?;
            let completion = slot.completion.take().unwrap();
            slot.key = completion.key;
            slot.sequence = completion.sequence;
            self.copy.delete_completion(completion);
            if self
                .latest
                .is_none_or(|latest| self.slots[latest].sequence < self.slots[index].sequence)
            {
                self.latest = Some(index);
            }
        }
        Ok(())
    }

    fn reusable_slots(&self) -> impl Iterator<Item = (usize, SlotState<'_>)> {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            (self.latest != Some(index) && slot.completion.is_none()).then_some((
                index,
                SlotState {
                    mutex: &slot.surface.mutex,
                    key: slot.key,
                    sequence: slot.sequence,
                },
            ))
        })
    }

    fn copy_frame(
        &self,
        index: usize,
        author: &super::super::NativeContext,
        source: &super::super::surface::Surface,
        options: super::super::Options,
    ) -> Result<completion::Completion, String> {
        let slot = &self.slots[index];
        let key = slot.key.checked_add(1).ok_or("GPU frame key exhausted")?;
        let sequence = self
            .sequence
            .checked_add(1)
            .ok_or("GPU frame sequence exhausted")?;
        self.copy.order_copy_after_author(author)?;
        let texture = source.presentation_texture();
        if let Some(samples) = source.presentation_resolve_source() {
            self.copy
                .resolve(samples, texture, self.width, self.height)?;
            source.mark_presentation_resolved();
        }
        let handle = self.copy.copy(
            &slot.surface,
            texture,
            self.width,
            self.height,
            options.alpha,
            options.premultiplied_alpha,
        )?;
        Ok(completion::Completion {
            handle,
            key,
            sequence,
        })
    }

    pub(super) fn finish_pending(&mut self) -> Result<(), String> {
        if self.slots.iter().any(|slot| slot.completion.is_some()) {
            self.copy.finish_pending()?;
            self.complete_ready()?;
        }
        Ok(())
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // Resize, loss and document retirement cannot destroy a surface while
        // its private draw still owns the write mutex. This is not a frame wait.
        let current = self.slots.iter().any(|slot| slot.completion.is_some())
            && self.copy.finish_pending().is_ok();
        for slot in &mut self.slots {
            if let Some(completion) = slot.completion.take() {
                if current {
                    self.copy.delete_completion(completion);
                }
                let _ = unsafe { slot.surface.mutex.ReleaseSync(0) };
            }
        }
    }
}

impl WebGl {
    pub(crate) fn poll_gpu_frame(&mut self) -> Result<Export, String> {
        let extent = (self.surface.width, self.surface.height);
        if self.gpu_unavailable_extent == Some(extent) {
            return Ok(Export::default());
        }
        let result = self.export_gpu_frame();
        let restored = self.native.make_current();
        if result.is_err() || restored.is_err() {
            self.gpu_unavailable_extent = Some(extent);
            // Retain the pool for synchronous recovery of its newest submission.
        }
        restored?;
        result
    }

    fn export_gpu_frame(&mut self) -> Result<Export, String> {
        if self.options.api != super::super::ApiVersion::Two || self.objects.poisoned {
            return Ok(Export::default());
        }
        self.native.make_current()?;
        self.prepare_frame_pool()?;
        let pool = self.gpu_frames.as_mut().unwrap();
        pool.complete_ready()?;
        self.native.make_current()?;
        let submitted = self.surface.presentation_dirty && self.submit_frame()?;
        let pool = self.gpu_frames.as_ref().unwrap();
        Ok(Export {
            frame: pool.frame(),
            pending: pool.slots.iter().any(|slot| slot.completion.is_some())
                || (self.surface.presentation_dirty && !submitted),
            submitted,
            supported: true,
        })
    }

    /// Have a pool of the drawing buffer's size.
    fn prepare_frame_pool(&mut self) -> Result<(), String> {
        if self.gpu_frames.as_ref().is_some_and(|pool| {
            (pool.width, pool.height) != (self.surface.width, self.surface.height)
        }) {
            let mut pool = self.gpu_frames.take().unwrap();
            let resized = pool.resize(self);
            self.native.make_current()?;
            resized?;
            self.gpu_frames = Some(pool);
        }
        if self.gpu_frames.is_none() {
            self.gpu_frames = Some(Pool::new(self)?);
        }
        Ok(())
    }

    /// Copy the drawing buffer to a free slot, if there is one.
    /// Never waits for an external reader.
    fn submit_frame(&mut self) -> Result<bool, String> {
        let pool = self.gpu_frames.as_mut().unwrap();
        let Some(index) = acquire_slot(pool.reusable_slots())? else {
            return Ok(false);
        };
        match pool.copy_frame(index, &self.native, &self.surface, self.options) {
            Ok(completion) => {
                let handle = completion.handle;
                pool.sequence = completion.sequence;
                pool.slots[index].completion = Some(completion);
                pool.copy.order_author_after_copy(&self.native, handle)?;
                Ok(true)
            }
            Err(error) => {
                // A failed fence allocation may follow a successful draw.
                let _ = pool.copy.finish_pending();
                let _ = unsafe { pool.slots[index].surface.mutex.ReleaseSync(0) };
                Err(error)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn gpu_frame(&mut self) -> Result<Option<GpuFrame>, String> {
        let export = self.poll_gpu_frame()?;
        if !export.supported || !export.submitted {
            return Ok(None);
        }
        let pool = self.gpu_frames.as_mut().unwrap();
        pool.finish_pending()?;
        let frame = pool.frame();
        self.native.make_current()?;
        Ok(frame)
    }
}
