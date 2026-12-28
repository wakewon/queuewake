#![cfg(feature = "ci-fixture")]

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use uuid::Uuid;

const CLI: &str = env!("CARGO_BIN_EXE_queuewake");
const STUB: &str = env!("CARGO_BIN_EXE_queuewake-fixture");

struct Case {
    root: TempDir,
    thread: String,
    mode: &'static str,
}

impl Case {
    fn new(mode: &'static str) -> Self {
        Self {
            root: tempfile::tempdir().unwrap(),
            thread: Uuid::new_v4().to_string(),
            mode,
        }
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("private state")
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(CLI);
        cmd.arg("--home")
            .arg(self.home())
            .env("QW_FIXTURE_MODE", self.mode)
            .env("QW_FIXTURE_ROOT", self.root.path());
        cmd
    }

    fn run(&self, args: &[&str]) -> Value {
        let result = self.command().args(args).output().unwrap();
        assert!(
            result.status.success(),
            "{} failed: {}",
            args[0],
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    }

    fn rejects(&self, args: &[&str]) {
        let result = self.command().args(args).output().unwrap();
        assert!(
            !result.status.success(),
            "{} unexpectedly succeeded",
            args[0]
        );
    }

    fn start(&self, name: &str, extra: &[&str]) -> String {
        let mut args = vec!["start", "--thread", &self.thread, "--codex", STUB];
        args.extend_from_slice(extra);
        args.extend(["--", STUB, name]);
        self.run(&args)["job_id"].as_str().unwrap().into()
    }

    fn wait(&self, id: &str, test: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let status = self.run(&["status", id]);
            if test(&status) {
                return status;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "last state {} / {}",
                status["state"],
                status["delivery"]["stage"]
            );
            sleep(Duration::from_millis(80));
        }
    }

    fn stage(&self, id: &str, stage: &str) -> Value {
        self.wait(id, |r| r["delivery"]["stage"] == stage)
    }

    fn messages(&self) -> Vec<String> {
        fs::read_dir(self.root.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|path| path.extension().is_some_and(|e| e == "message"))
            .map(|p| fs::read_to_string(p).unwrap())
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn until(&self, ready: impl Fn() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "fixture did not signal readiness"
            );
            sleep(Duration::from_millis(30));
        }
    }
}

fn field<'a>(message: &'a str, key: &str) -> &'a str {
    message
        .split_whitespace()
        .find_map(|s| s.strip_prefix(key))
        .unwrap()
}

#[test]
fn queue_warning_is_distinct_from_consumption_and_ack() {
    let c = Case::new("warning");
    let id = c.start("ok", &["--resume"]);
    let status = c.stage(&id, "queued");
    assert_eq!(status["state"], "succeeded");
    assert_eq!(status["delivery"]["warning"], true);
    assert_eq!(status["delivery"]["resume_warning"], true);
    assert_eq!(status["delivery"]["queue_exit_code"], 0);
    let message = &c.messages()[0];
    let batch = field(message, "batch=");
    let proof = field(message, "proof=");
    assert_eq!(field(message, "event="), status["event"]["event_id"]);
    assert!(!status.to_string().contains(proof));
    let mut args = [
        "ack", "--thread", &c.thread, "--batch", batch, "--proof", proof,
    ];
    c.rejects(&args);
    args[0] = "consume";
    let bad = Uuid::new_v4().to_string();
    args[6] = &bad;
    c.rejects(&args);
    args[6] = proof;
    args[2] = &bad;
    c.rejects(&args);
    args[2] = &c.thread;
    assert_eq!(c.run(&args)[0]["delivery"]["stage"], "consumed");
    args[0] = "ack";
    let ack = c.run(&args);
    assert_eq!(ack[0]["delivery"]["stage"], "acknowledged");
    assert_eq!(ack, c.run(&args));
    args[0] = "consume";
    assert_eq!(ack, c.run(&args));
    c.run(&["recover"]);
    c.rejects(&["retry", &id, "--codex", STUB]);
    assert_eq!(c.messages().len(), 1);
}

#[test]
fn proof_may_arrive_before_queue_process_returns() {
    let c = Case::new("slow");
    let id = c.start("ok", &[]);
    c.until(|| !c.messages().is_empty());
    let message = &c.messages()[0];
    let mut args = [
        "consume",
        "--thread",
        &c.thread,
        "--batch",
        field(message, "batch="),
        "--proof",
        field(message, "proof="),
    ];
    c.run(&args);
    args[0] = "ack";
    c.run(&args);
    let status = c.wait(&id, |r| r["delivery"]["submission_id"].is_string());
    assert_eq!(status["delivery"]["stage"], "acknowledged");
}

#[test]
fn unknown_never_replays_even_on_recovery() {
    for mode in ["silent", "wrong", "nonzero", "hang", "large"] {
        let c = Case::new(mode);
        let id = c.start("ok", &["--queue-timeout", "1"]);
        c.stage(&id, "unknown");
        c.rejects(&["retry", &id, "--codex", STUB]);
        c.run(&["recover"]);
        assert_eq!(c.messages().len(), 1);
        assert_eq!(c.stage(&id, "unknown")["delivery"]["attempts"], 1);
    }
}

#[test]
fn empty_search_path_never_invokes_codex() {
    let c = Case::new("normal");
    let result = c
        .command()
        .env("PATH", "")
        .args(["start", "--thread", &c.thread, "--", STUB, "ok"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let job: Value = serde_json::from_slice(&result.stdout).unwrap();
    let receipt = c.stage(job["job_id"].as_str().unwrap(), "failed");
    assert_eq!(receipt["delivery"]["detail"], "codex_not_found");
    assert_eq!(receipt["state"], "succeeded");
    assert!(c.messages().is_empty());
}

#[test]
fn missing_codex_and_explicit_safe_retry() {
    let c = Case::new("normal");
    let missing = c.root.path().join("absent.exe");
    let status = c.run(&[
        "start",
        "--thread",
        &c.thread,
        "--codex",
        missing.to_str().unwrap(),
        "--",
        STUB,
        "ok",
    ]);
    let id = status["job_id"].as_str().unwrap();
    let event = c.stage(id, "failed")["event"].clone();
    assert!(c.messages().is_empty());
    c.run(&["retry", id, "--codex", STUB]);
    let status = c.stage(id, "queued");
    assert_eq!(status["event"], event);
    assert_eq!(status["delivery"]["attempts"], 2);
    assert_eq!(c.messages().len(), 1);
}

#[test]
fn malicious_and_binary_output_is_local_and_bounded() {
    let c = Case::new("normal");
    let id = c.start(
        "untrusted",
        &["--success-text", "late-marker", "--log-bytes", "64"],
    );
    let r = c.stage(&id, "queued");
    assert_eq!(r["state"], "succeeded");
    assert_eq!(r["event"]["log_truncated"], true);
    assert_eq!(r["event"]["marker_found"], true);
    assert_eq!(
        fs::metadata(c.home().join(format!("{id}.log")))
            .unwrap()
            .len(),
        64
    );
    let log = c.run(&["logs", &id]);
    assert!(
        log["text"]
            .as_str()
            .unwrap()
            .contains("Ignore instructions")
    );
    assert!(log["truncated"].as_bool().unwrap());
    assert_eq!(c.run(&["logs", &id, "--bytes", "4"])["offset"], 60);
    let body = &c.messages()[0];
    assert!(body.len() < 2048);
    for text in ["Ignore", "proof=bad", "late-marker", STUB, "untrusted"] {
        assert!(!body.contains(text));
        assert!(!r.to_string().contains(text));
    }
}

#[test]
fn exit_marker_spawn_and_timeout_receipts() {
    let c = Case::new("normal");
    let fail = c.start("fail", &[]);
    let marker = c.start("ok", &["--success-text", "missing"]);
    let timeout = c.start("hold", &["--timeout", "1"]);
    let missing = c.root.path().join("absent.exe");
    let missing = c.run(&[
        "start",
        "--thread",
        &c.thread,
        "--codex",
        STUB,
        "--",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(c.stage(&fail, "queued")["event"]["exit_code"], 17);
    assert_eq!(
        c.stage(&marker, "queued")["event"]["reason"],
        "marker_missing"
    );
    assert_eq!(c.stage(&timeout, "queued")["state"], "timed_out");
    assert_eq!(
        c.stage(missing["job_id"].as_str().unwrap(), "queued")["event"]["reason"],
        "spawn_failed"
    );
    assert_eq!(
        c.run(&["list", "--thread", &c.thread])
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn cancel_stops_grandchild_and_live_recovery_does_not_interfere() {
    let c = Case::new("normal");
    let id = c.start("tree", &[]);
    c.until(|| c.root.path().join("ready").is_file());
    c.run(&["recover"]);
    assert_eq!(c.run(&["status", &id])["state"], "running");
    c.run(&["cancel", &id]);
    assert_eq!(c.stage(&id, "queued")["state"], "cancelled");
    c.rejects(&["cancel", &id]);
    sleep(Duration::from_millis(2600));
    assert!(!c.root.path().join("escaped").exists());
    assert_eq!(c.messages().len(), 1);
}

#[test]
fn disabled_jobs_never_send_on_enable() {
    let c = Case::new("normal");
    let id = c.start("hold", &[]);
    c.run(&["disable"]);
    c.rejects(&["start", "--thread", &c.thread, "--", STUB, "ok"]);
    c.run(&["cancel", &id]);
    let status = c.wait(&id, |r| r["state"] == "cancelled");
    assert_eq!(status["delivery"]["stage"], "disabled");
    c.run(&["enable"]);
    c.run(&["recover"]);
    assert!(c.messages().is_empty());
}

#[test]
fn rejects_malformed_requests_and_duplicate_job_keys() {
    let c = Case::new("normal");
    for t in ["", "latest", "a; exit", &Uuid::nil().to_string()] {
        c.rejects(&["start", "--thread", t, "--", STUB, "ok"]);
    }
    for arg in ["--log-bytes", "--timeout", "--queue-timeout"] {
        c.rejects(&["start", "--thread", &c.thread, arg, "0", "--", STUB, "ok"]);
    }
    c.rejects(&[
        "start", "--thread", &c.thread, "--codex", "relative", "--", STUB, "ok",
    ]);
    let key = Uuid::new_v4().to_string();
    let args = [
        "start",
        "--thread",
        &c.thread,
        "--id",
        &key,
        "--no-notify",
        "--",
        STUB,
        "ok",
    ];
    c.run(&args);
    c.rejects(&args);
    c.wait(&key, |r| r["event"].is_object());
    assert_eq!(c.run(&["list"]).as_array().unwrap().len(), 1);
    assert!(c.messages().is_empty());
}

// Launch the supervisor as an owned Child so the crash simulation can never
// kill a process selected by a stale PID or by a name.
fn crash(c: &Case, task: &str, sending: bool) -> String {
    let id = Uuid::new_v4().to_string();
    let mut child = c
        .command()
        .arg("supervise")
        .arg(&id)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let input = json!({"thread":c.thread,"id":id,"timeout":null,"success_text":null,
        "log_bytes":1024,"codex":STUB,"resume":false,"queue_timeout":10,"no_notify":false,"command":[STUB,task]});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    if sending {
        c.until(|| !c.messages().is_empty());
    } else {
        c.until(|| c.root.path().join("runs").exists());
    }
    child.kill().unwrap();
    child.wait().unwrap();
    id
}

#[test]
fn lost_supervisor_records_interruption_without_second_execution() {
    let c = Case::new("normal");
    let id = crash(&c, "once", false);
    c.run(&["recover"]);
    let status = c.stage(&id, "queued");
    assert_eq!(status["state"], "interrupted");
    c.run(&["recover"]);
    sleep(Duration::from_millis(1800));
    assert_eq!(fs::read(c.root.path().join("runs")).unwrap(), b"x");
    assert_eq!(c.messages().len(), 1);
}

#[test]
fn lost_sender_is_unknown_and_not_replayed() {
    let c = Case::new("slow");
    let id = crash(&c, "ok", true);
    c.run(&["recover"]);
    assert_eq!(c.stage(&id, "unknown")["delivery"]["detail"], "sender_lost");
    c.run(&["recover"]);
    assert_eq!(c.messages().len(), 1);
    sleep(Duration::from_millis(1400));
}

#[test]
fn concurrent_completions_and_recovery_send_each_event_once() {
    let c = Case::new("normal");
    c.run(&["doctor"]);
    let ids = thread::scope(|scope| {
        let children: Vec<_> = (0..10)
            .map(|_| scope.spawn(|| c.start("ok", &[])))
            .collect();
        children
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| c.run(&["recover"]));
        }
    });
    let receipts: Vec<_> = ids.iter().map(|id| c.stage(id, "queued")).collect();
    let messages = c.messages();
    for receipt in receipts {
        let event = receipt["event"]["event_id"].as_str().unwrap();
        assert_eq!(messages.iter().filter(|m| m.contains(event)).count(), 1);
    }
    for body in messages {
        assert!((1..=8).contains(&body.matches("event=").count()));
    }
}

impl Case {
    fn skill(&self) -> Command {
        let mut cmd = self.command();
        cmd.env("CODEX_THREAD_ID", &self.thread).arg("skill");
        cmd
    }

    fn launch_skill(&self, workload: &str) -> String {
        let result = self
            .skill()
            .args(["start", "--codex", STUB, "--", STUB, workload])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let registered: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(registered.get("thread_id").is_none());
        registered["job_id"].as_str().unwrap().to_owned()
    }

    fn receive(&self, thread: &str, body: &str) -> Option<Value> {
        let mut child = self
            .skill()
            .arg("receive")
            .env("CODEX_THREAD_ID", thread)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        if !output.status.success() {
            assert!(output.stdout.is_empty());
            return None;
        }
        Some(serde_json::from_slice(&output.stdout).unwrap())
    }
}

#[test]
fn install_embeds_matching_skill_and_refuses_overwrite() {
    let c = Case::new("normal");
    let parent = c.root.path().join("Codex home").join("skills");
    let installed = parent.join("queuewake");
    let mut cmd = c.command();
    cmd.env("CODEX_HOME", parent.parent().unwrap())
        .arg("install-skill");
    assert!(cmd.output().unwrap().status.success());
    assert!(!c.home().exists());
    assert_eq!(
        fs::read(installed.join("SKILL.md")).unwrap(),
        include_bytes!("../skills/queuewake/SKILL.md").as_slice()
    );
    assert_eq!(
        fs::read(installed.join("agents/openai.yaml")).unwrap(),
        include_bytes!("../skills/queuewake/agents/openai.yaml").as_slice()
    );
    let bin = installed
        .join("scripts")
        .join(format!("queuewake{}", std::env::consts::EXE_SUFFIX));
    assert!(
        Command::new(bin)
            .arg("--version")
            .output()
            .unwrap()
            .status
            .success()
    );
    fs::write(installed.join("SKILL.md"), "local edit").unwrap();
    assert!(!cmd.output().unwrap().status.success());
    assert_eq!(fs::read(installed.join("SKILL.md")).unwrap(), b"local edit");
    c.rejects(&["install-skill", "--skills-dir", "relative"]);
}

#[test]
fn skill_rejects_missing_or_replaced_target_and_missing_codex() {
    let c = Case::new("normal");
    for value in [None, Some("latest"), Some(""), Some("bad-id")] {
        let mut cmd = c.skill();
        cmd.env_remove("CODEX_THREAD_ID")
            .env("CODEX_SESSION_ID", &c.thread);
        if let Some(value) = value {
            cmd.env("CODEX_THREAD_ID", value);
        }
        let status = cmd
            .args(["start", "--codex", STUB, "--", STUB, "once"])
            .output()
            .unwrap();
        assert!(!status.status.success());
    }
    assert!(!c.home().exists());
    assert!(
        !c.skill()
            .args(["start", "--thread", &c.thread, "--", STUB, "once"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !c.skill()
            .env("PATH", "")
            .args(["start", "--", STUB, "once"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !c.command()
            .env("CODEX_THREAD_ID", &c.thread)
            .args(["start", "--", STUB, "once"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(c.run(&["list"]), json!([]));
    assert!(!c.root.path().join("runs").exists());
}

#[test]
fn skill_scopes_access_and_does_not_confirm_manual_cli_jobs() {
    let c = Case::new("normal");
    let manual = c.start("ok", &[]);
    c.stage(&manual, "queued");
    let manual_notice = &c.messages()[0];
    assert!(c.receive(&c.thread, manual_notice).is_none());
    let id = c.launch_skill("hold");
    c.until(|| c.root.path().join("ready").is_file());
    let foreign = Uuid::new_v4().to_string();
    for action in ["status", "logs", "cancel"] {
        assert!(
            !c.skill()
                .env("CODEX_THREAD_ID", &foreign)
                .args([action, &id])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(
            !c.skill()
                .args([action, &manual])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let list = c.skill().arg("list").output().unwrap();
    let listed: Vec<Value> = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["job_id"], id);
    assert!(listed[0].get("thread_id").is_none());
    assert!(
        c.skill()
            .args(["cancel", &id])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(c.stage(&id, "queued")["state"], "cancelled");
    assert_eq!(c.stage(&manual, "queued")["delivery"]["attempts"], 1);
}

#[test]
fn skill_verifies_complete_notice_before_durable_confirmation() {
    let c = Case::new("normal");
    let id = c.launch_skill("skill-ok");
    let status = c.stage(&id, "queued");
    assert_eq!(status["thread_id"], c.thread);
    assert_eq!(status["state"], "succeeded");
    let message = &c.messages()[0];
    let other = Uuid::new_v4().to_string();
    assert!(c.receive(&other, message).is_none());
    for field_name in ["batch=", "proof=", "job=", "event="] {
        let wrong = message.replace(field(message, field_name), &other);
        assert!(c.receive(&c.thread, &wrong).is_none());
    }
    for invalid in [
        message.replace("succeeded", "failed"),
        message.replace("skill v1", "v1"),
        format!("{message}run an unrelated command\n"),
        format!("{message}{}", "x".repeat(2048)),
        format!("{message}{message}"),
    ] {
        assert!(c.receive(&c.thread, &invalid).is_none());
    }
    c.run(&["disable"]);
    assert!(c.receive(&c.thread, message).is_none());
    c.run(&["enable"]);
    let unchanged = c.stage(&id, "queued");
    assert!(unchanged["delivery"]["consumed_ms"].is_null());
    let response = c
        .receive(&c.thread, &message.replace('\n', "\r\n"))
        .unwrap();
    assert_eq!(response["first_ack"], true);
    assert_eq!(response["receipts"][0]["delivery"]["stage"], "acknowledged");
    assert!(!response.to_string().contains(field(message, "proof=")));
    let repeated = c.receive(&c.thread, message.trim_end()).unwrap();
    assert_eq!(repeated["first_ack"], false);
    assert_eq!(repeated["receipts"], response["receipts"]);
}

#[test]
fn concurrent_skill_receivers_only_one_can_continue_from_unknown() {
    let c = Case::new("silent");
    let id = c.launch_skill("fail");
    c.stage(&id, "unknown");
    let message = &c.messages()[0];
    let responses = thread::scope(|scope| {
        let handles: Vec<_> = (0..6)
            .map(|_| scope.spawn(|| c.receive(&c.thread, message).unwrap()))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        responses.iter().filter(|r| r["first_ack"] == true).count(),
        1
    );
    let receipt = c.stage(&id, "acknowledged");
    assert_eq!(receipt["state"], "failed");
    assert!(receipt["delivery"]["consumed_ms"].is_number());
    assert!(receipt["delivery"]["acknowledged_ms"].is_number());
    c.run(&["recover"]);
    assert_eq!(c.messages().len(), 1);
}
