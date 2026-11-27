//! Bounded Wayland binary wire protocol encoder/decoder (TigerStyle).

use dimmer_core::types::CoreError;

/// Maximum single Wayland message payload size in bytes (`64 KiB`).
pub const MAX_WIRE_MESSAGE_BYTES: usize = 65_536;

/// Wayland header size in bytes (`object_id: u32` + `size_and_opcode: u32`).
pub const WIRE_HEADER_BYTES: usize = 8;

/// Pre-allocated object ID for `wl_display`.
pub const WL_DISPLAY_ID: u32 = 1;

/// Encodes Wayland request packets with explicit size bounds and 4-byte alignment.
#[derive(Debug, Clone)]
pub struct WireEncoder {
    buf: Vec<u8>,
}

impl Default for WireEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl WireEncoder {
    /// Creates an empty wire encoder.
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(256),
        }
    }

    /// Encodes a complete Wayland request header and writes payload via `write_args`.
    pub fn encode_message<F>(
        &mut self,
        object_id: u32,
        opcode: u16,
        write_args: F,
    ) -> Result<&[u8], CoreError>
    where
        F: FnOnce(&mut WireArgs<'_>) -> Result<(), CoreError>,
    {
        assert!(object_id > 0);
        self.buf.clear();
        self.buf.extend_from_slice(&object_id.to_ne_bytes());
        self.buf.extend_from_slice(&[0u8; 4]); // placeholder for size_and_opcode

        {
            let mut args = WireArgs { buf: &mut self.buf };
            write_args(&mut args)?;
        }

        let total_len = self.buf.len();
        if !(WIRE_HEADER_BYTES..=MAX_WIRE_MESSAGE_BYTES).contains(&total_len) {
            return Err(CoreError::OutOfRange {
                field: "wayland_wire_message_bytes",
                value: total_len as i64,
                min: WIRE_HEADER_BYTES as i64,
                max: MAX_WIRE_MESSAGE_BYTES as i64,
            });
        }
        assert_eq!(total_len % 4, 0);

        let size_and_opcode = ((total_len as u32) << 16) | u32::from(opcode);
        self.buf[4..8].copy_from_slice(&size_and_opcode.to_ne_bytes());
        Ok(&self.buf)
    }
}

/// Argument writer passed to [`WireEncoder::encode_message`].
pub struct WireArgs<'a> {
    buf: &'a mut Vec<u8>,
}

impl WireArgs<'_> {
    /// Appends a `u32` (`uint`, `object`, or `new_id`).
    pub fn push_u32(&mut self, value: u32) -> Result<(), CoreError> {
        self.ensure_room(4)?;
        self.buf.extend_from_slice(&value.to_ne_bytes());
        Ok(())
    }

    /// Appends an `i32` (`int` or `fixed`).
    pub fn push_i32(&mut self, value: i32) -> Result<(), CoreError> {
        self.ensure_room(4)?;
        self.buf.extend_from_slice(&value.to_ne_bytes());
        Ok(())
    }

    /// Appends a Wayland NUL-terminated string padded to a 4-byte boundary.
    pub fn push_str(&mut self, value: &str) -> Result<(), CoreError> {
        let len_with_nul = value.len().saturating_add(1);
        let padded_len = (len_with_nul.saturating_add(3)) & !3usize;
        self.ensure_room(4usize.saturating_add(padded_len))?;

        let len_u32 = u32::try_from(len_with_nul).map_err(|_| CoreError::OutOfRange {
            field: "wayland_str_len",
            value: len_with_nul as i64,
            min: 1,
            max: i64::from(u32::MAX),
        })?;
        self.buf.extend_from_slice(&len_u32.to_ne_bytes());
        self.buf.extend_from_slice(value.as_bytes());
        self.buf.push(0);

        let pad_bytes = padded_len.saturating_sub(len_with_nul);
        for _ in 0..pad_bytes {
            self.buf.push(0);
        }
        Ok(())
    }

    fn ensure_room(&self, extra: usize) -> Result<(), CoreError> {
        let projected = self.buf.len().saturating_add(extra);
        if projected > MAX_WIRE_MESSAGE_BYTES {
            return Err(CoreError::CapacityExceeded {
                resource: "wayland_wire_message",
                limit: MAX_WIRE_MESSAGE_BYTES,
            });
        }
        Ok(())
    }
}

/// Decoded Wayland event header + payload slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireMessage<'a> {
    /// Target object ID.
    pub object_id: u32,
    /// Event opcode.
    pub opcode: u16,
    /// Payload bytes after the 8-byte header.
    pub payload: &'a [u8],
}

/// Parses a single Wayland event from `bytes`, returning `(message, bytes_consumed)` if complete.
pub fn parse_next_message(bytes: &[u8]) -> Result<Option<(WireMessage<'_>, usize)>, CoreError> {
    if bytes.len() < WIRE_HEADER_BYTES {
        return Ok(None);
    }

    let object_id = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let size_and_opcode = u32::from_ne_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let msg_len = (size_and_opcode >> 16) as usize;
    let opcode = (size_and_opcode & 0xFFFF) as u16;

    if !(WIRE_HEADER_BYTES..=MAX_WIRE_MESSAGE_BYTES).contains(&msg_len) {
        return Err(CoreError::OutOfRange {
            field: "wayland_event_len",
            value: msg_len as i64,
            min: WIRE_HEADER_BYTES as i64,
            max: MAX_WIRE_MESSAGE_BYTES as i64,
        });
    }
    if !msg_len.is_multiple_of(4) {
        return Err(CoreError::BackendFailure {
            backend: "wayland_wire",
            detail: format!("unaligned wayland message length: {msg_len}"),
        });
    }
    if bytes.len() < msg_len {
        return Ok(None);
    }

    Ok(Some((
        WireMessage {
            object_id,
            opcode,
            payload: &bytes[WIRE_HEADER_BYTES..msg_len],
        },
        msg_len,
    )))
}

/// Cursor for safely decoding Wayland event payload fields without panicking.
pub struct WireReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> WireReader<'a> {
    /// Creates a new payload reader.
    pub const fn new(payload: &'a [u8]) -> Self {
        Self { bytes: payload, offset: 0 }
    }

    /// Reads the next `u32` field.
    pub fn read_u32(&mut self) -> Result<u32, CoreError> {
        let end = self.offset.saturating_add(4);
        if end > self.bytes.len() {
            return Err(CoreError::BackendFailure {
                backend: "wayland_wire",
                detail: "unexpected EOF reading u32".to_owned(),
            });
        }
        let val = u32::from_ne_bytes([
            self.bytes[self.offset],
            self.bytes[self.offset.saturating_add(1)],
            self.bytes[self.offset.saturating_add(2)],
            self.bytes[self.offset.saturating_add(3)],
        ]);
        self.offset = end;
        Ok(val)
    }

    /// Reads the next `i32` field.
    pub fn read_i32(&mut self) -> Result<i32, CoreError> {
        let raw = self.read_u32()?;
        Ok(i32::from_ne_bytes(raw.to_ne_bytes()))
    }

    /// Reads the next Wayland NUL-terminated, 4-byte-padded string.
    pub fn read_str(&mut self) -> Result<&'a str, CoreError> {
        let len_with_nul = self.read_u32()? as usize;
        if len_with_nul == 0 {
            return Ok("");
        }
        let padded_len = (len_with_nul.saturating_add(3)) & !3usize;
        let end = self.offset.saturating_add(padded_len);
        if end > self.bytes.len() {
            return Err(CoreError::BackendFailure {
                backend: "wayland_wire",
                detail: "unexpected EOF reading string".to_owned(),
            });
        }
        let str_slice = &self.bytes[self.offset..self.offset.saturating_add(len_with_nul.saturating_sub(1))];
        self.offset = end;
        std::str::from_utf8(str_slice).map_err(|err| CoreError::BackendFailure {
            backend: "wayland_wire",
            detail: format!("invalid utf8 in wayland string: {err}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_registry_bind_roundtrip() {
        let mut enc = WireEncoder::new();
        let encoded = enc.encode_message(2, 0, |args| {
            args.push_u32(7)?;
            args.push_str("wl_output")?;
            args.push_u32(4)?;
            args.push_u32(3)
        });
        assert!(encoded.is_ok());
        if let Ok(bytes) = encoded {
            assert_eq!(bytes.len() % 4, 0);
            let parsed = parse_next_message(bytes);
            assert!(parsed.is_ok());
            if let Ok(Some((msg, consumed))) = parsed {
                assert_eq!(consumed, bytes.len());
                assert_eq!(msg.object_id, 2);
                assert_eq!(msg.opcode, 0);
                let mut reader = WireReader::new(msg.payload);
                assert_eq!(reader.read_u32(), Ok(7));
                assert_eq!(reader.read_str(), Ok("wl_output"));
                assert_eq!(reader.read_u32(), Ok(4));
                assert_eq!(reader.read_u32(), Ok(3));
            }
        }
    }
}
