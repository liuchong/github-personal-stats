use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use github_personal_stats_collect::{antigravity, opencode, pi};
use github_personal_stats_core::DayBucket;
use rusqlite::Connection;

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let directory = std::env::temp_dir().join(format!(
        "gps-sources-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("scratch directory should be creatable");
    directory
}

fn spent(days: &BTreeMap<String, DayBucket>, date: &str, model: &str) -> (u64, u64, u64) {
    days.get(date)
        .and_then(|day| day.tokens.get(model))
        .map(|usage| (usage.input, usage.output, usage.cached))
        .unwrap_or_default()
}

fn write_lines(path: &Path, lines: &[&str]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("{}\n", lines.join("\n"))).unwrap();
}

#[test]
fn pi_sessions_track_model_changes_cache_writes_and_resume() {
    let home = scratch("pi");
    let state = home.join("state");
    assert!(
        pi::read(&home, &state, None, &mut BTreeMap::new())
            .unwrap()
            .is_empty()
    );

    write_lines(
        &pi::sessions_path(&home).join("proj/one.jsonl"),
        &[
            r#"{"type":"model_change","id":"1","timestamp":"2026-08-20T04:00:00.000Z","modelId":"kimi-for-coding"}"#,
            r#"{"type":"message","id":"2","timestamp":"2026-08-20T04:01:00.000Z","message":{"role":"assistant","model":"kimi-for-coding","usage":{"input":10,"output":20,"cacheRead":300,"cacheWrite":5}}}"#,
        ],
    );

    let mut days = BTreeMap::new();
    let moments = pi::read(&home, &state, None, &mut days).unwrap();
    let day = days.keys().next().expect("one Pi day should be recorded");
    assert_eq!(spent(&days, day, "kimi-for-coding"), (15, 20, 300));
    assert_eq!(moments.len(), 2);
    assert!(state.join("resume/pi").is_dir());

    let mut cached_days = BTreeMap::new();
    let cached_moments = pi::read(&home, &state, None, &mut cached_days).unwrap();
    assert_eq!(days, cached_days);
    assert_eq!(moments.len(), cached_moments.len());
}

#[test]
fn opencode_reads_session_message_and_pushes_down_since() {
    let home = scratch("opencode-v2");
    assert!(
        opencode::read(&home, None, &mut BTreeMap::new())
            .unwrap()
            .is_empty()
    );

    let db = opencode::database_path(&home);
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE session_message (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL,
                type TEXT NOT NULL,
                data TEXT NOT NULL
            );",
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO session_message VALUES (?1, 's1', ?2, ?3, 'assistant', ?4)",
            (
                "m1",
                1_796_529_600_000_i64,
                1_796_529_660_000_i64,
                r#"{"model":{"id":"gpt-5.6"},"tokens":{"input":100,"output":20,"reasoning":5,"cache":{"read":400,"write":10}}}"#,
            ),
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO session_message VALUES (?1, 's1', ?2, ?3, 'assistant', ?4)",
            (
                "m2",
                1_796_875_200_000_i64,
                1_796_875_260_000_i64,
                r#"{"modelID":"claude-opus-5","tokens":{"input":200,"output":30,"reasoning":15,"cache":{"read":800,"write":25}}}"#,
            ),
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO session_message VALUES (?1, 's1', ?2, ?3, 'user', ?4)",
            (
                "m3",
                1_796_875_300_000_i64,
                1_796_875_300_000_i64,
                r#"{"tokens":{"input":999,"output":999}}"#,
            ),
        )
        .unwrap();

    let mut all_days = BTreeMap::new();
    let all_moments = opencode::read(&home, None, &mut all_days).unwrap();
    assert_eq!(all_days.len(), 2);
    assert_eq!(all_moments.len(), 4);

    let mut since_days = BTreeMap::new();
    let since_moments = opencode::read(&home, Some("2026-12-08"), &mut since_days).unwrap();
    assert_eq!(since_days.len(), 1);
    let day = since_days.keys().next().unwrap();
    assert_eq!(spent(&since_days, day, "claude-opus-5"), (225, 45, 800));
    assert_eq!(since_moments.len(), 2);
}

#[test]
fn opencode_falls_back_to_legacy_message_table() {
    let home = scratch("opencode-v1");
    let db = opencode::database_path(&home);
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE message (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL,
                data TEXT NOT NULL
            );",
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO message VALUES ('m1', 's1', ?1, ?2, ?3)",
            (
                1_787_208_000_000_i64,
                1_787_208_000_000_i64,
                r#"{"role":"assistant","modelID":"minimax-m2","tokens":{"input":50,"output":12,"reasoning":3,"cache":{"read":100,"write":0}}}"#,
            ),
        )
        .unwrap();

    let mut days = BTreeMap::new();
    let moments = opencode::read(&home, None, &mut days).unwrap();
    let day = days.keys().next().unwrap();
    assert_eq!(spent(&days, day, "minimax-m2"), (50, 15, 100));
    assert_eq!(moments.len(), 1);
}

#[test]
fn antigravity_counts_planner_checkpoints_and_overlong_lines() {
    let home = scratch("antigravity");
    let state = home.join("state");
    assert!(
        antigravity::read(&home, &state, None, &mut BTreeMap::new())
            .unwrap()
            .is_empty()
    );

    let big_body = "a".repeat(70 * 1024);
    let overlong_line = format!(
        r#"{{"type":"PLANNER_RESPONSE","created_at":"2026-08-20T04:03:00Z","model":"gemini-4-neon","input_tokens":300,"cache_read_tokens":400,"output_tokens":40,"content":"{big_body}"}}"#
    );
    let log_path = antigravity::brain_path(&home)
        .join("conv-1")
        .join(".system_generated/logs/transcript.jsonl");
    write_lines(
        &log_path,
        &[
            r#"{"type":"USER_INPUT","created_at":"2026-08-20T04:00:00Z","content":"example \"input_tokens\": 999999"}"#,
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-08-20T04:01:00Z","model":"gemini-4-neon","input_tokens":100,"cache_read_tokens":500,"output_tokens":25,"content":"ok"}"#,
            r#"{"type":"CHECKPOINT","created_at":"2026-08-20T04:02:00Z","source":"SYSTEM","input_tokens":50,"cache_read_tokens":200,"output_tokens":10}"#,
            &overlong_line,
        ],
    );

    let mut days = BTreeMap::new();
    let moments = antigravity::read(&home, &state, None, &mut days).unwrap();
    let day = days
        .keys()
        .next()
        .expect("one Antigravity day should be recorded");
    assert_eq!(spent(&days, day, "gemini-4-neon"), (450, 75, 1100));
    assert_eq!(moments.len(), 4);
    assert!(state.join("resume/antigravity").is_dir());

    let mut cached_days = BTreeMap::new();
    let cached_moments = antigravity::read(&home, &state, None, &mut cached_days).unwrap();
    assert_eq!(days, cached_days);
    assert_eq!(moments.len(), cached_moments.len());
}

#[test]
fn pi_opencode_and_antigravity_count_successful_edits_and_replay() {
    let home = scratch("edit-lines");
    let state = home.join("state");
    write_lines(
        &pi::sessions_path(&home).join("proj/one.jsonl"),
        &[
            r#"{"type":"message","timestamp":"2026-12-20T12:00:00Z","message":{"role":"assistant","model":"pi-model","content":[{"type":"toolCall","id":"one","name":"edit","arguments":{"path":"main.rs","oldText":"old","newText":"new\nmore"}},{"type":"toolCall","id":"two","name":"write","arguments":{"path":"failed.rs","content":"no"}}]}}"#,
            r#"{"type":"message","timestamp":"2026-12-20T12:01:00Z","message":{"role":"toolResult","toolCallId":"one","isError":false}}"#,
            r#"{"type":"message","timestamp":"2026-12-20T12:02:00Z","message":{"role":"toolResult","toolCallId":"two","isError":true}}"#,
        ],
    );
    write_lines(
        &antigravity::brain_path(&home).join("proj/.system_generated/logs/transcript.jsonl"),
        &[
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-12-20T12:00:00Z","model":"agy-model","status":"DONE","step_index":1,"tool_calls":[{"name":"edit_file","args":{"Path":"\"main.py\"","Edits":"[]"}},{"name":"write_file","args":{"Path":"\"new.py\"","Content":"\"one\\ntwo\\n\""}},{"name":"write_file","args":{"Path":"\"session.json\"","Content":"\"one\\ntwo\\n\""}}]}"#,
            r#"{"type":"GENERIC","created_at":"2026-12-20T12:01:00Z","status":"DONE","step_index":2,"content":"Made 1 replacement in main.py starting at line 1 (+3/-2 lines)."}"#,
            r#"{"type":"GENERIC","created_at":"2026-12-20T12:02:00Z","status":"DONE","step_index":3,"content":"Created file."}"#,
            r#"{"type":"GENERIC","created_at":"2026-12-20T12:03:00Z","status":"DONE","step_index":4,"content":"Created file."}"#,
        ],
    );
    let db = opencode::database_path(&home);
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(db).unwrap();
    connection.execute_batch("CREATE TABLE session_message (id TEXT PRIMARY KEY, type TEXT, time_created INTEGER, time_updated INTEGER, data TEXT); CREATE TABLE session_part (message_id TEXT, type TEXT, time_created INTEGER, time_updated INTEGER, data TEXT);").unwrap();
    connection
        .execute(
            "INSERT INTO session_message VALUES ('m1','assistant',1797768000000,1797768000000,?1)",
            [r#"{"model":{"id":"oc-model"}}"#],
        )
        .unwrap();
    connection.execute("INSERT INTO session_part VALUES ('m1','tool',1797768000000,1797768000000,?1)", [r#"{"name":"edit","state":{"status":"completed","metadata":{"files":[{"file":"main.ts","additions":4,"deletions":3}]}}}"#]).unwrap();
    let read = || {
        let mut days = BTreeMap::new();
        pi::read(&home, &state, None, &mut days).unwrap();
        opencode::read(&home, None, &mut days).unwrap();
        antigravity::read(&home, &state, None, &mut days).unwrap();
        days
    };
    let first = read();
    assert_eq!(read(), first);
    let facts: Vec<_> = first.values().flat_map(|day| &day.lines).collect();
    assert_eq!(facts.len(), 3);
    for (language, model, added, deleted) in [
        ("Rust", "pi-model", 2, 1),
        ("Python", "agy-model", 5, 2),
        ("TypeScript", "oc-model", 4, 3),
    ] {
        assert!(facts.iter().any(|fact| fact.language == language
            && fact.model == model
            && fact.added == added
            && fact.deleted == deleted));
    }
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn known_custom_languages_and_assets_have_distinct_categories() {
    use github_personal_stats_collect::language::from_extension;
    for (extension, expected) in [
        (".赋", "赋"),
        ("FU", "赋"),
        (".eli", "Eliscript"),
        ("ml", "OCaml"),
        ("mli", "OCaml"),
        ("pm", "Perl"),
        ("png", "Images"),
        ("svg", "Images"),
        ("obj", "3D Models"),
        ("gltf", "3D Models"),
        ("blend", "3D Models"),
        ("unknown", "Other"),
    ] {
        assert_eq!(from_extension(extension), expected);
    }
}
