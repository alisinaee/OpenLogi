//! Unified OpenLogi JSON-RPC 2.0 (`2025-06-18`) MCP server protocol covering
//! Devices, Workspaces, Clipboard, and Config with a fail-closed `confirm: true`
//! safety gate for window-moving or destructive operations.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// MCP protocol version advertised during `initialize`.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// Declarative specification of one tool exposed by `openlogi mcp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct McpToolSpec {
    /// MCP tool identifier.
    pub name: &'static str,
    /// Human-readable description shown to AI agents.
    pub description: &'static str,
    /// Whether invoking this tool mutates persistent state or desktop windows.
    pub mutates: bool,
    /// Whether invoking this tool rearranges live desktop windows.
    pub touches_windows: bool,
}

impl McpToolSpec {
    /// Whether callers must pass `"confirm": true` before execution is allowed.
    #[must_use]
    pub const fn requires_confirmation(self) -> bool {
        self.mutates || self.touches_windows
    }
}

/// Unified OpenLogi MCP tool catalog (Devices, Config, Clipboard, Workspaces).
pub const ALL_MCP_TOOLS: &[McpToolSpec] = &[
    McpToolSpec {
        name: "agent_guide",
        description: "Return OpenLogi CLI & MCP usage guide, safety rules, and exit codes.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "openlogi_devices_list",
        description: "List connected Logitech HID++ devices and battery/DPI state.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "openlogi_config_get",
        description: "Read current OpenLogi configuration as JSON.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "openlogi_clipboard_list",
        description: "List recent clipboard history previews (no secret/password contents).",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_status",
        description: "Read Accessibility, SkyLight health, connected displays, and saved profile count.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_spaces",
        description: "List live macOS Spaces per display in Mission Control order.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_windows",
        description: "List live open windows with AX titles, frames, and Space IDs.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_profile_list",
        description: "List all saved Workspace profiles.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_profile_show",
        description: "Show full JSON for a saved Workspace profile by name or UUID.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_plan",
        description: "Build a read-only dry-run restore plan for a saved Workspace profile.",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_verify",
        description: "Compare a saved Workspace profile against live windows (read-only).",
        mutates: false,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_capture",
        description: "Capture live windows into a new saved Workspace profile. Requires confirm: true.",
        mutates: true,
        touches_windows: false,
    },
    McpToolSpec {
        name: "workspace_run",
        description: "Restore a saved Workspace profile on the live desktop. Requires confirm: true.",
        mutates: true,
        touches_windows: true,
    },
    McpToolSpec {
        name: "workspace_profile_delete",
        description: "Soft-delete a saved Workspace profile to trash. Requires confirm: true.",
        mutates: true,
        touches_windows: false,
    },
];

/// Outcome returned by the host CLI runner when executing an approved MCP tool.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolExecResult {
    /// True when the underlying command failed.
    pub is_error: bool,
    /// Text or JSON payload returned to the MCP client.
    pub content: String,
}

/// Process one JSON-RPC 2.0 request line. Returns `None` for notifications that
/// expect no response (`notifications/initialized`).
pub fn handle_jsonrpc_line(
    line: &str,
    mut runner: impl FnMut(&str, &Value) -> ToolExecResult,
) -> Option<String> {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(
                json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                })
                .to_string(),
            );
        }
    };

    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned();

    if method == "notifications/initialized" || id.is_none() {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    let response = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "openlogi",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }
        }),
        "tools/list" => {
            let tools: Vec<Value> = ALL_MCP_TOOLS
                .iter()
                .map(|t| {
                    let mut props = serde_json::Map::new();
                    if t.requires_confirmation() {
                        props.insert(
                            "confirm".to_owned(),
                            json!({
                                "type": "boolean",
                                "description": "Must be true to approve mutating or window-moving operations."
                            }),
                        );
                    }
                    props.insert(
                        "profile".to_owned(),
                        json!({ "type": "string", "description": "Optional profile name or UUID." }),
                    );
                    props.insert(
                        "name".to_owned(),
                        json!({ "type": "string", "description": "Optional name for capture." }),
                    );
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "inputSchema": {
                            "type": "object",
                            "properties": props
                        }
                    })
                })
                .collect();
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tools }
            })
        }
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            return Some(handle_tools_call(&id, &params, &mut runner).to_string());
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not found: {other}") }
        }),
    };

    Some(response.to_string())
}

fn handle_tools_call(
    id: &Value,
    params: &Value,
    runner: &mut impl FnMut(&str, &Value) -> ToolExecResult,
) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let Some(spec) = ALL_MCP_TOOLS.iter().find(|t| t.name == name) else {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "isError": true,
                "content": [{ "type": "text", "text": format!("unknown tool '{name}'") }]
            }
        });
    };

    if name == "agent_guide" {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "isError": false,
                "content": [{
                    "type": "text",
                    "text": "OpenLogi unified MCP server: read-only tools run immediately; window-moving or mutating tools (workspace_run, workspace_capture, workspace_profile_delete) require confirm: true."
                }]
            }
        });
    }

    if spec.requires_confirmation() {
        let confirmed = args
            .get("confirm")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !confirmed {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "isError": true,
                    "content": [{
                        "type": "text",
                        "text": format!("Refused '{name}': pass confirm: true after obtaining user approval.")
                    }]
                }
            });
        }
    }

    let exec = runner(name, &args);
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "isError": exec.is_error,
            "content": [{ "type": "text", "text": exec.content }]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_and_tools_list_advertise_unified_openlogi_tools() {
        let init = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
            |_, _| unreachable!(),
        )
        .expect("init response");
        assert!(init.contains(MCP_PROTOCOL_VERSION));

        let list = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            |_, _| unreachable!(),
        )
        .expect("tools/list response");
        assert!(list.contains("openlogi_devices_list"));
        assert!(list.contains("openlogi_clipboard_list"));
        assert!(list.contains("workspace_run"));
    }

    #[test]
    fn unconfirmed_workspace_run_is_refused_without_invoking_runner() {
        let mut called = false;
        let resp = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"workspace_run","arguments":{"profile":"Coding"}}}"#,
            |_, _| {
                called = true;
                ToolExecResult {
                    is_error: false,
                    content: "ok".into(),
                }
            },
        )
        .expect("response");
        assert!(!called);
        assert!(resp.contains(r#""isError":true"#));
    }

    #[test]
    fn confirmed_workspace_run_and_readonly_list_dispatch_cleanly() {
        let mut called_with = String::new();
        let resp = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"workspace_run","arguments":{"profile":"Coding","confirm":true}}}"#,
            |name, _| {
                called_with = name.to_owned();
                ToolExecResult {
                    is_error: false,
                    content: "restored".into(),
                }
            },
        )
        .expect("response");
        assert_eq!(called_with, "workspace_run");
        assert!(resp.contains(r#""isError":false"#));

        let ro = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"workspace_profile_list","arguments":{}}}"#,
            |_, _| ToolExecResult {
                is_error: false,
                content: "[]".into(),
            },
        )
        .expect("read-only response");
        assert!(ro.contains(r#""isError":false"#));
    }
}
