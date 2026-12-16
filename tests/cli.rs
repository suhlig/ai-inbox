use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

fn cmd(dir: &TempDir) -> Command {
    let mut command = Command::cargo_bin("ai-inbox").unwrap();
    command
        .env("HOME", dir.path())
        .env("AI_INBOX_CONFIG", dir.path().join("config.toml"))
        .env("AI_INBOX_DB", dir.path().join("inbox.sqlite"))
        .env("AI_INBOX_HA_TOKEN_FILE", dir.path().join("ha-token"));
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
fn capture_check_list_decide_flow_without_calendar() {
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
    ]));
    assert_eq!(added["created"], true);
    assert_eq!(added["action"], "created");
    assert_eq!(added["item"]["state"], "created");
    assert_eq!(added["projection_status"], "pending");
    assert!(added["calendar_error"]
        .as_str()
        .unwrap()
        .contains("CalDAV username is not configured"));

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
        "pending"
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
    assert_eq!(decided["projection_status"], "pending");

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
fn undated_item_is_stored_absent_without_calendar() {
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
    assert_eq!(added["projection_status"], "absent");
    assert_eq!(added["item"]["projection"]["desired_state"], "absent");
    assert!(added["calendar_error"].is_null());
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
    assert_eq!(review["calendar_checked"], false);
    assert!(review["calendar_error"]
        .as_str()
        .unwrap()
        .contains("CalDAV username is not configured"));
    assert!(review["aging"]["untriaged"]["0_7"].is_number());
    let waiting = &review["queues"]["waiting_for"][0];
    assert_eq!(waiting["undated"], true);
    assert!(review["queues"]["due_and_overdue"][0]["overdue"]
        .as_bool()
        .unwrap());
    let issues = review["projection_issues"].as_array().unwrap();
    assert!(issues.iter().any(|issue| issue["source_key"] == "a"));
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
    assert_eq!(doctor["schema_version"], 1);
    assert_eq!(doctor["integrity_check"], "ok");
    assert_eq!(doctor["ha"]["configured"], false);

    let backup_path = dir.path().join("backup.sqlite");
    let backup = run_ok(cmd(&dir).args(["backup", "--to", backup_path.to_str().unwrap()]));
    assert_eq!(backup["integrity_check"], "ok");
    assert_eq!(backup["schema_version"], 1);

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

#[test]
fn doctor_reports_unconfigured_home_assistant_when_url_is_set() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        "ha_url = \"http://127.0.0.1:1\"\ncalendar_entity = \"calendar.ai_inbox\"\n",
    )
    .unwrap();
    let output = cmd(&dir).arg("doctor").output().unwrap();
    assert!(!output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["ok"], false);
    assert_eq!(value["ha"]["configured"], false);
    assert!(value["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().contains("token")));
}
