use super::*;
use crate::GithubGraphqlClient;
use serde_json::json;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const QUERY: &str = r#"
fragment Project on Repository { id nameWithOwner visibility stargazerCount forkCount primaryLanguage { name } }
query Atlas($login:String!, $from:DateTime!, $to:DateTime!, $search:String!, $issues:String, $reviews:String, $prs:String) {
 viewer { login }
 user(login:$login) {
  contributionsCollection(from:$from, to:$to) {
   totalRepositoriesWithContributedCommits
   commitContributionsByRepository(maxRepositories:100) {
    repository { ...Project }
    contributions(first:31){ nodes { occurredAt commitCount } pageInfo { hasNextPage } }
   }
   issueContributions(first:100, after:$issues) {
    nodes { occurredAt issue { id number repository { ...Project } } }
    pageInfo { hasNextPage endCursor }
   }
   pullRequestReviewContributions(first:100, after:$reviews) {
    nodes { occurredAt pullRequest { id number repository { ...Project } } }
    pageInfo { hasNextPage endCursor }
   }
  }
 }
 merged: search(type:ISSUE, query:$search, first:100, after:$prs) {
  issueCount pageInfo { hasNextPage endCursor }
  nodes { ... on PullRequest { id number mergedAt repository { ...Project } } }
 }
}"#;

fn advance(vars: &mut Value, page: &Value) -> Result<bool, &'static str> {
    let c = &page["user"]["contributionsCollection"];
    let mut more = false;
    for (name, conn) in [
        ("issues", &c["issueContributions"]),
        ("reviews", &c["pullRequestReviewContributions"]),
        ("prs", &page["merged"]),
    ] {
        if conn["pageInfo"]["hasNextPage"] == true {
            let next = field(&conn["pageInfo"], "endCursor")?;
            if vars[name] == next {
                return Err(INVALID);
            }
            vars[name] = json!(next);
            more = true;
        }
    }
    Ok(more)
}

impl Report {
    pub fn collect(
        user: &str,
        year: u16,
        scope: Scope,
        fixture: Option<&str>,
        key: Option<&str>,
    ) -> Result<Self, &'static str> {
        if !login(user) || !(2008..=9998).contains(&year) {
            return Err("invalid account or year");
        }
        let mut ledger = Ledger {
            user,
            year,
            scope,
            partial: false,
            buckets: BTreeMap::new(),
        };
        if let Some(input) = fixture {
            let pages: Vec<Value> = serde_json::from_str(input).map_err(|_| INVALID)?;
            if pages.is_empty() {
                return Err(INVALID);
            }
            for page in pages {
                ledger.ingest(&page)?;
            }
        } else {
            let token = std::env::var("GITHUB_TOKEN").map_err(|_| "missing GITHUB_TOKEN")?;
            let client = GithubGraphqlClient::new("https://api.github.com/graphql");
            let today = crate::date_from_ordinal(
                (SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| INVALID)?
                    .as_secs()
                    / 86400) as i32,
            );
            if format!("{year}-01-01") > today {
                return Err("year is in the future");
            }
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| "runtime unavailable")?;
            runtime.block_on(async {
                for mut vars in windows(user, year, scope, &today)? {
                    for index in 0..20 {
                        let page = request(&client, &token, &vars).await?;
                        ledger.ingest(&page)?;
                        if !advance(&mut vars, &page)? {
                            break;
                        }
                        if index == 19 {
                            ledger.partial = true;
                        }
                    }
                }
                Ok::<(), &'static str>(())
            })?;
        }
        ledger.finish(key)
    }
}

fn windows(user: &str, year: u16, scope: Scope, today: &str) -> Result<Vec<Value>, &'static str> {
    let mut windows = Vec::new();
    let visibility = if scope == Scope::Public {
        "public"
    } else {
        "private"
    };
    for month in 1..=12 {
        let start = format!("{year}-{month:02}-01");
        if start.as_str() > today {
            break;
        }
        let next = if month == 12 {
            format!("{}-01-01", year + 1)
        } else {
            format!("{year}-{:02}-01", month + 1)
        };
        let last = crate::date_from_ordinal(crate::date_to_ordinal(&next).ok_or(INVALID)? - 1);
        let end = last.as_str().min(today);
        windows.push(json!({
            "login": user,
            "from": format!("{start}T00:00:00Z"),
            "to": format!("{end}T23:59:59Z"),
            "search": format!("is:pr is:merged is:{visibility} author:{user} merged:{start}..{end}")
        }));
    }
    Ok(windows)
}

#[test]
fn calendar_windows_cover_leap_day_and_clip_the_current_month() {
    let full = windows("octo", 2024, Scope::Public, "2025-01-04").unwrap();
    assert_eq!(full.len(), 12);
    assert_eq!(full[1]["to"], "2024-02-29T23:59:59Z");
    assert_eq!(full[11]["to"], "2024-12-31T23:59:59Z");
    let live = windows("octo", 2025, Scope::Aliases, "2025-02-08").unwrap();
    assert_eq!(live.len(), 2);
    assert_eq!(
        live[1]["search"],
        "is:pr is:merged is:private author:octo merged:2025-02-01..2025-02-08"
    );
}

#[test]
fn cursors_advance_independently_and_stalls_are_rejected() {
    let mut vars = json!({});
    let mut body = json!({"merged":{"pageInfo":{"hasNextPage":true,"endCursor":"p"}}});
    assert!(advance(&mut vars, &body).unwrap());
    assert_eq!(vars["prs"], "p");
    assert!(advance(&mut vars, &body).is_err());
    body["merged"]["pageInfo"]["hasNextPage"] = json!(false);
    assert!(!advance(&mut vars, &body).unwrap());
}

async fn request(
    client: &GithubGraphqlClient,
    token: &str,
    vars: &Value,
) -> Result<Value, &'static str> {
    use crate::{GithubStatsError, RemoteErrorKind};
    tokio::time::timeout(Duration::from_secs(35), client.post(token, QUERY, vars))
        .await
        .map_err(|_| "GitHub timeout")?
        .map_err(|err| match err {
            GithubStatsError::Remote { kind, .. } => match kind {
                RemoteErrorKind::Authentication => "check GITHUB_TOKEN",
                RemoteErrorKind::Permission => "insufficient GitHub permissions",
                RemoteErrorKind::RateLimit => "GitHub rate limit reached",
                RemoteErrorKind::NotFound => "GitHub account unavailable",
                RemoteErrorKind::UpstreamUnavailable => "GitHub unavailable",
                _ => INVALID,
            },
            _ => INVALID,
        })
}
