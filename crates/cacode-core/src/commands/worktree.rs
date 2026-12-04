//! Git worktree helpers for isolated agent runs.
use anyhow::{anyhow, Result};
use std::path::PathBuf;
use std::process::Command;

pub fn create(name: &str) -> Result<PathBuf> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(anyhow!("invalid worktree name '{}'", name));
    }
    let root = std::env::current_dir()?;
    // ensure git repo
    let status = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(&root)
        .output()?;
    if !status.status.success() {
        return Err(anyhow!("not a git repository"));
    }
    let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
    let dir = home.join(".cacode").join("worktrees").join(name);
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if dir.exists() {
        return Err(anyhow!(
            "worktree '{}' already exists at {}",
            name,
            dir.display()
        ));
    }
    let branch = format!("cacode/{}", name);
    let out = Command::new("git")
        .arg("worktree")
        .arg("add")
        .arg("-b")
        .arg(&branch)
        .arg(&dir)
        .current_dir(&root)
        .output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git worktree add failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(dir)
}

pub fn list() -> Result<Vec<(String, PathBuf)>> {
    let root = std::env::current_dir()?;
    let out = Command::new("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(&root)
        .output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git worktree list failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let mut res = Vec::new();
    let mut path: Option<PathBuf> = None;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if line.is_empty() {
            if let Some(p) = path.take() {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                res.push((name, p));
            }
        }
    }
    if let Some(p) = path.take() {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        res.push((name, p));
    }
    Ok(res)
}

pub fn remove(name_or_path: &str, force: bool) -> Result<()> {
    let root = std::env::current_dir()?;
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(name_or_path);
    let out = Command::new("git")
        .args(&args)
        .current_dir(&root)
        .output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git worktree remove failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}
