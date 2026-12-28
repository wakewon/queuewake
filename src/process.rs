//! Only this owning supervisor may signal a live child. A stored PID is diagnostic.
use crate::ledger::{Event, Job, Ledger, Outcome, get};
use anyhow::{Context, Result};
use memchr::memmem;
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[cfg(unix)]
type Handle = std::process::Child;
#[cfg(windows)]
type Handle = Box<dyn process_wrap::std::ChildWrapper>;

struct Tree {
    child: Handle,
    reaped: bool,
}

impl Tree {
    fn spawn(mut command: Command) -> io::Result<Self> {
        command.stdin(Stdio::null());
        #[cfg(unix)]
        let child = {
            use std::os::unix::process::CommandExt;
            command.process_group(0).spawn()?
        };
        #[cfg(windows)]
        let child = {
            use process_wrap::std::{CommandWrap, JobObject, KillOnDrop};
            CommandWrap::from(command)
                .wrap(KillOnDrop)
                .wrap(JobObject)
                .spawn()?
        };
        Ok(Self {
            child,
            reaped: false,
        })
    }

    fn stop(&mut self) -> io::Result<ExitStatus> {
        #[cfg(unix)]
        {
            let leader = i32::try_from(self.child.id()).map_err(io::Error::other)?;
            if leader <= 1 {
                return Err(io::Error::other("invalid process group"));
            }
            // SAFETY: the new process group is ours and its leader is still
            // unreaped. No ID read from disk or passed by a caller is used.
            if unsafe { libc::kill(-leader, libc::SIGKILL) } != 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::ESRCH) {
                    return Err(err);
                }
            }
        }
        #[cfg(windows)]
        self.child.kill()?;
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }

    fn monitor(&mut self, db: &Ledger, job: &Job) -> Result<(ExitStatus, Option<Outcome>)> {
        let start = Instant::now();
        let timeout = job.receipt.timeout_secs.map(Duration::from_secs);
        loop {
            if let Some(status) = self.child.try_wait()? {
                self.reaped = true;
                return Ok((status, None));
            }
            if get(&db.db, job.receipt.job_id)?.receipt.cancel_requested {
                return Ok((self.stop()?, Some(Outcome::Cancelled)));
            }
            if timeout.is_some_and(|limit| start.elapsed() >= limit) {
                return Ok((self.stop()?, Some(Outcome::TimedOut)));
            }
            thread::sleep(Duration::from_millis(150));
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.stop();
        }
    }
}

struct Capture {
    seen: u64,
    matched: Option<bool>,
    failed: bool,
}

// Drain even after reaching the disk limit. Carry the last m-1 bytes between
// chunks so a marker can straddle any read boundary, including after truncation.
fn drain(
    mut input: impl Read,
    mut output: impl Write,
    limit: u64,
    marker: Option<String>,
) -> Capture {
    let mut result = Capture {
        seen: 0,
        matched: marker.as_ref().map(|_| false),
        failed: false,
    };
    let mut window = Vec::new();
    let mut buf = [0; 16384];
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                result.failed = true;
                break;
            }
        };
        let keep = limit.saturating_sub(result.seen).min(n as u64) as usize;
        if !result.failed && keep > 0 && output.write_all(&buf[..keep]).is_err() {
            result.failed = true;
        }
        result.seen = result.seen.saturating_add(n as u64);
        if let Some(text) = &marker
            && result.matched == Some(false)
        {
            window.extend_from_slice(&buf[..n]);
            if memmem::find(&window, text.as_bytes()).is_some() {
                result.matched = Some(true);
            }
            window.drain(..window.len().saturating_sub(text.len().saturating_sub(1)));
        }
    }
    result.failed |= output.flush().is_err();
    result
}

fn run(db: &mut Ledger, job: &Job, args: &[String], marker: Option<String>) -> Result<Event> {
    let id = job.receipt.job_id;
    let limit = job.receipt.log_limit;
    let mut log = File::create_new(db.log(id))?;
    let (input, output) = io::pipe()?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        let mut result = drain(input, &mut log, limit, marker);
        result.failed |= log.sync_all().is_err();
        let _ = tx.send(result);
    })?;

    if get(&db.db, id)?.receipt.cancel_requested {
        return Ok(Event::new(Outcome::Cancelled, "before_spawn"));
    }
    let mut cmd = Command::new(&args[0]);
    if job.route.skill {
        // A detached computation is not itself the originating Codex shell.
        cmd.env_remove("CODEX_THREAD_ID");
    }
    cmd.args(&args[1..])
        .stdout(output.try_clone()?)
        .stderr(output);
    let mut tree = match Tree::spawn(cmd) {
        Ok(child) => child,
        Err(_) => return Ok(Event::new(Outcome::Failed, "spawn_failed")),
    };
    db.change(id, |job| {
        job.receipt.child_pid = Some(tree.child.id());
        Ok(())
    })?;
    let (status, stopped) = tree.monitor(db, job)?;
    drop(tree);
    // A program can deliberately detach and retain a pipe. Never hang forever
    // or report success without seeing EOF and a durable log.
    let captured = rx.recv_timeout(Duration::from_secs(3)).ok();
    let mut event = match stopped {
        Some(Outcome::TimedOut) => Event::new(Outcome::TimedOut, "deadline"),
        Some(_) => Event::new(Outcome::Cancelled, "cancel_requested"),
        None if !status.success() => Event::new(Outcome::Failed, "nonzero_exit"),
        None if captured.as_ref().is_none_or(|c| c.failed) => {
            Event::new(Outcome::Failed, "incomplete_log")
        }
        None if captured.as_ref().and_then(|c| c.matched) == Some(false) => {
            Event::new(Outcome::Failed, "marker_missing")
        }
        None => Event::new(Outcome::Succeeded, "exit_ok"),
    };
    event.exit_code = status.code();
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        event.signal = status.signal();
    }
    if let Some(result) = captured {
        event.log_bytes_seen = result.seen;
        event.log_truncated = result.seen > limit || result.failed;
        event.marker_found = result.matched;
    } else {
        event.log_truncated = true;
    }
    Ok(event)
}

pub fn supervise(
    db: &mut Ledger,
    job: &Job,
    args: &[String],
    marker: Option<String>,
) -> Result<()> {
    let id = job.receipt.job_id;
    let _owner = crate::ledger::lock(&db.root, "job", id)?.context("already supervised")?;
    db.register(job)?;
    let event = run(db, job, args, marker)
        .unwrap_or_else(|_| Event::new(Outcome::Interrupted, "supervision_error"));
    db.change(id, |job| job.finish(event))?;
    Ok(())
}

pub fn detach(cmd: &mut Command) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and has no pointer arguments.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::Foundation::{
            HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
        };

        // Redirecting STARTUPINFO alone leaves the original inheritable pipe
        // handles open in descendants. A caller capturing CLI output would
        // wait for the entire task to exit before seeing EOF.
        for handle in [
            io::stdin().as_raw_handle(),
            io::stdout().as_raw_handle(),
            io::stderr().as_raw_handle(),
        ] {
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                continue;
            }
            // SAFETY: these are this short-lived CLI's own standard handles.
            // Only their inheritance flag changes. We never close them.
            if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        cmd.creation_flags(0x08000000 | 0x00000200); // NO_WINDOW | NEW_PROCESS_GROUP
    }
    Ok(())
}

pub fn logs(db: &Ledger, id: Uuid, bytes: u64) -> Result<serde_json::Value> {
    use std::io::{Seek, SeekFrom};
    let job = get(&db.db, id)?.receipt;
    let mut file = File::open(db.log(id))?;
    let end = file.metadata()?.len().min(job.log_limit);
    let offset = end.saturating_sub(bytes);
    file.seek(SeekFrom::Start(offset))?;
    let mut buffer = Vec::new();
    file.take(end - offset).read_to_end(&mut buffer)?;
    Ok(serde_json::json!({
        "offset": offset, "text": String::from_utf8_lossy(&buffer),
        "truncated": offset != 0 || job.event.is_some_and(|e| e.log_truncated)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_across_reads_beyond_retention_limit() {
        let mut bytes = vec![b'x'; 16382];
        bytes.extend_from_slice(b"finished");
        let mut log = Vec::new();
        let result = drain(&bytes[..], &mut log, 5, Some("finished".into()));
        assert_eq!(result.seen, bytes.len() as u64);
        assert_eq!(log, b"xxxxx");
        assert_eq!(result.matched, Some(true));
        assert!(!result.failed);
    }

    #[test]
    fn failed_write_still_drains() {
        let bytes = vec![1u8; 48000];
        let result = drain(&bytes[..], &mut [0u8; 1][..], 500, None);
        assert_eq!(result.seen, 48000);
        assert!(result.failed);
    }
}
