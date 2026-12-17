//! Antigravity conversation transcript logs: active timestamps and token counts.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use github_personal_stats_core::{DayBucket, TokenUsage};
use serde_json::Value;

use crate::{
    clock::LocalCalendar,
    error::CollectError,
    resume::{self, Captured},
    sessions::Event,
    transcripts,
};

pub fn brain_path(home: &Path) -> PathBuf {
    home.join(".gemini").join("antigravity").join("brain")
}

pub fn transcripts(root: &Path) -> Result<Vec<PathBuf>, CollectError> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let entries = fs::read_dir(root).map_err(|error| CollectError::Unreadable {
        path: root.to_path_buf(),
        message: error.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| CollectError::Unreadable {
            path: root.to_path_buf(),
            message: error.to_string(),
        })?;
        let candidate = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if candidate.is_file() {
            found.push(candidate);
        }
    }
    found.sort();
    Ok(found)
}

pub fn read(
    home: &Path,
    state_dir: &Path,
    since: Option<&str>,
    days: &mut BTreeMap<String, DayBucket>,
) -> Result<Vec<Event>, CollectError> {
    let mut calendar = LocalCalendar::new()?;
    let mut moments = Vec::new();
    let floor_ms = resume::since_floor_seconds(since).map(|second| second * 1000);
    let paths = transcripts(&brain_path(home))?;
    transcripts::replay_files(
        paths,
        transcripts::ReplayScope {
            state_dir,
            source: "antigravity",
            floor_ms,
        },
        &mut calendar,
        days,
        &mut moments,
        capture_file,
    )?;
    moments.sort_by_key(|moment| moment.second);
    Ok(moments)
}

fn capture_file(
    path: &Path,
    updated_at_ms: i64,
    size: u64,
    calendar: &mut LocalCalendar,
) -> Result<Captured, CollectError> {
    let mut last_model = String::new();
    let mut days = BTreeMap::new();
    let mut moments = Vec::new();

    for (line, overran) in transcripts::lines_prefixed(path)? {
        let header = header_slice(&line);
        let Some(stamp) = transcripts::field(header, "created_at") else {
            continue;
        };
        let kind = transcripts::field(header, "type").unwrap_or_default();
        let counts_tokens = matches!(kind.as_str(), "PLANNER_RESPONSE" | "CHECKPOINT");

        if !overran && counts_tokens {
            if let Ok(event) = serde_json::from_str::<Value>(&line) {
                if kind == "PLANNER_RESPONSE"
                    && let Some(named) = event["model"].as_str().filter(|named| !named.is_empty())
                {
                    last_model = named.to_owned();
                }
                transcripts::observed(calendar, &stamp, &last_model, &mut moments)?;
                transcripts::collapse_same_second(&mut moments);

                let event_stamp = event["created_at"].as_str().unwrap_or(&stamp);
                let usage = TokenUsage {
                    input: transcripts::number(&event["input_tokens"]),
                    output: transcripts::number(&event["output_tokens"]),
                    cached: transcripts::number(&event["cache_read_tokens"]),
                };
                transcripts::spend(&mut days, calendar, event_stamp, &last_model, usage)?;
                continue;
            }
        }

        if counts_tokens {
            if kind == "PLANNER_RESPONSE"
                && let Some(named) =
                    transcripts::field(header, "model").filter(|named| !named.is_empty())
            {
                last_model = named;
            }
            transcripts::observed(calendar, &stamp, &last_model, &mut moments)?;
            transcripts::collapse_same_second(&mut moments);

            let usage = TokenUsage {
                input: number_field(header, "input_tokens").unwrap_or_default(),
                output: number_field(header, "output_tokens").unwrap_or_default(),
                cached: number_field(header, "cache_read_tokens").unwrap_or_default(),
            };
            transcripts::spend(&mut days, calendar, &stamp, &last_model, usage)?;
            continue;
        }

        transcripts::observed(calendar, &stamp, &last_model, &mut moments)?;
        transcripts::collapse_same_second(&mut moments);
    }

    Ok(transcripts::into_captured(
        &path.to_string_lossy(),
        updated_at_ms,
        size,
        moments,
        days,
    ))
}

fn header_slice(line: &str) -> &str {
    let end = match (line.find("\"content\""), line.find("\"tool_calls\"")) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => line.len(),
    };
    &line[..end]
}

fn number_field(line: &str, name: &str) -> Option<u64> {
    let key = format!("\"{name}\"");
    let at = line.find(&key)? + key.len();
    let rest = line[at..].trim_start().strip_prefix(':')?.trim_start();
    let digits_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits_len == 0 {
        return None;
    }
    rest[..digits_len].parse().ok()
}
