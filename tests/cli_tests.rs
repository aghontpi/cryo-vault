use assert_cmd::Command;
use predicates::prelude::*;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::path::Path;
use tempfile::TempDir;

const TEST_TIMESTAMP: i64 = 1_700_000_000; // 2023-11-14

fn cryo_command(db_path: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cryo-vault"));
    cmd.env("CRYO_DB_PATH", db_path);
    cmd
}

#[test]
fn test_capture_dry_run_reports_no_saved_observation_or_import() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("db");
    let root = temp_dir.path().join("imports");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("session.json"),
        r#"{"session_id":"dry","messages":[{"role":"user","content":"hello"}]}"#,
    )
    .unwrap();

    for _ in 0..2 {
        cryo_command(&db_path)
            .env("CRYO_CAPTURE_IMPORT_ROOTS", &root)
            .args([
                "capture",
                "run",
                "--platform",
                "generic",
                "--dry-run",
                "--verbose",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "dry runs do not save observations",
            ))
            .stdout(predicate::str::contains("Capture would write 0"))
            .stderr(predicate::str::contains("dry run does not save it"));
    }
    cryo_command(&db_path)
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &root)
        .args(["capture", "run", "--platform", "generic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("unstable 1"));
}

#[test]
fn test_cli_capture_run_and_idempotency() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let import_root = temp_dir.path().join(".cryo-vault/imports");
    std::fs::create_dir_all(&import_root).unwrap();
    std::fs::write(
        import_root.join("session.json"),
        r#"{"session_id":"capture-one","messages":[{"role":"user","content":"capture me"},{"role":"assistant","content":"done"}]}"#,
    )
    .unwrap();

    cryo_command(&db_path)
        .env("HOME", temp_dir.path())
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args(["capture", "run", "--platform", "generic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("unstable 1"));

    cryo_command(&db_path)
        .env("HOME", temp_dir.path())
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args(["capture", "run", "--platform", "generic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("imported 1"));

    cryo_command(&db_path)
        .arg("search")
        .arg("capture me")
        .assert()
        .success()
        .stdout(predicate::str::contains("capture-generic-"));
}

#[test]
fn test_cli_capture_verbose_first_pass_guidance_is_safe() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let import_root = temp_dir.path().join("imports");
    std::fs::create_dir_all(&import_root).unwrap();
    let transcript = import_root.join("pending.json");
    std::fs::write(
        &transcript,
        r#"{"session_id":"pending","messages":[{"role":"user","content":"private transcript body"}]}"#,
    )
    .unwrap();

    cryo_command(&db_path)
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args(["capture", "run", "--platform", "generic"])
        .assert()
        .success()
        .stdout(predicate::str::contains("unstable 1"));

    let output = cryo_command(&db_path)
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args([
            "capture",
            "run",
            "--platform",
            "generic",
            "--settle",
            "0s",
            "-v",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("Capture:"));
    assert!(!stdout.contains(transcript.to_str().unwrap()));
    assert!(!stdout.contains("— imported"));
    assert!(!stdout.contains("private transcript body"));
    assert_eq!(stderr.matches(transcript.to_str().unwrap()).count(), 1);
    assert!(stderr.contains("imported"));
}

#[test]
fn test_cli_capture_no_session_id_deduplicates_across_paths_and_state_reset() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let import_root = temp_dir.path().join("imports");
    std::fs::create_dir_all(&import_root).unwrap();
    let transcript = r#"{"messages":[{"role":"user","content":"same visible transcript"},{"role":"assistant","content":"same answer"}]}"#;
    std::fs::write(import_root.join("one.json"), transcript).unwrap();
    std::fs::write(import_root.join("two.json"), transcript).unwrap();

    let first = cryo_command(&db_path)
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args([
            "capture",
            "run",
            "--platform",
            "generic",
            "--settle",
            "0s",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(first.status.success());
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(report["imported_sessions"], 1);

    std::fs::remove_file(db_path.join("capture-state.json")).unwrap();
    let second = cryo_command(&db_path)
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args([
            "capture",
            "run",
            "--platform",
            "generic",
            "--settle",
            "0s",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(second.status.success());
    let report: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(report["imported_sessions"], 0);

    cryo_command(&db_path)
        .arg("stats")
        .assert()
        .success()
        .stdout(predicate::str::contains("Total Sessions:   1"));
}

#[test]
fn test_cli_capture_changed_no_session_id_keeps_one_latest_revision() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let import_root = temp_dir.path().join("imports");
    std::fs::create_dir_all(&import_root).unwrap();
    let transcript = import_root.join("revisable.json");
    std::fs::write(
        &transcript,
        r#"{"messages":[{"role":"user","content":"old visible text"}]}"#,
    )
    .unwrap();

    for expected in [1, 1] {
        let output = cryo_command(&db_path)
            .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
            .args([
                "capture",
                "run",
                "--platform",
                "generic",
                "--settle",
                "0s",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["imported_sessions"], expected);
        if expected == 1 {
            std::fs::write(
                &transcript,
                r#"{"messages":[{"role":"user","content":"new visible text"}]}"#,
            )
            .unwrap();
        }
    }

    cryo_command(&db_path)
        .arg("stats")
        .assert()
        .success()
        .stdout(predicate::str::contains("Total Sessions:   1"));
    cryo_command(&db_path)
        .args(["show", "--diagnostics"])
        .assert()
        .success()
        .stdout(predicate::str::contains("capture_revision: 2"))
        .stdout(predicate::str::contains("new visible text").not());
    cryo_command(&db_path)
        .args(["search", "new visible text"])
        .assert()
        .success()
        .stdout(predicate::str::contains("capture-generic-"));
    cryo_command(&db_path)
        .args(["search", "old visible text"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No matches found"));
}

#[test]
fn test_cli_capture_reimports_reverted_no_session_id_revision() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let import_root = temp_dir.path().join("imports");
    std::fs::create_dir_all(&import_root).unwrap();
    let transcript = import_root.join("revertible.json");

    for content in ["revision A", "revision B", "revision A"] {
        std::fs::write(
            &transcript,
            format!(r#"{{"messages":[{{"role":"user","content":"{content}"}}]}}"#),
        )
        .unwrap();
        let output = cryo_command(&db_path)
            .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
            .args([
                "capture",
                "run",
                "--platform",
                "generic",
                "--settle",
                "0s",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["imported_sessions"], 1, "{content}");
    }

    cryo_command(&db_path)
        .arg("stats")
        .assert()
        .success()
        .stdout(predicate::str::contains("Total Sessions:   1"));
}

#[test]
fn test_cli_capture_json_settle_imports_without_transcript_content() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let import_root = temp_dir.path().join("imports");
    std::fs::create_dir_all(&import_root).unwrap();
    std::fs::write(
        import_root.join("settled.json"),
        r#"{"session_id":"settled","messages":[{"role":"user","content":"do not print this transcript"}]}"#,
    )
    .unwrap();

    let output = cryo_command(&db_path)
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args([
            "capture",
            "run",
            "--platform",
            "generic",
            "--settle",
            "0s",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["imported_sessions"], 1);
    assert_eq!(report["discovered_by_platform"]["generic"], 1);
    assert_eq!(report["candidates"][0]["outcome"], "imported");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("do not print this transcript"));
}

#[test]
fn test_cli_capture_malformed_file_is_named_on_stderr() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let import_root = temp_dir.path().join("imports");
    std::fs::create_dir_all(&import_root).unwrap();
    let transcript = import_root.join("malformed.json");
    std::fs::write(&transcript, "not valid json").unwrap();

    let output = cryo_command(&db_path)
        .env("CRYO_CAPTURE_IMPORT_ROOTS", &import_root)
        .args([
            "capture",
            "run",
            "--platform",
            "generic",
            "--settle",
            "0s",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["failed_files"], 1);
    assert_eq!(report["candidates"][0]["outcome"], "failed");
    assert!(String::from_utf8_lossy(&output.stderr).contains(transcript.to_str().unwrap()));
    assert!(String::from_utf8_lossy(&output.stdout).contains(transcript.to_str().unwrap()));
}

#[test]
fn test_cli_capture_scheduler_dry_run_and_time_validation() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    cryo_command(&db_path)
        .args(["capture", "install", "--time", "01:15", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains("01:15"));

    cryo_command(&db_path)
        .args(["capture", "install", "--time", "25:00", "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("capture time must be HH:MM"));
}

#[test]
fn test_cli_capture_hint_queues_only_json_result() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    cryo_command(&db_path)
        .args(["capture", "hint", "--platform", "antigravity", "--stdin"])
        .write_stdin(
            r#"{"conversationId":"conversation-1","transcriptPath":"/tmp/transcript.jsonl"}"#,
        )
        .assert()
        .success()
        .stdout("{\"queued\":true}\n")
        .stderr(predicate::str::is_empty());

    assert!(!db_path.join("capture-state.json").exists());
    assert_eq!(
        std::fs::read_dir(db_path.join("capture-hints"))
            .unwrap()
            .count(),
        1
    );
}

/// Tests that the `stats` command works correctly on an empty database.
/// Verifies that the output contains "Database Statistics" and "Total Sessions: 0".
#[test]
fn test_cli_stats_empty() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    cryo_command(&db_path)
        .arg("stats")
        .assert()
        .success()
        .stdout(predicate::str::contains("Database Statistics"))
        .stdout(predicate::str::contains("Total Sessions:   0"));
}

/// Tests the basic workflow of adding a session via stdin and searching for it.
/// Validates:
/// - Adding a session with `add` command via JSON input
/// - Stats command shows correct session count
/// - Search command finds the session by content
#[test]
fn test_cli_add_and_search() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    // Add session via stdin
    let session_json = format!(
        r#"{{
        "id": "s1",
        "title": "CLI Test",
        "source": "test",
        "model": "gpt-4",
        "created_at": {},
        "metadata": {{}},
        "messages": [
            {{
                "role": "user",
                "content": "Hello CLI"
            }}
        ]
    }}"#,
        TEST_TIMESTAMP
    );

    cryo_command(&db_path)
        .arg("add")
        .write_stdin(session_json)
        .assert()
        .success();

    // Verify stats
    cryo_command(&db_path)
        .arg("stats")
        .assert()
        .success()
        .stdout(predicate::str::contains("Total Sessions:   1"));

    // Search
    cryo_command(&db_path)
        .arg("search")
        .arg("Hello")
        .assert()
        .success()
        .stdout(predicate::str::contains("[s1] CLI Test"));

    cryo_command(&db_path)
        .args(["show", "s1", "--diagnostics"])
        .assert()
        .success()
        .stdout(predicate::str::contains("importer: \"add\""))
        .stdout(predicate::str::contains("source_path: \"unknown\""))
        .stdout(predicate::str::contains("source_session_id: \"s1\""))
        .stdout(predicate::str::contains("records_read:"))
        .stdout(predicate::str::contains("visible_messages_extracted:"))
        .stdout(predicate::str::contains("records_skipped_by_reason:"))
        .stdout(predicate::str::contains("malformed_records:"));
}

/// Tests adding sessions via the streaming interface.
/// Validates:
/// - Processing streaming events (session_start, message, finalize)
/// - Correct session archival count
/// - Search can find the streamed session
#[test]
fn test_cli_add_stream() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    let event1 = r#"{"type":"session_start", "session_id":"ws1", "metadata":{}}"#;
    let event2 = r#"{"type":"message", "session_id":"ws1", "message":{"id":"m1","role":"user","content":"Streamed Msg"}}"#;
    let event3 = r#"{"type":"finalize", "session_id":"ws1"}"#;
    let input = format!("{}\n{}\n{}", event1, event2, event3);

    cryo_command(&db_path)
        .arg("add")
        .arg("--stream")
        .write_stdin(input)
        .assert()
        .success()
        .stdout(predicate::str::contains("Archived 1 sessions"));

    // Verify search
    cryo_command(&db_path)
        .arg("search")
        .arg("Streamed")
        .assert()
        .success()
        .stdout(predicate::str::contains("[ws1] Untitled")); // No title in stream

    cryo_command(&db_path)
        .args(["show", "ws1", "--diagnostics"])
        .assert()
        .success()
        .stdout(predicate::str::contains("importer: \"stream\""))
        .stdout(predicate::str::contains("parser_version:"))
        .stdout(predicate::str::contains("source_platform: \"unknown\""))
        .stdout(predicate::str::contains("source_path: \"unknown\""))
        .stdout(predicate::str::contains("source_session_id: \"ws1\""));
}

/// Tests the `show` command to display a specific session by ID.
/// Validates:
/// - Adding a session
/// - Retrieving and displaying the session with correct title
#[test]
fn test_cli_show() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    // Add session
    let session_json = r#"{
        "id": "show_me",
        "title": "Show Title",
        "metadata": {},
        "messages": []
    }"#;

    cryo_command(&db_path)
        .arg("add")
        .write_stdin(session_json)
        .assert()
        .success();

    // Show
    cryo_command(&db_path)
        .arg("show")
        .arg("show_me")
        .assert()
        .success()
        .stdout(predicate::str::contains("Title: Show Title"));
}

/// Tests the `first` and `last` commands for retrieving sessions by creation order.
/// Validates:
/// - Adding multiple sessions
/// - `first N` command retrieves the first N sessions
/// - `last N` command retrieves the last N sessions
#[test]
fn test_cli_first_last() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    // Add 3 sessions
    for i in 1..=3 {
        let session = format!(r#"{{ "id": "s{}", "messages": [] }}"#, i);
        cryo_command(&db_path)
            .arg("add")
            .write_stdin(session)
            .assert()
            .success();
    }

    // Test First 2
    cryo_command(&db_path)
        .arg("first")
        .arg("2")
        .assert()
        .success()
        .stdout(predicate::str::contains("first 2"));

    // Test Last 2
    cryo_command(&db_path)
        .arg("last")
        .arg("2")
        .assert()
        .success()
        .stdout(predicate::str::contains("last 2"));
}

#[test]
fn test_cli_first_last_source_filter_is_chronological() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    for (id, source, created_at) in [
        ("old-codex", "codex", 1_700_000_001),
        ("middle-claude", "claude-code", 1_700_000_002),
        ("new-codex", "codex", 1_700_000_003),
    ] {
        cryo_command(&db_path)
            .arg("add")
            .write_stdin(format!(
                r#"{{"id":"{id}","source":"{source}","created_at":{created_at},"messages":[]}}"#
            ))
            .assert()
            .success();
    }

    cryo_command(&db_path)
        .args(["first", "1", "--source", "codex"])
        .assert()
        .success()
        .stdout(predicate::str::contains("old-codex"))
        .stdout(predicate::str::contains("new-codex").not());
    cryo_command(&db_path)
        .args(["last", "1", "--source", "codex"])
        .assert()
        .success()
        .stdout(predicate::str::contains("new-codex"))
        .stdout(predicate::str::contains("old-codex").not());
}

#[test]
fn test_cli_audit_provenance_reports_source_less_legacy_session() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    cryo_command(&db_path)
        .arg("add")
        .write_stdin(r#"{"id":"legacy-session","messages":[]}"#)
        .assert()
        .success();

    cryo_command(&db_path)
        .args(["audit", "provenance"])
        .assert()
        .success()
        .stdout(predicate::str::contains("legacy-session"))
        .stdout(predicate::str::contains(
            "original source cannot be reconstructed",
        ))
        .stdout(predicate::str::contains("Untraceable sessions: 1"));
}

/// Tests the `reindex` command to rebuild the search index.
/// Validates:
/// - Adding a session
/// - Reindexing with --yes flag
/// - Correct count of reindexed sessions
#[test]
fn test_cli_reindex() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    // Add data
    let session = r#"{ "id": "s1", "messages": [] }"#;
    cryo_command(&db_path)
        .arg("add")
        .write_stdin(session)
        .assert()
        .success();

    cryo_command(&db_path)
        .arg("reindex")
        .arg("--yes")
        .assert()
        .success()
        .stdout(predicate::str::contains("Reindexed 1 sessions"));
}

/// Tests error handling when adding invalid JSON input.
/// Validates that the command fails with appropriate error message.
#[test]
fn test_cli_add_invalid_json() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    cryo_command(&db_path)
        .arg("add")
        .write_stdin("not valid json")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Failed to parse input"));
}

/// Tests error handling for invalid date format in search command.
/// Validates that --after flag with invalid date produces appropriate error.
#[test]
fn test_cli_search_invalid_date() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    cryo_command(&db_path)
        .arg("search")
        .arg("query")
        .arg("--after")
        .arg("invalid-date")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Invalid date format"));
}

/// Tests the date range filtering functionality in search command.
/// Validates:
/// - Adding a session with specific timestamp (1700000000 = 2023-11-14)
/// - --after flag correctly includes sessions after the specified date
/// - --before flag correctly excludes sessions after the specified date
#[test]
fn test_cli_search_date_range() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    // Add session with specific date (1700000000 = 2023-11-14)
    let session = format!(
        r#"{{ "id": "s1", "created_at": {}, "messages": [{{"role":"user","content":"test"}}] }}"#,
        TEST_TIMESTAMP
    );
    cryo_command(&db_path)
        .arg("add")
        .write_stdin(session)
        .assert()
        .success();

    // Search After (Match)
    cryo_command(&db_path)
        .arg("search")
        .arg("test")
        .arg("--after")
        .arg("2023-11-01")
        .assert()
        .success()
        .stdout(predicate::str::contains("[s1]"));

    // Search Before (No Match)
    cryo_command(&db_path)
        .arg("search")
        .arg("test")
        .arg("--before")
        .arg("2023-01-01")
        .assert()
        .success()
        .stdout(predicate::str::contains("No matches found"));
}

/// Tests the `show` command behavior when session ID doesn't exist.
/// Validates that the command fails (or succeeds with message) as expected.
#[test]
fn test_cli_show_not_found() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    cryo_command(&db_path)
        .arg("show")
        .arg("unknown_id")
        .assert()
        .success() // Should succeed but print "not found"
        .stdout(predicate::str::contains("Session not found"));
}

/// Tests importing ChatGPT export format (array of conversations).
/// Validates:
/// - Parsing ChatGPT export JSON structure with conversation mapping
/// - Successful import with appropriate success message
/// - Imported session is retrievable with correct title
#[test]
fn test_cli_add_chatgpt_export() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    // Minimal ChatGPT export format (Array of conversations)
    let export = r#"[
        {
            "id": "conv1",
            "title": "GPT Chat",
            "create_time": 1600000000,
            "mapping": {},
            "current_node": null
        }
    ]"#;

    cryo_command(&db_path)
        .arg("add")
        .write_stdin(export)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Imported 1 ChatGPT conversations to",
        ));

    // Verify it exists
    cryo_command(&db_path)
        .arg("show")
        .arg("conv1")
        .assert()
        .success()
        .stdout(predicate::str::contains("GPT Chat"));
}

/// Tests importing multiple sessions via JSON array input.
/// Validates:
/// - Parsing array of session objects
/// - Correct count of imported sessions in output
#[test]
fn test_cli_add_array() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    let array = r#"[
        { "id": "a1", "messages": [] },
        { "id": "a2", "messages": [] }
    ]"#;

    cryo_command(&db_path)
        .arg("add")
        .write_stdin(array)
        .assert()
        .success()
        .stdout(predicate::str::contains("Imported 2 sessions"));
}

/// Tests the cancellation flow for the reindex command.
/// Validates that reindex without --yes flag can be cancelled via stdin input.
#[test]
fn test_cli_reindex_cancel() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");

    cryo_command(&db_path)
        .arg("reindex") // No --yes
        .write_stdin("n\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("Cancelled"));
}

#[test]
fn test_cli_capture_deepseek_harness_and_private_diagnostics() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let dsh_home = temp_dir.path().join(".dsh");
    let session_dir = dsh_home
        .join("sessions")
        .join("--Users-example-project--")
        .join("session-deepseek-fixture-v4");
    std::fs::create_dir_all(&session_dir).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/capture/deepseek-harness-v4.jsonl");
    std::fs::copy(fixture, session_dir.join("session.v4.jsonl")).unwrap();

    let output = cryo_command(&db_path)
        .env("DSH_HOME", &dsh_home)
        .args([
            "capture",
            "run",
            "--platform",
            "deepseek-harness",
            "--settle",
            "0s",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["imported_sessions"], 1);
    assert_eq!(report["failed_files"], 0);
    assert_eq!(report["discovered_by_platform"]["deepseek-harness"], 1);
    assert_eq!(report["candidates"][0]["outcome"], "imported");
    for canary in [
        "REASONING SECRET CANARY",
        "STREAM SECRET CANARY",
        "REPLAY SECRET CANARY",
        "RAW RESPONSE SECRET CANARY",
        "SYSTEM SECRET CANARY",
        "HEADER SECRET CANARY",
        "ATTACHMENT SECRET CANARY",
    ] {
        assert!(!stdout.contains(canary), "stdout leaked {canary}");
        assert!(!stderr.contains(canary), "stderr leaked {canary}");
    }

    cryo_command(&db_path)
        .env("DSH_HOME", &dsh_home)
        .args(["show", "--diagnostics"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "source_platform: \"deepseek-harness\"",
        ))
        .stdout(predicate::str::contains(
            "parser_version: \"capture-v3-deepseek-harness-v4\"",
        ))
        .stdout(predicate::str::contains("capture_revision: 1"))
        .stdout(predicate::str::contains("records_read: 10"))
        .stdout(predicate::str::contains("opaque reasoning"))
        .stdout(predicate::str::contains("REASONING SECRET CANARY").not());

    cryo_command(&db_path)
        .args(["search", "DeepSeek visible response"])
        .assert()
        .success()
        .stdout(predicate::str::contains("DeepSeek Harness capture"))
        .stdout(predicate::str::contains("capture-deepseek-harness-"));
    cryo_command(&db_path)
        .args(["last", "1", "--source", "dsh"])
        .assert()
        .success()
        .stdout(predicate::str::contains("DeepSeek Harness capture"))
        .stdout(predicate::str::contains("Source: deepseek-harness"));
    for hidden in [
        "REASONING SECRET CANARY",
        "STREAM SECRET CANARY",
        "REPLAY SECRET CANARY",
        "SYSTEM SECRET CANARY",
        "HEADER SECRET CANARY",
    ] {
        cryo_command(&db_path)
            .args(["search", hidden])
            .assert()
            .success()
            .stdout(predicate::str::contains("No matches found."));
    }
    cryo_command(&db_path)
        .arg("stats")
        .assert()
        .success()
        .stdout(predicate::str::contains("Total Sessions:   1"));

    let again = cryo_command(&db_path)
        .env("DSH_HOME", &dsh_home)
        .args(["capture", "run", "--platform", "dsh", "--json"])
        .output()
        .unwrap();
    assert!(again.status.success());
    let again_report: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(again_report["imported_sessions"], 0);
    assert_eq!(again_report["candidates"][0]["outcome"], "unchanged");
}

fn create_opencode_db(data_home: &Path) -> std::path::PathBuf {
    let data_dir = data_home.join("opencode");
    std::fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("opencode.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE session_v2 (
            id TEXT PRIMARY KEY,
            parent_id TEXT,
            title TEXT,
            directory TEXT,
            model TEXT,
            version TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL
        );
        CREATE TABLE session_message (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            type TEXT NOT NULL,
            seq INTEGER NOT NULL,
            data TEXT NOT NULL,
            time_updated INTEGER NOT NULL
        );
        CREATE TABLE session_part (
            message_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            type TEXT NOT NULL,
            call_id TEXT,
            data TEXT NOT NULL,
            time_updated INTEGER NOT NULL,
            PRIMARY KEY (message_id, ordinal)
        );
        "#,
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_v2 (id, parent_id, title, directory, model, version, time_created, time_updated) \
         VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            "ses_d3c714befffd7Vjbm6qUUhS9NA",
            "Continue prior ChatGPT conversation",
            "/Users/example/vimthread",
            json!({"id": "deepseek-v4.1-flash", "providerID": "opencode-go", "variant": "max"})
                .to_string(),
            "2.6.7",
            1798577239076i64,
            1798579021152i64
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_v2 (id, parent_id, title, directory, model, version, time_created, time_updated) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            "ses_child_subagent",
            "ses_d3c714befffd7Vjbm6qUUhS9NA",
            "Explore subagent",
            "/Users/example/vimthread",
            json!({"id": "deepseek-v4.1-flash", "providerID": "opencode-go"}).to_string(),
            "2.6.7",
            1798577239077i64,
            1798579021153i64
        ],
    )
    .unwrap();
    let insert_message = |id: &str, session_id: &str, kind: &str, seq: i64, data: Value| {
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, data, time_updated) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                session_id,
                kind,
                seq,
                data.to_string(),
                1798579000000i64 + seq
            ],
        )
        .unwrap();
    };
    insert_message(
        "msg_user",
        "ses_d3c714befffd7Vjbm6qUUhS9NA",
        "user",
        0,
        json!({"text": "visible OpenCode question", "files": [{"data": "BASE64 USER SECRET"}]}),
    );
    insert_message(
        "msg_assistant",
        "ses_d3c714befffd7Vjbm6qUUhS9NA",
        "assistant",
        1,
        json!({"content": []}),
    );
    insert_message(
        "msg_system",
        "ses_d3c714befffd7Vjbm6qUUhS9NA",
        "system",
        2,
        json!({"text": "SYSTEM SECRET CANARY"}),
    );
    insert_message(
        "msg_child_user",
        "ses_child_subagent",
        "user",
        0,
        json!({"text": "SUBAGENT SECRET PROMPT"}),
    );
    insert_message(
        "msg_child_assistant",
        "ses_child_subagent",
        "assistant",
        1,
        json!({"content": [{"type": "text", "text": "subagent answer"}]}),
    );
    let insert_part = |message_id: &str,
                       session_id: &str,
                       ordinal: i64,
                       kind: &str,
                       call_id: Option<&str>,
                       data: Value| {
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, data, time_updated) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                message_id,
                session_id,
                ordinal,
                kind,
                call_id,
                data.to_string(),
                1798579010000i64 + ordinal
            ],
        )
        .unwrap();
    };
    insert_part(
        "msg_assistant",
        "ses_d3c714befffd7Vjbm6qUUhS9NA",
        0,
        "reasoning",
        None,
        json!({"type": "reasoning", "text": "REASONING SECRET CANARY"}),
    );
    insert_part(
        "msg_assistant",
        "ses_d3c714befffd7Vjbm6qUUhS9NA",
        1,
        "text",
        None,
        json!({"type": "text", "text": "Visible OpenCode answer"}),
    );
    insert_part(
        "msg_assistant",
        "ses_d3c714befffd7Vjbm6qUUhS9NA",
        2,
        "tool",
        Some("call_1"),
        json!({
            "type": "tool",
            "id": "call_1",
            "name": "shell",
            "state": {
                "status": "completed",
                "input": {"command": "pwd"},
                "content": [
                    {"type": "text", "text": "visible tool output"},
                    {"type": "file", "mime": "image/png", "name": "/tmp/shot.png", "uri": "data:image/png;base64,BASE64 FILE SECRET"}
                ]
            }
        }),
    );
    db_path
}

#[test]
fn test_cli_capture_opencode_visible_only_idempotent_and_resumable() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join(".cryo");
    let data_home = temp_dir.path().join(".local/share");
    let opencode_db = create_opencode_db(&data_home);

    let first = cryo_command(&db_path)
        .env("HOME", temp_dir.path())
        .env("XDG_DATA_HOME", &data_home)
        .args([
            "capture",
            "run",
            "--platform",
            "opencode",
            "--settle",
            "0s",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(first.status.success(), "{:?}", first);
    let stdout = String::from_utf8_lossy(&first.stdout);
    let stderr = String::from_utf8_lossy(&first.stderr);
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(report["imported_sessions"], 1);
    assert_eq!(report["failed_files"], 0);
    assert_eq!(report["discovered_by_platform"]["opencode"], 1);
    assert_eq!(report["candidates"][0]["platform"], "opencode");
    assert_eq!(report["candidates"][0]["outcome"], "imported");
    for canary in [
        "REASONING SECRET CANARY",
        "SYSTEM SECRET CANARY",
        "BASE64 USER SECRET",
        "BASE64 FILE SECRET",
        "SUBAGENT SECRET PROMPT",
    ] {
        assert!(!stdout.contains(canary), "stdout leaked {canary}");
        assert!(!stderr.contains(canary), "stderr leaked {canary}");
    }

    cryo_command(&db_path)
        .args(["show", "--diagnostics"])
        .assert()
        .success()
        .stdout(predicate::str::contains("source_platform: \"opencode\""))
        .stdout(predicate::str::contains(
            "parser_version: \"capture-v1-opencode-v2\"",
        ))
        .stdout(predicate::str::contains("capture_revision: 1"))
        .stdout(predicate::str::contains("opaque reasoning"))
        .stdout(predicate::str::contains("REASONING SECRET CANARY").not());

    cryo_command(&db_path)
        .args(["search", "Visible OpenCode answer"])
        .assert()
        .success()
        .stdout(predicate::str::contains("capture-opencode-"));
    for hidden in [
        "REASONING SECRET CANARY",
        "SYSTEM SECRET CANARY",
        "BASE64 USER SECRET",
        "BASE64 FILE SECRET",
        "SUBAGENT SECRET PROMPT",
    ] {
        cryo_command(&db_path)
            .args(["search", hidden])
            .assert()
            .success()
            .stdout(predicate::str::contains("No matches found."));
    }
    cryo_command(&db_path)
        .args(["last", "1", "--source", "opencode"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Continue prior ChatGPT conversation",
        ))
        .stdout(predicate::str::contains("Source: opencode"))
        .stdout(predicate::str::contains("Model: deepseek-v4.1-flash"));

    let unchanged = cryo_command(&db_path)
        .env("HOME", temp_dir.path())
        .env("XDG_DATA_HOME", &data_home)
        .args(["capture", "run", "--platform", "opencode", "--json"])
        .output()
        .unwrap();
    assert!(unchanged.status.success());
    let unchanged_report: Value = serde_json::from_slice(&unchanged.stdout).unwrap();
    assert_eq!(unchanged_report["imported_sessions"], 0);
    assert_eq!(unchanged_report["candidates"][0]["outcome"], "unchanged");

    let conn = Connection::open(&opencode_db).unwrap();
    conn.execute(
        "INSERT INTO session_message (id, session_id, type, seq, data, time_updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            "msg_user_2",
            "ses_d3c714befffd7Vjbm6qUUhS9NA",
            "user",
            3,
            json!({"text": "follow up OpenCode question"}).to_string(),
            1798579022000i64
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message (id, session_id, type, seq, data, time_updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            "msg_assistant_2",
            "ses_d3c714befffd7Vjbm6qUUhS9NA",
            "assistant",
            4,
            json!({"content": []}).to_string(),
            1798579022001i64
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, data, time_updated) VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6)",
        params![
            "msg_assistant_2",
            "ses_d3c714befffd7Vjbm6qUUhS9NA",
            0,
            "text",
            json!({"type": "text", "text": "second OpenCode answer"}).to_string(),
            1798579022002i64
        ],
    )
    .unwrap();
    conn.execute(
        "UPDATE session_v2 SET time_updated = ?1 WHERE id = ?2",
        params![1798579022152i64, "ses_d3c714befffd7Vjbm6qUUhS9NA"],
    )
    .unwrap();
    drop(conn);

    let resumed = cryo_command(&db_path)
        .env("HOME", temp_dir.path())
        .env("XDG_DATA_HOME", &data_home)
        .args([
            "capture",
            "run",
            "--platform",
            "opencode",
            "--settle",
            "0s",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(resumed.status.success(), "{:?}", resumed);
    let resumed_report: Value = serde_json::from_slice(&resumed.stdout).unwrap();
    assert_eq!(resumed_report["imported_sessions"], 1);
    assert_eq!(resumed_report["candidates"][0]["outcome"], "imported");
    cryo_command(&db_path)
        .args(["show", "--diagnostics"])
        .assert()
        .success()
        .stdout(predicate::str::contains("capture_revision: 2"));
    cryo_command(&db_path)
        .args(["search", "second OpenCode answer"])
        .assert()
        .success()
        .stdout(predicate::str::contains("capture-opencode-"));
    cryo_command(&db_path)
        .args(["last", "1", "--source", "opencode"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Messages: 4"));
}
