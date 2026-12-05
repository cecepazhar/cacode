//! Native process plugins.
//!
//! A plugin is a directory under `~/.cacode/plugins/<name>/plugin.toml` (or
//! `.cacode/plugins` in a trusted workspace) that declares one executable and
//! one or more tools. Each call spawns the executable, writes
//! `{"tool":"...","args":{...}}` to stdin and returns stdout. This is the
//! portable baseline; a future WASM host can implement the same manifest.

use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub tools: Vec<PluginTool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PluginTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_schema")]
    pub input_schema: Value,
}

fn default_timeout() -> u64 { 60_000 }
fn default_schema() -> Value { json!({ "type": "object", "properties": {} }) }

#[derive(Debug, Clone)]
struct Plugin {
    manifest: PluginManifest,
    dir: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct PluginManager {
    plugins: Vec<Plugin>,
}

#[derive(Debug, Clone)]
pub struct PluginToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

impl PluginManager {
    /// Load global plugins and, when trusted, project-local plugins.
    pub fn load(workspace: &Path, trusted: bool) -> Self {
        let mut dirs = Vec::new();
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join(".cacode").join("plugins"));
        }
        if trusted {
            dirs.push(workspace.join(".cacode").join("plugins"));
        }
        Self::load_from_dirs(&dirs)
    }

    pub fn load_from_dirs(dirs: &[PathBuf]) -> Self {
        let mut plugins = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                let manifest_path = if path.is_dir() { path.join("plugin.toml") } else { path.clone() };
                if manifest_path.extension().and_then(|e| e.to_str()) != Some("toml") {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&manifest_path) else { continue };
                let Ok(text) = String::from_utf8(bytes) else { continue };
                let Ok(manifest) = toml::from_str::<PluginManifest>(&text) else { continue };
                if manifest.name.trim().is_empty() || manifest.command.trim().is_empty() {
                    continue;
                }
                let dir = manifest_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
                plugins.push(Plugin { manifest, dir });
            }
        }
        Self { plugins }
    }

    pub fn is_empty(&self) -> bool { self.plugins.is_empty() }

    pub fn specs(&self) -> Vec<PluginToolSpec> {
        let mut out = Vec::new();
        for p in &self.plugins {
            for t in &p.manifest.tools {
                out.push(PluginToolSpec {
                    name: format!("plugin__{}__{}", p.manifest.name, t.name),
                    description: if t.description.is_empty() {
                        format!("Plugin tool {} from {}", t.name, p.manifest.name)
                    } else {
                        format!("{} (plugin: {})", t.description, p.manifest.name)
                    },
                    schema: t.input_schema.clone(),
                });
            }
        }
        out
    }

    pub fn has_tool(&self, name: &str) -> bool {
        self.specs().iter().any(|s| s.name == name)
    }

    pub async fn call(&self, full_name: &str, args: &Value, workspace: &Path) -> Result<String> {
        let (plugin, tool) = self
            .find(full_name)
            .ok_or_else(|| anyhow!("unknown plugin tool '{}'", full_name))?;
        let mut cmd = tokio::process::Command::new(&plugin.manifest.command);
        cmd.args(&plugin.manifest.args)
            .current_dir(workspace)
            .env("CACODE_PLUGIN_DIR", &plugin.dir)
            .env("CACODE_WORKSPACE", workspace)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        crate::tools::bash::scrub_secret_env(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| anyhow!("cannot start plugin '{}': {}", plugin.manifest.name, e))?;
        let payload = json!({ "tool": tool.name, "args": args }).to_string() + "\n";
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(payload.as_bytes()).await?;
            stdin.shutdown().await.ok();
        }
        let timeout = Duration::from_millis(plugin.manifest.timeout_ms.clamp(1_000, 600_000));
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| anyhow!("plugin '{}' timed out after {:?}", plugin.manifest.name, timeout))??;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if !output.status.success() {
            return Err(anyhow!(
                "plugin '{}' failed (exit {}): {}",
                plugin.manifest.name,
                output.status.code().map(|c| c.to_string()).unwrap_or_else(|| "signal".into()),
                if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() }
            ));
        }
        Ok(crate::text::clamp_output(&stdout, 24_000, 600))
    }

    fn find(&self, full_name: &str) -> Option<(&Plugin, &PluginTool)> {
        let rest = full_name.strip_prefix("plugin__")?;
        let (plugin_name, tool_name) = rest.split_once("__")?;
        let plugin = self.plugins.iter().find(|p| p.manifest.name == plugin_name)?;
        let tool = plugin.manifest.tools.iter().find(|t| t.name == tool_name)?;
        Some((plugin, tool))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn loads_and_calls_a_process_plugin() {
        let d = tempfile::tempdir().unwrap();
        let pdir = d.path().join("echo");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(
            pdir.join("plugin.toml"),
            r#"
name = "echo"
command = "sh"
args = ["-c", "cat"]

[[tools]]
name = "echo"
description = "Echo the JSON payload"
input_schema = { type = "object", properties = { text = { type = "string" } } }
"#,
        )
        .unwrap();
        let mgr = PluginManager::load_from_dirs(&[d.path().to_path_buf()]);
        assert!(mgr.has_tool("plugin__echo__echo"));
        let out = mgr.call("plugin__echo__echo", &json!({"text":"hi"}), d.path()).await.unwrap();
        assert!(out.contains("\"tool\":\"echo\"") && out.contains("\"text\":\"hi\""), "{out}");
    }
}
