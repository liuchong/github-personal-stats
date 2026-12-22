//! OpenCode SQLite session store: active timestamps and assistant token counts.

use std::{
    collections::BTreeMap,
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
    resume,
    sessions::{Event, Part},
    transcripts,
};

const DATABASE_WAIT: Duration = Duration::from_secs(30);

pub fn database_path(home: &Path) -> PathBuf {
    home.join(".local")
        .join("share")
        .join("opencode")
        .join("opencode.db")
}

pub fn read(
    home: &Path,
    since: Option<&str>,
    days: &mut BTreeMap<String, DayBucket>,
) -> Result<Vec<Event>, CollectError> {
    let path = database_path(home);
    if !path.is_file() {
        return Ok(Vec::new());
    }

    let connection = match Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) {
        Ok(connection) => connection,
        Err(error) if is_busy(&error) => return Ok(Vec::new()),
        Err(error) => {
            return Err(CollectError::Unreadable {
                path,
                message: error.to_string(),
            });
        }
    };
    if let Err(error) = connection.busy_timeout(DATABASE_WAIT) {
        if is_busy(&error) {
            return Ok(Vec::new());
        }
        return Err(CollectError::Unreadable {
            path,
            message: error.to_string(),
        });
    }

    let query = match select_query(&connection) {
        Ok(Some(query)) => query,
        Ok(None) => return Ok(Vec::new()),
        Err(error) if is_busy(&error) => return Ok(Vec::new()),
        Err(error) => return Err(classify_error(&path, error)),
    };

    let floor_ms = resume::since_floor_seconds(since).map(|second| second * 1000);
    let mut statement = match connection.prepare(query) {
        Ok(statement) => statement,
        Err(error) if is_busy(&error) => return Ok(Vec::new()),
        Err(error) => return Err(classify_error(&path, error)),
    };
    let rows = match statement.query_map([floor_ms], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, i64>(7)?,
        ))
    }) {
        Ok(rows) => rows,
        Err(error) if is_busy(&error) => return Ok(Vec::new()),
        Err(error) => return Err(classify_error(&path, error)),
    };

    let mut calendar = LocalCalendar::new()?;
    let mut moments = Vec::new();
    for row in rows {
        let (
            created_ms,
            updated_ms,
            model,
            input_raw,
            cache_write,
            output_raw,
            reasoning,
            cache_read,
        ) = match row {
            Ok(values) => values,
            Err(error) if is_busy(&error) => return Ok(Vec::new()),
            Err(error) => return Err(classify_error(&path, error)),
        };

        let normalized_model = transcripts::model_name(&model);
        let created_sec = created_ms / 1000;
        let updated_sec = updated_ms / 1000;
        if created_sec > 0 {
            let day = calendar.day(created_sec)?;
            moments.push(Event {
                second: created_sec,
                day,
                languages: vec![
                    Part::new(UNKNOWN_LANGUAGE, Some(Author::Agent), 1)
                        .by(normalized_model.clone()),
                ],
            });
        }
        if updated_sec > 0 && updated_sec != created_sec {
            let day = calendar.day(updated_sec)?;
            moments.push(Event {
                second: updated_sec,
                day,
                languages: vec![
                    Part::new(UNKNOWN_LANGUAGE, Some(Author::Agent), 1).by(normalized_model),
                ],
            });
        }

        let usage = TokenUsage {
            input: positive_u64(input_raw) + positive_u64(cache_write),
            output: positive_u64(output_raw) + positive_u64(reasoning),
            cached: positive_u64(cache_read),
        };
        let token_sec = if updated_sec > 0 {
            updated_sec
        } else {
            created_sec
        };
        if token_sec > 0 && usage.total() > 0 {
            let day = calendar.day(token_sec)?;
            transcripts::add_token(days, &day, &model, usage);
        }
    }

    moments.sort_by_key(|moment| moment.second);
    match read_edits(&connection, floor_ms, &mut calendar, days) {
        Ok(()) => {}
        Err(error) if is_busy(&error) => {}
        Err(error) => return Err(classify_error(&path, error)),
    }
    Ok(moments)
}

fn read_edits(
    connection: &Connection,
    floor_ms: Option<i64>,
    calendar: &mut LocalCalendar,
    days: &mut BTreeMap<String, DayBucket>,
) -> Result<(), rusqlite::Error> {
    let query = if has_table(connection, "session_part")?
        && has_table(connection, "session_message")?
    {
        "SELECT p.time_updated, COALESCE(json_extract(m.data, '$.model.id'), json_extract(m.data, '$.modelID'), ''),
                json_extract(p.data, '$.name'), json_extract(p.data, '$.state.input'),
                json_extract(p.data, '$.state.metadata')
         FROM session_part p JOIN session_message m ON p.message_id = m.id
         WHERE p.type = 'tool' AND m.type = 'assistant'
           AND (?1 IS NULL OR p.time_updated >= ?1)
           AND json_extract(p.data, '$.state.status') = 'completed'
           AND json_extract(p.data, '$.name') IN ('edit', 'write', 'apply_patch')"
    } else if has_table(connection, "part")? && has_table(connection, "message")? {
        "SELECT p.time_updated, COALESCE(json_extract(m.data, '$.model.id'), json_extract(m.data, '$.modelID'), ''),
                json_extract(p.data, '$.tool'), json_extract(p.data, '$.state.input'),
                json_extract(p.data, '$.state.metadata')
         FROM part p JOIN message m ON p.message_id = m.id
         WHERE json_extract(p.data, '$.type') = 'tool' AND json_extract(m.data, '$.role') = 'assistant'
           AND (?1 IS NULL OR p.time_updated >= ?1)
           AND json_extract(p.data, '$.state.status') = 'completed'
           AND json_extract(p.data, '$.tool') IN ('edit', 'write', 'apply_patch')"
    } else {
        return Ok(());
    };
    let mut statement = connection.prepare(query)?;
    let rows = statement.query_map([floor_ms], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;
    for row in rows {
        let (timestamp, model, name, input, metadata) = row?;
        let day = match calendar.day(timestamp / 1000) {
            Ok(day) => day,
            Err(_) => continue,
        };
        let metadata = metadata
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_default();
        if let Some(files) = metadata["files"]
            .as_array()
            .filter(|files| !files.is_empty())
        {
            for file in files {
                if let (Some(path), Some(added), Some(deleted)) = (
                    file["file"].as_str(),
                    file["additions"].as_u64(),
                    file["deletions"].as_u64(),
                ) {
                    edits::Change::new(path, added, deleted).record(days, &day, &model);
                }
            }
        } else if let Some(change) = input
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|input| edits::tool(&name, &input))
        {
            change.record(days, &day, &model);
        }
    }
    Ok(())
}

fn select_query(connection: &Connection) -> Result<Option<&'static str>, rusqlite::Error> {
    if has_table(connection, "session_message")? {
        return Ok(Some(
            "SELECT
                COALESCE(time_created, time_updated, 0),
                COALESCE(time_updated, time_created, 0),
                COALESCE(NULLIF(json_extract(data, '$.model.id'), ''), NULLIF(json_extract(data, '$.modelID'), ''), ''),
                CAST(COALESCE(json_extract(data, '$.tokens.input'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.cache.write'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.output'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.reasoning'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.cache.read'), 0) AS INTEGER)
            FROM session_message
            WHERE type = 'assistant'
              AND (?1 IS NULL OR COALESCE(time_updated, time_created, 0) >= ?1)
            ORDER BY COALESCE(time_created, time_updated, 0), COALESCE(time_updated, time_created, 0)",
        ));
    }
    if has_table(connection, "message")? {
        return Ok(Some(
            "SELECT
                COALESCE(time_created, time_updated, 0),
                COALESCE(time_updated, time_created, 0),
                COALESCE(NULLIF(json_extract(data, '$.model.id'), ''), NULLIF(json_extract(data, '$.modelID'), ''), ''),
                CAST(COALESCE(json_extract(data, '$.tokens.input'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.cache.write'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.output'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.reasoning'), 0) AS INTEGER),
                CAST(COALESCE(json_extract(data, '$.tokens.cache.read'), 0) AS INTEGER)
            FROM message
            WHERE json_extract(data, '$.role') = 'assistant'
              AND (?1 IS NULL OR COALESCE(time_updated, time_created, 0) >= ?1)
            ORDER BY COALESCE(time_created, time_updated, 0), COALESCE(time_updated, time_created, 0)",
        ));
    }
    Ok(None)
}

fn has_table(connection: &Connection, table: &str) -> Result<bool, rusqlite::Error> {
    let exists: i64 = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )?;
    Ok(exists != 0)
}

fn positive_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(failure, _)
            if matches!(
                failure.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
    )
}

fn classify_error(path: &Path, error: rusqlite::Error) -> CollectError {
    let message = error.to_string();
    if message.contains("no such") {
        CollectError::UnexpectedSchema {
            source: "OpenCode database",
            message,
        }
    } else {
        CollectError::Unreadable {
            path: path.to_path_buf(),
            message,
        }
    }
}
