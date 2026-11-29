//! Non-destructive Claude Code / Claude Desktop MCP configuration installer.
//!
//! Preserves every unrelated JSON key and MCP server verbatim and writes atomically.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use atomic_write_file::AtomicWriteFile;
use serde_json::{Map, Value, json};

/// Merge `"openlogi": { "command": binary_path, "args": ["mcp"] }` into
/// `config_path`'s `mcpServers` object without clobbering any other keys.
///
/// # Errors
/// Returns an error if existing JSON is invalid or atomic write fails.
pub fn connect_mcp(config_path: &Path, binary_path: &str) -> Result<(), String> {
    let mut root: Map<String, Value> = if config_path.exists() {
        let raw = fs::read_to_string(config_path).map_err(|e| e.to_string())?;
        let val: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        val.as_object()
            .cloned()
            .ok_or_else(|| "MCP config root must be a JSON object".to_owned())?
    } else {
        Map::new()
    };

    let servers = root
        .entry("mcpServers".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let servers_obj = servers
        .as_object_mut()
        .ok_or_else(|| "mcpServers must be a JSON object".to_owned())?;
    servers_obj.insert(
        "openlogi".to_owned(),
        json!({
            "command": binary_path,
            "args": ["mcp"]
        }),
    );

    write_json_atomic(config_path, &Value::Object(root))
}

/// Remove only the `"openlogi"` entry from `config_path`'s `mcpServers` object.
///
/// # Errors
/// Returns an error if existing JSON is invalid or atomic write fails.
pub fn disconnect_mcp(config_path: &Path) -> Result<bool, String> {
    if !config_path.exists() {
        return Ok(false);
    }
    let raw = fs::read_to_string(config_path).map_err(|e| e.to_string())?;
    let mut val: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let Some(obj) = val.as_object_mut() else {
        return Ok(false);
    };
    let removed = obj
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .and_then(|s| s.remove("openlogi"))
        .is_some();
    if removed {
        write_json_atomic(config_path, &val)?;
    }
    Ok(removed)
}

fn write_json_atomic(path: &Path, val: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(val).map_err(|e| e.to_string())?;
    let mut file = AtomicWriteFile::options()
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.commit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_and_disconnect_preserve_other_mcp_servers_and_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = dir.path().join("claude_desktop_config.json");
        fs::write(
            &cfg,
            r#"{"theme":"dark","mcpServers":{"other":{"command":"node","args":["a.js"]}}}"#,
        )
        .expect("seed");

        connect_mcp(&cfg, "/usr/local/bin/openlogi").expect("connect");
        let after: Value =
            serde_json::from_str(&fs::read_to_string(&cfg).expect("read")).expect("json");
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["mcpServers"]["other"]["command"], "node");
        assert_eq!(
            after["mcpServers"]["openlogi"]["command"],
            "/usr/local/bin/openlogi"
        );

        assert!(disconnect_mcp(&cfg).expect("disconnect"));
        let final_val: Value =
            serde_json::from_str(&fs::read_to_string(&cfg).expect("read")).expect("json");
        assert_eq!(final_val["theme"], "dark");
        assert!(final_val["mcpServers"].get("other").is_some());
        assert!(final_val["mcpServers"].get("openlogi").is_none());
    }
}
