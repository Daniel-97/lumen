//! Bounded `zwlr_foreign_toplevel_manager_v1` enumeration for window targeting.

use std::collections::HashMap;

use dimmer_core::types::{CoreError, MAX_DISPLAYS};
use crate::client::{OwnedEvent, WaylandConnection};
use crate::wire::WireReader;

/// Hard upper bound on tracked toplevel windows.
pub const MAX_TOPLEVELS: usize = 64;

/// Maximum characters stored from a toplevel title or app id.
pub const MAX_TOPLEVEL_TEXT_CHARS: usize = 256;

/// Maximum outputs tracked for a single toplevel.
pub const MAX_TOPLEVEL_OUTPUTS: usize = MAX_DISPLAYS;

/// Maximum state entries accepted from one `state` event.
pub const MAX_TOPLEVEL_STATES: usize = 16;

/// Maximum unrelated events deferred while enumerating toplevels.
pub const MAX_DEFERRED_EVENTS: usize = 64;

const MANAGER_INTERFACE: &str = "zwlr_foreign_toplevel_manager_v1";
const MANAGER_VERSION: u32 = 3;

/// Snapshot of one foreign toplevel window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToplevelInfo {
    /// Client-side handle object ID usable with capture protocols.
    pub handle_id: u32,
    /// Window title, if advertised.
    pub title: Option<String>,
    /// Application id (Wayland `app_id`), if advertised.
    pub app_id: Option<String>,
    /// True when the toplevel is currently activated.
    pub activated: bool,
    /// Bound `wl_output` object IDs the toplevel is visible on.
    pub output_ids: Vec<u32>,
}

impl ToplevelInfo {
    /// Human-readable `app_id — title` label.
    pub fn label(&self) -> String {
        format!(
            "{} — {}",
            self.app_id.as_deref().unwrap_or("(no app_id)"),
            self.title.as_deref().unwrap_or("(untitled)")
        )
    }

    /// Case-insensitive exact or substring match against app id or title.
    pub fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return false;
        }
        let needle = query.to_ascii_lowercase();
        if let Some(app_id) = self.app_id.as_deref() {
            let lowered = app_id.to_ascii_lowercase();
            if lowered == needle || lowered.contains(&needle) {
                return true;
            }
        }
        if let Some(title) = self.title.as_deref() {
            return title.to_ascii_lowercase().contains(&needle);
        }
        false
    }
}

/// Bound `zwlr_foreign_toplevel_manager_v1` plus its discovered handles.
pub struct WaylandToplevels {
    manager_id: u32,
    manager_version: u32,
    handles: HashMap<u32, ToplevelInfo>,
    finished: bool,
}

impl WaylandToplevels {
    /// Binds the foreign-toplevel manager and performs an initial enumeration.
    pub fn initialize(conn: &mut WaylandConnection) -> Result<Self, CoreError> {
        let global = conn
            .find_global(MANAGER_INTERFACE)
            .ok_or(CoreError::Unsupported {
                capability: MANAGER_INTERFACE,
            })?
            .clone();
        let manager_version = global.version.min(MANAGER_VERSION);
        let manager_id = conn.bind_global(global.name, MANAGER_INTERFACE, manager_version)?;

        let mut manager = Self {
            manager_id,
            manager_version,
            handles: HashMap::new(),
            finished: false,
        };
        manager.refresh(conn)?;
        Ok(manager)
    }

    /// Collects pending toplevel events and returns the current window list.
    pub fn refresh(&mut self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        if self.finished {
            return Ok(());
        }
        conn.roundtrip()?;

        let mut deferred: Vec<OwnedEvent> = Vec::with_capacity(4);
        let mut closed: Vec<u32> = Vec::new();
        while let Some(event) = conn.pop_event() {
            if event.object_id == self.manager_id {
                self.apply_manager_event(event.opcode, &event.payload)?;
                continue;
            }

            let Some(info) = self.handles.get_mut(&event.object_id) else {
                if deferred.len() >= MAX_DEFERRED_EVENTS {
                    return Err(CoreError::CapacityExceeded {
                        resource: "toplevel_deferred_events",
                        limit: MAX_DEFERRED_EVENTS,
                    });
                }
                deferred.push(event);
                continue;
            };

            match apply_handle_event(info, event.opcode, &event.payload)? {
                HandleEvent::Updated => {}
                HandleEvent::Closed => closed.push(event.object_id),
            }
        }

        for handle_id in closed {
            self.handles.remove(&handle_id);
        }
        for event in deferred {
            conn.requeue_event(event)?;
        }
        Ok(())
    }

    /// Returns a label-sorted snapshot of currently tracked toplevels.
    pub fn list(&self) -> Vec<ToplevelInfo> {
        let mut windows: Vec<ToplevelInfo> = self.handles.values().cloned().collect();
        windows.sort_by_key(ToplevelInfo::label);
        windows
    }

    /// Finds the best case-insensitive match for `query`.
    pub fn find(&self, query: &str) -> Option<ToplevelInfo> {
        if query.is_empty() {
            return None;
        }
        let mut windows: Vec<&ToplevelInfo> = self.handles.values().collect();
        windows.sort_by_key(|info| info.label());

        if let Some(info) = windows.iter().find(|info| {
            info.app_id
                .as_deref()
                .is_some_and(|app_id| app_id.eq_ignore_ascii_case(query))
        }) {
            return Some((*info).clone());
        }
        if let Some(info) = windows.iter().find(|info| {
            info.title
                .as_deref()
                .is_some_and(|title| title.eq_ignore_ascii_case(query))
        }) {
            return Some((*info).clone());
        }
        windows
            .into_iter()
            .find(|info| info.matches(query))
            .cloned()
    }

    /// Returns true when the compositor stopped sending toplevel events.
    pub const fn is_finished(&self) -> bool {
        self.finished
    }

    /// Returns the bound manager protocol version.
    pub const fn manager_version(&self) -> u32 {
        self.manager_version
    }

    /// Stops the manager and destroys known handles.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        for handle_id in self.handles.keys() {
            // zwlr_foreign_toplevel_handle_v1::destroy (opcode 7)
            conn.send_request(*handle_id, 7, None, |_args| Ok(()))?;
        }
        if !self.finished {
            // zwlr_foreign_toplevel_manager_v1::stop (opcode 0)
            conn.send_request(self.manager_id, 0, None, |_args| Ok(()))?;
        }
        Ok(())
    }

    fn apply_manager_event(&mut self, opcode: u16, payload: &[u8]) -> Result<(), CoreError> {
        match opcode {
            0 => {
                let handle_id = WireReader::new(payload).read_u32()?;
                if self.handles.len() >= MAX_TOPLEVELS {
                    return Err(CoreError::CapacityExceeded {
                        resource: "toplevels",
                        limit: MAX_TOPLEVELS,
                    });
                }
                let info = ToplevelInfo {
                    handle_id,
                    title: None,
                    app_id: None,
                    activated: false,
                    output_ids: Vec::with_capacity(2),
                };
                self.handles.insert(handle_id, info);
            }
            1 => {
                self.finished = true;
            }
            _ => {}
        }
        Ok(())
    }
}

enum HandleEvent {
    Updated,
    Closed,
}

fn apply_handle_event(
    info: &mut ToplevelInfo,
    opcode: u16,
    payload: &[u8],
) -> Result<HandleEvent, CoreError> {
    let mut reader = WireReader::new(payload);
    match opcode {
        0 => {
            info.title = Some(bounded_text(reader.read_str()?));
        }
        1 => {
            info.app_id = Some(bounded_text(reader.read_str()?));
        }
        2 => {
            let output_id = reader.read_u32()?;
            if !info.output_ids.contains(&output_id) && info.output_ids.len() < MAX_TOPLEVEL_OUTPUTS {
                info.output_ids.push(output_id);
            }
        }
        3 => {
            let output_id = reader.read_u32()?;
            info.output_ids.retain(|id| *id != output_id);
        }
        4 => {
            info.activated = parse_state_activated(&mut reader)?;
        }
        5 => {}
        6 => return Ok(HandleEvent::Closed),
        7 => {}
        _ => {}
    }
    Ok(HandleEvent::Updated)
}

fn parse_state_activated(reader: &mut WireReader<'_>) -> Result<bool, CoreError> {
    let byte_len = usize::try_from(reader.read_u32()?).unwrap_or(usize::MAX);
    if !byte_len.is_multiple_of(4) {
        return Err(CoreError::BackendFailure {
            backend: "foreign_toplevel",
            detail: "state array length is not u32-aligned".to_owned(),
        });
    }

    let count = byte_len / 4;
    if count > MAX_TOPLEVEL_STATES {
        return Err(CoreError::CapacityExceeded {
            resource: "toplevel_states",
            limit: MAX_TOPLEVEL_STATES,
        });
    }

    let mut activated = false;
    for _ in 0..count {
        let state = reader.read_u32()?;
        if state == 2 {
            activated = true;
        }
    }
    Ok(activated)
}

fn bounded_text(value: &str) -> String {
    value.chars().take(MAX_TOPLEVEL_TEXT_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_bytes(values: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(values.len().saturating_mul(4));
        for value in values {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        bytes
    }

    fn string_bytes(value: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        let len_with_nul = value.len().saturating_add(1);
        let padded_len = (len_with_nul.saturating_add(3)) & !3;
        bytes.extend_from_slice(&u32::try_from(len_with_nul).unwrap_or(u32::MAX).to_ne_bytes());
        bytes.extend_from_slice(value.as_bytes());
        bytes.push(0);
        bytes.resize(
            bytes.len().saturating_add(padded_len.saturating_sub(len_with_nul)),
            0,
        );
        bytes
    }

    fn sample_info() -> ToplevelInfo {
        ToplevelInfo {
            handle_id: 42,
            title: Some("Documentation".to_owned()),
            app_id: Some("firefox".to_owned()),
            activated: false,
            output_ids: Vec::new(),
        }
    }

    #[test]
    fn applies_title_app_id_and_states() {
        let mut info = sample_info();
        let title = string_bytes("Nuovo titolo");
        assert!(matches!(
            apply_handle_event(&mut info, 0, &title),
            Ok(HandleEvent::Updated)
        ));
        assert_eq!(info.title.as_deref(), Some("Nuovo titolo"));

        let app_id = string_bytes("org.example.App");
        assert!(matches!(
            apply_handle_event(&mut info, 1, &app_id),
            Ok(HandleEvent::Updated)
        ));
        assert_eq!(info.app_id.as_deref(), Some("org.example.App"));

        let states = u32_bytes(&[8, 2, 3]);
        assert!(matches!(
            apply_handle_event(&mut info, 4, &states),
            Ok(HandleEvent::Updated)
        ));
        assert!(info.activated);
    }

    #[test]
    fn tracks_output_enter_and_leave() {
        let mut info = sample_info();
        assert!(apply_handle_event(&mut info, 2, &u32_bytes(&[7])).is_ok());
        assert_eq!(info.output_ids, vec![7]);
        assert!(apply_handle_event(&mut info, 3, &u32_bytes(&[7])).is_ok());
        assert!(info.output_ids.is_empty());
    }

    #[test]
    fn closed_event_is_reported() {
        let mut info = sample_info();
        assert!(matches!(
            apply_handle_event(&mut info, 6, &[]),
            Ok(HandleEvent::Closed)
        ));
    }

    #[test]
    fn query_matches_app_id_and_title_case_insensitively() {
        let info = sample_info();
        assert!(info.matches("FIREFOX"));
        assert!(info.matches("document"));
        assert!(!info.matches("terminal"));
        assert!(!info.matches(""));
    }

    #[test]
    fn text_is_bounded() {
        let long = "x".repeat(MAX_TOPLEVEL_TEXT_CHARS.saturating_add(100));
        assert_eq!(
            bounded_text(&long).chars().count(),
            MAX_TOPLEVEL_TEXT_CHARS
        );
    }

    #[test]
    fn malformed_state_array_is_rejected() {
        let payload = u32_bytes(&[3]);
        assert!(parse_state_activated(&mut WireReader::new(&payload)).is_err());
    }
}
