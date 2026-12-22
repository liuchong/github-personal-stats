//! Pi session transcripts: active timestamps and per-assistant-turn tokens.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

use github_personal_stats_core::{DayBucket, TokenUsage};
use serde_json::Value;

use crate::{
    clock::LocalCalendar,
    edits,
    error::CollectError,
    resume::{self, Captured},
    sessions::Event,
    transcripts,
};

const PI_SESSIONS: [&str; 3] = [".pi", "agent", "sessions"];

pub fn sessions_path(home: &Path) -> PathBuf {
    home.join(PI_SESSIONS[0])
        .join(PI_SESSIONS[1])
        .join(PI_SESSIONS[2])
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
    let paths = transcripts::transcripts(&sessions_path(home))?;
    transcripts::replay_files(
        paths,
        transcripts::ReplayScope {
            state_dir,
            source: "pi",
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
    let mut model = String::new();
    let mut days = BTreeMap::new();
    let mut moments = Vec::new();
    let mut pending = HashMap::new();
    let mut completed = HashSet::new();

    for line in transcripts::lines(path)? {
        let Some(stamp) = transcripts::field(&line, "timestamp") else {
            continue;
        };

        if line.contains("\"model_change\"") {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["type"] == "model_change"
                && let Some(named) = event["modelId"].as_str().filter(|named| !named.is_empty())
            {
                model = named.to_owned();
            }
            transcripts::observed(calendar, &stamp, &model, &mut moments)?;
            transcripts::collapse_same_second(&mut moments);
            continue;
        }

        if (line.contains("\"usage\"")
            || line.contains("\"toolCall\"")
            || line.contains("\"toolResult\""))
            && let Ok(event) = serde_json::from_str::<Value>(&line)
            && event["type"] == "message"
        {
            let message = &event["message"];
            if message["role"] == "assistant" {
                if let Some(named) = message["model"].as_str().filter(|named| !named.is_empty()) {
                    model = named.to_owned();
                }
                for call in message["content"].as_array().into_iter().flatten() {
                    if call["type"] == "toolCall"
                        && let Some(id) = call["id"].as_str()
                        && !completed.contains(id)
                        && let Some(change) = edits::tool(
                            call["name"].as_str().unwrap_or_default(),
                            &call["arguments"],
                        )
                    {
                        pending.insert(id.to_owned(), (model.clone(), change));
                    }
                }
                transcripts::observed(calendar, &stamp, &model, &mut moments)?;
                transcripts::collapse_same_second(&mut moments);

                let spent = &message["usage"];
                if spent.is_object() {
                    let event_stamp = event["timestamp"].as_str().unwrap_or(&stamp);
                    let usage = TokenUsage {
                        input: transcripts::number(&spent["input"])
                            + transcripts::number(&spent["cacheWrite"]),
                        output: transcripts::number(&spent["output"]),
                        cached: transcripts::number(&spent["cacheRead"]),
                    };
                    transcripts::spend(&mut days, calendar, event_stamp, &model, usage)?;
                }
                continue;
            }
            if message["role"] == "toolResult"
                && let Some(id) = message["toolCallId"].as_str()
                && let Some((model, change)) = pending.remove(id)
                && completed.insert(id.to_owned())
                && message["isError"] == false
                && let Some(day) = edits::day(calendar, &stamp)?
            {
                let change = if let Some(diff) = message["details"]["diff"].as_str() {
                    change.with_numbered_diff(diff)
                } else {
                    change
                };
                change.record(&mut days, &day, &model);
            }
        }

        transcripts::observed(calendar, &stamp, &model, &mut moments)?;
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
