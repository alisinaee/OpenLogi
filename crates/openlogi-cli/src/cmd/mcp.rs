//! Unified `openlogi mcp` stdio JSON-RPC 2.0 server command.

use std::io::{self, BufRead as _, Write as _};
use std::process::{Command, ExitCode};

use anyhow::Result;
use openlogi_workspaces_core::mcp::{ToolExecResult, handle_jsonrpc_line};
use serde_json::Value;

/// Run the stdio JSON-RPC 2.0 MCP server until stdin closes.
pub fn run() -> Result<ExitCode> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(reply) = handle_jsonrpc_line(trimmed, dispatch_tool) {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn dispatch_tool(name: &str, args: &Value) -> ToolExecResult {
    let Ok(exe) = std::env::current_exe() else {
        return ToolExecResult {
            is_error: true,
            content: "could not resolve openlogi executable path".to_owned(),
        };
    };
    let cli_args = match build_cli_args(name, args) {
        Ok(a) => a,
        Err(msg) => {
            return ToolExecResult {
                is_error: true,
                content: msg,
            };
        }
    };
    match Command::new(exe).args(&cli_args).output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            let text = if stdout.is_empty() { stderr } else { stdout };
            ToolExecResult {
                is_error: !out.status.success(),
                content: text,
            }
        }
        Err(e) => ToolExecResult {
            is_error: true,
            content: format!("failed to invoke openlogi CLI: {e}"),
        },
    }
}

fn build_cli_args(name: &str, args: &Value) -> Result<Vec<String>, String> {
    let profile = || {
        args.get("profile")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let out = match name {
        "openlogi_devices_list" => vec!["list".into(), "--json".into()],
        "openlogi_config_get" => vec!["config".into(), "get".into()],
        "openlogi_clipboard_list" => vec!["clipboard".into(), "list".into()],
        "workspace_status" => vec!["workspace".into(), "--json".into(), "status".into()],
        "workspace_spaces" => vec!["workspace".into(), "--json".into(), "spaces".into()],
        "workspace_windows" => vec!["workspace".into(), "--json".into(), "windows".into()],
        "workspace_profile_list" => vec![
            "workspace".into(),
            "--json".into(),
            "profile".into(),
            "list".into(),
        ],
        "workspace_profile_show" => vec![
            "workspace".into(),
            "--json".into(),
            "profile".into(),
            "show".into(),
            profile(),
        ],
        "workspace_plan" => vec![
            "workspace".into(),
            "--json".into(),
            "plan".into(),
            profile(),
        ],
        "workspace_verify" => vec![
            "workspace".into(),
            "--json".into(),
            "verify".into(),
            profile(),
        ],
        "workspace_capture" => {
            let n = args
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Captured Workspace")
                .to_owned();
            vec!["workspace".into(), "--json".into(), "capture".into(), n]
        }
        "workspace_run" => vec!["workspace".into(), "--json".into(), "run".into(), profile()],
        "workspace_profile_delete" => vec![
            "workspace".into(),
            "--json".into(),
            "profile".into(),
            "delete".into(),
            profile(),
            "--yes".into(),
        ],
        other => return Err(format!("unsupported tool: {other}")),
    };
    Ok(out)
}
