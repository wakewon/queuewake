//! Private, local SQLite ledger. State changes use IMMEDIATE transactions.
//! No commands or log text are serialized into receipts.
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, Params, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    Interrupted,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Event {
    pub event_id: Uuid,
    pub finished_ms: u64,
    pub outcome: Outcome,
    pub reason: String,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub log_bytes_seen: u64,
    pub log_truncated: bool,
    pub marker_found: Option<bool>,
}

impl Event {
    pub fn new(outcome: Outcome, reason: &str) -> Self {
        Self {
            event_id: Uuid::new_v4(),
            finished_ms: now(),
            outcome,
            reason: reason.into(),
            exit_code: None,
            signal: None,
            log_bytes_seen: 0,
            log_truncated: false,
            marker_found: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Waiting,
    Pending,
    Sending,
    Queued,
    Consumed,
    Acknowledged,
    Failed,
    Unknown,
    Disabled,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Delivery {
    pub stage: Stage,
    pub attempts: u32,
    pub batch_id: Option<Uuid>,
    pub submission_id: Option<String>,
    pub warning: bool,
    #[serde(default)]
    pub resume_warning: bool,
    pub queue_exit_code: Option<i32>,
    pub queue_finished_ms: Option<u64>,
    pub detail: Option<String>,
    pub attempted_ms: Option<u64>,
    pub queued_ms: Option<u64>,
    pub consumed_ms: Option<u64>,
    pub acknowledged_ms: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub job_id: Uuid,
    pub thread_id: Uuid,
    pub created_ms: u64,
    pub supervisor_pid: u32,
    pub child_pid: Option<u32>,
    pub timeout_secs: Option<u64>,
    pub log_limit: u64,
    pub cancel_requested: bool,
    pub event: Option<Event>,
    pub delivery: Delivery,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Route {
    pub codex: Option<PathBuf>,
    pub resume: bool,
    pub queue_timeout: u64,
    // Older rows and manually targeted jobs must never enter a Skill batch.
    #[serde(default)]
    pub skill: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Job {
    pub receipt: Receipt,
    pub route: Route,
}

impl Job {
    pub fn new(
        id: Uuid,
        thread: Uuid,
        timeout: Option<u64>,
        log_limit: u64,
        route: Route,
        notify: bool,
    ) -> Self {
        Self {
            receipt: Receipt {
                job_id: id,
                thread_id: thread,
                created_ms: now(),
                supervisor_pid: std::process::id(),
                child_pid: None,
                timeout_secs: timeout,
                log_limit,
                cancel_requested: false,
                event: None,
                delivery: Delivery {
                    stage: if notify {
                        Stage::Waiting
                    } else {
                        Stage::Disabled
                    },
                    attempts: 0,
                    batch_id: None,
                    submission_id: None,
                    warning: false,
                    resume_warning: false,
                    queue_exit_code: None,
                    queue_finished_ms: None,
                    detail: None,
                    attempted_ms: None,
                    queued_ms: None,
                    consumed_ms: None,
                    acknowledged_ms: None,
                },
            },
            route,
        }
    }

    pub fn finish(&mut self, event: Event) -> Result<()> {
        ensure!(self.receipt.event.is_none(), "job already finished");
        self.receipt.event = Some(event);
        if self.receipt.delivery.stage == Stage::Waiting {
            self.receipt.delivery.stage = Stage::Pending;
        }
        Ok(())
    }

    pub fn save(&self, db: &Connection) -> Result<()> {
        let changed = db.execute(
            "UPDATE jobs SET data=?1 WHERE id=?2",
            params![
                serde_json::to_string(self)?,
                self.receipt.job_id.to_string()
            ],
        )?;
        ensure!(changed == 1, "job missing");
        Ok(())
    }
}

pub struct Ledger {
    pub root: PathBuf,
    pub db: Connection,
}

fn private_root(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "state directory must be absolute");
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(path)?;
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.is_dir(), "expected a dedicated state directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid takes no arguments and cannot fail.
        ensure!(
            meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
            "state directory must be private and owned by this user (mode 0700)"
        );
    }
    Ok(path.to_owned())
}

impl Ledger {
    pub fn open(root: &Path) -> Result<Self> {
        let root = private_root(root)?;
        let db = Connection::open(root.join("ledger.sqlite"))?;
        db.busy_timeout(Duration::from_secs(8))?;
        db.pragma_update(None, "synchronous", "FULL")?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            0 => db.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE IF NOT EXISTS settings (
                    id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL);
                 INSERT OR IGNORE INTO settings VALUES(1,1);
                 CREATE TABLE IF NOT EXISTS jobs (
                    id TEXT PRIMARY KEY, data TEXT NOT NULL CHECK(json_valid(data)),
                    thread TEXT GENERATED ALWAYS AS (data->>'$.receipt.thread_id'),
                    stage TEXT GENERATED ALWAYS AS (data->>'$.receipt.delivery.stage'),
                    batch TEXT GENERATED ALWAYS AS (data->>'$.receipt.delivery.batch_id'),
                    event TEXT GENERATED ALWAYS AS (data->>'$.receipt.event.event_id') UNIQUE,
                    CHECK (id = data->>'$.receipt.job_id'));
                 CREATE INDEX IF NOT EXISTS stages ON jobs(stage,thread);
                 CREATE INDEX IF NOT EXISTS batches ON jobs(batch);
                 CREATE TABLE IF NOT EXISTS proofs (batch TEXT PRIMARY KEY, proof TEXT NOT NULL);
                 PRAGMA user_version=1;
                 COMMIT;",
            )?,
            1 => {}
            _ => bail!("unsupported ledger version"),
        }
        Ok(Self { root, db })
    }

    pub fn write<T>(&mut self, change: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = change(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn register(&mut self, job: &Job) -> Result<()> {
        self.write(|db| {
            ensure!(enabled(db)?, "QueueWake disabled");
            db.execute(
                "INSERT INTO jobs(id,data) VALUES(?1,?2)",
                params![job.receipt.job_id.to_string(), serde_json::to_string(job)?],
            )?;
            Ok(())
        })
    }

    pub fn change(
        &mut self,
        id: Uuid,
        update: impl FnOnce(&mut Job) -> Result<()>,
    ) -> Result<Receipt> {
        self.write(|db| {
            let mut job = get(db, id)?;
            update(&mut job)?;
            job.save(db)?;
            Ok(job.receipt)
        })
    }

    pub fn set_enabled(&mut self, value: bool) -> Result<()> {
        self.write(|db| {
            db.execute("UPDATE settings SET enabled=?1", [value])?;
            if !value {
                db.execute(
                    "UPDATE jobs SET data=json_set(data,'$.receipt.delivery.stage','disabled')
                            WHERE stage IN ('waiting','pending')",
                    [],
                )?;
            }
            Ok(())
        })
    }

    pub fn log(&self, id: Uuid) -> PathBuf {
        self.root.join(format!("{id}.log"))
    }
}

pub fn enabled(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT enabled FROM settings WHERE id=1", [], |r| r.get(0))?)
}

pub fn lookup(db: &Connection, id: Uuid) -> Result<Option<Job>> {
    let data: Option<String> = db
        .query_row("SELECT data FROM jobs WHERE id=?1", [id.to_string()], |r| {
            r.get(0)
        })
        .optional()?;
    data.map(|s| serde_json::from_str(&s).map_err(Into::into))
        .transpose()
}

pub fn get(db: &Connection, id: Uuid) -> Result<Job> {
    lookup(db, id)?.context("unknown job")
}

pub fn select(db: &Connection, sql: &str, args: impl Params) -> Result<Vec<Job>> {
    let mut statement = db.prepare(sql)?;
    let rows = statement.query_map(args, |row| row.get::<_, String>(0))?;
    rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
}

/// Locks must stay at stable names. Removing a lock file could allow two owners.
pub fn lock(root: &Path, kind: &str, id: Uuid) -> Result<Option<File>> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(format!("{kind}-{id}.lock")))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}
