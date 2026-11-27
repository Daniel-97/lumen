//! Bounded `wl_shm` frame geometry validation and RGBA8 conversion.

use dimmer_core::cinema::{MAX_FRAME_BYTES, MAX_FRAME_DIM_PX, rgba8_len_bytes};
use dimmer_core::types::CoreError;

/// `WL_SHM_FORMAT_ARGB8888`: memory bytes `B, G, R, A`.
pub const WL_SHM_FORMAT_ARGB8888: u32 = 0;

/// `WL_SHM_FORMAT_XRGB8888`: memory bytes `B, G, R, X`.
pub const WL_SHM_FORMAT_XRGB8888: u32 = 1;

/// `WL_SHM_FORMAT_ABGR8888`: memory bytes `R, G, B, A`.
pub const WL_SHM_FORMAT_ABGR8888: u32 = 0x3432_4241;

/// `WL_SHM_FORMAT_XBGR8888`: memory bytes `R, G, B, X`.
pub const WL_SHM_FORMAT_XBGR8888: u32 = 0x3432_4258;

/// Maximum accepted stride padding above `width_px * 4` bytes.
pub const MAX_STRIDE_PADDING_BYTES: u32 = 4_096;

/// Supported `wl_shm` pixel formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShmFormat {
    /// 32-bit ARGB with `B, G, R, A` memory order.
    Argb8888,
    /// 32-bit XRGB with `B, G, R, X` memory order (alpha forced opaque).
    Xrgb8888,
    /// 32-bit ABGR with `R, G, B, A` memory order.
    Abgr8888,
    /// 32-bit XBGR with `R, G, B, X` memory order (alpha forced opaque).
    Xbgr8888,
}

impl ShmFormat {
    /// Returns the raw `wl_shm.format` value.
    pub const fn raw(self) -> u32 {
        match self {
            Self::Argb8888 => WL_SHM_FORMAT_ARGB8888,
            Self::Xrgb8888 => WL_SHM_FORMAT_XRGB8888,
            Self::Abgr8888 => WL_SHM_FORMAT_ABGR8888,
            Self::Xbgr8888 => WL_SHM_FORMAT_XBGR8888,
        }
    }

    /// Maps a raw `wl_shm.format` to a supported [`ShmFormat`].
    pub fn from_raw(raw: u32) -> Result<Self, CoreError> {
        match raw {
            WL_SHM_FORMAT_ARGB8888 => Ok(Self::Argb8888),
            WL_SHM_FORMAT_XRGB8888 => Ok(Self::Xrgb8888),
            WL_SHM_FORMAT_ABGR8888 => Ok(Self::Abgr8888),
            WL_SHM_FORMAT_XBGR8888 => Ok(Self::Xbgr8888),
            _ => Err(CoreError::BackendFailure {
                backend: "screencopy",
                detail: format!("unsupported wl_shm format 0x{raw:08x}"),
            }),
        }
    }
}

/// Validated geometry advertised by `zwlr_screencopy_frame_v1.buffer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmFrameSpec {
    /// Pixel format advertised by the compositor.
    pub format: ShmFormat,
    /// Frame width in pixels.
    pub width_px: u32,
    /// Frame height in pixels.
    pub height_px: u32,
    /// Row stride in bytes (including padding).
    pub stride_bytes: u32,
}

impl ShmFrameSpec {
    /// Validates dimensions, stride and total SHM size, returning total bytes.
    pub fn validate(&self) -> Result<usize, CoreError> {
        rgba8_len_bytes(self.width_px, self.height_px)?;

        let min_stride = self
            .width_px
            .checked_mul(4)
            .ok_or(CoreError::CapacityExceeded {
                resource: "shm_stride_bytes",
                limit: MAX_FRAME_BYTES,
            })?;
        let max_stride = min_stride.checked_add(MAX_STRIDE_PADDING_BYTES).ok_or(
            CoreError::CapacityExceeded {
                resource: "shm_stride_bytes",
                limit: MAX_FRAME_BYTES,
            },
        )?;

        if self.stride_bytes < min_stride || self.stride_bytes > max_stride {
            return Err(CoreError::OutOfRange {
                field: "shm_stride_bytes",
                value: i64::from(self.stride_bytes),
                min: i64::from(min_stride),
                max: i64::from(max_stride),
            });
        }
        if !self.stride_bytes.is_multiple_of(4) {
            return Err(CoreError::OutOfRange {
                field: "shm_stride_bytes",
                value: i64::from(self.stride_bytes),
                min: i64::from(min_stride),
                max: i64::from(max_stride),
            });
        }

        let total_bytes = u64::from(self.stride_bytes)
            .checked_mul(u64::from(self.height_px))
            .ok_or(CoreError::CapacityExceeded {
                resource: "shm_frame_bytes",
                limit: MAX_FRAME_BYTES,
            })?;
        if total_bytes > MAX_FRAME_BYTES as u64 {
            return Err(CoreError::CapacityExceeded {
                resource: "shm_frame_bytes",
                limit: MAX_FRAME_BYTES,
            });
        }

        usize::try_from(total_bytes).map_err(|_| CoreError::CapacityExceeded {
            resource: "shm_frame_bytes",
            limit: MAX_FRAME_BYTES,
        })
    }
}

/// Converts a raw `wl_shm` capture buffer into tightly packed RGBA8 bytes.
pub fn convert_to_rgba8(
    raw: &[u8],
    spec: ShmFrameSpec,
    y_invert: bool,
) -> Result<Vec<u8>, CoreError> {
    let total_bytes = spec.validate()?;
    if raw.len() != total_bytes {
        return Err(CoreError::OutOfRange {
            field: "shm_frame_bytes",
            value: i64::try_from(raw.len()).unwrap_or(i64::MAX),
            min: i64::try_from(total_bytes).unwrap_or(i64::MAX),
            max: i64::try_from(total_bytes).unwrap_or(i64::MAX),
        });
    }

    let width = usize::try_from(spec.width_px).map_err(|_| CoreError::CapacityExceeded {
        resource: "frame_width_px",
        limit: MAX_FRAME_DIM_PX as usize,
    })?;
    let height = usize::try_from(spec.height_px).map_err(|_| CoreError::CapacityExceeded {
        resource: "frame_height_px",
        limit: MAX_FRAME_DIM_PX as usize,
    })?;
    let stride = usize::try_from(spec.stride_bytes).map_err(|_| CoreError::CapacityExceeded {
        resource: "shm_stride_bytes",
        limit: MAX_FRAME_BYTES,
    })?;
    let row_bytes = width.saturating_mul(4);
    let rgba_len = rgba8_len_bytes(spec.width_px, spec.height_px)?;
    let mut out = Vec::with_capacity(rgba_len);

    for y in 0..height {
        let src_y = if y_invert {
            height.saturating_sub(1).saturating_sub(y)
        } else {
            y
        };
        let offset = src_y.saturating_mul(stride);
        let end = offset.saturating_add(row_bytes);
        let Some(row) = raw.get(offset..end) else {
            return Err(CoreError::BackendFailure {
                backend: "screencopy",
                detail: "shm row slice escaped advertised buffer".to_owned(),
            });
        };

        for pixel in row.as_chunks::<4>().0 {
            match spec.format {
                ShmFormat::Argb8888 => {
                    out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]])
                }
                ShmFormat::Xrgb8888 => out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]),
                ShmFormat::Abgr8888 => out.extend_from_slice(pixel),
                ShmFormat::Xbgr8888 => out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]),
            }
        }
    }

    debug_assert_eq!(out.len(), rgba_len);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(format: ShmFormat, width_px: u32, height_px: u32, stride_bytes: u32) -> ShmFrameSpec {
        ShmFrameSpec {
            format,
            width_px,
            height_px,
            stride_bytes,
        }
    }

    #[test]
    fn parses_supported_formats() {
        assert_eq!(ShmFormat::from_raw(0), Ok(ShmFormat::Argb8888));
        assert_eq!(ShmFormat::from_raw(1), Ok(ShmFormat::Xrgb8888));
        assert_eq!(ShmFormat::from_raw(0x3432_4241), Ok(ShmFormat::Abgr8888));
        assert_eq!(ShmFormat::from_raw(0x3432_4258), Ok(ShmFormat::Xbgr8888));
        assert!(ShmFormat::from_raw(0xdead_beef).is_err());
    }

    #[test]
    fn converts_argb_and_forces_xrgb_opaque() {
        let argb = [10, 20, 30, 40];
        let rgba = convert_to_rgba8(&argb, spec(ShmFormat::Argb8888, 1, 1, 4), false);
        assert_eq!(rgba, Ok(vec![30, 20, 10, 40]));

        let xrgb = [10, 20, 30, 0];
        let rgba = convert_to_rgba8(&xrgb, spec(ShmFormat::Xrgb8888, 1, 1, 4), false);
        assert_eq!(rgba, Ok(vec![30, 20, 10, 255]));
    }

    #[test]
    fn converts_abgr_and_forces_xbgr_opaque() {
        let abgr = [10, 20, 30, 40];
        let rgba = convert_to_rgba8(&abgr, spec(ShmFormat::Abgr8888, 1, 1, 4), false);
        assert_eq!(rgba, Ok(vec![10, 20, 30, 40]));

        let xbgr = [10, 20, 30, 0];
        let rgba = convert_to_rgba8(&xbgr, spec(ShmFormat::Xbgr8888, 1, 1, 4), false);
        assert_eq!(rgba, Ok(vec![10, 20, 30, 255]));
    }

    #[test]
    fn ignores_padding_and_honours_y_invert() {
        let raw = [
            1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, // first row + 4 padding bytes
            9, 10, 11, 12, 13, 14, 15, 16, 0, 0, 0, 0, // second row + padding
        ];
        let rgba = convert_to_rgba8(&raw, spec(ShmFormat::Abgr8888, 2, 2, 12), true);
        assert_eq!(
            rgba,
            Ok(vec![9, 10, 11, 12, 13, 14, 15, 16, 1, 2, 3, 4, 5, 6, 7, 8])
        );
    }

    #[test]
    fn rejects_invalid_geometry() {
        assert!(spec(ShmFormat::Xrgb8888, 0, 1, 4).validate().is_err());
        assert!(spec(ShmFormat::Xrgb8888, 2, 1, 4).validate().is_err());
        assert!(spec(ShmFormat::Xrgb8888, 1, 1, 8_000).validate().is_err());
        assert!(
            spec(
                ShmFormat::Xrgb8888,
                MAX_FRAME_DIM_PX.saturating_add(1),
                1,
                4
            )
            .validate()
            .is_err()
        );
    }

    #[test]
    fn rejects_truncated_payload() {
        assert!(convert_to_rgba8(&[0u8; 3], spec(ShmFormat::Xrgb8888, 1, 1, 4), false).is_err());
    }
}
