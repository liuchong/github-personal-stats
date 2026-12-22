pub mod antigravity;
pub mod clock;
pub mod cursor;
mod edits;
pub mod error;
pub mod language;
pub mod machine;
pub mod opencode;
pub mod pi;
pub mod preferences;
pub mod presence;
pub mod pulse;
pub mod random;
pub mod records;
mod resume;
pub mod sessions;
pub mod sink;
pub mod transcripts;

use std::{collections::BTreeMap, path::PathBuf};

use github_personal_stats_core::{ActivitySnapshot, DayBucket, MEASURE_AGENT, MEASURE_EDITOR};

pub use error::CollectError;

pub const DEFAULT_IDLE_TIMEOUT_MINUTES: i64 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub home: PathBuf,
    pub state_dir: PathBuf,
    /// The root the record is published under. One directory per machine goes
    /// here, and one file per day inside that.
    pub snapshot: PathBuf,
    pub idle_timeout_seconds: i64,
    pub since: Option<String>,
}

pub fn validate_since(value: &str) -> Result<String, CollectError> {
    let bytes = value.as_bytes();
    let valid_shape = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit());
    if valid_shape {
        let year: i64 = value[0..4].parse().unwrap_or(0);
        let month: u32 = value[5..7].parse().unwrap_or(0);
        let day: u32 = value[8..10].parse().unwrap_or(0);
        let max_day = days_in_month(year, month);
        if (1..=12).contains(&month) && (1..=max_day).contains(&day) {
            return Ok(value.to_owned());
        }
    }
    Err(CollectError::Rejected {
        message: format!("--since wants YYYY-MM-DD, not {value:?}"),
    })
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Reads what the local sources say right now.
///
/// This is a reading, not the record. It reaches back only as far as the sources
/// do — Cursor keeps roughly a month — and it deliberately does not consult what
/// has already been published. Growing a history out of successive readings is
/// `records::publish`, which folds a reading into the days already on disk and
/// keeps whichever reading of each day saw more.
///
/// Keeping the two apart is what makes a reading safe to take at any time: it
/// cannot shrink a record it never opened.
pub fn collect(settings: &Settings) -> Result<ActivitySnapshot, CollectError> {
    if let Some(since) = settings.since.as_deref() {
        validate_since(since)?;
    }
    let machine = machine::identity(&settings.state_dir)?;
    let editor = match cursor::read(&cursor::database_path(&settings.home)) {
        Ok(reading) => reading,
        Err(CollectError::NotFound { .. }) => cursor::Reading {
            days: BTreeMap::new(),
            moments: Vec::new(),
        },
        Err(error) => return Err(error),
    };
    let mut days: BTreeMap<String, DayBucket> = editor.days;

    // Terminal agents keep their own records: tokens nothing else can see, and
    // timestamps for work that never passes through an editor.
    let mut moments = editor.moments;
    let since = settings.since.as_deref();
    moments.extend(transcripts::read(
        &settings.home,
        &settings.state_dir,
        since,
        &mut days,
    )?);
    moments.extend(pi::read(
        &settings.home,
        &settings.state_dir,
        since,
        &mut days,
    )?);
    moments.extend(opencode::read(&settings.home, since, &mut days)?);
    moments.extend(antigravity::read(
        &settings.home,
        &settings.state_dir,
        since,
        &mut days,
    )?);

    // One timeline, not one per source. An afternoon in which an agent ran in the
    // editor and another in a terminal is one afternoon, and the only way to say
    // so is to sort every moment together and let the gaps fall where they fall.
    // Two sources counting their own hours would count that afternoon twice; two
    // sources here instead bound each other's gaps, which is the whole reason the
    // figure gets better rather than merely larger.
    moments.sort_by_key(|moment| moment.second);
    for (date, worked) in sessions::accumulate(&moments, settings.idle_timeout_seconds) {
        *days
            .entry(date.clone())
            .or_insert_with(|| DayBucket::new(&date))
            .measure_mut(MEASURE_AGENT) = worked;
    }

    // Editor time is a different quantity and stays a separate measure. Cursor's
    // store knows what an agent changed; the editor plugins know when someone was
    // present. The two are never added — an agent working while its operator
    // watches is time in both, and summing them would make a day longer than a
    // day.
    for (date, present) in pulse::read(&settings.state_dir, settings.idle_timeout_seconds)? {
        *days
            .entry(date.clone())
            .or_insert_with(|| DayBucket::new(&date))
            .measure_mut(MEASURE_EDITOR) = present;
    }

    if let Some(since) = settings.since.as_deref() {
        days.retain(|date, _| date.as_str() >= since);
    }

    let mut snapshot = ActivitySnapshot::new(machine, clock::utc_timestamp(clock::now()));
    snapshot.days = days.into_values().collect();
    Ok(snapshot)
}
