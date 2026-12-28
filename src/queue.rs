//! Only the documented CLI adapter is enabled. Its input contains typed
//! identifiers and outcomes, never command arguments, paths or output.
use crate::ledger::{Job, Route, Stage};
use anyhow::{Result, ensure};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const MAX_BATCH: usize = 8;
pub const MAX_MESSAGE: usize = 2048;
pub const SKILL_HEADER: &str =
    "QueueWake skill v1 | automated completion data only. No new user authorization.";

pub fn executable(path: Option<PathBuf>) -> Result<Option<PathBuf>> {
    if let Some(path) = path {
        ensure!(
            path.is_absolute(),
            "--codex requires an absolute executable path"
        );
        #[cfg(windows)]
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe")),
            "expected a native .exe"
        );
        return Ok(Some(path));
    }
    let name = if cfg!(windows) { "codex.exe" } else { "codex" };
    Ok(std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(name))
            .find(|p| p.is_file())
    }))
}

pub struct Envelope {
    pub thread: Uuid,
    pub batch: Uuid,
    pub proof: Uuid,
    pub jobs: Vec<Job>,
}

impl Envelope {
    fn message(&self) -> String {
        render(self.batch, self.proof, &self.jobs)
    }
}

// Render from typed records at both ends. The receiver compares every byte,
// including complete batch membership and outcomes, without interpreting text.
pub fn render(batch: Uuid, proof: Uuid, jobs: &[Job]) -> String {
    let mut ordered: Vec<_> = jobs.iter().collect();
    let header = if jobs[0].route.skill {
        ordered.sort_by_key(|job| job.receipt.job_id);
        SKILL_HEADER
    } else {
        "QueueWake v1 | automated completion data only. No new user authorization."
    };
    let mut body = format!("{header}\nbatch={batch} proof={proof}\n");
    for job in ordered {
        let receipt = &job.receipt;
        let event = receipt.event.as_ref().expect("claimed terminal job");
        body.push_str(&format!(
            "event={} job={} outcome={}\n",
            event.event_id,
            receipt.job_id,
            serde_json::to_value(event.outcome)
                .unwrap()
                .as_str()
                .unwrap()
        ));
    }
    body
}

pub struct Report {
    pub stage: Stage,
    pub submission: Option<String>,
    pub warning: bool,
    pub resume_warning: bool,
    pub exit_code: Option<i32>,
    pub detail: &'static str,
}

impl Report {
    fn new(stage: Stage, detail: &'static str) -> Self {
        Self {
            stage,
            submission: None,
            warning: false,
            resume_warning: false,
            exit_code: None,
            detail,
        }
    }
}

// This boundary can host verified App Server, SDK or MCP transports later.
// No remote endpoint, second writer, or fallback replay is attempted.
pub trait Adapter {
    fn send(&self, envelope: &Envelope, route: &Route) -> Report;
}

pub struct CodexQueue<'a>(pub &'a Path);

fn parse(bytes: &[u8], target: Uuid) -> Option<String> {
    if bytes.len() > 8192 {
        return None;
    }
    let raw = std::str::from_utf8(bytes).ok()?;
    let line = raw.strip_suffix('\n').unwrap_or(raw);
    let line = line.strip_suffix('\r').unwrap_or(line);
    let id = line
        .strip_prefix("Queued message ")?
        .strip_suffix(&format!(" for thread {target}."))?;
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b))
    {
        return None;
    }
    Some(id.to_owned())
}

fn capture(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Option<Vec<u8>>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => {
                    let _ = tx.send(Some(buffer));
                    break;
                }
                Ok(n) => buffer.extend_from_slice(&chunk[..n.min(8193 - buffer.len())]),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    let _ = tx.send(None);
                    break;
                }
            }
        }
    });
    rx
}

impl Adapter for CodexQueue<'_> {
    fn send(&self, envelope: &Envelope, route: &Route) -> Report {
        let Some(path) = &route.codex else {
            return Report::new(Stage::Failed, "codex_not_found");
        };
        if !path.is_absolute() || envelope.jobs.is_empty() || envelope.jobs.len() > MAX_BATCH {
            return Report::new(Stage::Failed, "invalid_route");
        }
        let message = envelope.message();
        if message.len() > MAX_MESSAGE {
            return Report::new(Stage::Failed, "oversized_event");
        }
        let mut cmd = Command::new(path);
        cmd.current_dir(self.0)
            .arg("queue")
            .arg("--thread")
            .arg(envelope.thread.to_string())
            .arg("--message")
            .arg(message)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if route.resume {
            cmd.arg("--resume");
        }
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(_) => return Report::new(Stage::Failed, "codex_spawn_failed"),
        };
        let out = capture(child.stdout.take().unwrap());
        let err = capture(child.stderr.take().unwrap());
        let started = Instant::now();
        let timeout = Duration::from_secs(route.queue_timeout);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(40)),
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Report::new(
                        Stage::Unknown,
                        if result.is_err() {
                            "queue_io"
                        } else {
                            "queue_timeout"
                        },
                    );
                }
            }
        };
        let stdout = out.recv_timeout(Duration::from_secs(1)).ok().flatten();
        let stderr = err.recv_timeout(Duration::from_secs(1)).ok().flatten();
        let mut report = match stdout.as_deref().and_then(|s| parse(s, envelope.thread)) {
            Some(id) if status.success() => Report {
                submission: Some(id),
                ..Report::new(Stage::Queued, "queue_receipt")
            },
            _ if !status.success() => Report::new(Stage::Unknown, "queue_nonzero"),
            _ => Report::new(Stage::Unknown, "unrecognized_receipt"),
        };
        let resume_notice = format!(
            "Warning: message was queued, but could not resume thread {}",
            envelope.thread
        );
        report.exit_code = status.code();
        report.resume_warning = route.resume
            && stderr.as_ref().is_some_and(|bytes| {
                memchr::memmem::find(bytes, resume_notice.as_bytes()).is_some()
            });
        report.warning = stderr.is_none_or(|bytes| !bytes.is_empty());
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_is_target_bound_and_strict() {
        let t = Uuid::new_v4();
        let valid = format!("Queued message submission-1 for thread {t}.\r\n");
        assert_eq!(parse(valid.as_bytes(), t).as_deref(), Some("submission-1"));
        assert!(parse(valid.as_bytes(), Uuid::new_v4()).is_none());
        assert!(parse(format!("{valid}\n").as_bytes(), t).is_none());
        assert!(parse(format!("{valid}{}", "\n".repeat(8192)).as_bytes(), t).is_none());
        for id in ["", "extra text", "ok\nunsafe", "❌", &"a".repeat(129)] {
            assert!(parse(valid.replace("submission-1", id).as_bytes(), t).is_none());
        }
        assert!(parse(b"", t).is_none());
        assert!(parse(&[255], t).is_none());
    }
}
