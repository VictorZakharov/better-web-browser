//! Checked byte footprints for GLES3 pixel subrectangles and volume slices.
use super::{ApiVersion, Result, gl};
#[derive(Clone, Copy)]
pub(super) enum Direction {
    Pack,
    Unpack,
}
pub(super) fn extended_parameter(pname: u32) -> bool {
    [
        0x0d02, 0x0d03, 0x0d04, 0x0cf2, 0x0cf3, 0x0cf4, 0x806d, 0x806e,
    ]
    .contains(&pname)
}
#[derive(Clone, Copy, Default)]
pub(super) struct Store {
    pub alignment: usize,
    pub row_length: usize,
    pub skip_rows: usize,
    pub skip_pixels: usize,
    pub image_height: usize,
    pub skip_images: usize,
}
pub(super) struct Layout {
    pub size: usize,
    pub start: usize,
    pub row_stride: usize,
}
impl Store {
    pub(super) fn native(api: ApiVersion, direction: Direction) -> Result<Self> {
        let (alignment, row, rows, pixels) = match direction {
            Direction::Pack => (gl::PACK_ALIGNMENT, 0x0d02, 0x0d03, 0x0d04),
            Direction::Unpack => (gl::UNPACK_ALIGNMENT, 0x0cf2, 0x0cf3, 0x0cf4),
        };
        fn scalar(pname: u32) -> Result<usize> {
            let mut value = 0;
            unsafe { gl::GetIntegerv(pname, &mut value) };
            usize::try_from(value).map_err(|_| gl::INVALID_OPERATION)
        }
        let mut state = Self {
            alignment: scalar(alignment)?,
            ..Self::default()
        };
        if api == ApiVersion::Two {
            state.row_length = scalar(row)?;
            state.skip_rows = scalar(rows)?;
            state.skip_pixels = scalar(pixels)?;
            if matches!(direction, Direction::Unpack) {
                state.image_height = scalar(0x806e)?;
                state.skip_images = scalar(0x806d)?;
            }
        }
        Ok(state)
    }
    pub(super) fn layout(
        self,
        width: usize,
        height: usize,
        depth: usize,
        bytes: usize,
        volume: bool,
    ) -> Result<Layout> {
        if ![1, 2, 4, 8].contains(&self.alignment) || bytes == 0 || bytes > 16 {
            return Err(gl::INVALID_OPERATION);
        }
        let (columns, rows) = self.stored_extent(width, height, volume)?;
        let row_stride = columns
            .checked_mul(bytes)
            .and_then(|row| row.checked_add(self.alignment - 1))
            .ok_or(gl::INVALID_OPERATION)?
            / self.alignment
            * self.alignment;
        if width == 0 || height == 0 || depth == 0 {
            return Ok(Layout {
                size: 0,
                start: 0,
                row_stride,
            });
        }
        let slice_stride = row_stride.checked_mul(rows).ok_or(gl::INVALID_OPERATION)?;
        let skip_images = if volume { self.skip_images } else { 0 };
        let start = sum_products(
            0,
            [
                (skip_images, slice_stride),
                (self.skip_rows, row_stride),
                (self.skip_pixels, bytes),
            ],
        )?;
        let size = sum_products(
            start,
            [
                (depth - 1, slice_stride),
                (height - 1, row_stride),
                (width, bytes),
            ],
        )?;
        Ok(Layout {
            size,
            start,
            row_stride,
        })
    }

    /// Columns and rows of each stored image, which the skipped part and the
    /// selected one must share.
    fn stored_extent(self, width: usize, height: usize, volume: bool) -> Result<(usize, usize)> {
        let rows = if self.image_height == 0 || !volume {
            height
        } else {
            self.image_height
        };
        let columns = if self.row_length == 0 {
            width
        } else {
            self.row_length
        };
        let fits = |skip: usize, size: usize, extent: usize| {
            skip.checked_add(size).is_some_and(|end| end <= extent)
        };
        if !fits(self.skip_pixels, width, columns) || volume && !fits(self.skip_rows, height, rows)
        {
            return Err(gl::INVALID_OPERATION);
        }
        Ok((columns, rows))
    }
}

fn sum_products(base: usize, terms: [(usize, usize); 3]) -> Result<usize> {
    terms
        .into_iter()
        .try_fold(base, |sum, (count, size)| {
            count.checked_mul(size)?.checked_add(sum)
        })
        .ok_or(gl::INVALID_OPERATION)
}
