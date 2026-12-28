use crate::ledger::{Event, Ledger, Outcome, Receipt, Stage, enabled, get, lock, now, select};
use crate::queue::{Adapter, CodexQueue, Envelope, MAX_BATCH};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use std::fs::File;
use std::path::PathBuf;
use uuid::Uuid;

fn claim(db: &mut Ledger, id: Uuid) -> Result<Option<(Envelope, File)>> {
    let root = db.root.clone();
    db.write(|tx| {
        let first = get(tx, id)?;
        if !enabled(tx)? || first.receipt.delivery.stage != Stage::Pending {
            return Ok(None);
        }
        let thread = first.receipt.thread_id;
        let batch = Uuid::new_v4();
        let proof = Uuid::new_v4();
        let owner = lock(&root, "send", batch)?.context("batch already claimed")?;
        let mut jobs = vec![first];
        let route = serde_json::to_string(&jobs[0].route)?;
        jobs.extend(select(
            tx,
            "SELECT data FROM jobs WHERE stage='pending' AND thread=?1 AND id<>?2
             AND json_extract(data,'$.route')=?3 ORDER BY rowid LIMIT ?4",
            params![thread.to_string(), id.to_string(), route, MAX_BATCH - 1],
        )?);
        tx.execute(
            "INSERT INTO proofs(batch,proof) VALUES(?1,?2)",
            params![batch.to_string(), proof.to_string()],
        )?;
        for job in &mut jobs {
            ensure!(job.receipt.event.is_some(), "pending job has no event");
            let delivery = &mut job.receipt.delivery;
            delivery.stage = Stage::Sending;
            delivery.batch_id = Some(batch);
            delivery.attempts += 1;
            delivery.attempted_ms = Some(now());
            delivery.queue_finished_ms = None;
            delivery.detail = None;
            job.save(tx)?;
        }
        Ok(Some((
            Envelope {
                thread,
                batch,
                proof,
                jobs,
            },
            owner,
        )))
    })
}

pub fn deliver(db: &mut Ledger, id: Uuid) -> Result<()> {
    let Some((envelope, _owner)) = claim(db, id)? else {
        return Ok(());
    };
    // The claim is committed before crossing the process boundary. Never hold
    // a database transaction while running Codex, even during a fast ACK.
    let report = CodexQueue(&db.root).send(&envelope, &envelope.jobs[0].route);
    db.write(|tx| {
        for sent in envelope.jobs {
            let mut job = get(tx, sent.receipt.job_id)?;
            let delivery = &mut job.receipt.delivery;
            ensure!(delivery.batch_id == Some(envelope.batch), "batch changed");
            if delivery.stage == Stage::Sending {
                delivery.stage = report.stage;
            }
            if report.stage == Stage::Queued {
                delivery.queued_ms = Some(now());
            }
            delivery.submission_id.clone_from(&report.submission);
            delivery.detail = Some(report.detail.into());
            delivery.warning = report.warning;
            delivery.resume_warning = report.resume_warning;
            delivery.queue_exit_code = report.exit_code;
            delivery.queue_finished_ms = Some(now());
            job.save(tx)?;
        }
        Ok(())
    })
}

pub fn confirm(
    db: &mut Ledger,
    thread: Uuid,
    batch: Uuid,
    proof: Uuid,
    ack: bool,
) -> Result<Vec<Receipt>> {
    Ok(confirm_inner(db, thread, batch, proof, ack, None)?.0)
}

pub fn receive(
    db: &mut Ledger,
    thread: Uuid,
    batch: Uuid,
    proof: Uuid,
    notice: &str,
) -> Result<(Vec<Receipt>, bool)> {
    // Separate commits preserve consumed evidence if interrupted before ACK.
    confirm_inner(db, thread, batch, proof, false, Some(notice))?;
    confirm_inner(db, thread, batch, proof, true, Some(notice))
}

fn confirm_inner(
    db: &mut Ledger,
    thread: Uuid,
    batch: Uuid,
    proof: Uuid,
    ack: bool,
    notice: Option<&str>,
) -> Result<(Vec<Receipt>, bool)> {
    db.write(|tx| {
        let valid: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM proofs WHERE batch=?1 AND proof=?2)",
            params![batch.to_string(), proof.to_string()],
            |r| r.get(0),
        )?;
        ensure!(valid, "invalid confirmation");
        let jobs = select(
            tx,
            "SELECT data FROM jobs WHERE batch=?1",
            [batch.to_string()],
        )?;
        ensure!(!jobs.is_empty(), "unknown batch");
        if let Some(notice) = notice {
            ensure!(enabled(tx)?, "QueueWake disabled");
            ensure!(
                jobs.len() <= MAX_BATCH
                    && jobs.iter().all(|job| {
                        job.route.skill
                            && job.receipt.thread_id == thread
                            && job.receipt.event.is_some()
                    }),
                "not a Skill batch for this thread"
            );
            ensure!(
                crate::queue::render(batch, proof, &jobs) == notice,
                "notice does not match the entire batch"
            );
        }
        // Only the transaction actually transitioning this entire batch wins.
        let first_ack = ack
            && jobs
                .iter()
                .all(|job| job.receipt.delivery.stage == Stage::Consumed);
        let mut receipts = Vec::new();
        for mut job in jobs {
            ensure!(job.receipt.thread_id == thread, "wrong thread");
            let d = &mut job.receipt.delivery;
            if ack {
                ensure!(
                    matches!(d.stage, Stage::Consumed | Stage::Acknowledged),
                    "consume before ACK"
                );
                d.stage = Stage::Acknowledged;
                d.acknowledged_ms.get_or_insert_with(now);
            } else {
                ensure!(
                    matches!(
                        d.stage,
                        Stage::Queued
                            | Stage::Unknown
                            | Stage::Sending
                            | Stage::Consumed
                            | Stage::Acknowledged
                    ),
                    "not submitted"
                );
                if d.stage != Stage::Acknowledged {
                    d.stage = Stage::Consumed;
                }
                d.consumed_ms.get_or_insert_with(now);
            }
            job.save(tx)?;
            receipts.push(job.receipt);
        }
        Ok((receipts, first_ack))
    })
}

pub fn retry(db: &mut Ledger, id: Uuid, path: PathBuf) -> Result<()> {
    db.write(|tx| {
        ensure!(enabled(tx)?, "QueueWake disabled");
        let mut job = get(tx, id)?;
        let d = &mut job.receipt.delivery;
        ensure!(
            d.stage == Stage::Failed,
            "only confirmed pre-spawn failures are retryable"
        );
        job.route.codex = Some(path);
        d.stage = Stage::Pending;
        d.batch_id = None;
        job.save(tx)
    })?;
    deliver(db, id)
}

pub fn recover(db: &mut Ledger) -> Result<Vec<Uuid>> {
    let candidates = select(
        &db.db,
        "SELECT data FROM jobs WHERE event IS NULL OR stage='sending'",
        [],
    )?;
    let mut changed = Vec::new();
    for job in candidates {
        let id = job.receipt.job_id;
        let sending = job.receipt.delivery.stage == Stage::Sending;
        let (kind, key) = if sending {
            (
                "send",
                job.receipt.delivery.batch_id.context("missing batch")?,
            )
        } else {
            ("job", id)
        };
        let Some(_guard) = lock(&db.root, kind, key)? else {
            continue;
        };
        let updated = db.write(|tx| {
            let mut current = get(tx, id)?;
            if !sending && current.receipt.event.is_none() {
                current.finish(Event::new(Outcome::Interrupted, "supervisor_lost"))?;
            } else if sending
                && current.receipt.delivery.stage == Stage::Sending
                && current.receipt.delivery.batch_id == Some(key)
            {
                current.receipt.delivery.stage = Stage::Unknown;
                current.receipt.delivery.detail = Some("sender_lost".into());
            } else {
                return Ok(false);
            }
            current.save(tx)?;
            Ok(true)
        })?;
        if updated {
            changed.push(id);
        }
    }
    let pending = select(
        &db.db,
        "SELECT data FROM jobs WHERE stage='pending' ORDER BY rowid",
        [],
    )?;
    for job in pending {
        let id = job.receipt.job_id;
        deliver(db, id)?;
        if !changed.contains(&id) {
            changed.push(id);
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{Job, Route};

    fn terminal(db: &mut Ledger, thread: Uuid, resume: bool) -> Uuid {
        let id = Uuid::new_v4();
        let route = Route {
            codex: None,
            resume,
            queue_timeout: 5,
            skill: false,
        };
        let mut job = Job::new(id, thread, None, 64, route, true);
        job.finish(Event::new(Outcome::Succeeded, "exit_ok"))
            .unwrap();
        assert!(
            job.finish(Event::new(Outcome::Failed, "duplicate"))
                .is_err()
        );
        db.register(&job).unwrap();
        id
    }

    #[test]
    fn claim_is_bounded_and_scoped_and_live_owner_survives_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state");
        let mut db = Ledger::open(&path).unwrap();
        let thread = Uuid::new_v4();
        let other = terminal(&mut db, Uuid::new_v4(), false);
        let different = terminal(&mut db, thread, true);
        let ids: Vec<_> = (0..MAX_BATCH + 1)
            .map(|_| terminal(&mut db, thread, false))
            .collect();
        let (message, _lock) = claim(&mut db, ids[0]).unwrap().unwrap();
        assert_eq!(message.jobs.len(), MAX_BATCH);
        assert!(message.jobs.iter().all(|j| ids.contains(&j.receipt.job_id)));
        assert!(claim(&mut db, ids[1]).unwrap().is_none());
        assert_eq!(
            get(&db.db, other).unwrap().receipt.delivery.stage,
            Stage::Pending
        );
        assert_eq!(
            get(&db.db, different).unwrap().receipt.delivery.stage,
            Stage::Pending
        );
        let mut reopened = Ledger::open(&path).unwrap();
        recover(&mut reopened).unwrap();
        assert_eq!(
            get(&db.db, ids[1]).unwrap().receipt.delivery.stage,
            Stage::Sending
        );
        let consumed = confirm(&mut db, thread, message.batch, message.proof, false).unwrap();
        assert_eq!(consumed.len(), MAX_BATCH);
        let ack = confirm(&mut db, thread, message.batch, message.proof, true).unwrap();
        assert!(ack.iter().all(|r| r.delivery.stage == Stage::Acknowledged));
    }

    #[test]
    fn skill_batches_verify_the_complete_set_and_isolate_manual_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Ledger::open(&dir.path().join("state")).unwrap();
        let thread = Uuid::new_v4();
        let manual = terminal(&mut db, thread, false);
        let a = terminal(&mut db, thread, false);
        let b = terminal(&mut db, thread, false);
        for id in [a, b] {
            db.change(id, |job| {
                job.route.skill = true;
                Ok(())
            })
            .unwrap();
        }
        let (batch, _owner) = claim(&mut db, b).unwrap().unwrap();
        assert_eq!(batch.jobs.len(), 2);
        let partial = crate::queue::render(batch.batch, batch.proof, &batch.jobs[..1]);
        assert!(receive(&mut db, thread, batch.batch, batch.proof, &partial).is_err());
        assert_eq!(
            get(&db.db, b).unwrap().receipt.delivery.stage,
            Stage::Sending
        );
        assert_eq!(
            get(&db.db, manual).unwrap().receipt.delivery.stage,
            Stage::Pending
        );
        let full = crate::queue::render(batch.batch, batch.proof, &batch.jobs);
        let (result, first) = receive(&mut db, thread, batch.batch, batch.proof, &full).unwrap();
        assert!(first);
        assert_eq!(result.len(), 2);
        assert!(
            result
                .iter()
                .all(|r| r.delivery.stage == Stage::Acknowledged)
        );
    }

    #[test]
    fn interrupted_claim_does_not_revert_to_pending() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Ledger::open(&dir.path().join("state")).unwrap();
        let id = terminal(&mut db, Uuid::new_v4(), false);
        let (batch, guard) = claim(&mut db, id).unwrap().unwrap();
        drop(guard);
        recover(&mut db).unwrap();
        assert_eq!(
            get(&db.db, id).unwrap().receipt.delivery.stage,
            Stage::Unknown
        );
        assert!(claim(&mut db, id).unwrap().is_none());
        confirm(&mut db, batch.thread, batch.batch, batch.proof, false).unwrap();
        assert_eq!(
            get(&db.db, id).unwrap().receipt.delivery.stage,
            Stage::Consumed
        );
    }

    #[test]
    fn rollback_and_future_schema_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state");
        let mut db = Ledger::open(&path).unwrap();
        let id = terminal(&mut db, Uuid::new_v4(), false);
        let change: Result<()> = db.write(|tx| {
            tx.execute("DELETE FROM jobs", [])?;
            anyhow::bail!("synthetic interruption")
        });
        assert!(change.is_err());
        assert!(get(&db.db, id).is_ok());
        db.db.pragma_update(None, "user_version", 999).unwrap();
        drop(db);
        assert!(Ledger::open(&path).is_err());
    }
}
