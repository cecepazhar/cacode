//! Workspace sandbox: every path a tool touches is resolved against the
//! workspace root and rejected if it escapes it (absolute paths, `..`,
//! symlinks pointing outside).

use anyhow::{anyhow, Result};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
    /// extra directories the user explicitly added this session (`/add-dir`).
    extra_roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

impl Workspace {
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root = root
            .as_ref()
            .canonicalize()
            .map_err(|e| anyhow!("Cannot open workspace root {}: {}", root.as_ref().display(), e))?;
        Ok(Self { root, extra_roots: Vec::new() })
    }

    pub fn current_dir() -> Result<Self> {
        Self::new(std::env::current_dir()?)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn roots(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.root.as_path()).chain(self.extra_roots.iter().map(|p| p.as_path()))
    }

    /// Add an extra directory the tools may read/write. Rejects non-directories.
    pub fn add_root(&mut self, dir: impl AsRef<Path>) -> Result<()> {
        let p = dir.as_ref().canonicalize().map_err(|e| anyhow!("cannot open {}: {}", dir.as_ref().display(), e))?;
        if !p.is_dir() {
            return Err(anyhow!("{} is not a directory", p.display()));
        }
        if !self.roots().any(|r| r == p) {
            self.extra_roots.push(p);
        }
        Ok(())
    }

    pub fn extra_roots(&self) -> &[PathBuf] {
        &self.extra_roots
    }

    /// Path relative to the root, for display.
    pub fn display(&self, p: &Path) -> String {
        for root in self.roots() {
            if let Ok(r) = p.strip_prefix(root) {
                let s = r.display().to_string();
                return if s.is_empty() { ".".to_string() } else { s };
            }
        }
        p.display().to_string()
    }

    /// Resolve `input` to an absolute path inside the workspace.
    pub fn resolve(&self, input: &str, access: Access) -> Result<PathBuf> {
        let input = input.trim();
        if input.is_empty() {
            return Err(anyhow!("Empty path"));
        }
        let expanded = if let Some(rest) = input.strip_prefix("~/") {
            dirs::home_dir().ok_or_else(|| anyhow!("no home dir"))?.join(rest)
        } else {
            PathBuf::from(input)
        };
        let joined = if expanded.is_absolute() { expanded } else { self.root.join(expanded) };

        // Canonicalize the longest existing ancestor (follows symlinks), then
        // re-append the not-yet-existing tail, refusing `..` in the tail.
        let mut existing = joined.clone();
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        while !existing.exists() {
            match existing.file_name() {
                Some(name) => {
                    tail.push(name.to_os_string());
                    if !existing.pop() {
                        break;
                    }
                }
                None => {
                    // path ends with `..` or root component
                    return Err(self.outside(input));
                }
            }
        }
        let mut resolved = existing
            .canonicalize()
            .map_err(|e| anyhow!("Cannot resolve {}: {}", input, e))?;
        for part in tail.iter().rev() {
            let p = Path::new(part);
            if p.components().any(|c| !matches!(c, Component::Normal(_))) {
                return Err(self.outside(input));
            }
            resolved.push(part);
        }

        if !self.roots().any(|r| resolved.starts_with(r)) {
            return Err(self.outside(input));
        }

        if access == Access::Write {
            let rel = self.roots().find_map(|r| resolved.strip_prefix(r).ok()).unwrap_or(&resolved);
            if rel.components().any(|c| c.as_os_str() == ".git") {
                return Err(anyhow!("PermissionDenied: writing inside .git/ is not allowed ({})", input));
            }
        }
        Ok(resolved)
    }

    fn outside(&self, input: &str) -> anyhow::Error {
        anyhow!(
            "PathOutsideWorkspace: '{}' resolves outside the workspace root {}. Only paths inside the workspace are allowed.",
            input,
            self.root.display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escape_attempts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        assert!(ws.resolve("a.txt", Access::Read).is_ok());
        assert!(ws.resolve("new/dir/b.txt", Access::Write).is_ok());
        for bad in ["../../etc/passwd", "/etc/hostname", "/etc/passwd", "new/../../x", "~/.ssh/id_rsa"] {
            let r = ws.resolve(bad, Access::Read);
            assert!(r.is_err(), "{bad} should be rejected");
            assert!(r.unwrap_err().to_string().contains("PathOutsideWorkspace"));
        }
        assert!(ws.resolve(".git/config", Access::Write).is_err());
    }

    #[test]
    fn added_root_is_accessible() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("b.txt"), "x").unwrap();
        let mut ws = Workspace::new(dir.path()).unwrap();
        assert!(ws.resolve(other.path().join("b.txt").to_str().unwrap(), Access::Read).is_err());
        ws.add_root(other.path()).unwrap();
        assert!(ws.resolve(other.path().join("b.txt").to_str().unwrap(), Access::Read).is_ok());
        assert!(ws.resolve("../escape", Access::Read).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_out() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc", dir.path().join("etc_link")).unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        assert!(ws.resolve("etc_link/hostname", Access::Read).is_err());
        assert!(ws.resolve("etc_link/newfile", Access::Write).is_err());
    }
}
