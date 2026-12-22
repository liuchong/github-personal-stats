use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use github_personal_stats_core::{Author, DayBucket};
use rusqlite::{Connection, OpenFlags};

use crate::{
    error::CollectError,
    language,
    sessions::{Event, Part},
};

const SCORED_COMMITS: &str = "scored_commits";
const CODE_HASHES: &str = "ai_code_hashes";

/// How long to wait for the editor to finish writing before giving up on a read.
const LOCK_WAIT: Duration = Duration::from_secs(30);

const COMMITTED_QUERY: &str = "SELECT commitDate, \
     tabLinesAdded, tabLinesDeleted, \
     composerLinesAdded, composerLinesDeleted, \
     humanLinesAdded, humanLinesDeleted, \
     blankLinesAdded, blankLinesDeleted, \
     linesAdded, linesDeleted \
     FROM scored_commits GROUP BY commitHash";

/// Moments where lines nothing generated appeared across too many files at once
/// to have been edited.
///
/// An edit happens to a file. When the tracker records unattributed lines in a
/// dozen files inside the same second it is not watching anyone work, it is
/// taking inventory: the sweep it makes of a workspace it has just been pointed
/// at, or the pass a formatter makes over a tree. Measured on this record the two
/// kinds do not overlap — the largest sweep put 47,804 lines across 135 files in
/// one second, where no other unattributed moment reached beyond four files, and
/// no generated edit reached beyond fourteen. Counting the sweep as work would
/// have credited a month with tens of thousands of lines that were on disk before
/// the tracker existed, and the day it landed on was not even the day they were
/// written.
///
/// Only unattributed rows are weighed. A generated edit is accounted for by the
/// request behind it however many files it touched.
const SWEEPS: &str = "SELECT createdAt / 1000 FROM ai_code_hashes \
     WHERE source = 'human' GROUP BY createdAt / 1000 \
     HAVING COUNT(DISTINCT fileName) > 8";

/// Lines grouped as finely as the source allows: by day, by who wrote them, by
/// which model, and by what file they landed in.
///
/// Grouping by all four at once rather than by one at a time is what lets the
/// record answer questions nobody asked while collecting — lines a given model
/// wrote in a given language, say. The row count stays small because the grouping
/// keys are few in practice: a handful of models across a few dozen extensions.
const GENERATED_QUERY: &str = "SELECT date(createdAt / 1000, 'unixepoch', 'localtime') AS day, \
     source, COALESCE(NULLIF(model, ''), '') AS model, \
     COALESCE(fileExtension, '') AS extension, COALESCE(fileName, '') AS path, COUNT(*) AS lines \
     FROM ai_code_hashes \
     WHERE NOT (source = 'human' AND createdAt / 1000 IN (SELECT * FROM sweeps)) \
     GROUP BY day, source, model, extension, path";

/// Moments, kept by who caused them as well as by what file they touched.
///
/// The source and model columns cost nothing to carry and are what let a measure
/// of time be divided the same ways lines are. Dropping them here would have meant
/// the record could say which language an hour went to but not who spent it or
/// what answered, for no reason other than not having asked.
const EVENT_QUERY: &str = "SELECT createdAt / 1000 AS second, \
     date(createdAt / 1000, 'unixepoch', 'localtime') AS day, \
     COALESCE(fileExtension, '') AS extension, source, \
     COALESCE(NULLIF(model, ''), '') AS model, COUNT(*) AS weight \
     FROM ai_code_hashes \
     WHERE NOT (source = 'human' AND createdAt / 1000 IN (SELECT * FROM sweeps)) \
     GROUP BY second, extension, source, model ORDER BY second";

/// Puts the definition of a sweep in front of a query that leaves them out.
///
/// The two readings of the table have to agree about what a sweep is, or a moment
/// could be dropped from the lines and kept in the timeline, and an inventory
/// would go on opening a session on a day nobody worked.
fn excluding_sweeps(query: &str) -> String {
    format!("WITH sweeps AS ({SWEEPS}) {query}")
}

const REQUEST_QUERY: &str = "SELECT date(createdAt / 1000, 'unixepoch', 'localtime') AS day, \
     COUNT(DISTINCT requestId) AS requests \
     FROM ai_code_hashes WHERE requestId IS NOT NULL GROUP BY day";

pub fn database_path(home: &Path) -> PathBuf {
    home.join(".cursor")
        .join("ai-tracking")
        .join("ai-code-tracking.db")
}

/// What one source saw: whole days, and the moments behind any time in them.
///
/// The moments are handed out rather than turned into hours here because hours
/// are not a property of one source. Two agents working the same afternoon are
/// one afternoon, and only a caller holding every source's moments can say so;
/// a source that counted its own hours would have them counted again beside the
/// other's.
pub struct Reading {
    pub days: BTreeMap<String, DayBucket>,
    pub moments: Vec<Event>,
}

pub fn read(path: &Path) -> Result<Reading, CollectError> {
    if !path.exists() {
        return Err(CollectError::NotFound {
            what: "Cursor AI tracking database",
            path: path.to_path_buf(),
        });
    }

    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| CollectError::Unreadable {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;

    // This database belongs to the editor, which writes to it continuously and
    // keeps it on a rollback journal rather than a write-ahead log, so a write in
    // progress locks readers out entirely. Waiting is the right answer: the editor
    // is the owner and its commits are short, while a collection that gives up
    // loses the run. The default would be five seconds, which measurement showed
    // is close enough to real contention to be reached.
    connection
        .busy_timeout(LOCK_WAIT)
        .map_err(|error| CollectError::Unreadable {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;

    let mut days = BTreeMap::new();
    read_committed(&connection, &mut days)?;
    read_generated(&connection, &mut days)?;
    read_requests(&connection, &mut days)?;
    let moments = read_moments(&connection)?;
    Ok(Reading { days, moments })
}

fn read_committed(
    connection: &Connection,
    days: &mut BTreeMap<String, DayBucket>,
) -> Result<(), CollectError> {
    let mut statement = connection
        .prepare(COMMITTED_QUERY)
        .map_err(|error| schema_error(SCORED_COMMITS, error))?;

    let rows = statement
        .query_map([], |row| {
            let mut counts = [0_i64; 10];
            for (index, slot) in counts.iter_mut().enumerate() {
                *slot = row.get::<_, Option<i64>>(index + 1)?.unwrap_or_default();
            }
            Ok((row.get::<_, Option<String>>(0)?, counts))
        })
        .map_err(|error| schema_error(SCORED_COMMITS, error))?;

    for row in rows {
        let (commit_date, counts) = row.map_err(|error| schema_error(SCORED_COMMITS, error))?;
        let Some(date) = commit_date.as_deref().and_then(commit_day) else {
            continue;
        };

        let tab_added = positive(counts[0]);
        let tab_deleted = positive(counts[1]);
        let agent_added = positive(counts[2]);
        let agent_deleted = positive(counts[3]);
        let human_added = positive(counts[4]);
        let human_deleted = positive(counts[5]);
        let blank_added = positive(counts[6]);
        let blank_deleted = positive(counts[7]);
        let named_added = tab_added + agent_added + human_added + blank_added;
        let named_deleted = tab_deleted + agent_deleted + human_deleted + blank_deleted;

        let bucket = days
            .entry(date.clone())
            .or_insert_with(|| DayBucket::new(date));
        bucket.commits.tab_added += tab_added;
        bucket.commits.tab_deleted += tab_deleted;
        bucket.commits.agent_added += agent_added;
        bucket.commits.agent_deleted += agent_deleted;
        bucket.commits.human_added += human_added;
        bucket.commits.human_deleted += human_deleted;
        bucket.commits.blank_added += blank_added;
        bucket.commits.blank_deleted += blank_deleted;
        bucket.commits.unattributed_added += positive(counts[8]).saturating_sub(named_added);
        bucket.commits.unattributed_deleted += positive(counts[9]).saturating_sub(named_deleted);
    }

    Ok(())
}

fn read_generated(
    connection: &Connection,
    days: &mut BTreeMap<String, DayBucket>,
) -> Result<(), CollectError> {
    let mut statement = connection
        .prepare(&excluding_sweeps(GENERATED_QUERY))
        .map_err(|error| schema_error(CODE_HASHES, error))?;

    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })
        .map_err(|error| schema_error(CODE_HASHES, error))?;

    for row in rows {
        let (day, source, model, extension, path, lines) =
            row.map_err(|error| schema_error(CODE_HASHES, error))?;
        let (Some(date), Some(language)) = (day, language::source_path(&path, &extension)) else {
            continue;
        };
        let bucket = days
            .entry(date.clone())
            .or_insert_with(|| DayBucket::new(date));

        // A change nobody generated carries no model, so the model column is
        // dropped for it rather than recorded as belonging to whatever was loaded.
        let author = author_of(&source);
        let model = match author {
            Author::Human => String::new(),
            Author::Agent => model,
        };
        bucket.add_lines(language, author, &model, positive(lines), 0);
    }

    Ok(())
}

/// Reads the source column as an author.
///
/// Anything the editor generated names what generated it; the one value that
/// means otherwise is the one it uses for changes it merely observed. Treating
/// unrecognised values as generated would credit an agent for work no agent was
/// seen doing, so the test is for the observed case and everything else is a
/// named generator.
fn author_of(source: &str) -> Author {
    if source == "human" {
        Author::Human
    } else {
        Author::Agent
    }
}

fn read_moments(connection: &Connection) -> Result<Vec<Event>, CollectError> {
    let mut statement = connection
        .prepare(&excluding_sweeps(EVENT_QUERY))
        .map_err(|error| schema_error(CODE_HASHES, error))?;

    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })
        .map_err(|error| schema_error(CODE_HASHES, error))?;

    let mut moments = Vec::<Event>::new();
    for row in rows {
        let (second, day, extension, source, model, weight) =
            row.map_err(|error| schema_error(CODE_HASHES, error))?;
        let Some(day) = day else {
            continue;
        };
        let author = author_of(&source);
        let part = Part::new(
            crate::language::from_extension(&extension),
            Some(author),
            positive(weight),
        )
        .by(match author {
            // A change nobody generated carries no model, on the same reasoning
            // that keeps it off the line counts: whatever model happened to be
            // loaded did not cause it.
            Author::Human => String::new(),
            Author::Agent => model,
        });

        match moments.last_mut() {
            Some(moment) if moment.second == second => moment.languages.push(part),
            _ => moments.push(Event {
                second,
                day,
                languages: vec![part],
            }),
        }
    }

    for moment in &mut moments {
        moment.languages.sort_by(|left, right| {
            right
                .weight
                .cmp(&left.weight)
                .then_with(|| left.language.cmp(right.language))
        });
    }

    Ok(moments)
}

fn read_requests(
    connection: &Connection,
    days: &mut BTreeMap<String, DayBucket>,
) -> Result<(), CollectError> {
    let mut statement = connection
        .prepare(REQUEST_QUERY)
        .map_err(|error| schema_error(CODE_HASHES, error))?;

    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|error| schema_error(CODE_HASHES, error))?;

    for row in rows {
        let (day, requests) = row.map_err(|error| schema_error(CODE_HASHES, error))?;
        let Some(day) = day else {
            continue;
        };
        days.entry(day.clone())
            .or_insert_with(|| DayBucket::new(day))
            .requests += u32::try_from(requests).unwrap_or(u32::MAX);
    }

    Ok(())
}

pub fn commit_day(commit_date: &str) -> Option<String> {
    let mut fields = commit_date.split_whitespace().skip(1);
    let month = month_number(fields.next()?)?;
    let day = fields.next()?.parse::<u32>().ok()?;
    let year = fields.nth(1)?.parse::<u32>().ok()?;
    if !(1..=31).contains(&day) || year < 1970 {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn month_number(name: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    MONTHS
        .iter()
        .position(|month| month.eq_ignore_ascii_case(name))
        .map(|index| index as u32 + 1)
}

fn positive(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

/// Sorts a failed query into the two things it can mean.
///
/// Losing the lock race and reading a database whose shape has changed both
/// arrive here as one error type, and they ask for opposite responses: waiting
/// again later, or changing this code. Reporting a lock as a schema problem sends
/// the reader looking for a column that was never missing.
fn schema_error(source: &'static str, error: rusqlite::Error) -> CollectError {
    if let rusqlite::Error::SqliteFailure(failure, _) = &error {
        if matches!(
            failure.code,
            rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
        ) {
            return CollectError::Busy {
                what: source,
                waited: LOCK_WAIT,
            };
        }
    }
    CollectError::UnexpectedSchema {
        source,
        message: error.to_string(),
    }
}
