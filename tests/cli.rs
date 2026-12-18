use std::fs;
use std::path::PathBuf;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

const FAKE_HELPER: &str = r#"#!/usr/bin/env python3
import json, sys
from pathlib import Path

state_path = Path(__file__).with_name("fake_reminders_state.json")
if len(sys.argv) < 3:
    print(json.dumps({"ok": False, "code": "usage", "error": "usage"}))
    sys.exit(1)
action = sys.argv[1]
state = json.loads(state_path.read_text()) if state_path.exists() else {"next": 1, "reminders": []}
if action == "list":
    print(json.dumps({"ok": True, "reminders": state["reminders"]}))
elif action == "create":
    spec = json.loads(sys.stdin.read())
    rid = f"reminder-{state['next']}"
    created = float(state["next"])
    state["next"] += 1
    state["reminders"].append({
        "id": rid,
        "name": spec["name"],
        "body": spec["body"],
        "due_date": spec.get("due_date"),
        "url": spec.get("url"),
        "completed": False,
        "created_at": created,
    })
    state_path.write_text(json.dumps(state))
    print(json.dumps({"ok": True, "id": rid}))
elif action == "update":
    rid = sys.argv[3]
    spec = json.loads(sys.stdin.read())
    for reminder in state["reminders"]:
        if reminder["id"] == rid:
            reminder.update({
                "name": spec["name"],
                "body": spec["body"],
                "due_date": spec.get("due_date"),
                "url": spec.get("url"),
            })
    state_path.write_text(json.dumps(state))
    print(json.dumps({"ok": True, "id": rid}))
elif action == "delete":
    rid = sys.argv[3]
    state["reminders"] = [r for r in state["reminders"] if r["id"] != rid]
    state_path.write_text(json.dumps(state))
    print(json.dumps({"ok": True, "id": rid}))
else:
    print(json.dumps({"ok": False, "code": "usage", "error": "unknown action"}))
    sys.exit(1)
"#;

fn fake_helper(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("fake_reminders_helper.py");
    if !path.exists() {
        fs::write(&path, FAKE_HELPER).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&path, permissions).unwrap();
        }
    }
    path
}

fn fake_reminders(dir: &TempDir) -> PathBuf {
    dir.path().join("fake_reminders_state.json")
}

fn read_fake_reminders(dir: &TempDir) -> Value {
    let raw = fs::read_to_string(fake_reminders(dir)).unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn cmd(dir: &TempDir) -> Command {
    let mut command = Command::cargo_bin("ai-inbox").unwrap();
    command
        .env("HOME", dir.path())
        .env("AI_INBOX_CONFIG", dir.path().join("config.toml"))
        .env("AI_INBOX_DB", dir.path().join("inbox.sqlite"))
        .env("AI_INBOX_REMINDERS_HELPER", fake_helper(dir));
    command
}

fn cmd_without_bridge(dir: &TempDir) -> Command {
    let mut command = Command::cargo_bin("ai-inbox").unwrap();
    command
        .env("HOME", dir.path())
        .env("AI_INBOX_CONFIG", dir.path().join("config.toml"))
        .env("AI_INBOX_DB", dir.path().join("inbox.sqlite"))
        .env(
            "AI_INBOX_REMINDERS_HELPER",
            dir.path().join("missing-helper"),
        );
    command
}

fn run_ok(command: &mut Command) -> Value {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "command failed: status={:?}\nstdout={}\nstderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn run_err(command: &mut Command) -> Value {
    let output = command.output().unwrap();
    assert!(!output.status.success(), "command unexpectedly succeeded");
    serde_json::from_slice(&output.stderr).unwrap()
}

#[test]
fn version_is_json() {
    let dir = TempDir::new().unwrap();
    let value = run_ok(cmd(&dir).arg("version"));
    assert_eq!(value["name"], "ai-inbox");
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn capture_check_list_decide_flow_with_fake_reminders() {
    let dir = TempDir::new().unwrap();

    let check = run_ok(cmd(&dir).args(["check", "--source-key", "consorsbank:doc:638"]));
    assert_eq!(check["known"], false);
    assert_eq!(check["action"], "create");

    let dry = run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "consorsbank:doc:638",
        "--source",
        "Consorsbank",
        "--source-date",
        "2026-10-15",
        "--title",
        "AGB zustimmen",
        "--category",
        "Finanzen",
        "--due-date",
        "2026-12-16",
        "--dry-run",
    ]));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["action"], "create");
    let still_unknown = run_ok(cmd(&dir).args(["check", "--source-key", "consorsbank:doc:638"]));
    assert_eq!(still_unknown["known"], false);

    let added = run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "consorsbank:doc:638",
        "--source",
        "Consorsbank",
        "--source-date",
        "2026-10-15",
        "--title",
        "AGB zustimmen",
        "--category",
        "Finanzen",
        "--due-date",
        "2026-12-16",
        "--source-url",
        "file:///tmp/statement.pdf",
        "--source-url",
        "https://example.com/context",
    ]));
    assert_eq!(added["created"], true);
    assert_eq!(added["action"], "created");
    assert_eq!(added["item"]["state"], "created");
    assert_eq!(
        added["item"]["source_urls"],
        serde_json::json!(["file:///tmp/statement.pdf", "https://example.com/context"])
    );
    assert_eq!(added["projection_status"], "present");
    assert!(added["projection_error"].is_null());
    let reminders = read_fake_reminders(&dir);
    assert_eq!(reminders["reminders"][0]["due_date"], "2026-12-16");
    assert_eq!(
        reminders["reminders"][0]["url"],
        "file:///tmp/statement.pdf"
    );
    let body = reminders["reminders"][0]["body"].as_str().unwrap();
    assert!(body.contains("Quelle-Link: file:///tmp/statement.pdf"));
    assert!(body.contains("Quelle-Link: https://example.com/context"));

    // Idempotent add: no duplicate, same item id.
    let again = run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "consorsbank:doc:638",
        "--source",
        "Consorsbank",
        "--source-date",
        "2026-10-15",
        "--title",
        "AGB zustimmen",
        "--category",
        "Finanzen",
        "--due-date",
        "2026-12-16",
    ]));
    assert_eq!(again["created"], false);
    assert_eq!(again["action"], "exists");
    assert_eq!(again["item"]["id"], added["item"]["id"]);

    let check = run_ok(cmd(&dir).args(["check", "--source-key", "consorsbank:doc:638"]));
    assert_eq!(check["known"], true);
    assert_eq!(check["action"], "exists");

    let listed = run_ok(cmd(&dir).args(["list", "--state", "created"]));
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["items"][0]["source_key"], "consorsbank:doc:638");
    assert_eq!(listed["items"][0]["projection"]["desired_state"], "present");
    assert_eq!(
        listed["items"][0]["projection"]["projected_state"],
        "present"
    );

    let history = run_ok(cmd(&dir).args(["list", "--history"]));
    assert_eq!(
        history["items"][0]["decisions"].as_array().unwrap().len(),
        1
    );

    let decided = run_ok(cmd(&dir).args([
        "decide",
        "--source-key",
        "consorsbank:doc:638",
        "--decision",
        "waiting",
        "--reason",
        "Antwort der Bank abwarten",
        "--actor",
        "human",
        "--recheck-after",
        "2027-01-05",
        "--outcome",
        "AGB bestätigt",
        "--next-action",
        "Online-Banking prüfen",
        "--waiting-on",
        "Consorsbank",
    ]));
    assert_eq!(decided["item"]["state"], "waiting");
    assert_eq!(decided["item"]["waiting_on"], "Consorsbank");
    assert_eq!(decided["desired_state"], "present");
    assert_eq!(decided["projection_status"], "present");

    let check = run_ok(cmd(&dir).args([
        "--today",
        "2026-12-16",
        "check",
        "--source-key",
        "consorsbank:doc:638",
    ]));
    assert_eq!(check["action"], "wait");
    let check_due = run_ok(cmd(&dir).args([
        "--today",
        "2027-01-05",
        "check",
        "--source-key",
        "consorsbank:doc:638",
    ]));
    assert_eq!(check_due["action"], "recheck");

    let resurfaced = run_ok(cmd(&dir).args([
        "--today",
        "2027-01-05",
        "add",
        "--source-key",
        "consorsbank:doc:638",
        "--source",
        "Consorsbank",
        "--source-date",
        "2026-10-15",
        "--title",
        "AGB zustimmen",
        "--category",
        "Finanzen",
    ]));
    assert_eq!(resurfaced["action"], "recheck");
    assert_eq!(resurfaced["resurfaced"], true);
    assert_eq!(resurfaced["item"]["state"], "created");
    assert_eq!(resurfaced["item"]["due_date"], "2027-01-05");
    assert_eq!(resurfaced["projection_status"], "present");

    let decided = run_ok(cmd(&dir).args([
        "decide",
        "--source-key",
        "consorsbank:doc:638",
        "--decision",
        "promoted",
        "--reason",
        "in Privat verschoben",
        "--actor",
        "human",
    ]));
    assert_eq!(decided["item"]["state"], "promoted");
    assert_eq!(decided["projection_status"], "absent");

    // Promoted items keep accepting source-link backfills without re-projecting.
    let linked = run_ok(cmd(&dir).args([
        "set-sources",
        "--source-key",
        "consorsbank:doc:638",
        "--source-url",
        "file:///tmp/statement.pdf",
        "--source-url",
        "https://example.com/archive",
    ]));
    assert_eq!(linked["action"], "sources_updated");
    assert_eq!(linked["item"]["state"], "promoted");
    assert_eq!(
        linked["item"]["source_urls"],
        serde_json::json!(["file:///tmp/statement.pdf", "https://example.com/archive"])
    );
    assert_eq!(linked["projection_status"], "absent");
    assert!(read_fake_reminders(&dir)["reminders"]
        .as_array()
        .unwrap()
        .is_empty());

    let conflict = run_err(cmd(&dir).args([
        "decide",
        "--source-key",
        "consorsbank:doc:638",
        "--decision",
        "dismissed",
        "--reason",
        "late",
    ]));
    assert!(conflict["error"].as_str().unwrap().contains("terminal"));
}

#[test]
fn undated_item_projects_without_due_date() {
    let dir = TempDir::new().unwrap();
    let added = run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "waiting:1",
        "--source",
        "Finanzamt",
        "--source-date",
        "2026-12-01",
        "--title",
        "Rückmeldung abwarten",
    ]));
    assert_eq!(added["created"], true);
    assert_eq!(added["projection_status"], "present");
    assert_eq!(added["item"]["projection"]["desired_state"], "present");
    assert!(added["item"]["projection"]["projected_start"].is_null());
    assert!(added["projection_error"].is_null());
    let reminders = read_fake_reminders(&dir);
    assert_eq!(reminders["reminders"][0]["due_date"], Value::Null);
}

#[test]
fn missing_bridge_leaves_projection_pending() {
    let dir = TempDir::new().unwrap();
    let added = run_ok(cmd_without_bridge(&dir).args([
        "add",
        "--source-key",
        "waiting:2",
        "--source",
        "Finanzamt",
        "--source-date",
        "2026-12-01",
        "--title",
        "Rückmeldung abwarten",
    ]));
    assert_eq!(added["created"], true);
    assert_eq!(added["projection_status"], "pending");
    assert!(added["projection_error"]
        .as_str()
        .unwrap()
        .contains("cannot run Reminders helper"));
}

#[test]
fn review_exposes_queues_and_aging() {
    let dir = TempDir::new().unwrap();
    run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "a",
        "--source",
        "S",
        "--source-date",
        "2026-12-01",
        "--title",
        "Overdue",
        "--due-date",
        "2026-12-10",
    ]));
    run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "b",
        "--source",
        "S",
        "--source-date",
        "2026-12-01",
        "--title",
        "Waiting undated",
    ]));
    run_ok(cmd(&dir).args([
        "decide",
        "--source-key",
        "b",
        "--decision",
        "waiting",
        "--reason",
        "waiting for reply",
        "--waiting-on",
        "Someone",
    ]));
    run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "c",
        "--source",
        "S",
        "--source-date",
        "2026-12-01",
        "--title",
        "Someday",
    ]));
    run_ok(cmd(&dir).args([
        "decide",
        "--source-key",
        "c",
        "--decision",
        "deferred",
        "--reason",
        "someday/maybe",
    ]));
    run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "d",
        "--source",
        "S",
        "--source-date",
        "2026-12-01",
        "--title",
        "Tickler",
    ]));
    run_ok(cmd(&dir).args([
        "decide",
        "--source-key",
        "d",
        "--decision",
        "deferred",
        "--reason",
        "check later",
        "--recheck-after",
        "2026-12-15",
    ]));

    let review = run_ok(cmd(&dir).args(["--today", "2026-12-16", "review"]));
    assert_eq!(review["counts"]["untriaged"], 1);
    assert_eq!(review["counts"]["due_and_overdue"], 1);
    assert_eq!(review["counts"]["waiting_for"], 1);
    assert_eq!(review["counts"]["tickler_due"], 1);
    assert_eq!(review["counts"]["someday_maybe"], 1);
    assert_eq!(review["reminders_checked"], true);
    assert!(review["reminders_error"].is_null());
    assert!(review["aging"]["untriaged"]["0_7"].is_number());
    let waiting = &review["queues"]["waiting_for"][0];
    assert_eq!(waiting["undated"], true);
    assert!(review["queues"]["due_and_overdue"][0]["overdue"]
        .as_bool()
        .unwrap());
    let issues = review["projection_issues"].as_array().unwrap();
    assert!(issues.is_empty());
}

#[test]
fn doctor_backup_verify_and_restore_roundtrip() {
    let dir = TempDir::new().unwrap();
    run_ok(cmd(&dir).args([
        "add",
        "--source-key",
        "k1",
        "--source",
        "Consorsbank",
        "--source-date",
        "2026-10-15",
        "--title",
        "AGB zustimmen",
        "--due-date",
        "2026-12-16",
    ]));

    let doctor = run_ok(cmd(&dir).arg("doctor"));
    assert_eq!(doctor["ok"], true);
    assert_eq!(doctor["schema_version"], 3);
    assert_eq!(doctor["integrity_check"], "ok");
    assert_eq!(doctor["reminders"]["list_found"], true);

    let backup_path = dir.path().join("backup.sqlite");
    let backup = run_ok(cmd(&dir).args(["backup", "--to", backup_path.to_str().unwrap()]));
    assert_eq!(backup["integrity_check"], "ok");
    assert_eq!(backup["schema_version"], 3);

    let verified =
        run_ok(cmd(&dir).args(["verify-backup", "--file", backup_path.to_str().unwrap()]));
    assert_eq!(verified["integrity_check"], "ok");

    let restored_path = dir.path().join("restored.sqlite");
    let restored = run_ok(cmd(&dir).args([
        "restore",
        "--from",
        backup_path.to_str().unwrap(),
        "--to",
        restored_path.to_str().unwrap(),
    ]));
    assert_eq!(restored["integrity_check"], "ok");
    assert_eq!(restored["items"], 1);
    assert_eq!(restored["decisions"], 1);

    let mut restored_cmd = cmd(&dir);
    restored_cmd.env("AI_INBOX_DB", &restored_path);
    let listed = run_ok(restored_cmd.args(["list"]));
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["items"][0]["source_key"], "k1");
}
