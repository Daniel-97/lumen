//! Bounded `ext_foreign_toplevel_list_v1` enumeration for portable capture.

use std::collections::HashMap;

use dimmer_core::types::CoreError;

use crate::client::{OwnedEvent, WaylandConnection};
use crate::wire::WireReader;

/// Hard upper bound on tracked ext toplevels.
pub const MAX_EXT_TOPLEVELS: usize = 64;

/// Maximum characters stored from a title, app id or identifier.
pub const MAX_EXT_TOPLEVEL_TEXT_CHARS: usize = 256;

/// Maximum unrelated events deferred while refreshing.
pub const MAX_EXT_DEFERRED_EVENTS: usize = 64;

const LIST_INTERFACE: &str = "ext_foreign_toplevel_list_v1";

/// Snapshot of one `ext_foreign_toplevel_handle_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtToplevelInfo {
    /// Client-side handle object ID.
    pub handle_id: u32,
    /// Stable compositor identifier, when advertised.
    pub identifier: Option<String>,
    /// Window title.
    pub title: Option<String>,
    /// Application id.
    pub app_id: Option<String>,
}

impl ExtToplevelInfo {
    /// Human-readable `app_id — title` label.
    pub fn label(&self) -> String {
        format!(
            "{} — {}",
            self.app_id.as_deref().unwrap_or("(no app_id)"),
            self.title.as_deref().unwrap_or("(untitled)")
        )
    }

    /// Case-insensitive match against identifier, app id or title.
    pub fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return false;
        }
        let needle = query.to_ascii_lowercase();
        self.identifier
            .as_deref()
            .is_some_and(|value| value.to_ascii_lowercase().contains(&needle))
            || self
                .app_id
                .as_deref()
                .is_some_and(|value| value.to_ascii_lowercase().contains(&needle))
            || self
                .title
                .as_deref()
                .is_some_and(|value| value.to_ascii_lowercase().contains(&needle))
    }
}

/// Bound `ext_foreign_toplevel_list_v1` plus its handles.
pub struct WaylandExtToplevels {
    list_id: u32,
    handles: HashMap<u32, ExtToplevelInfo>,
    finished: bool,
}

impl WaylandExtToplevels {
    /// Binds the list and performs an initial enumeration.
    pub fn initialize(conn: &mut WaylandConnection) -> Result<Self, CoreError> {
        let global = conn
            .find_global(LIST_INTERFACE)
            .ok_or(CoreError::Unsupported {
                capability: LIST_INTERFACE,
            })?
            .clone();
        let list_id = conn.bind_global(global.name, LIST_INTERFACE, global.version.min(1))?;

        let mut list = Self {
            list_id,
            handles: HashMap::new(),
            finished: false,
        };
        list.refresh(conn)?;
        Ok(list)
    }

    /// Refreshes the handle list.
    pub fn refresh(&mut self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        if self.finished {
            return Ok(());
        }
        conn.roundtrip()?;

        let mut deferred: Vec<OwnedEvent> = Vec::with_capacity(4);
        let mut closed: Vec<u32> = Vec::new();
        while let Some(event) = conn.pop_event() {
            if event.object_id == self.list_id {
                match event.opcode {
                    0 => {
                        let handle_id = WireReader::new(&event.payload).read_u32()?;
                        if self.handles.len() >= MAX_EXT_TOPLEVELS {
                            return Err(CoreError::CapacityExceeded {
                                resource: "ext_toplevels",
                                limit: MAX_EXT_TOPLEVELS,
                            });
                        }
                        self.handles.insert(
                            handle_id,
                            ExtToplevelInfo {
                                handle_id,
                                identifier: None,
                                title: None,
                                app_id: None,
                            },
                        );
                    }
                    1 => self.finished = true,
                    _ => {}
                }
                continue;
            }

            let Some(info) = self.handles.get_mut(&event.object_id) else {
                if deferred.len() >= MAX_EXT_DEFERRED_EVENTS {
                    return Err(CoreError::CapacityExceeded {
                        resource: "ext_toplevel_deferred_events",
                        limit: MAX_EXT_DEFERRED_EVENTS,
                    });
                }
                deferred.push(event);
                continue;
            };

            if apply_handle_event(info, event.opcode, &event.payload)? {
                closed.push(event.object_id);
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

    /// Returns a label-sorted snapshot.
    pub fn list(&self) -> Vec<ExtToplevelInfo> {
        let mut handles: Vec<ExtToplevelInfo> = self.handles.values().cloned().collect();
        handles.sort_by_key(ExtToplevelInfo::label);
        handles
    }

    /// Finds a handle by identifier, app id or title.
    pub fn find(&self, query: &str) -> Option<ExtToplevelInfo> {
        let mut handles: Vec<&ExtToplevelInfo> = self.handles.values().collect();
        handles.sort_by_key(|info| info.label());

        handles
            .iter()
            .find(|info| {
                info.identifier
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case(query))
            })
            .or_else(|| {
                handles.iter().find(|info| {
                    info.app_id
                        .as_deref()
                        .is_some_and(|value| value.eq_ignore_ascii_case(query))
                })
            })
            .or_else(|| {
                handles.iter().find(|info| {
                    info.title
                        .as_deref()
                        .is_some_and(|value| value.eq_ignore_ascii_case(query))
                })
            })
            .or_else(|| handles.iter().find(|info| info.matches(query)))
            .map(|info| (*info).clone())
    }

    /// Returns the number of tracked handles.
    pub fn len(&self) -> usize {
        self.handles.len()
    }

    /// Returns true when no handles are tracked.
    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }

    /// Destroys known handles and stops the list.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        for handle_id in self.handles.keys() {
            // ext_foreign_toplevel_handle_v1::destroy (opcode 0)
            conn.send_request(*handle_id, 0, None, |_args| Ok(()))?;
        }
        if !self.finished {
            // ext_foreign_toplevel_list_v1::stop (opcode 0)
            conn.send_request(self.list_id, 0, None, |_args| Ok(()))?;
        }
        // ext_foreign_toplevel_list_v1::destroy (opcode 1)
        conn.send_request(self.list_id, 1, None, |_args| Ok(()))
    }
}

fn apply_handle_event(
    info: &mut ExtToplevelInfo,
    opcode: u16,
    payload: &[u8],
) -> Result<bool, CoreError> {
    let mut reader = WireReader::new(payload);
    match opcode {
        0 => return Ok(true),
        1 => {}
        2 => info.title = Some(bounded_text(reader.read_str()?)),
        3 => info.app_id = Some(bounded_text(reader.read_str()?)),
        4 => info.identifier = Some(bounded_text(reader.read_str()?)),
        _ => {}
    }
    Ok(false)
}

fn bounded_text(value: &str) -> String {
    value.chars().take(MAX_EXT_TOPLEVEL_TEXT_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn sample() -> ExtToplevelInfo {
        ExtToplevelInfo {
            handle_id: 7,
            identifier: None,
            title: None,
            app_id: None,
        }
    }

    #[test]
    fn parses_title_app_id_and_identifier() {
        let mut info = sample();
        assert!(!apply_handle_event(&mut info, 2, &string_bytes("Docs")).unwrap_or(true));
        assert!(!apply_handle_event(&mut info, 3, &string_bytes("firefox")).unwrap_or(true));
        assert!(!apply_handle_event(&mut info, 4, &string_bytes("id-1")).unwrap_or(true));
        assert_eq!(info.title.as_deref(), Some("Docs"));
        assert_eq!(info.app_id.as_deref(), Some("firefox"));
        assert_eq!(info.identifier.as_deref(), Some("id-1"));
        assert!(info.matches("FIREFOX"));
    }

    #[test]
    fn closed_event_is_reported() {
        let mut info = sample();
        assert!(apply_handle_event(&mut info, 0, &[]).unwrap_or(false));
    }
}
