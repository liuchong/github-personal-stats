//! Terminal-agent activity, token usage and completed file changes.
//!
//! Two agents, two formats, the same two questions. Both keep a file per session
//! under a directory of their own, and both write one JSON object per line, so
//! both are read the same way — a line at a time, parsing only the lines that
//! could carry what is wanted.
//!
//! Reading these matters more than it looks. Measurement of one month's record
//! found eight thousand minutes in which the editor saw an agent write code and
//! thirteen thousand further minutes in which only a terminal agent was working:
//! more work happening outside the editor's view than inside it. A measure built
//! on the editor alone does not merely undercount those hours, it fills them in
//! by interpolation, which is a guess where there is evidence to be had.
//!
//! Reading the files rather than asking the agents to report also gives the
//! record its history: a hook installed today knows nothing about last month,
//! and these files go back as far as the agent has been used.
//!
//! Only timestamps, model names, token counts and aggregate line counts by
//! language are retained. File paths and edit contents are discarded after
//! measuring changes, and arbitrary shell commands do not establish line counts.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::Duration,
};

use github_personal_stats_core::{Author, DayBucket, TokenUsage, UNKNOWN_LANGUAGE};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::{
    clock::LocalCalendar,
    edits,
    error::CollectError,
    resume::{self, Captured, LineRow, Moment, TokenRow},
    sessions::{Event, Part},
};

/// Ordinary records have a small bound; edit records can contain complete diffs.
pub(crate) const LINE_LIMIT: usize = 64 * 1024;
const EDIT_LIMIT: usize = 4 * 1024 * 1024;

/// Where each agent keeps its sessions, relative to the home directory.
const CODEX_SESSIONS: [&str; 2] = [".codex", "sessions"];
const CLAUDE_SESSIONS: [&str; 2] = [".claude", "projects"];

pub fn codex_path(home: &Path) -> PathBuf {
    home.join(CODEX_SESSIONS[0]).join(CODEX_SESSIONS[1])
}

pub fn claude_path(home: &Path) -> PathBuf {
    home.join(CLAUDE_SESSIONS[0]).join(CLAUDE_SESSIONS[1])
}

/// Reads whichever of the two records is present, adding tokens to `days` and
/// returning the moments the sessions were seen at.
///
/// A missing directory is not an error: it means that agent was never used here,
/// and a machine that only ever ran one of them should not have to say so.
pub fn read(
    home: &Path,
    state_dir: &Path,
    since: Option<&str>,
    days: &mut BTreeMap<String, DayBucket>,
) -> Result<Vec<Event>, CollectError> {
    let mut calendar = LocalCalendar::new()?;
    let mut moments = Vec::new();
    let floor_ms = resume::since_floor_seconds(since).map(|second| second * 1000);
    read_codex(home, state_dir, floor_ms, &mut calendar, days, &mut moments)?;
    read_claude(
        &claude_path(home),
        state_dir,
        floor_ms,
        &mut calendar,
        days,
        &mut moments,
    )?;
    moments.sort_by_key(|moment| moment.second);
    Ok(moments)
}

/// Notes that an agent was working at this instant.
///
/// Every timestamped line is evidence of that, whatever the line was about, which
/// is the whole of what a moment claims. What it does not claim is a file: these
/// carry no language, and the time they account for is filed under the unnamed
/// one rather than being spread over the languages the editor happened to see.
/// Naming it would put hours against a language on no evidence at all.
pub(crate) fn observed(
    calendar: &mut LocalCalendar,
    stamp: &str,
    model: &str,
    moments: &mut Vec<Event>,
) -> Result<(), CollectError> {
    let Some(instant) = crate::clock::instant_from_iso8601(stamp) else {
        return Ok(());
    };
    let day = calendar.day(instant)?;
    moments.push(Event {
        second: instant,
        day,
        languages: vec![Part::new(UNKNOWN_LANGUAGE, Some(Author::Agent), 1).by(model_name(model))],
    });
    Ok(())
}

/// Codex counts tokens twice over: a running total for the session and the cost
/// of the last request. They agree — the totals are the running sum of the
/// requests — and the per-request figure is the one taken, because a session that
/// runs past midnight spends on both days and only the per-request figure can say
/// how much on each.
fn read_codex(
    home: &Path,
    state_dir: &Path,
    floor_ms: Option<i64>,
    calendar: &mut LocalCalendar,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
) -> Result<(), CollectError> {
    if let Some(index) = codex_index(home) {
        return match thread_index(&index) {
            Ok(threads) => replay_codex(&threads, state_dir, floor_ms, calendar, days, moments),
            Err(IndexFailure::Busy) => replay_stored(state_dir, "codex", days, moments),
            Err(IndexFailure::Schema(message)) => Err(CollectError::UnexpectedSchema {
                source: "terminal session index",
                message,
            }),
            Err(IndexFailure::Unreadable(message)) => Err(CollectError::Unreadable {
                path: index,
                message,
            }),
        };
    }
    for path in transcripts(&codex_path(home))? {
        if let Some(floor) = floor_ms
            && resume::file_stamp(&path).is_some_and(|(updated_at_ms, _)| updated_at_ms < floor)
        {
            continue;
        }
        accept_file(&path, calendar, days, moments)?;
    }
    Ok(())
}

/// Sessions the index names, folded in whole.
///
/// A day published from only the sessions that moved would be a partial day, and
/// the larger reading already on disk would hide the new tokens. Each file's
/// contribution is remembered, the ones that moved are read again, and every
/// contribution is folded back in.
fn replay_codex(
    threads: &[(String, i64)],
    state_dir: &Path,
    floor_ms: Option<i64>,
    calendar: &mut LocalCalendar,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
) -> Result<(), CollectError> {
    let mut kept = HashSet::new();
    for (path, updated_at_ms) in threads {
        if path.is_empty() || floor_ms.is_some_and(|floor| *updated_at_ms < floor) {
            continue;
        }
        kept.insert(resume::file_id(path));
        let captured = match resume::load(state_dir, "codex", path) {
            Some(stored) if stored.updated_at_ms == *updated_at_ms => stored,
            _ => match capture_file(path, *updated_at_ms, calendar) {
                Ok(fresh) => {
                    resume::store(state_dir, "codex", &fresh)?;
                    fresh
                }
                Err(CollectError::NotFound { .. }) => {
                    match resume::load(state_dir, "codex", path) {
                        Some(stored) => stored,
                        None => continue,
                    }
                }
                Err(error) => return Err(error),
            },
        };
        apply_captured(&captured, days, moments);
    }
    resume::retain(state_dir, "codex", &kept)
}

fn replay_stored(
    state_dir: &Path,
    source: &str,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
) -> Result<(), CollectError> {
    let directory = resume::directory(state_dir, source);
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(CollectError::Unreadable {
                path: directory,
                message: error.to_string(),
            });
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| CollectError::Unreadable {
            path: directory.clone(),
            message: error.to_string(),
        })?;
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.ends_with(".bin"))
        {
            continue;
        }
        if let Some(captured) = resume::read_stored(&entry.path()) {
            apply_captured(&captured, days, moments);
        }
    }
    Ok(())
}

pub(crate) struct ReplayScope<'a> {
    pub state_dir: &'a Path,
    pub source: &'a str,
    pub floor_ms: Option<i64>,
}

pub(crate) fn replay_files<F>(
    paths: Vec<PathBuf>,
    scope: ReplayScope<'_>,
    calendar: &mut LocalCalendar,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
    mut capture: F,
) -> Result<(), CollectError>
where
    F: FnMut(&Path, i64, u64, &mut LocalCalendar) -> Result<Captured, CollectError>,
{
    let mut kept = HashSet::new();
    for path in paths {
        let Some((updated_at_ms, size)) = resume::file_stamp(&path) else {
            continue;
        };
        if scope.floor_ms.is_some_and(|floor| updated_at_ms < floor) {
            continue;
        }
        let key = path.to_string_lossy().into_owned();
        kept.insert(resume::file_id(&key));
        let captured = match resume::load(scope.state_dir, scope.source, &key) {
            Some(stored) if stored.updated_at_ms == updated_at_ms && stored.size == size => stored,
            _ => {
                let fresh = capture(&path, updated_at_ms, size, calendar)?;
                resume::store(scope.state_dir, scope.source, &fresh)?;
                fresh
            }
        };
        apply_captured(&captured, days, moments);
    }
    resume::retain(scope.state_dir, scope.source, &kept)
}

pub(crate) fn apply_captured(
    captured: &Captured,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
) {
    for moment in &captured.moments {
        moments.push(Event {
            second: moment.second,
            day: moment.day.clone(),
            languages: vec![
                Part::new(UNKNOWN_LANGUAGE, Some(Author::Agent), 1).by(moment.model.clone()),
            ],
        });
    }
    for row in &captured.tokens {
        let held = days
            .entry(row.day.clone())
            .or_insert_with(|| DayBucket::new(&row.day))
            .tokens
            .entry(row.model.clone())
            .or_default();
        held.input += row.usage.input;
        held.output += row.usage.output;
        held.cached += row.usage.cached;
    }
    for row in &captured.lines {
        days.entry(row.day.clone())
            .or_insert_with(|| DayBucket::new(&row.day))
            .add_lines(
                &row.language,
                Author::Agent,
                &row.model,
                row.added,
                row.deleted,
            );
    }
}

fn accept_file(
    path: &Path,
    calendar: &mut LocalCalendar,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
) -> Result<(), CollectError> {
    let mut model = String::new();
    let mut last_total = None;
    let mut edits_seen = HashSet::new();
    for line in lines(path)? {
        accept_line(
            &line,
            &mut model,
            &mut last_total,
            &mut edits_seen,
            calendar,
            days,
            moments,
        )?;
    }
    Ok(())
}

fn capture_file(
    path: &str,
    updated_at_ms: i64,
    calendar: &mut LocalCalendar,
) -> Result<Captured, CollectError> {
    let file = Path::new(path);
    if !file.is_file() {
        return Err(CollectError::NotFound {
            what: "session transcript",
            path: file.to_path_buf(),
        });
    }
    let mut model = String::new();
    let mut last_total = None;
    let mut edits_seen = HashSet::new();
    let mut days = BTreeMap::new();
    let mut moments = Vec::new();
    for line in lines(file)? {
        accept_line(
            &line,
            &mut model,
            &mut last_total,
            &mut edits_seen,
            calendar,
            &mut days,
            &mut moments,
        )?;
        collapse_same_second(&mut moments);
    }
    Ok(into_captured(path, updated_at_ms, 0, moments, days))
}

pub(crate) fn into_captured(
    path: &str,
    updated_at_ms: i64,
    size: u64,
    moments: Vec<Event>,
    days: BTreeMap<String, DayBucket>,
) -> Captured {
    let mut tokens = Vec::new();
    let mut lines = Vec::new();
    for (day, bucket) in days {
        for fact in bucket.lines {
            lines.push(LineRow {
                day: day.clone(),
                language: fact.language,
                model: fact.model,
                added: fact.added,
                deleted: fact.deleted,
            });
        }
        for (model, usage) in bucket.tokens {
            if usage.total() == 0 {
                continue;
            }
            tokens.push(TokenRow {
                day: day.clone(),
                model,
                usage,
            });
        }
    }
    Captured {
        updated_at_ms,
        size,
        path: path.to_owned(),
        moments: moments
            .into_iter()
            .map(|event| Moment {
                second: event.second,
                day: event.day,
                model: event
                    .languages
                    .into_iter()
                    .next()
                    .map(|part| part.model)
                    .unwrap_or_default(),
            })
            .collect(),
        tokens,
        lines,
    }
}

pub(crate) fn collapse_same_second(moments: &mut Vec<Event>) {
    if moments.len() < 2 {
        return;
    }
    let latest = &moments[moments.len() - 1];
    let earlier = &moments[moments.len() - 2];
    let same_second = latest.second == earlier.second;
    let same_model = latest.languages.first().map(|part| part.model.as_str())
        == earlier.languages.first().map(|part| part.model.as_str());
    if same_second && same_model {
        moments.pop();
    }
}

fn accept_line(
    line: &str,
    model: &mut String,
    last_total: &mut Option<(u64, u64, u64)>,
    edits_seen: &mut HashSet<String>,
    calendar: &mut LocalCalendar,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
) -> Result<(), CollectError> {
    // Every timestamped line says the session was live then, which is what a
    // moment is; only some of them say what it cost. The cheap test comes first
    // so that the great majority of lines are neither parsed nor held.
    let Some(stamp) = stamp_in(line) else {
        return Ok(());
    };
    observed(calendar, &stamp, model, moments)?;

    if !line.contains("\"token_count\"")
        && !line.contains("\"turn_context\"")
        && !line.contains("\"FileChange\"")
        && !line.contains("\"patch_apply_end\"")
    {
        return Ok(());
    }
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return Ok(());
    };
    let payload = &event["payload"];

    if event["type"] == "event_msg" {
        let item = &payload["item"];
        let (id, changes) = if payload["type"] == "item_completed"
            && item["type"] == "FileChange"
            && item["status"] == "completed"
        {
            (item["id"].as_str(), &item["changes"])
        } else if payload["type"] == "patch_apply_end" && payload["success"] == true {
            (payload["call_id"].as_str(), &payload["changes"])
        } else {
            (None, &Value::Null)
        };
        if let Some(id) = id
            && edits_seen.insert(id.to_owned())
            && let Some(day) = edits::day(calendar, &stamp)?
        {
            for change in edits::codex_changes(changes) {
                change.record(days, &day, model);
            }
        }
    }

    if event["type"] == "turn_context" {
        if let Some(named) = payload["model"].as_str() {
            *model = named.to_owned();
        }
    }
    if payload["type"] != "token_count" {
        return Ok(());
    }
    let Some(stamp) = event["timestamp"].as_str() else {
        return Ok(());
    };
    let total_spent = &payload["info"]["total_token_usage"];
    let total = (
        number(&total_spent["input_tokens"]),
        number(&total_spent["cached_input_tokens"]),
        number(&total_spent["output_tokens"]),
    );
    if total != (0, 0, 0) {
        if *last_total == Some(total) {
            return Ok(());
        }
        *last_total = Some(total);
    }
    let spent = &payload["info"]["last_token_usage"];
    // Codex counts cached input inside its input figure, and reasoning inside
    // its output. The record keeps the cache apart, since tokens a cache served
    // were not paid for at the same rate.
    let input = number(&spent["input_tokens"]);
    let cached = number(&spent["cached_input_tokens"]);
    let usage = TokenUsage {
        input: input.saturating_sub(cached),
        output: number(&spent["output_tokens"]),
        cached,
    };
    spend(days, calendar, stamp, model, usage)
}

const INDEX_WAIT: Duration = Duration::from_secs(30);

enum IndexFailure {
    Busy,
    Schema(String),
    Unreadable(String),
}

/// The newest `state_<n>.sqlite` beside the session tree. The number in the
/// name is a schema generation, so it is discovered rather than hard-coded.
fn codex_index(home: &Path) -> Option<PathBuf> {
    let directory = home.join(".codex");
    let mut best: Option<(u32, PathBuf)> = None;
    let entries = fs::read_dir(&directory).ok()?;
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(generation) = name
            .strip_prefix("state_")
            .and_then(|rest| rest.strip_suffix(".sqlite"))
            .and_then(|generation| generation.parse::<u32>().ok())
        else {
            continue;
        };
        if best.as_ref().is_none_or(|(held, _)| generation > *held) {
            best = Some((generation, path));
        }
    }
    best.map(|(_, path)| path)
}

fn thread_index(path: &Path) -> Result<Vec<(String, i64)>, IndexFailure> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(classify_index)?;
    connection
        .busy_timeout(INDEX_WAIT)
        .map_err(classify_index)?;
    let mut statement = connection
        .prepare("SELECT rollout_path, updated_at_ms FROM threads")
        .map_err(classify_index)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(classify_index)?;
    let mut threads = Vec::new();
    for row in rows {
        threads.push(row.map_err(classify_index)?);
    }
    Ok(threads)
}

fn classify_index(error: rusqlite::Error) -> IndexFailure {
    if let rusqlite::Error::SqliteFailure(failure, _) = &error {
        if matches!(
            failure.code,
            rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
        ) {
            return IndexFailure::Busy;
        }
        let message = error.to_string();
        if message.contains("no such") {
            return IndexFailure::Schema(message);
        }
    }
    IndexFailure::Unreadable(error.to_string())
}

/// Claude Code reports usage on each message it receives, which is already the
/// cost of that one request, so the figures are summed as they are read.
fn read_claude(
    root: &Path,
    state_dir: &Path,
    floor_ms: Option<i64>,
    calendar: &mut LocalCalendar,
    days: &mut BTreeMap<String, DayBucket>,
    moments: &mut Vec<Event>,
) -> Result<(), CollectError> {
    let paths = transcripts(root)?;
    replay_files(
        paths,
        ReplayScope {
            state_dir,
            source: "claude",
            floor_ms,
        },
        calendar,
        days,
        moments,
        capture_claude,
    )
}

fn capture_claude(
    path: &Path,
    updated_at_ms: i64,
    size: u64,
    calendar: &mut LocalCalendar,
) -> Result<Captured, CollectError> {
    let mut days = BTreeMap::new();
    let mut moments = Vec::new();
    let mut by_id: HashMap<String, (String, String, TokenUsage)> = HashMap::new();
    let mut edit_models = HashMap::new();
    let mut edits_seen = HashSet::new();
    for line in lines(path)? {
        let Some(stamp) = stamp_in(&line) else {
            continue;
        };
        // Claude names the model on the messages that report usage, so a
        // moment from any other line has none to give. That is the truth
        // about it rather than a gap worth filling from a neighbour.
        let named = model_of(&line);
        observed(
            calendar,
            &stamp,
            named.as_deref().unwrap_or_default(),
            &mut moments,
        )?;
        collapse_same_second(&mut moments);

        if !line.contains("\"usage\"") && !line.contains("\"toolUseResult\"") {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let message = &event["message"];
        if event["type"] == "assistant" {
            for tool in message["content"].as_array().into_iter().flatten() {
                if tool["type"] == "tool_use"
                    && matches!(tool["name"].as_str(), Some("Edit" | "Write" | "MultiEdit"))
                    && let Some(id) = tool["id"].as_str()
                {
                    edit_models.insert(
                        id.to_owned(),
                        message["model"].as_str().unwrap_or_default().to_owned(),
                    );
                }
            }
        } else if event["type"] == "user" {
            let result = &event["toolUseResult"];
            for tool in message["content"].as_array().into_iter().flatten() {
                if tool["type"] == "tool_result"
                    && tool["is_error"] != true
                    && result["userModified"] != true
                    && let Some(id) = tool["tool_use_id"].as_str()
                    && let Some(model) = edit_models.get(id)
                    && edits_seen.insert(id.to_owned())
                    && let Some(change) = edits::claude_result(result)
                    && let Some(day) = edits::day(calendar, &stamp)?
                {
                    change.record(&mut days, &day, model);
                }
            }
        }
        let spent = &message["usage"];
        if !spent.is_object() {
            continue;
        }
        let Some(stamp) = event["timestamp"].as_str() else {
            continue;
        };
        // Writing to the cache is charged; reading from it is not, so only
        // the read counts as cached.
        let usage = TokenUsage {
            input: number(&spent["input_tokens"]) + number(&spent["cache_creation_input_tokens"]),
            output: number(&spent["output_tokens"]),
            cached: number(&spent["cache_read_input_tokens"]),
        };
        if usage.total() == 0 {
            continue;
        }
        let Some(instant) = crate::clock::instant_from_iso8601(stamp) else {
            continue;
        };
        let day = calendar.day(instant)?;
        let model = message["model"].as_str().unwrap_or_default();
        if let Some(id) = message["id"].as_str().filter(|id| !id.is_empty()) {
            let entry = by_id
                .entry(id.to_owned())
                .or_insert_with(|| (day.clone(), model.to_owned(), TokenUsage::default()));
            entry.0 = day;
            if !model.is_empty() {
                entry.1 = model.to_owned();
            }
            entry.2.input = entry.2.input.max(usage.input);
            entry.2.output = entry.2.output.max(usage.output);
            entry.2.cached = entry.2.cached.max(usage.cached);
        } else {
            add_token(&mut days, &day, model, usage);
        }
    }
    for (_, (day, model, usage)) in by_id {
        add_token(&mut days, &day, &model, usage);
    }
    Ok(into_captured(
        &path.to_string_lossy(),
        updated_at_ms,
        size,
        moments,
        days,
    ))
}

pub(crate) fn spend(
    days: &mut BTreeMap<String, DayBucket>,
    calendar: &mut LocalCalendar,
    stamp: &str,
    model: &str,
    usage: TokenUsage,
) -> Result<(), CollectError> {
    if usage.total() == 0 {
        return Ok(());
    }
    let Some(instant) = crate::clock::instant_from_iso8601(stamp) else {
        return Ok(());
    };
    let day = calendar.day(instant)?;
    add_token(days, &day, model, usage);
    Ok(())
}

pub(crate) fn add_token(
    days: &mut BTreeMap<String, DayBucket>,
    day: &str,
    model: &str,
    usage: TokenUsage,
) {
    if usage.total() == 0 {
        return;
    }
    let held = days
        .entry(day.to_owned())
        .or_insert_with(|| DayBucket::new(day))
        .tokens
        .entry(model_name(model))
        .or_default();
    held.input += usage.input;
    held.output += usage.output;
    held.cached += usage.cached;
}

/// What to file usage under when the agent did not name a model.
///
/// Some sessions are answered by whatever the router picked and report that as
/// the model, which is the truthful answer to what was asked for even though it
/// is not the name of a model. It is kept as it was reported; inventing a name
/// would be worse than an unhelpful one.
pub(crate) fn model_name(reported: &str) -> String {
    if reported.is_empty() {
        "unnamed".to_owned()
    } else {
        reported.to_owned()
    }
}

pub(crate) fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or_default()
}

/// The timestamp of a line, cut out rather than parsed.
///
/// Every line of these files carries one and almost none of them carry anything
/// else this module wants, so the common case has to be cheap: parsing each line
/// into a document to reach one field near its front would be the difference
/// between reading these records and not being able to afford to.
fn stamp_in(line: &str) -> Option<String> {
    field(line, "timestamp")
}

fn model_of(line: &str) -> Option<String> {
    field(line, "model")
}

/// Reads `"name":"value"` out of a line, allowing the spacing a writer may add.
pub(crate) fn field(line: &str, name: &str) -> Option<String> {
    let key = format!("\"{name}\"");
    let at = line.find(&key)? + key.len();
    let rest = line[at..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    // A value with an escape in it is not one of these fields, so the first
    // backslash means this was something else with a similar name.
    let end = rest.find('"')?;
    if rest[..end].contains('\\') {
        return None;
    }
    Some(rest[..end].to_owned())
}

/// Every `.jsonl` under a root, at any depth, in a settled order.
///
/// One agent files sessions by date and the other by project, so the depth is
/// not the same between them and neither is worth knowing: a transcript is a
/// transcript wherever it sits.
pub(crate) fn transcripts(root: &Path) -> Result<Vec<PathBuf>, CollectError> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory).map_err(|error| CollectError::Unreadable {
            path: directory.clone(),
            message: error.to_string(),
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| CollectError::Unreadable {
                path: directory.clone(),
                message: error.to_string(),
            })?;
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|kind| kind == "jsonl") {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Complete transcript records within the bounded reader's size limit.
pub(crate) fn lines(path: &Path) -> Result<impl Iterator<Item = String> + use<>, CollectError> {
    Ok(lines_prefixed(path)?.filter_map(|(line, overran)| (!overran).then_some(line)))
}

pub(crate) fn lines_prefixed(
    path: &Path,
) -> Result<impl Iterator<Item = (String, bool)> + use<>, CollectError> {
    let file = File::open(path).map_err(|error| CollectError::Unreadable {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let mut reader = BufReader::new(file);
    let mut held = Vec::new();
    Ok(std::iter::from_fn(move || {
        held.clear();
        let overran = read_prefix(&mut reader, &mut held)?;
        let text = String::from_utf8_lossy(&held).into_owned();
        Some((text, overran))
    }))
}

fn read_prefix(reader: &mut impl BufRead, into: &mut Vec<u8>) -> Option<bool> {
    let mut room = LINE_LIMIT;
    let mut overran = false;
    let mut extended = false;
    loop {
        let available = match reader.fill_buf() {
            Ok([]) => return (!into.is_empty() || overran).then_some(overran),
            Ok(bytes) => bytes,
            Err(_) => return None,
        };
        let (chunk, done) = match available.iter().position(|byte| *byte == b'\n') {
            Some(at) => (&available[..at], Some(at + 1)),
            None => (available, None),
        };
        let taken = chunk.len();
        let mut remaining = chunk;
        if remaining.len() > room && !extended && !overran {
            into.extend_from_slice(&chunk[..room]);
            remaining = &chunk[room..];
            let prefix = String::from_utf8_lossy(into);
            extended = true;
            if [
                "\"FileChange\"",
                "\"patch_apply_end\"",
                "\"toolUseResult\"",
                "\"toolCall\"",
                "\"tool_use\"",
                "\"tool_calls\"",
            ]
            .iter()
            .any(|marker| prefix.contains(marker))
            {
                room = EDIT_LIMIT - into.len();
            } else {
                room = 0;
            }
        }
        if remaining.len() > room {
            if room > 0 {
                into.extend_from_slice(&remaining[..room]);
                room = 0;
            }
            overran = true;
        } else {
            into.extend_from_slice(remaining);
            room -= remaining.len();
        }
        reader.consume(done.unwrap_or(taken));
        if done.is_some() {
            return Some(overran);
        }
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;

    fn scratch() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let directory = std::env::temp_dir().join(format!(
            "gps-codex-index-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn write_session(path: &Path, input: u64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let body = format!(
            "{{\"timestamp\":\"2026-08-20T04:00:00.000Z\",\"type\":\"turn_context\",\"payload\":{{\"model\":\"gpt\"}}}}\n\
             {{\"timestamp\":\"2026-08-20T04:00:01.000Z\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\"last_token_usage\":{{\"input_tokens\":{input},\"cached_input_tokens\":0,\"output_tokens\":1}},\"total_token_usage\":{{\"input_tokens\":0,\"cached_input_tokens\":0,\"output_tokens\":0}}}}}}}}\n"
        );
        fs::write(path, body).unwrap();
    }

    fn index(home: &Path, rows: &[(&Path, i64)]) {
        fs::create_dir_all(home.join(".codex")).unwrap();
        let path = home.join(".codex").join("state_1.sqlite");
        let _ = fs::remove_file(&path);
        let database = Connection::open(path).unwrap();
        database
            .execute_batch(
                "CREATE TABLE threads (rollout_path TEXT NOT NULL, updated_at_ms INTEGER NOT NULL);",
            )
            .unwrap();
        for (path, updated) in rows {
            database
                .execute(
                    "INSERT INTO threads (rollout_path, updated_at_ms) VALUES (?1, ?2)",
                    (path.display().to_string(), updated),
                )
                .unwrap();
        }
    }

    fn input_tokens(home: &Path) -> u64 {
        let mut days = BTreeMap::new();
        read(home, &home.join("state"), None, &mut days).expect("index should be readable");
        days.values()
            .flat_map(|day| day.tokens.values())
            .map(|usage| usage.input)
            .sum()
    }

    #[test]
    fn the_index_names_which_files_count_and_an_unchanged_one_is_not_reread() {
        let home = scratch();
        let kept = home.join("kept.jsonl");
        let changed = home.join("changed.jsonl");
        let ignored = home.join("ignored.jsonl");
        write_session(&kept, 10);
        write_session(&changed, 20);
        write_session(&ignored, 100);
        index(&home, &[(&kept, 1), (&changed, 1)]);

        assert_eq!(input_tokens(&home), 30);

        fs::remove_file(&kept).unwrap();
        write_session(&changed, 7);
        assert_eq!(
            input_tokens(&home),
            30,
            "an unchanged stamp must be served from the resume, even if the file is gone or rewritten"
        );

        index(&home, &[(&kept, 1), (&changed, 2)]);
        assert_eq!(input_tokens(&home), 17);
    }

    #[test]
    fn a_session_the_index_forgets_stops_contributing() {
        let home = scratch();
        let first = home.join("first.jsonl");
        let second = home.join("second.jsonl");
        write_session(&first, 4);
        write_session(&second, 6);
        index(&home, &[(&first, 1), (&second, 1)]);
        assert_eq!(input_tokens(&home), 10);

        index(&home, &[(&first, 1)]);
        assert_eq!(input_tokens(&home), 4);
    }

    #[test]
    fn an_index_without_the_expected_table_is_not_silently_walked() {
        let home = scratch();
        fs::create_dir_all(home.join(".codex")).unwrap();
        Connection::open(home.join(".codex").join("state_9.sqlite"))
            .unwrap()
            .execute_batch("CREATE TABLE other (id INTEGER);")
            .unwrap();
        write_session(&home.join(".codex/sessions/one.jsonl"), 50);

        let mut days = BTreeMap::new();
        let error = match read(&home, &home.join("state"), None, &mut days) {
            Err(error) => error,
            Ok(_) => panic!("a schema the collector does not know should fail the run"),
        };
        assert!(
            matches!(error, CollectError::UnexpectedSchema { .. }),
            "{error}"
        );
        assert!(days.is_empty());
    }

    #[test]
    fn indexed_codex_sessions_keep_moments_across_seconds_and_collapse_same_second() {
        let home = scratch();
        let path = home.join("timed.jsonl");
        fs::write(
            &path,
            concat!(
                r#"{"timestamp":"2026-08-20T04:00:00.000Z","type":"turn_context","payload":{"model":"gpt"}}"#,
                "\n",
                r#"{"timestamp":"2026-08-20T04:00:30.000Z","type":"event_msg","payload":{"type":"assistant"}}"#,
                "\n",
                r#"{"timestamp":"2026-08-20T04:00:30.500Z","type":"event_msg","payload":{"type":"assistant"}}"#,
                "\n",
                r#"{"timestamp":"2026-08-20T04:01:30.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":10,"cached_input_tokens":0,"output_tokens":1},"total_token_usage":{"input_tokens":0,"cached_input_tokens":0,"output_tokens":0}}}}"#,
                "\n",
            ),
        )
        .unwrap();
        index(&home, &[(&path, 1)]);

        let mut days = BTreeMap::new();
        let moments = read(&home, &home.join("state"), None, &mut days).unwrap();

        assert_eq!(moments.len(), 3);
        assert_eq!(moments[0].second + 30, moments[1].second);
        assert_eq!(moments[0].second + 90, moments[2].second);
        let accumulated = crate::sessions::accumulate(&moments, 300);
        assert_eq!(
            accumulated
                .values()
                .map(|bucket| bucket.seconds)
                .sum::<u64>(),
            90
        );
    }
}
