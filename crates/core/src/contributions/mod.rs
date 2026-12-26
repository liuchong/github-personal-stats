mod fetch;
mod render;

use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Public,
    Summary,
    Aliases,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub account: String,
    pub year: u16,
    pub partial: bool,
    pub repositories: Vec<Project>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub visibility: String,
    pub stars: u64,
    pub forks: u64,
    pub language: String,
    pub commits: u64,
    pub merged_prs: u64,
    pub reviewed_prs: u64,
    pub issues: u64,
    pub active_months: usize,
    pub evidence: Vec<Evidence>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub kind: String,
    pub number: u64,
    pub date: String,
}

#[derive(Default)]
struct Bucket {
    row: Project,
    months: BTreeSet<String>,
    events: BTreeSet<(String, String)>,
}

const INVALID: &str = "invalid contribution data";

fn count(v: &Value) -> Result<u64, &'static str> {
    v.as_u64().ok_or(INVALID)
}
fn list(v: &Value) -> Result<&Vec<Value>, &'static str> {
    v.as_array().ok_or(INVALID)
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str, &'static str> {
    v[k].as_str().filter(|s| !s.is_empty()).ok_or(INVALID)
}
pub fn login(s: &str) -> bool {
    (1..=39).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
fn repository(s: &str) -> bool {
    s.split_once('/').is_some_and(|(org, name)| {
        login(org)
            && !matches!(name, "." | "..")
            && (1..=100).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    })
}

struct Ledger<'a> {
    user: &'a str,
    year: u16,
    scope: Scope,
    buckets: BTreeMap<String, Bucket>,
    partial: bool,
}

impl Ledger<'_> {
    fn record(
        &mut self,
        repo: &Value,
        date: &str,
        kind: &str,
        item: &Value,
    ) -> Result<(), &'static str> {
        let public = self.scope == Scope::Public;
        if field(repo, "visibility")? != if public { "PUBLIC" } else { "PRIVATE" } {
            return Ok(());
        }
        let day = date
            .get(..10)
            .filter(|d| d.is_ascii() && crate::date_to_ordinal(d).is_some())
            .ok_or(INVALID)?;
        if !day.starts_with(&self.year.to_string()) {
            return Err(INVALID);
        }
        let id = field(repo, "id")?;
        let b = self.buckets.entry(id.into()).or_default();
        let p = &mut b.row;
        if public {
            let name = field(repo, "nameWithOwner")?;
            if !repository(name) {
                return Err(INVALID);
            }
            p.name = name.into();
            p.stars = count(&repo["stargazerCount"])?;
            p.forks = count(&repo["forkCount"])?;
            p.language = repo["primaryLanguage"]["name"]
                .as_str()
                .unwrap_or("")
                .into();
            p.visibility = "public".into();
        }
        b.months.insert(day[..7].into());
        let key = if kind == "commit" {
            day
        } else {
            field(item, "id")?
        };
        if !b.events.insert((kind.into(), key.into())) {
            return Ok(());
        }
        match kind {
            "commit" => {
                p.commits = p
                    .commits
                    .checked_add(count(&item["commitCount"])?)
                    .ok_or(INVALID)?;
                return Ok(());
            }
            "mergedPR" => p.merged_prs += 1,
            "review" => p.reviewed_prs += 1,
            _ => p.issues += 1,
        }
        if public {
            p.evidence.push(Evidence {
                kind: kind.into(),
                number: count(&item["number"])?,
                date: day.into(),
            })
        }
        Ok(())
    }

    fn ingest(&mut self, v: &Value) -> Result<(), &'static str> {
        if self.scope != Scope::Public
            && !field(&v["viewer"], "login")?.eq_ignore_ascii_case(self.user)
        {
            return Err("private analytics require the authenticated account");
        }
        let c = &v["user"]["contributionsCollection"];
        let repos = list(&c["commitContributionsByRepository"])?;
        self.partial |= count(&c["totalRepositoriesWithContributedCommits"])? > repos.len() as u64;
        for group in repos {
            let commits = &group["contributions"];
            self.partial |= commits["pageInfo"]["hasNextPage"] == true;
            for event in list(&commits["nodes"])? {
                self.record(
                    &group["repository"],
                    field(event, "occurredAt")?,
                    "commit",
                    event,
                )?;
            }
        }
        for (conn, kind, key) in [
            ("issueContributions", "issue", "issue"),
            ("pullRequestReviewContributions", "review", "pullRequest"),
        ] {
            for event in list(&c[conn]["nodes"])? {
                self.record(
                    &event[key]["repository"],
                    field(event, "occurredAt")?,
                    kind,
                    &event[key],
                )?;
            }
        }
        let merged = &v["merged"];
        self.partial |= count(&merged["issueCount"])? > 1000;
        for item in list(&merged["nodes"])? {
            self.record(
                &item["repository"],
                field(item, "mergedAt")?,
                "mergedPR",
                item,
            )?;
        }
        Ok(())
    }

    fn finish(mut self, key: Option<&str>) -> Result<Report, &'static str> {
        if self.scope == Scope::Summary {
            let mut all = Bucket::default();
            for b in self.buckets.values() {
                all.row.commits += b.row.commits;
                all.row.issues += b.row.issues;
                all.row.merged_prs += b.row.merged_prs;
                all.row.reviewed_prs += b.row.reviewed_prs;
                all.months.extend(b.months.iter().cloned());
            }
            all.row.name = format!("Private projects ({})", self.buckets.len());
            self.buckets = BTreeMap::from([(String::new(), all)]);
        }
        let mut rows = Vec::new();
        for (id, b) in self.buckets {
            let mut p = b.row;
            if self.scope == Scope::Aliases {
                let secret = key
                    .filter(|s| s.len() >= 24)
                    .ok_or("set STATS_ALIAS_KEY to a private random key of at least 24 bytes")?;
                let k = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
                let tag = hmac::sign(
                    &k,
                    format!("{}:{id}", self.user.to_ascii_lowercase()).as_bytes(),
                );
                let code = tag.as_ref()[..6]
                    .iter()
                    .map(|n| format!("{n:02X}"))
                    .collect::<String>();
                p.name = format!("Project {code}");
            }
            if self.scope != Scope::Public {
                p.visibility = "private".into()
            }
            p.active_months = b.months.len();
            p.evidence
                .sort_by(|a, b| b.date.cmp(&a.date).then(a.number.cmp(&b.number)));
            rows.push(p)
        }
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Report {
            account: self.user.into(),
            year: self.year,
            partial: self.partial,
            repositories: rows,
        })
    }
}

impl Report {
    pub fn public_snapshot(text: &str) -> Result<Self, &'static str> {
        let r: Self = serde_json::from_str(text).map_err(|_| INVALID)?;
        if !login(&r.account)
            || r.repositories
                .iter()
                .any(|p| p.visibility != "public" || !repository(&p.name) || p.active_months > 12)
        {
            return Err(INVALID);
        }
        Ok(r)
    }
    pub fn json(&self) -> String {
        serde_json::to_string_pretty(self).expect("plain contribution values")
    }
}

#[cfg(test)]
mod tests;
