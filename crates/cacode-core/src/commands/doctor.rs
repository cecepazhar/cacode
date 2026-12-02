//! `cacode doctor` — environment and configuration health check.

use crate::config::CaCodeConfig;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
    pub fix: Option<String>,
}

impl Check {
    fn ok(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Ok, detail: detail.into(), fix: None }
    }
    fn warn(name: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { name, status: Status::Warn, detail: detail.into(), fix: Some(fix.into()) }
    }
    fn fail(name: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { name, status: Status::Fail, detail: detail.into(), fix: Some(fix.into()) }
    }
}

fn has(v: &Option<String>, env: &str) -> bool {
    v.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) || std::env::var(env).map(|s| !s.trim().is_empty()).unwrap_or(false)
}

/// Host:port of an http(s) URL, defaulting the port by scheme.
fn host_port(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next()?;
    if authority.is_empty() {
        return None;
    }
    if authority.contains(':') {
        Some(authority.to_string())
    } else {
        Some(format!("{}:{}", authority, if scheme == "https" { 443 } else { 80 }))
    }
}

fn reachable(url: &str) -> bool {
    let Some(hp) = host_port(url) else { return false };
    hp.to_socket_addrs()
        .ok()
        .and_then(|mut it| it.next())
        .map(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(800)).is_ok())
        .unwrap_or(false)
}

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file() || d.join(format!("{bin}.exe")).is_file()))
        .unwrap_or(false)
}

/// Run every check. `home` is the config directory root (`~/.cacode` parent), `cwd` the workspace.
pub fn collect(cfg: &CaCodeConfig, home: &Path, cwd: &Path) -> Vec<Check> {
    let mut out = Vec::new();
    out.push(Check::ok("version", env!("CARGO_PKG_VERSION")));

    // Config + vault
    let cdir = home.join(".cacode");
    if cdir.join("config.toml").exists() {
        out.push(Check::ok("config", format!("{}", cdir.join("config.toml").display())));
    } else {
        out.push(Check::warn("config", "no config.toml yet", "run `cacode setup`"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let key = cdir.join("vault.key");
        if key.exists() {
            match std::fs::metadata(&key).map(|m| m.permissions().mode() & 0o077) {
                Ok(0) => out.push(Check::ok("vault", "vault.key mode 0600")),
                Ok(_) => out.push(Check::fail("vault", "vault.key is readable by other users", format!("chmod 600 {}", key.display()))),
                Err(e) => out.push(Check::fail("vault", format!("cannot stat vault.key: {e}"), "check permissions")),
            }
        }
    }

    // Providers
    let mut configured = Vec::new();
    if has(&cfg.openai_api_key, "OPENAI_API_KEY") {
        configured.push("openai");
    }
    if has(&cfg.anthropic_api_key, "ANTHROPIC_API_KEY") {
        configured.push("anthropic");
    }
    if has(&cfg.router9_api_key, "ROUTER9_API_KEY") {
        configured.push("9router");
    }
    if has(&cfg.antigravity_zen_api_key, "ANTIGRAVITY_API_KEY") {
        configured.push("zen");
    }
    if !cfg.custom_providers.is_empty() {
        configured.push("custom");
    }
    let ollama_url = cfg.ollama_url.clone().or_else(|| std::env::var("OLLAMA_URL").ok()).unwrap_or_else(|| "http://localhost:11434".into());
    let ollama_up = reachable(&ollama_url);
    if ollama_up {
        configured.push("ollama");
    }
    if configured.is_empty() {
        out.push(Check::fail("provider", "no provider configured", "run `cacode setup` (or set ANTHROPIC_API_KEY / OPENAI_API_KEY, or start Ollama)"));
    } else {
        out.push(Check::ok("provider", configured.join(", ")));
    }
    if ollama_up {
        out.push(Check::ok("ollama", format!("reachable at {ollama_url}")));
    } else {
        out.push(Check::warn("ollama", format!("not reachable at {ollama_url}"), "optional: `ollama serve` for local models"));
    }

    // Tools
    if on_path("git") {
        out.push(Check::ok("git", "found"));
    } else {
        out.push(Check::fail("git", "not found in PATH", "install git"));
    }
    if cfg!(target_os = "linux") {
        if crate::tools::bash::bwrap_available() {
            out.push(Check::ok("sandbox", "bubblewrap available"));
        } else if cfg.sandbox == "required" {
            out.push(Check::fail("sandbox", "sandbox=required but bwrap is missing", "install bubblewrap or set sandbox = \"auto\""));
        } else {
            out.push(Check::warn("sandbox", "bubblewrap missing; bash is only permission-gated", "install bubblewrap (dnf/apt install bubblewrap)"));
        }
    } else {
        out.push(Check::warn("sandbox", "OS sandbox is Linux-only; bash is permission-gated", "use `ask` permission mode"));
    }

    // Workspace
    if cwd.join(".git").exists() {
        out.push(Check::ok("workspace", format!("git repo at {}", cwd.display())));
    } else {
        out.push(Check::warn("workspace", format!("{} is not a git repo", cwd.display()), "`git init` so /undo and diffs work best"));
    }
    if crate::trust::is_trusted(cwd) {
        out.push(Check::ok("trust", "workspace trusted"));
    } else if crate::trust::project_exec_files(cwd).is_empty() {
        out.push(Check::ok("trust", "no project hooks/.mcp.json to trust"));
    } else {
        out.push(Check::warn("trust", "project hooks/.mcp.json present but workspace untrusted (ignored)", "run `cacode --trust-workspace` if you trust this repo"));
    }

    // Sessions dir writable
    let sdir = crate::sessions::SessionStore::default_dir();
    match std::fs::create_dir_all(&sdir).and_then(|_| {
        let t = sdir.join(".doctor");
        std::fs::write(&t, b"ok")?;
        std::fs::remove_file(&t)
    }) {
        Ok(()) => out.push(Check::ok("sessions", format!("{} writable", sdir.display()))),
        Err(e) => out.push(Check::fail("sessions", format!("{}: {e}", sdir.display()), "fix directory permissions")),
    }

    // MCP config parse
    let mcp = crate::mcp::load_configs(cwd, crate::trust::is_trusted(cwd));
    out.push(Check::ok("mcp", format!("{} server(s) configured", mcp.len())));
    out
}

pub fn failures(checks: &[Check]) -> usize {
    checks.iter().filter(|c| c.status == Status::Fail).count()
}

pub fn render(checks: &[Check]) -> String {
    let mut s = String::new();
    for c in checks {
        let mark = match c.status {
            Status::Ok => "✓",
            Status::Warn => "!",
            Status::Fail => "✗",
        };
        s.push_str(&format!("{mark} {:<10} {}\n", c.name, c.detail));
        if let Some(fix) = &c.fix {
            s.push_str(&format!("    → {fix}\n"));
        }
    }
    s
}

/// Print the report; returns the process exit code (1 when any check failed).
pub fn run() -> anyhow::Result<i32> {
    let cfg = CaCodeConfig::load().unwrap_or_default();
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("no home directory"))?;
    let cwd = std::env::current_dir()?;
    let checks = collect(&cfg, &home, &cwd);
    print!("{}", render(&checks));
    let n = failures(&checks);
    if n > 0 {
        println!("\n{n} check(s) failed.");
        Ok(1)
    } else {
        println!("\nAll required checks passed.");
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_port_parsing() {
        assert_eq!(host_port("http://localhost:11434").as_deref(), Some("localhost:11434"));
        assert_eq!(host_port("https://api.openai.com/v1").as_deref(), Some("api.openai.com:443"));
        assert_eq!(host_port("nonsense"), None);
    }

    #[test]
    fn no_provider_is_a_failure_with_fix() {
        let d = tempfile::tempdir().unwrap();
        let cfg = CaCodeConfig { ollama_url: Some("http://127.0.0.1:1".into()), ..Default::default() };
        // env keys may exist on the dev machine; only assert when none are set
        if std::env::var("OPENAI_API_KEY").is_err() && std::env::var("ANTHROPIC_API_KEY").is_err() && std::env::var("ROUTER9_API_KEY").is_err() && std::env::var("ANTIGRAVITY_API_KEY").is_err() {
            let checks = collect(&cfg, d.path(), d.path());
            let p = checks.iter().find(|c| c.name == "provider").unwrap();
            assert_eq!(p.status, Status::Fail);
            assert!(p.fix.as_deref().unwrap().contains("cacode setup"));
            assert!(failures(&checks) >= 1);
        }
    }

    #[test]
    fn configured_key_passes_and_render_marks_status() {
        let d = tempfile::tempdir().unwrap();
        let cfg = CaCodeConfig { anthropic_api_key: Some("sk-ant-x".into()), ollama_url: Some("http://127.0.0.1:1".into()), ..Default::default() };
        let checks = collect(&cfg, d.path(), d.path());
        assert_eq!(checks.iter().find(|c| c.name == "provider").unwrap().status, Status::Ok);
        let text = render(&checks);
        assert!(text.contains("✓ provider"));
    }
}
