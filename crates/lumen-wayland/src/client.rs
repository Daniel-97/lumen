//! Low-level Wayland Unix socket transport, registry discovery, and FD passing via `rustix`.

use std::collections::{HashSet, VecDeque};
use std::io::IoSlice;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use lumen_core::types::{CoreError, MAX_DISPLAYS};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::{RecvAncillaryBuffer, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, recvmsg, sendmsg};

use crate::wire::{WL_DISPLAY_ID, WireEncoder, WireMessage, WireReader, parse_next_message};

/// Maximum globals buffered during registry enumeration.
pub const MAX_GLOBALS: usize = 256;

/// Maximum events buffered before the caller drains the queue.
pub const MAX_EVENT_QUEUE: usize = 1024;

/// Maximum retries for a zero-timeout `poll` interrupted by a signal.
const MAX_POLL_RETRIES: usize = 4;

/// Maximum simultaneously registered `wl_buffer` objects.
pub const MAX_LIVE_BUFFERS: usize = 256;

/// Maximum retired buffer IDs remembered for release filtering.
pub const MAX_RETIRED_BUFFERS: usize = 512;

/// Maximum bounded read iterations for a single roundtrip sync.
const MAX_ROUNDTRIP_READS: usize = 128;

/// Maximum incoming wire buffer size (`256 KiB`).
const MAX_RECV_BUF_BYTES: usize = 262_144;

/// Discovered Wayland global advertisement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryGlobal {
    /// Numeric global ID.
    pub name: u32,
    /// Protocol interface name.
    pub interface: String,
    /// Advertised interface version.
    pub version: u32,
}

/// Discovered `wl_output` state from Wayland registry + output events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaylandOutputInfo {
    /// Registry global name.
    pub global_name: u32,
    /// Bound `wl_output` client object ID.
    pub object_id: u32,
    /// Output connector name (e.g., `eDP-1`, `DP-1`) if advertised by `wl_output` v4+.
    pub name: Option<String>,
    /// Output description if advertised.
    pub description: Option<String>,
    /// Current pixel width.
    pub width_px: u32,
    /// Current pixel height.
    pub height_px: u32,
    /// Integer scale factor.
    pub scale: i32,
}

/// Buffered Wayland event owned for dispatch.
#[derive(Debug, Clone)]
pub struct OwnedEvent {
    /// Target object ID.
    pub object_id: u32,
    /// Event opcode.
    pub opcode: u16,
    /// Raw event payload bytes.
    pub payload: Vec<u8>,
}

/// Pure-Rust Wayland connection managing object IDs, roundtrips, and `SCM_RIGHTS` FDs.
pub struct WaylandConnection {
    stream: UnixStream,
    encoder: WireEncoder,
    next_id: u32,
    recv_buf: Vec<u8>,
    event_queue: VecDeque<OwnedEvent>,
    live_buffers: HashSet<u32>,
    retired_buffers: VecDeque<u32>,
    /// Advertised globals discovered via `wl_registry`.
    pub globals: Vec<RegistryGlobal>,
    /// Registry object ID (`0` if not bound yet).
    pub registry_id: u32,
}

impl WaylandConnection {
    /// Connects to `$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY` (or absolute `$WAYLAND_DISPLAY`).
    pub fn connect_env() -> Result<Self, CoreError> {
        let socket_path = resolve_wayland_socket_path()?;
        let stream = UnixStream::connect(&socket_path).map_err(|err| CoreError::BackendFailure {
            backend: "wayland",
            detail: format!("failed to connect to {}: {err}", socket_path.display()),
        })?;

        let mut conn = Self {
            stream,
            encoder: WireEncoder::new(),
            next_id: 2,
            recv_buf: Vec::with_capacity(8192),
            event_queue: VecDeque::new(),
            live_buffers: HashSet::new(),
            retired_buffers: VecDeque::new(),
            globals: Vec::new(),
            registry_id: 0,
        };

        let reg_id = conn.alloc_id()?;
        conn.registry_id = reg_id;
        // wl_display::get_registry (opcode 1)
        conn.send_request(WL_DISPLAY_ID, 1, None, |args| args.push_u32(reg_id))?;
        conn.roundtrip()?;
        Ok(conn)
    }

    /// Allocates a fresh client-side Wayland object ID.
    pub fn alloc_id(&mut self) -> Result<u32, CoreError> {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).ok_or(CoreError::CapacityExceeded {
            resource: "wayland_object_ids",
            limit: usize::MAX,
        })?;
        assert!(id >= 2);
        Ok(id)
    }

    /// Finds the first advertised global matching `interface`.
    pub fn find_global(&self, interface: &str) -> Option<&RegistryGlobal> {
        self.globals.iter().find(|g| g.interface == interface)
    }

    /// Binds a global to a newly allocated object ID via `wl_registry::bind` (opcode 0).
    pub fn bind_global(
        &mut self,
        name: u32,
        interface: &str,
        version: u32,
    ) -> Result<u32, CoreError> {
        assert!(self.registry_id >= 2);
        let new_id = self.alloc_id()?;
        let reg_id = self.registry_id;
        self.send_request(reg_id, 0, None, |args| {
            args.push_u32(name)?;
            args.push_str(interface)?;
            args.push_u32(version)?;
            args.push_u32(new_id)
        })?;
        Ok(new_id)
    }

    /// Sends a Wayland request with an optional attached `fd` (`SCM_RIGHTS`).
    pub fn send_request<F>(
        &mut self,
        object_id: u32,
        opcode: u16,
        fd: Option<BorrowedFd<'_>>,
        write_args: F,
    ) -> Result<(), CoreError>
    where
        F: FnOnce(&mut crate::wire::WireArgs<'_>) -> Result<(), CoreError>,
    {
        let packet = self.encoder.encode_message(object_id, opcode, write_args)?;
        let iov = [IoSlice::new(packet)];

        let sent = if let Some(raw_fd) = fd {
            let fds = [raw_fd];
            let mut cmsg_space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let mut ancillary = SendAncillaryBuffer::new(&mut cmsg_space);
            let pushed = ancillary.push(SendAncillaryMessage::ScmRights(&fds));
            assert!(pushed);
            sendmsg(&self.stream, &iov, &mut ancillary, SendFlags::empty())
        } else {
            let mut empty = SendAncillaryBuffer::default();
            sendmsg(&self.stream, &iov, &mut empty, SendFlags::empty())
        }
        .map_err(|err| CoreError::BackendFailure {
            backend: "wayland",
            detail: format!("sendmsg failed: {err}"),
        })?;

        if sent != packet.len() {
            return Err(CoreError::BackendFailure {
                backend: "wayland",
                detail: format!("partial sendmsg ({sent} of {} bytes)", packet.len()),
            });
        }
        Ok(())
    }

    /// Performs a synchronous `wl_display::sync` roundtrip, dispatching core display/registry events.
    pub fn roundtrip(&mut self) -> Result<(), CoreError> {
        let sync_cb_id = self.alloc_id()?;
        // wl_display::sync (opcode 0)
        self.send_request(WL_DISPLAY_ID, 0, None, |args| args.push_u32(sync_cb_id))?;

        let mut done = false;
        for _ in 0..MAX_ROUNDTRIP_READS {
            self.drain_queued_or_read_until_sync(sync_cb_id, &mut done)?;
            if done {
                return Ok(());
            }
        }

        Err(CoreError::BackendFailure {
            backend: "wayland",
            detail: "wayland roundtrip exceeded max read iterations".to_owned(),
        })
    }

    /// Pops buffered non-display/registry events for protocol handlers.
    pub fn pop_event(&mut self) -> Option<OwnedEvent> {
        while let Some(event) = self.event_queue.pop_front() {
            // Drop late wl_buffer.release events for buffers we already destroyed.
            if event.opcode == 0 && self.retired_buffers.contains(&event.object_id) {
                continue;
            }
            return Some(event);
        }
        None
    }

    /// Registers a live `wl_buffer` object ID for release tracking.
    pub fn register_buffer_id(&mut self, buffer_id: u32) -> Result<(), CoreError> {
        if self.live_buffers.len() >= MAX_LIVE_BUFFERS {
            return Err(CoreError::CapacityExceeded {
                resource: "wayland_live_buffers",
                limit: MAX_LIVE_BUFFERS,
            });
        }
        self.live_buffers.insert(buffer_id);
        Ok(())
    }

    /// Marks a destroyed `wl_buffer` so late release events can be discarded.
    pub fn retire_buffer_id(&mut self, buffer_id: u32) {
        self.live_buffers.remove(&buffer_id);
        if self.retired_buffers.len() >= MAX_RETIRED_BUFFERS {
            self.retired_buffers.pop_front();
        }
        self.retired_buffers.push_back(buffer_id);
    }

    /// Puts a previously popped event back at the end of the queue, enforcing [`MAX_EVENT_QUEUE`].
    pub fn requeue_event(&mut self, event: OwnedEvent) -> Result<(), CoreError> {
        if self.event_queue.len() >= MAX_EVENT_QUEUE {
            return Err(CoreError::CapacityExceeded {
                resource: "wayland_event_queue",
                limit: MAX_EVENT_QUEUE,
            });
        }
        self.event_queue.push_back(event);
        Ok(())
    }

    /// Enumerates active `wl_output` objects and collects their names/modes via roundtrip.
    pub fn enumerate_outputs(&mut self) -> Result<Vec<WaylandOutputInfo>, CoreError> {
        let output_globals: Vec<RegistryGlobal> = self
            .globals
            .iter()
            .filter(|g| g.interface == "wl_output")
            .take(MAX_DISPLAYS)
            .cloned()
            .collect();

        let mut outputs = Vec::with_capacity(output_globals.len());
        for global in output_globals {
            let bind_ver = global.version.min(4);
            let obj_id = self.bind_global(global.name, "wl_output", bind_ver)?;
            outputs.push(WaylandOutputInfo {
                global_name: global.name,
                object_id: obj_id,
                name: None,
                description: None,
                width_px: 0,
                height_px: 0,
                scale: 1,
            });
        }

        if !outputs.is_empty() {
            self.roundtrip()?;
            let mut deferred = VecDeque::new();
            while let Some(ev) = self.pop_event() {
                if let Some(out) = outputs.iter_mut().find(|o| o.object_id == ev.object_id) {
                    apply_wl_output_event(out, ev.opcode, &ev.payload)?;
                } else {
                    deferred.push_back(ev);
                }
            }
            self.event_queue.extend(deferred);
        }

        Ok(outputs)
    }

    /// Reads available socket bytes into the internal receive buffer without parsing.
    fn read_into_buffer(&mut self) -> Result<(), CoreError> {
        let mut chunk = [0u8; 8192];
        let mut cmsg_space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
        let mut ancillary = RecvAncillaryBuffer::new(&mut cmsg_space);
        let mut iov = [std::io::IoSliceMut::new(&mut chunk)];

        let res = recvmsg(&self.stream, &mut iov, &mut ancillary, RecvFlags::empty()).map_err(
            |err| {
                if err == rustix::io::Errno::INTR {
                    CoreError::Interrupted {
                        operation: "wayland_recv",
                    }
                } else {
                    CoreError::BackendFailure {
                        backend: "wayland",
                        detail: format!("recvmsg failed: {err}"),
                    }
                }
            },
        )?;

        if res.bytes == 0 {
            return Err(CoreError::BackendFailure {
                backend: "wayland",
                detail: "wayland socket closed by compositor".to_owned(),
            });
        }

        // Explicitly drop any unused received FDs so we never leak descriptors.
        for msg in ancillary.drain() {
            if let rustix::net::RecvAncillaryMessage::ScmRights(fds) = msg {
                for fd in fds {
                    let _: OwnedFd = fd;
                }
            }
        }

        let new_len = self.recv_buf.len().saturating_add(res.bytes);
        if new_len > MAX_RECV_BUF_BYTES {
            return Err(CoreError::CapacityExceeded {
                resource: "wayland_recv_buf",
                limit: MAX_RECV_BUF_BYTES,
            });
        }
        self.recv_buf.extend_from_slice(&chunk[..res.bytes]);
        Ok(())
    }

    /// Reads once from the Wayland socket and dispatches any complete events.
    pub fn read_events_once(&mut self) -> Result<(), CoreError> {
        self.read_into_buffer()?;
        self.parse_buffered_messages(0, &mut false)
    }

    /// Waits up to `timeout_ms` for socket readability, then dispatches one read.
    pub fn read_events_once_timeout(&mut self, timeout_ms: u64) -> Result<(), CoreError> {
        if timeout_ms == 0 {
            return Err(CoreError::OutOfRange {
                field: "wayland_poll_timeout_ms",
                value: 0,
                min: 1,
                max: i64::MAX,
            });
        }

        let timeout_ns = timeout_ms.saturating_mul(1_000_000);
        let tv_sec = i64::try_from(timeout_ns / 1_000_000_000).unwrap_or(i64::MAX);
        let tv_nsec = i64::try_from(timeout_ns % 1_000_000_000).unwrap_or(999_999_999);
        let timeout = Timespec { tv_sec, tv_nsec };

        let mut fds = [PollFd::new(&self.stream, PollFlags::IN)];
        let ready = poll(&mut fds, Some(&timeout)).map_err(|err| {
            if err == rustix::io::Errno::INTR {
                CoreError::Interrupted {
                    operation: "wayland_poll",
                }
            } else {
                CoreError::BackendFailure {
                    backend: "wayland",
                    detail: format!("poll failed: {err}"),
                }
            }
        })?;
        if ready == 0 {
            return Err(CoreError::Timeout {
                operation: "wayland_event",
                timeout_ms,
            });
        }

        self.read_events_once()
    }

    /// Non-blocking readability poll followed by one dispatch read when data is ready.
    pub fn poll_events_once(&mut self) -> Result<bool, CoreError> {
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        for _ in 0..MAX_POLL_RETRIES {
            let mut fds = [PollFd::new(&self.stream, PollFlags::IN)];
            let ready = match poll(&mut fds, Some(&timeout)) {
                Ok(ready) => ready,
                Err(rustix::io::Errno::INTR) => continue,
                Err(err) => {
                    return Err(CoreError::BackendFailure {
                        backend: "wayland",
                        detail: format!("poll failed: {err}"),
                    });
                }
            };
            if ready == 0 {
                return Ok(false);
            }
            self.read_events_once()?;
            return Ok(true);
        }
        Err(CoreError::Interrupted {
            operation: "wayland_poll",
        })
    }

    fn drain_queued_or_read_until_sync(
        &mut self,
        sync_cb_id: u32,
        done: &mut bool,
    ) -> Result<(), CoreError> {
        self.parse_buffered_messages(sync_cb_id, done)?;
        if *done {
            return Ok(());
        }
        self.read_into_buffer()?;
        self.parse_buffered_messages(sync_cb_id, done)
    }

    fn parse_buffered_messages(&mut self, sync_cb_id: u32, done: &mut bool) -> Result<(), CoreError> {
        let mut cursor = 0usize;
        while let Some((msg, consumed)) = parse_next_message(&self.recv_buf[cursor..])? {
            cursor = cursor.saturating_add(consumed);
            if msg.object_id == WL_DISPLAY_ID {
                handle_display_event(&msg)?;
            } else if msg.object_id == self.registry_id {
                handle_registry_event(&mut self.globals, &msg)?;
            } else if sync_cb_id != 0 && msg.object_id == sync_cb_id && msg.opcode == 0 {
                *done = true;
            } else {
                if self.event_queue.len() >= MAX_EVENT_QUEUE {
                    return Err(CoreError::CapacityExceeded {
                        resource: "wayland_event_queue",
                        limit: MAX_EVENT_QUEUE,
                    });
                }
                self.event_queue.push_back(OwnedEvent {
                    object_id: msg.object_id,
                    opcode: msg.opcode,
                    payload: msg.payload.to_vec(),
                });
            }
        }
        if cursor > 0 {
            self.recv_buf.drain(..cursor);
        }
        Ok(())
    }
}

fn handle_registry_event(
    globals: &mut Vec<RegistryGlobal>,
    msg: &WireMessage<'_>,
) -> Result<(), CoreError> {
    match msg.opcode {
        0 => {
            // wl_registry::global(name, interface, version)
            let mut reader = WireReader::new(msg.payload);
            let name = reader.read_u32()?;
            let interface = reader.read_str()?.to_owned();
            let version = reader.read_u32()?;
            if globals.len() < MAX_GLOBALS {
                globals.push(RegistryGlobal {
                    name,
                    interface,
                    version,
                });
            }
        }
        1 => {
            // wl_registry::global_remove(name)
            let mut reader = WireReader::new(msg.payload);
            let name = reader.read_u32()?;
            globals.retain(|g| g.name != name);
        }
        _ => {}
    }
    Ok(())
}

/// Exposes the underlying Wayland stream FD for `poll` / event loops.
impl AsFd for WaylandConnection {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

fn handle_display_event(msg: &WireMessage<'_>) -> Result<(), CoreError> {
    if msg.opcode == 0 {
        let mut reader = WireReader::new(msg.payload);
        let obj_id = reader.read_u32()?;
        let code = reader.read_u32()?;
        let message = reader.read_str()?;
        return Err(CoreError::BackendFailure {
            backend: "wayland",
            detail: format!("wl_display error on obj {obj_id} (code {code}): {message}"),
        });
    }
    Ok(())
}

fn apply_wl_output_event(
    out: &mut WaylandOutputInfo,
    opcode: u16,
    payload: &[u8],
) -> Result<(), CoreError> {
    let mut reader = WireReader::new(payload);
    match opcode {
        1 => {
            // wl_output::mode(flags, width, height, refresh)
            let flags = reader.read_u32()?;
            let width = reader.read_i32()?;
            let height = reader.read_i32()?;
            let _refresh = reader.read_i32()?;
            // Bit 0 (`WL_OUTPUT_MODE_CURRENT`) indicates active mode.
            if (flags & 1) != 0 && width > 0 && height > 0 {
                out.width_px = width as u32;
                out.height_px = height as u32;
            }
        }
        3 => {
            // wl_output::scale(factor)
            let factor = reader.read_i32()?;
            if factor > 0 {
                out.scale = factor;
            }
        }
        4 => {
            // wl_output::name(name)
            let name = reader.read_str()?;
            if !name.is_empty() {
                out.name = Some(name.to_owned());
            }
        }
        5 => {
            // wl_output::description(description)
            let desc = reader.read_str()?;
            if !desc.is_empty() {
                out.description = Some(desc.to_owned());
            }
        }
        _ => {}
    }
    Ok(())
}

fn resolve_wayland_socket_path() -> Result<PathBuf, CoreError> {
    let display = std::env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or(CoreError::Unsupported {
            capability: "WAYLAND_DISPLAY_not_set",
        })?;

    let display_path = PathBuf::from(&display);
    if display_path.is_absolute() {
        return Ok(display_path);
    }

    let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or(CoreError::BackendFailure {
            backend: "wayland",
            detail: "XDG_RUNTIME_DIR is not set".to_owned(),
        })?;

    Ok(PathBuf::from(runtime_dir).join(display_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn roundtrip_parser_recognizes_sync_done_alongside_globals() {
        let Ok((sock_a, _sock_b)) = UnixStream::pair() else {
            return;
        };
        let mut enc = WireEncoder::new();
        let mut raw = Vec::new();

        // 1. wl_registry::global(name=1, interface="wl_output", version=4)
        if let Ok(pkt) = enc.encode_message(2, 0, |args| {
            args.push_u32(1)?;
            args.push_str("wl_output")?;
            args.push_u32(4)
        }) {
            raw.extend_from_slice(pkt);
        }
        // 2. wl_callback::done(callback_data=0) on sync_cb_id = 3
        if let Ok(pkt) = enc.encode_message(3, 0, |args| args.push_u32(0)) {
            raw.extend_from_slice(pkt);
        }

        let mut conn = WaylandConnection {
            stream: sock_a,
            encoder: WireEncoder::new(),
            next_id: 4,
            recv_buf: raw,
            event_queue: VecDeque::new(),
            live_buffers: HashSet::new(),
            retired_buffers: VecDeque::new(),
            globals: Vec::new(),
            registry_id: 2,
        };

        let mut done = false;
        assert!(conn.parse_buffered_messages(3, &mut done).is_ok());
        assert!(done);
        assert_eq!(conn.globals.len(), 1);
        assert_eq!(conn.globals[0].interface, "wl_output");
    }
}
