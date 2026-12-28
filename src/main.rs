mod delivery;
mod ledger;
mod process;
mod queue;
mod skill;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use ledger::{Job, Ledger, Receipt, Route, Stage, enabled, get, lookup, select};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_REQUEST: u64 = 1024 * 1024;

#[derive(Parser)]
#[command(
    version,
    about = "Supervise local commands and queue bounded Codex completion events"
)]
struct Cli {
    /// Dedicated absolute state directory (default ~/.queuewake)
    #[arg(long, env = "QUEUEWAKE_HOME", global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Install this executable and its matching Codex skill without overwriting files
    InstallSkill {
        /// Absolute parent skills directory (default CODEX_HOME/skills or ~/.codex/skills)
        #[arg(long)]
        skills_dir: Option<PathBuf>,
    },
    /// Operate only on Skill jobs in the current Codex shell thread
    Skill {
        #[command(subcommand)]
        action: skill::Action,
    },
    /// Start a new detached supervisor. Pass the executable and argv after --.
    Start {
        /// Explicit destination session UUID
        #[arg(long, value_parser = thread_id)]
        thread: Uuid,
        #[command(flatten)]
        request: Launch,
    },
    #[command(hide = true)]
    Supervise { id: Uuid },
    /// List recent receipts, optionally for one thread
    List {
        #[arg(long, value_parser = thread_id)]
        thread: Option<Uuid>,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
    /// Show one job and its delivery evidence
    Status { job: Uuid },
    /// Read the tail of the retained prefix as untrusted JSON text
    Logs {
        job: Uuid,
        #[arg(long, default_value_t = 8192, value_parser = clap::value_parser!(u64).range(1..=1048576))]
        bytes: u64,
    },
    /// Ask the owning supervisor to stop the running process tree
    Cancel { job: Uuid },
    /// Confirm receipt of a batch with the challenge in its message
    Consume(Confirmation),
    /// Acknowledge a previously consumed batch
    Ack(Confirmation),
    /// Retry only a confirmed failure to launch Codex
    Retry {
        job: Uuid,
        #[arg(long)]
        codex: PathBuf,
    },
    /// Reconcile lost owners and submit never-attempted pending events
    Recover,
    /// Block new jobs and suppress unsent events. Running commands continue.
    Disable,
    /// Allow new jobs. Previously suppressed events stay suppressed.
    Enable,
    /// Show local configuration without running Codex
    Doctor,
}

#[derive(Args, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    // Assigned by the chosen CLI action before sending the private request.
    #[arg(skip)]
    thread: Uuid,
    #[arg(skip)]
    #[serde(default)]
    skill: bool,
    /// Optional caller-generated job UUID. Reuse fails without another spawn.
    #[arg(long)]
    id: Option<Uuid>,
    /// Wall time limit for the command in seconds
    #[arg(long)]
    timeout: Option<u64>,
    /// Require this literal substring in stdout or stderr and a zero exit code
    #[arg(long)]
    success_text: Option<String>,
    /// Maximum retained bytes of merged output per job
    #[arg(long, default_value_t = 1048576)]
    log_bytes: u64,
    /// Absolute Codex executable (default searches absolute PATH entries)
    #[arg(long)]
    codex: Option<PathBuf>,
    /// Also request Codex daemon resume after enqueueing
    #[arg(long)]
    resume: bool,
    /// Seconds before an unresponsive queue invocation becomes unknown
    #[arg(long, default_value_t = 90)]
    queue_timeout: u64,
    /// Save the local receipt without invoking Codex
    #[arg(long)]
    no_notify: bool,
    #[arg(last = true, required = true, num_args = 1..)]
    command: Vec<String>,
}

#[derive(Args)]
struct Confirmation {
    #[arg(long, value_parser = thread_id)]
    thread: Uuid,
    #[arg(long)]
    batch: Uuid,
    #[arg(long)]
    proof: Uuid,
}

fn thread_id(s: &str) -> Result<Uuid, String> {
    Uuid::parse_str(s)
        .ok()
        .filter(|id| !id.is_nil() && s.len() == 36)
        .ok_or_else(|| "expected a non-nil hyphenated UUID".into())
}

impl Launch {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.thread.is_nil() && self.id.is_none_or(|id| !id.is_nil()),
            "nil UUID"
        );
        ensure!(
            self.timeout.is_none_or(|n| (1..=31536000).contains(&n)),
            "timeout must be 1..31536000"
        );
        ensure!(
            (1..=300).contains(&self.queue_timeout),
            "queue timeout must be 1..300"
        );
        ensure!(
            (1..=67108864).contains(&self.log_bytes),
            "log limit must be 1..67108864"
        );
        ensure!(
            self.success_text
                .as_ref()
                .is_none_or(|s| (1..=1024).contains(&s.len())),
            "marker must be 1..1024 bytes"
        );
        ensure!(
            self.command.first().is_some_and(|s| !s.is_empty())
                && self.command.iter().all(|s| !s.contains('\0')),
            "invalid command"
        );
        ensure!(
            !self.no_notify || (!self.resume && self.codex.is_none()),
            "notification options conflict"
        );
        let executable = queue::executable(self.codex.clone())?;
        if self.skill {
            ensure!(self.thread == skill::current_thread()?, "thread changed");
            ensure!(
                !self.no_notify && executable.is_some_and(|path| path.is_file()),
                "Skill launch needs an available Codex executable and notifications"
            );
        }
        Ok(())
    }
}

fn start(db: &Ledger, request: Launch) -> Result<Value> {
    request.validate()?;
    ensure!(enabled(&db.db)?, "QueueWake disabled");
    let id = request.id.unwrap_or_else(Uuid::new_v4);
    ensure!(lookup(&db.db, id)?.is_none(), "job ID already registered");
    let bytes = serde_json::to_vec(&request)?;
    ensure!(bytes.len() as u64 <= MAX_REQUEST, "request too large");
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("--home")
        .arg(&db.root)
        .arg("supervise")
        .arg(id.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    process::detach(&mut cmd)?;
    let mut worker = cmd.spawn()?;
    worker.stdin.take().unwrap().write_all(&bytes)?;
    let started = Instant::now();
    loop {
        if let Some(job) = lookup(&db.db, id)? {
            ensure!(
                job.receipt.supervisor_pid == worker.id(),
                "job ID already registered"
            );
            return Ok(view(job.receipt));
        }
        if worker.try_wait()?.is_some() || started.elapsed() >= Duration::from_secs(12) {
            // A very fast command may have registered and exited since lookup.
            if let Some(job) = lookup(&db.db, id)?
                && job.receipt.supervisor_pid == worker.id()
            {
                return Ok(view(job.receipt));
            }
            bail!("registration uncertain for {id}, inspect status before taking action");
        }
        thread::sleep(Duration::from_millis(30));
    }
}

fn supervise(db: &mut Ledger, id: Uuid) -> Result<()> {
    let mut input = Vec::new();
    std::io::stdin()
        .take(MAX_REQUEST + 1)
        .read_to_end(&mut input)?;
    ensure!(input.len() as u64 <= MAX_REQUEST, "request too large");
    let request: Launch = serde_json::from_slice(&input)?;
    request.validate()?;
    ensure!(
        !id.is_nil() && request.id.is_none_or(|key| key == id),
        "job identity mismatch"
    );
    let route = Route {
        codex: queue::executable(request.codex)?,
        resume: request.resume,
        queue_timeout: request.queue_timeout,
        skill: request.skill,
    };
    let job = Job::new(
        id,
        request.thread,
        request.timeout,
        request.log_bytes,
        route,
        !request.no_notify,
    );
    process::supervise(db, &job, &request.command, request.success_text)?;
    if get(&db.db, id)?.receipt.delivery.stage == Stage::Pending {
        thread::sleep(Duration::from_millis(450));
        delivery::deliver(db, id)?;
    }
    Ok(())
}

fn view(receipt: Receipt) -> Value {
    let mut value = json!(receipt);
    value["state"] = match receipt.event {
        Some(event) => json!(event.outcome),
        _ if receipt.cancel_requested => json!("cancelling"),
        _ if receipt.child_pid.is_some() => json!("running"),
        _ => json!("starting"),
    };
    value
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Action::InstallSkill { skills_dir } = cli.action {
        println!("{}", skill::install(skills_dir)?);
        return Ok(());
    }
    let root = cli
        .home
        .or_else(|| std::env::home_dir().map(|p| p.join(".queuewake")))
        .context("set --home")?;
    if let Action::Skill { action } = cli.action {
        println!("{}", skill::run(&root, action)?);
        return Ok(());
    }
    let mut db = Ledger::open(&root)?;
    let result = match cli.action {
        Action::InstallSkill { .. } | Action::Skill { .. } => unreachable!(),
        Action::Start {
            thread,
            mut request,
        } => {
            request.thread = thread;
            start(&db, request)?
        }
        Action::Supervise { id } => return supervise(&mut db, id),
        Action::List { thread, limit } => {
            let rows = select(
                &db.db,
                "SELECT data FROM jobs WHERE ?1 IS NULL OR thread=?1 ORDER BY rowid DESC LIMIT ?2",
                params![thread.map(|t| t.to_string()), limit],
            )?;
            Value::Array(rows.into_iter().map(|j| view(j.receipt)).collect())
        }
        Action::Status { job } => view(get(&db.db, job)?.receipt),
        Action::Logs { job, bytes } => process::logs(&db, job, bytes)?,
        Action::Cancel { job } => view(db.change(job, |j| {
            ensure!(j.receipt.event.is_none(), "job already finished");
            j.receipt.cancel_requested = true;
            Ok(())
        })?),
        Action::Consume(ref c) | Action::Ack(ref c) => {
            let ack = matches!(cli.action, Action::Ack(_));
            let receipts = delivery::confirm(&mut db, c.thread, c.batch, c.proof, ack)?;
            Value::Array(receipts.into_iter().map(view).collect())
        }
        Action::Retry { job, codex } => {
            let path = queue::executable(Some(codex))?.context("missing executable")?;
            delivery::retry(&mut db, job, path)?;
            view(get(&db.db, job)?.receipt)
        }
        Action::Recover => json!({"reconciled_or_pending": delivery::recover(&mut db)?}),
        Action::Enable | Action::Disable => {
            let value = matches!(cli.action, Action::Enable);
            db.set_enabled(value)?;
            json!({"enabled":value})
        }
        Action::Doctor => json!({
            "version":env!("CARGO_PKG_VERSION"), "enabled":enabled(&db.db)?,
            "codex_found":queue::executable(None)?.is_some(), "adapter":"codex_queue",
            "schema":1
        }),
    };
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}
