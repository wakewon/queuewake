//! Codex Skill entry points. The thread comes only from this tool invocation.
//! The Skill is embedded so the installed instructions always match the CLI.
use crate::ledger::{Job, Ledger, get, select};
use crate::{Launch, delivery, process, queue, start, thread_id, view};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use rusqlite::params;
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SKILL: &[u8] = include_bytes!("../skills/queuewake/SKILL.md");
const METADATA: &[u8] = include_bytes!("../skills/queuewake/agents/openai.yaml");

#[derive(Subcommand)]
pub enum Action {
    /// Start a job for this conversation without supplying a target
    Start(Launch),
    /// Verify a complete notice from stdin, record consumption and ACK once
    Receive,
    /// List only this thread's Skill jobs
    List {
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
    /// Inspect one Skill receipt
    Status { job: Uuid },
    /// Inspect bounded untrusted log text
    Logs {
        job: Uuid,
        #[arg(long, default_value_t = 4096, value_parser = clap::value_parser!(u64).range(1..=1048576))]
        bytes: u64,
    },
    /// Request cancellation of this thread's active job
    Cancel { job: Uuid },
}

pub fn current_thread() -> Result<Uuid> {
    let text = std::env::var("CODEX_THREAD_ID").context("missing Codex shell thread")?;
    thread_id(&text).map_err(|_| anyhow::anyhow!("invalid Codex shell thread"))
}

fn scoped(job: &Job, thread: Uuid) -> Result<()> {
    ensure!(
        job.route.skill && job.receipt.thread_id == thread,
        "unknown Skill job in this thread"
    );
    Ok(())
}

fn public_view(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.remove("thread_id");
    }
    value
}

fn receive(db: &mut Ledger, thread: Uuid, input: impl Read) -> Result<Value> {
    let mut raw = String::new();
    input
        .take((queue::MAX_MESSAGE + 1) as u64)
        .read_to_string(&mut raw)?;
    ensure!(
        raw.len() <= queue::MAX_MESSAGE && raw.is_ascii(),
        "invalid notice"
    );
    let mut notice = raw.replace("\r\n", "\n");
    if !notice.ends_with('\n') {
        notice.push('\n');
    }
    let mut lines = notice.lines();
    ensure!(lines.next() == Some(queue::SKILL_HEADER), "invalid notice");
    let (batch, proof) = lines
        .next()
        .and_then(|s| s.strip_prefix("batch="))
        .and_then(|s| s.split_once(" proof="))
        .context("invalid notice")?;
    let batch = Uuid::parse_str(batch).context("invalid batch")?;
    let proof = Uuid::parse_str(proof).context("invalid proof")?;
    let (receipts, first_ack) = delivery::receive(db, thread, batch, proof, &notice)?;
    let jobs: Vec<_> = receipts.into_iter().map(|r| public_view(view(r))).collect();
    Ok(json!({"first_ack": first_ack, "receipts": jobs}))
}

pub fn run(root: &Path, action: Action) -> Result<Value> {
    let thread = current_thread()?;
    let mut db = Ledger::open(root)?;
    match action {
        Action::Start(mut request) => {
            request.thread = thread;
            request.skill = true;
            Ok(public_view(start(&db, request)?))
        }
        Action::Receive => receive(&mut db, thread, io::stdin().lock()),
        Action::List { limit } => {
            let jobs = select(
                &db.db,
                "SELECT data FROM jobs WHERE thread=?1 AND data->>'$.route.skill'=1
                 ORDER BY rowid DESC LIMIT ?2",
                params![thread.to_string(), limit],
            )?;
            Ok(Value::Array(
                jobs.into_iter()
                    .map(|job| public_view(view(job.receipt)))
                    .collect(),
            ))
        }
        Action::Status { job } => {
            let record = get(&db.db, job)?;
            scoped(&record, thread)?;
            Ok(public_view(view(record.receipt)))
        }
        Action::Logs { job, bytes } => {
            scoped(&get(&db.db, job)?, thread)?;
            process::logs(&db, job, bytes)
        }
        Action::Cancel { job } => {
            let receipt = db.change(job, |record| {
                scoped(record, thread)?;
                ensure!(record.receipt.event.is_none(), "job already finished");
                record.receipt.cancel_requested = true;
                Ok(())
            })?;
            Ok(public_view(view(receipt)))
        }
    }
}

pub fn install(parent: Option<PathBuf>) -> Result<Value> {
    let parent = parent
        .or_else(|| {
            std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::home_dir().map(|root| root.join(".codex")))
                .map(|root| root.join("skills"))
        })
        .context("specify --skills-dir")?;
    ensure!(parent.is_absolute(), "skills directory must be absolute");
    fs::create_dir_all(&parent)?;
    let dir = parent.join("queuewake");
    // Reserve the name before writing. Never follow an existing target,
    // replace local changes or recursively delete an installation.
    fs::create_dir(&dir)
        .context("cannot create queuewake skill directory, check for an existing installation")?;
    let scripts = dir.join("scripts");
    let agents = dir.join("agents");
    fs::create_dir(&scripts)?;
    fs::create_dir(&agents)?;
    let executable = scripts.join(format!("queuewake{}", std::env::consts::EXE_SUFFIX));
    let mut source = File::open(std::env::current_exe()?)?;
    let mut target = File::create_new(&executable)?;
    io::copy(&mut source, &mut target)?;
    target.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        target.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    drop(target);
    let mut config = File::create_new(agents.join("openai.yaml"))?;
    config.write_all(METADATA)?;
    config.sync_all()?;
    // Publish the discoverable entry point last.
    let mut entry = File::create_new(dir.join("SKILL.md"))?;
    entry.write_all(SKILL)?;
    entry.sync_all()?;
    Ok(json!({"installed": dir, "version": env!("CARGO_PKG_VERSION")}))
}
