//! Zero-I/O frame types and ports for the Cinema / E-reader feature.
//!
//! Frames are always tightly packed RGBA8 (4 bytes per pixel, no row padding).
//! Every constructor validates dimensions and byte length against fixed limits so
//! adapters can never allocate or forward an unbounded frame.

use crate::types::{CoreError, DisplayId};

/// Hard upper bound on a captured frame width or height in pixels.
pub const MAX_FRAME_DIM_PX: u32 = 16_384;

/// Hard upper bound on a captured frame payload (`256 MiB`).
pub const MAX_FRAME_BYTES: usize = 256 * 1024 * 1024;

/// Bytes per pixel in a packed RGBA8 frame.
pub const FRAME_RGBA8_BYTES_PER_PIXEL: usize = 4;

/// Returns the validated packed RGBA8 byte length for `width_px` x `height_px`.
pub fn rgba8_len_bytes(width_px: u32, height_px: u32) -> Result<usize, CoreError> {
    if width_px == 0 {
        return Err(CoreError::OutOfRange {
            field: "frame_width_px",
            value: i64::from(width_px),
            min: 1,
            max: i64::from(MAX_FRAME_DIM_PX),
        });
    }
    if height_px == 0 {
        return Err(CoreError::OutOfRange {
            field: "frame_height_px",
            value: i64::from(height_px),
            min: 1,
            max: i64::from(MAX_FRAME_DIM_PX),
        });
    }
    if width_px > MAX_FRAME_DIM_PX {
        return Err(CoreError::OutOfRange {
            field: "frame_width_px",
            value: i64::from(width_px),
            min: 1,
            max: i64::from(MAX_FRAME_DIM_PX),
        });
    }
    if height_px > MAX_FRAME_DIM_PX {
        return Err(CoreError::OutOfRange {
            field: "frame_height_px",
            value: i64::from(height_px),
            min: 1,
            max: i64::from(MAX_FRAME_DIM_PX),
        });
    }

    let pixels = u64::from(width_px)
        .checked_mul(u64::from(height_px))
        .ok_or(CoreError::CapacityExceeded {
            resource: "frame_pixels",
            limit: MAX_FRAME_BYTES,
        })?;
    let bytes = pixels
        .checked_mul(FRAME_RGBA8_BYTES_PER_PIXEL as u64)
        .ok_or(CoreError::CapacityExceeded {
            resource: "frame_bytes",
            limit: MAX_FRAME_BYTES,
        })?;

    if bytes > MAX_FRAME_BYTES as u64 {
        return Err(CoreError::CapacityExceeded {
            resource: "frame_bytes",
            limit: MAX_FRAME_BYTES,
        });
    }

    usize::try_from(bytes).map_err(|_| CoreError::CapacityExceeded {
        resource: "frame_bytes",
        limit: MAX_FRAME_BYTES,
    })
}

/// Borrowed, validated view over a packed RGBA8 frame.
#[derive(Debug, Clone, Copy)]
pub struct FrameView<'a> {
    width_px: u32,
    height_px: u32,
    rgba8: &'a [u8],
}

impl<'a> FrameView<'a> {
    /// Validates dimensions and payload length, returning a borrowed frame view.
    pub fn try_new(width_px: u32, height_px: u32, rgba8: &'a [u8]) -> Result<Self, CoreError> {
        let expected = rgba8_len_bytes(width_px, height_px)?;
        if rgba8.len() != expected {
            return Err(CoreError::OutOfRange {
                field: "frame_rgba8_len",
                value: i64::try_from(rgba8.len()).unwrap_or(i64::MAX),
                min: i64::try_from(expected).unwrap_or(i64::MAX),
                max: i64::try_from(expected).unwrap_or(i64::MAX),
            });
        }

        Ok(Self {
            width_px,
            height_px,
            rgba8,
        })
    }

    /// Frame width in pixels.
    pub const fn width_px(&self) -> u32 {
        self.width_px
    }

    /// Frame height in pixels.
    pub const fn height_px(&self) -> u32 {
        self.height_px
    }

    /// Packed RGBA8 pixels (`width_px * height_px * 4` bytes).
    pub const fn rgba8(&self) -> &'a [u8] {
        self.rgba8
    }

    /// Payload length in bytes.
    pub const fn byte_len(&self) -> usize {
        self.rgba8.len()
    }
}

/// Owned, validated packed RGBA8 frame produced by capture or filtering.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    width_px: u32,
    height_px: u32,
    rgba8: Vec<u8>,
}

impl CapturedFrame {
    /// Validates dimensions and payload length, taking ownership of `rgba8`.
    pub fn try_new(width_px: u32, height_px: u32, rgba8: Vec<u8>) -> Result<Self, CoreError> {
        let expected = rgba8_len_bytes(width_px, height_px)?;
        if rgba8.len() != expected {
            return Err(CoreError::OutOfRange {
                field: "frame_rgba8_len",
                value: i64::try_from(rgba8.len()).unwrap_or(i64::MAX),
                min: i64::try_from(expected).unwrap_or(i64::MAX),
                max: i64::try_from(expected).unwrap_or(i64::MAX),
            });
        }

        Ok(Self {
            width_px,
            height_px,
            rgba8,
        })
    }

    /// Frame width in pixels.
    pub const fn width_px(&self) -> u32 {
        self.width_px
    }

    /// Frame height in pixels.
    pub const fn height_px(&self) -> u32 {
        self.height_px
    }

    /// Packed RGBA8 pixels (`width_px * height_px * 4` bytes).
    pub fn rgba8(&self) -> &[u8] {
        &self.rgba8
    }

    /// Borrows this frame as a validated [`FrameView`].
    pub fn view(&self) -> FrameView<'_> {
        FrameView {
            width_px: self.width_px,
            height_px: self.height_px,
            rgba8: &self.rgba8,
        }
    }
}

/// Captures one packed RGBA8 frame from a named display output.
pub trait ScreenCapturePort {
    /// Captures the next frame of `id`.
    fn capture_frame(&self, id: &DisplayId) -> Result<CapturedFrame, CoreError>;
}

/// Applies a visual filter chain to a packed RGBA8 frame.
pub trait FrameFilterPort {
    /// Filters `frame`, returning a new validated frame with the same dimensions.
    fn filter_frame(&self, frame: &FrameView<'_>) -> Result<CapturedFrame, CoreError>;
}

/// Presents a packed RGBA8 frame on a named display output.
pub trait FramePresentationPort {
    /// Presents `frame` full-screen on `id`.
    fn present_frame(&self, id: &DisplayId, frame: &FrameView<'_>) -> Result<(), CoreError>;

    /// Removes any frame previously presented on `id`.
    fn clear_frame(&self, id: &DisplayId) -> Result<(), CoreError>;
}

impl<T: ScreenCapturePort + ?Sized> ScreenCapturePort for &T {
    fn capture_frame(&self, id: &DisplayId) -> Result<CapturedFrame, CoreError> {
        (**self).capture_frame(id)
    }
}

impl<T: FrameFilterPort + ?Sized> FrameFilterPort for &T {
    fn filter_frame(&self, frame: &FrameView<'_>) -> Result<CapturedFrame, CoreError> {
        (**self).filter_frame(frame)
    }
}

impl<T: FramePresentationPort + ?Sized> FramePresentationPort for &T {
    fn present_frame(&self, id: &DisplayId, frame: &FrameView<'_>) -> Result<(), CoreError> {
        (**self).present_frame(id, frame)
    }

    fn clear_frame(&self, id: &DisplayId) -> Result<(), CoreError> {
        (**self).clear_frame(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba8_len_matches_packed_shape() {
        assert_eq!(rgba8_len_bytes(1, 1), Ok(4));
        assert_eq!(rgba8_len_bytes(2, 3), Ok(24));
        assert_eq!(rgba8_len_bytes(1920, 1080), Ok(8_294_400));
    }

    #[test]
    fn rgba8_len_rejects_zero_and_oversized_dimensions() {
        assert!(matches!(
            rgba8_len_bytes(0, 1),
            Err(CoreError::OutOfRange {
                field: "frame_width_px",
                ..
            })
        ));
        assert!(matches!(
            rgba8_len_bytes(1, 0),
            Err(CoreError::OutOfRange {
                field: "frame_height_px",
                ..
            })
        ));
        assert!(rgba8_len_bytes(MAX_FRAME_DIM_PX.saturating_add(1), 1).is_err());
        assert!(rgba8_len_bytes(1, MAX_FRAME_DIM_PX.saturating_add(1)).is_err());
    }

    #[test]
    fn rgba8_len_rejects_frames_above_byte_budget() {
        assert!(matches!(
            rgba8_len_bytes(MAX_FRAME_DIM_PX, MAX_FRAME_DIM_PX),
            Err(CoreError::CapacityExceeded {
                resource: "frame_bytes",
                ..
            })
        ));
    }

    #[test]
    fn frame_view_rejects_wrong_payload_length() {
        assert!(FrameView::try_new(2, 2, &[0u8; 15]).is_err());
        assert!(FrameView::try_new(2, 2, &[0u8; 17]).is_err());
        assert!(FrameView::try_new(2, 2, &[0u8; 16]).is_ok());
    }

    #[test]
    fn captured_frame_exposes_validated_payload() {
        let frame = CapturedFrame::try_new(1, 1, vec![1, 2, 3, 255]);
        assert!(frame.is_ok());
        if let Ok(frame) = frame {
            assert_eq!(frame.width_px(), 1);
            assert_eq!(frame.height_px(), 1);
            assert_eq!(frame.rgba8(), &[1, 2, 3, 255]);
            assert_eq!(frame.view().byte_len(), 4);
        }
    }

    #[test]
    fn captured_frame_rejects_wrong_payload_length() {
        assert!(CapturedFrame::try_new(2, 2, vec![0u8; 8]).is_err());
    }
}
