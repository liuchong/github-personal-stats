use std::collections::BTreeMap;

use github_personal_stats_core::{Author, DayBucket};
use serde_json::Value;

use crate::{clock::LocalCalendar, error::CollectError, language, transcripts};

#[derive(Debug, Clone)]
pub(crate) struct Change {
    language: Option<&'static str>,
    added: u64,
    deleted: u64,
}

impl Change {
    pub(crate) fn new(path: &str, added: u64, deleted: u64) -> Self {
        Self {
            language: language::source_path(path, ""),
            added,
            deleted,
        }
    }

    pub(crate) fn record(self, days: &mut BTreeMap<String, DayBucket>, day: &str, model: &str) {
        if let Some(language) = self.language
            && (self.added != 0 || self.deleted != 0)
        {
            days.entry(day.to_owned())
                .or_insert_with(|| DayBucket::new(day))
                .add_lines(
                    language,
                    Author::Agent,
                    &transcripts::model_name(model),
                    self.added,
                    self.deleted,
                );
        }
    }

    pub(crate) fn with_counts(mut self, added: u64, deleted: u64) -> Self {
        self.added = added;
        self.deleted = deleted;
        self
    }

    pub(crate) fn with_numbered_diff(self, diff: &str) -> Self {
        let added = diff.lines().filter(|line| line.starts_with('+')).count() as u64;
        let deleted = diff.lines().filter(|line| line.starts_with('-')).count() as u64;
        self.with_counts(added, deleted)
    }
}

pub(crate) fn day(
    calendar: &mut LocalCalendar,
    stamp: &str,
) -> Result<Option<String>, CollectError> {
    crate::clock::instant_from_iso8601(stamp)
        .map(|instant| calendar.day(instant))
        .transpose()
}

pub(crate) fn diff(path: &str, patch: &str) -> Change {
    let mut in_hunk = false;
    let mut added = 0;
    let mut deleted = 0;
    for line in patch.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
        } else if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if in_hunk {
            added += u64::from(line.starts_with('+'));
            deleted += u64::from(line.starts_with('-'));
        }
    }
    Change::new(path, added, deleted)
}

pub(crate) fn replacement(path: &str, old: &str, new: &str) -> Change {
    let mut before: Vec<_> = old.lines().collect();
    let mut after: Vec<_> = new.lines().collect();
    let common_prefix = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    before.drain(..common_prefix);
    after.drain(..common_prefix);
    let common_suffix = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    Change::new(
        path,
        (after.len() - common_suffix) as u64,
        (before.len() - common_suffix) as u64,
    )
}

pub(crate) fn written(path: &str, content: &str) -> Change {
    Change::new(path, content.lines().count() as u64, 0)
}

pub(crate) fn tool(name: &str, input: &Value) -> Option<Change> {
    match name {
        "Edit" | "edit" | "edit_file" => {
            let path = string(input, &["file_path", "filePath", "path", "Path"])?;
            let old = string(input, &["old_string", "oldString", "oldText", "Target"])?;
            let new = string(
                input,
                &["new_string", "newString", "newText", "Replacement"],
            )?;
            Some(replacement(path, old, new))
        }
        "Write" | "write" | "write_file" => {
            let path = string(input, &["file_path", "filePath", "path", "Path"])?;
            Some(written(path, string(input, &["content", "Content"])?))
        }
        _ => None,
    }
}

fn string<'a>(value: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| value[*name].as_str())
}

pub(crate) fn codex_changes(changes: &Value) -> Vec<Change> {
    let Some(files) = changes.as_object() else {
        return Vec::new();
    };
    files
        .iter()
        .filter_map(|(path, change)| match change["type"].as_str()? {
            "add" => Some(written(path, change["content"].as_str()?)),
            "delete" => Some(Change::new(
                path,
                0,
                change["content"].as_str()?.lines().count() as u64,
            )),
            "update" => Some(diff(path, change["unified_diff"].as_str()?)),
            _ => None,
        })
        .collect()
}

pub(crate) fn claude_result(result: &Value) -> Option<Change> {
    let path = result["filePath"].as_str()?;
    if result["userModified"].as_bool() == Some(true) {
        return None;
    }
    if let Some(patches) = result["structuredPatch"].as_array() {
        let mut added = 0;
        let mut deleted = 0;
        for patch in patches {
            for line in patch["lines"].as_array()? {
                let line = line.as_str()?;
                added += u64::from(line.starts_with('+'));
                deleted += u64::from(line.starts_with('-'));
            }
        }
        if added != 0 || deleted != 0 || result["type"] != "create" {
            return Some(Change::new(path, added, deleted));
        }
    }
    if result["type"] == "create" {
        return Some(written(path, result["content"].as_str()?));
    }
    None
}
