//! The small local facts: what time it is, which machine this is, and which
//! editors have said hello. Each is load-bearing for a snapshot that has to
//! merge cleanly with snapshots from other machines.

use std::{fs, path::PathBuf};

use github_personal_stats_collect::{
    CollectError, Settings, clock, collect, cursor,
    machine::{identity, state_directory},
    presence, transcripts, validate_since,
};
use rusqlite::Connection;

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("gps-local-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a scratch directory");
    root
}

#[test]
fn a_timestamp_is_written_in_the_one_shape_everything_else_reads() {
    // 24 August 2026, 19:00:00 UTC.
    assert_eq!(clock::utc_timestamp(1_787_598_000), "2026-08-24T19:00:00Z");
}

#[test]
fn the_epoch_itself_is_not_a_special_case() {
    assert_eq!(clock::utc_timestamp(0), "1970-01-01T00:00:00Z");
}

#[test]
fn a_leap_year_does_not_shift_the_date() {
    // 29 February 2024 exists, and a naive day count would call this 1 March.
    assert_eq!(clock::utc_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
}

#[test]
fn the_last_second_of_a_year_stays_in_that_year() {
    assert_eq!(clock::utc_timestamp(1_767_225_599), "2025-12-31T23:59:59Z");
}

#[test]
fn the_clock_reads_a_time_in_the_range_this_code_could_be_running_in() {
    let now = clock::now();

    assert!(now > 1_700_000_000, "not before this was written: {now}");
    let stamp = clock::utc_timestamp(now);
    assert_eq!(stamp.len(), 20, "{stamp}");
    assert!(stamp.ends_with('Z'), "{stamp}");
}

#[test]
fn a_machine_keeps_the_same_name_once_it_has_one() {
    // Snapshots are filed per machine, so a name that changed between runs would
    // accumulate duplicate history rather than extend it.
    let root = scratch("identity");

    let first = identity(&root).expect("a machine should be able to name itself");
    let second = identity(&root).expect("the name should be found again");

    assert_eq!(first, second);
    assert!(first.starts_with("m-"), "{first}");
}

#[test]
fn two_machines_do_not_pick_the_same_name() {
    let one = identity(&scratch("one")).unwrap();
    let other = identity(&scratch("other")).unwrap();

    assert_ne!(one, other);
}

#[test]
fn a_name_carries_nothing_about_who_or_where_this_is() {
    // The whole point of minting one: a hostname would identify the machine, and
    // a snapshot may be published somewhere public.
    let name = identity(&scratch("anonymous")).unwrap();

    let allowed = |c: char| c.is_ascii_hexdigit();
    assert!(
        name.strip_prefix("m-")
            .is_some_and(|rest| rest.chars().all(allowed)),
        "a name should be nothing but hex: {name}"
    );
}

#[test]
fn state_is_kept_somewhere_belonging_to_this_tool() {
    let path = state_directory(&PathBuf::from("/home/someone"));

    assert!(
        path.to_string_lossy().contains("github-personal-stats"),
        "{path:?}"
    );
    assert!(path.is_absolute(), "{path:?}");
}

#[test]
fn an_editor_that_has_said_nothing_leaves_nothing_to_read() {
    let announced = presence::read(&scratch("silent"));

    assert!(announced.is_empty());
}

#[test]
fn an_editor_that_announces_itself_can_be_read_back() {
    let root = scratch("hello");

    presence::announce(&root, "vscode", "1.4.0").expect("a hello should be recorded");
    let announced = presence::read(&root);

    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].editor, "vscode");
    assert_eq!(announced[0].version, "1.4.0");
    assert!(announced[0].at > 1_700_000_000);
}

#[test]
fn announcing_again_replaces_the_earlier_one_rather_than_piling_up() {
    // A window reloaded twenty times is still one editor.
    let root = scratch("reload");

    presence::announce(&root, "vscode", "1.4.0").unwrap();
    presence::announce(&root, "vscode", "1.4.1").unwrap();
    let announced = presence::read(&root);

    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].version, "1.4.1");
}

#[test]
fn two_editors_are_both_remembered() {
    let root = scratch("two-editors");

    presence::announce(&root, "vscode", "1.4.0").unwrap();
    presence::announce(&root, "neovim", "0.1.0").unwrap();

    assert_eq!(presence::read(&root).len(), 2);
}

#[test]
fn a_damaged_record_reads_as_nobody_rather_than_bringing_the_report_down() {
    // The file is one document, so a damaged one cannot be partly believed. It
    // says nobody announced, which is what a missing file would say too, and the
    // next editor to start will write it afresh.
    let root = scratch("damaged");
    presence::announce(&root, "vscode", "1.4.0").unwrap();
    fs::write(presence::path(&root), "{ not json at all").unwrap();

    assert!(presence::read(&root).is_empty());

    presence::announce(&root, "vscode", "1.4.0").expect("a later hello should still land");
    assert_eq!(presence::read(&root).len(), 1);
}

#[test]
fn the_most_recent_announcement_is_read_first() {
    let root = scratch("ordering");
    let path = presence::path(&root);
    fs::write(
        &path,
        r#"[{"editor":"old","version":"1","at":1000},
            {"editor":"new","version":"1","at":2000}]"#,
    )
    .unwrap();

    let announced = presence::read(&root);

    assert_eq!(announced[0].editor, "new");
    assert_eq!(announced[1].editor, "old");
}

#[test]
fn validate_since_accepts_calendar_dates_and_rejects_malformed_ones() {
    assert_eq!(validate_since("2026-12-08").unwrap(), "2026-12-08");
    assert_eq!(validate_since("2024-02-29").unwrap(), "2024-02-29");

    for bad in [
        "",
        "2026-12-8",
        "2026/12/08",
        "2026-00-01",
        "2026-13-01",
        "2026-02-29",
        "2026-04-31",
        "2026-12-00",
    ] {
        assert!(
            matches!(validate_since(bad), Err(CollectError::Rejected { .. })),
            "{bad:?} should be rejected"
        );
    }
}

#[test]
fn collect_with_since_drops_days_before_the_cutoff() {
    let root = scratch("since-cutoff");
    let db = cursor::database_path(&root);
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE scored_commits (
                commitHash TEXT, commitDate TEXT,
                tabLinesAdded INTEGER, tabLinesDeleted INTEGER,
                composerLinesAdded INTEGER, composerLinesDeleted INTEGER,
                humanLinesAdded INTEGER, humanLinesDeleted INTEGER,
                blankLinesAdded INTEGER, blankLinesDeleted INTEGER,
                linesAdded INTEGER, linesDeleted INTEGER
             );
             CREATE TABLE ai_code_hashes (
                createdAt INTEGER, source TEXT, model TEXT,
                fileExtension TEXT, requestId TEXT, fileName TEXT
             );",
        )
        .unwrap();

    let codex_file = transcripts::codex_path(&root).join("2026/12/session.jsonl");
    fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
    fs::write(
        &codex_file,
        concat!(
            r#"{"timestamp":"2026-12-06T04:00:00.000Z","type":"turn_context","payload":{"model":"gpt"}}"#,
            "\n",
            r#"{"timestamp":"2026-12-06T04:01:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":10}}}}"#,
            "\n",
            r#"{"timestamp":"2026-12-10T04:00:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":200,"cached_input_tokens":0,"output_tokens":20}}}}"#,
            "\n",
            r#"{"timestamp":"2026-12-10T04:02:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":50,"cached_input_tokens":0,"output_tokens":5}}}}"#,
            "\n",
        ),
    )
    .unwrap();

    let settings = Settings {
        home: root.clone(),
        state_dir: root.join("state"),
        snapshot: root.join("record"),
        idle_timeout_seconds: 300,
        since: Some("2026-12-08".to_owned()),
    };

    let snapshot = collect(&settings).expect("collection with --since should succeed");
    let dates = snapshot
        .days
        .iter()
        .map(|day| day.date.as_str())
        .collect::<Vec<_>>();
    assert_eq!(dates, ["2026-12-10"]);
    assert_eq!(snapshot.days[0].measure("agent").seconds, 120);
}

#[test]
fn collect_succeeds_without_a_cursor_database() {
    let root = scratch("no-cursor");
    let codex_file = transcripts::codex_path(&root).join("2026/12/session.jsonl");
    fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
    fs::write(
        &codex_file,
        concat!(
            r#"{"timestamp":"2026-12-10T04:00:00.000Z","type":"turn_context","payload":{"model":"gpt"}}"#,
            "\n",
            r#"{"timestamp":"2026-12-10T04:01:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":50,"cached_input_tokens":0,"output_tokens":5}}}}"#,
            "\n",
        ),
    )
    .unwrap();

    let settings = Settings {
        home: root.clone(),
        state_dir: root.join("state"),
        snapshot: root.join("record"),
        idle_timeout_seconds: 300,
        since: None,
    };

    let snapshot = collect(&settings).expect("missing Cursor DB should not abort collection");
    assert_eq!(snapshot.days.len(), 1);
    assert_eq!(snapshot.days[0].date, "2026-12-10");
}
