//! Scheduled local agent jobs (`cacode cron`).
//!
//! Jobs are stored in `~/.cacode/cron.toml`; each run is executed through the
//! normal headless CLI (fresh process, isolated session) and its output is
//! appended to `~/.cacode/jobs/<job-id>-<timestamp>.log`.
//!
//! The schedule accepts standard 5-field cron (`m h dom mon dow`) or the
//! 6/7-field form understood by the `cron` crate (`sec m h dom mon dow [year]`).

use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use cron::Schedule;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJob {
    pub id: String,
    pub schedule: String,
    pub prompt: String,
    /// Working directory for the run; empty means the directory where the job
    /// was added.
    #[serde(default)]
    pub cwd: String,
    #[serde(default = "default_mode")]
    pub permission_mode: String,
    /// RFC3339 timestamp of the next due run.
    pub next_run: String,
    #[serde(default)]
    pub last_run: Option<String>,
    #[serde(default)]
    pub last_status: Option<String>,
}

fn default_mode() -> String { "auto-edit".into() }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CronFile {
    #[serde(default)]
    pub jobs: Vec<CronJob>,
}

#[derive(Debug, Clone)]
pub struct CronStore {
    path: PathBuf,
    jobs_dir: PathBuf,
}

impl CronStore {
    pub fn open_default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        let dir = home.join(".cacode");
        Self { path: dir.join("cron.toml"), jobs_dir: dir.join("jobs") }
    }

    pub fn at(dir: &Path) -> Self {
        Self { path: dir.join("cron.toml"), jobs_dir: dir.join("jobs") }
    }

    fn load_file(&self) -> CronFile {
        std::fs::read(&self.path)
            .ok()
            .and_then(|b| String::from_utf8(b).ok()).and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save_file(&self, file: &CronFile) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let body = toml::to_string_pretty(file)?;
        std::fs::write(&self.path, body)?;
        Ok(())
    }

    pub fn list(&self) -> Vec<CronJob> {
        let mut jobs = self.load_file().jobs;
        jobs.sort_by(|a, b| a.next_run.cmp(&b.next_run));
        jobs
    }

    pub fn add(&self, schedule: &str, prompt: &str, cwd: &str, permission_mode: &str) -> Result<CronJob> {
        let normalized = normalize_schedule(schedule)?;
        let now = Utc::now();
        let next = next_after(&normalized, now)?;
        let mut file = self.load_file();
        let job = CronJob {
            id: format!("{:08x}", rand_u32()),
            schedule: normalized,
            prompt: prompt.to_string(),
            cwd: cwd.to_string(),
            permission_mode: permission_mode.to_string(),
            next_run: next.to_rfc3339(),
            last_run: None,
            last_status: None,
        };
        file.jobs.push(job.clone());
        self.save_file(&file)?;
        Ok(job)
    }

    pub fn remove(&self, id: &str) -> Result<bool> {
        let mut file = self.load_file();
        let before = file.jobs.len();
        file.jobs.retain(|j| j.id != id);
        if file.jobs.len() == before {
            return Ok(false);
        }
        self.save_file(&file)?;
        Ok(true)
    }

    pub fn due_now(&self, now: DateTime<Utc>) -> Vec<CronJob> {
        self.load_file()
            .jobs
            .into_iter()
            .filter(|j| parse_time(&j.next_run).map(|t| t <= now).unwrap_or(false))
            .collect()
    }

    pub fn mark_ran(&self, id: &str, now: DateTime<Utc>, status: &str) -> Result<()> {
        let mut file = self.load_file();
        for job in &mut file.jobs {
            if job.id == id {
                job.last_run = Some(now.to_rfc3339());
                job.last_status = Some(status.to_string());
                if let Ok(next) = next_after(&job.schedule, now) {
                    job.next_run = next.to_rfc3339();
                }
            }
        }
        self.save_file(&file)
    }

    /// Execute one job in a fresh `cacode -p` process and write its log.
    pub async fn run_job(&self, job: &CronJob, timeout: Duration) -> Result<String> {
        std::fs::create_dir_all(&self.jobs_dir)?;
        let exe = std::env::current_exe()?;
        let mut cmd = tokio::process::Command::new(exe);
        cmd.arg("-p")
            .arg(&job.prompt)
            .arg("--permission-mode")
            .arg(&job.permission_mode)
            .arg("--output-format")
            .arg("text")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if !job.cwd.trim().is_empty() {
            cmd.current_dir(&job.cwd);
        }
        let child = cmd.spawn().map_err(|e| anyhow!("cannot spawn cron job: {}", e))?;
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| anyhow!("cron job timed out after {:?}", timeout))??;
        let stamp = Utc::now().format("%Y%m%d-%H%M%S");
        let log = self.jobs_dir.join(format!("{}-{}.log", job.id, stamp));
        let body = format!(
            "job: {}\nschedule: {}\ncwd: {}\nprompt: {}\nexit: {}\n\n--- stdout ---\n{}\n--- stderr ---\n{}\n",
            job.id,
            job.schedule,
            if job.cwd.is_empty() { "." } else { &job.cwd },
            job.prompt,
            output.status.code().map(|c| c.to_string()).unwrap_or_else(|| "signal".into()),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        std::fs::write(&log, body)?;
        let status = if output.status.success() { "ok" } else { "failed" };
        self.mark_ran(&job.id, Utc::now(), status)?;
        Ok(log.display().to_string())
    }
}

fn rand_u32() -> u32 {
    let mut b = [0u8; 4];
    let _ = getrandom::getrandom(&mut b);
    u32::from_le_bytes(b)
}

pub fn normalize_schedule(expr: &str) -> Result<String> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    let normalized = match fields.len() {
        5 => format!("0 {}", fields.join(" ")),
        6 | 7 => fields.join(" "),
        n => return Err(anyhow!("invalid cron schedule '{}': expected 5-7 fields, got {}", expr, n)),
    };
    Schedule::from_str(&normalized).map_err(|e| anyhow!("invalid cron schedule '{}': {}", expr, e))?;
    Ok(normalized)
}

fn next_after(schedule: &str, after: DateTime<Utc>) -> Result<DateTime<Utc>> {
    let s = Schedule::from_str(schedule).map_err(|e| anyhow!("invalid cron schedule: {}", e))?;
    s.after(&after)
        .next()
        .ok_or_else(|| anyhow!("cron schedule '{}' has no future occurrence", schedule))
}

fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

/// Foreground scheduler loop. Ticks every 30 seconds and runs every due job.
pub async fn run_loop(store: CronStore, once: bool) -> Result<()> {
    loop {
        let now = Utc::now();
        for job in store.due_now(now) {
            eprintln!("[cron] running {} ({})", job.id, job.schedule);
            match store.run_job(&job, Duration::from_secs(3600)).await {
                Ok(log) => eprintln!("[cron] {} done -> {}", job.id, log),
                Err(e) => {
                    eprintln!("[cron] {} failed: {}", job.id, e);
                    let _ = store.mark_ran(&job.id, Utc::now(), &format!("failed: {}", e));
                }
            }
        }
        if once {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_five_field_schedules() {
        assert_eq!(normalize_schedule("0 2 * * *").unwrap(), "0 0 2 * * *");
        assert!(normalize_schedule("not a schedule").is_err());
    }

    #[test]
    fn add_list_remove_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let store = CronStore::at(d.path());
        let job = store.add("*/5 * * * *", "check deps", "", "auto-edit").unwrap();
        assert_eq!(store.list().len(), 1);
        assert!(store.remove(&job.id).unwrap());
        assert!(store.list().is_empty());
    }

    #[test]
    fn next_run_is_in_the_future() {
        let d = tempfile::tempdir().unwrap();
        let store = CronStore::at(d.path());
        let job = store.add("0 0 1 1 *", "new year", "", "yolo").unwrap();
        assert!(parse_time(&job.next_run).unwrap() > Utc::now());
    }
}
