use super::*;
use serde_json::json;

fn page() -> Value {
    let repo = json!({"id":"R","nameWithOwner":"demo/forest","visibility":"PUBLIC","stargazerCount":2500,"forkCount":21,"primaryLanguage":{"name":"Rust"}});
    let other = json!({"id":"SECRET_ID","nameWithOwner":"PRIVATE_NAME","visibility":"PRIVATE","primaryLanguage":{"name":"SECRET_LANG"}});
    let day = json!({"occurredAt":"2025-01-01T00:00:00Z","commitCount":12});
    json!({
        "viewer":{"login":"octo"},
        "user":{"contributionsCollection":{
            "totalRepositoriesWithContributedCommits":2,
            "commitContributionsByRepository":[
                {"repository":repo,"contributions":{"nodes":[day,day]}},
                {"repository":other,"contributions":{"nodes":[day]}}
            ],
            "issueContributions":{"nodes":[{"occurredAt":"2025-01-02","issue":{"id":"I","number":33,"repository":repo}}]},
            "pullRequestReviewContributions":{"nodes":[{"occurredAt":"2025-02-03","pullRequest":{"id":"P","number":14,"repository":repo}}]}
        }},
        "merged":{"issueCount":2,"nodes":[
            {"repository":repo,"id":"P","number":14,"mergedAt":"2025-02-04"},
            {"repository":other,"id":"SECRET","number":435,"mergedAt":"2025-04-04"}
        ]}
    })
}
fn report(page: Value, scope: Scope) -> Report {
    Report::collect(
        "Octo",
        2025,
        scope,
        Some(&json!([page, page]).to_string()),
        Some("a test key for aliases only"),
    )
    .unwrap()
}
#[test]
fn cross_page_duplicates_do_not_inflate_counts() {
    let r = report(page(), Scope::Public);
    assert!(!r.partial);
    assert_eq!(r.repositories.len(), 1);
    let p = &r.repositories[0];
    assert_eq!(p.active_months, 2);
    assert_eq!(p.language, "Rust");
    assert_eq!(p.commits, 12);
    assert_eq!(p.issues, 1);
    assert_eq!(p.reviewed_prs, 1);
    assert_eq!(p.merged_prs, 1);
    assert_eq!(p.evidence.len(), 3);
    assert_eq!(p.evidence[0].kind, "mergedPR");
    assert!(!r.json().contains("SECRET"));
    assert_eq!(Report::public_snapshot(&r.json()).unwrap().json(), r.json());
}
#[test]
fn private_views_cannot_be_served_as_public() {
    for scope in [Scope::Aliases, Scope::Summary] {
        let r = report(page(), scope);
        let p = &r.repositories[0];
        assert_eq!(r.repositories.len(), 1);
        assert_eq!(p.active_months, 2);
        assert_eq!(p.merged_prs, 1);
        assert_eq!(p.commits, 12);
        assert!(p.evidence.is_empty());
        assert!(Report::public_snapshot(&r.json()).is_err());
        for text in [r.svg("months", 1, true).unwrap(), r.json()] {
            for secret in ["SECRET", "PRIVATE_NAME", "435", "forest", "2025-04"] {
                assert!(!text.contains(secret))
            }
        }
        let mut renamed = page();
        renamed["user"]["contributionsCollection"]["commitContributionsByRepository"][1]["repository"]
            ["nameWithOwner"] = json!("renamed");
        assert_eq!(report(renamed, scope).json(), r.json());
    }
}
#[test]
fn authentication_and_malformed_data_fail_closed() {
    let data = json!([page()]).to_string();
    for (account, year, mode) in [
        ("octo", 2025, Scope::Aliases),
        ("invalid/login", 2025, Scope::Public),
        ("other", 2025, Scope::Summary),
        ("octo", 2001, Scope::Public),
    ] {
        assert!(Report::collect(account, year, mode, Some(&data), None).is_err());
    }
    for bad in ["[]", "{}", "null", "[{}]"] {
        assert!(Report::collect("octo", 2025, Scope::Public, Some(bad), None).is_err());
    }
    let mut v = page();
    v["merged"]["nodes"][0]["repository"]["nameWithOwner"] = json!("x/<script>");
    assert!(
        Report::collect(
            "octo",
            2025,
            Scope::Public,
            Some(&json!([v]).to_string()),
            None
        )
        .is_err()
    );
}
#[test]
fn visible_bounds_and_ranked_svg() {
    let mut v = page();
    v["merged"]["issueCount"] = json!(1001);
    let c = &mut v["user"]["contributionsCollection"];
    c["totalRepositoriesWithContributedCommits"] = json!(30);
    for (key, item) in [
        ("issueContributions", "issue"),
        ("pullRequestReviewContributions", "pullRequest"),
    ] {
        let repo = &mut c[key]["nodes"][0][item]["repository"];
        repo["id"] = json!(item);
        repo["nameWithOwner"] = json!(format!("demo/{item}"));
        repo["stargazerCount"] = json!(3000);
    }
    let r = report(v, Scope::Public);
    assert!(r.partial);
    assert_eq!(r.repositories.len(), 3);
    assert!(
        r.svg("reviews", 1, false)
            .unwrap()
            .contains("demo/pullRequest")
    );
    assert!(r.svg("issues", 1, false).unwrap().contains("demo/issue"));
    assert!(!r.svg("stars", 1, false).unwrap().contains("demo/forest"));
    for metric in ["commits", "merged", "months"] {
        let svg = r.svg(metric, 1, false).unwrap();
        assert!(svg.contains("PARTIAL"));
        assert!(svg.contains("demo/forest"));
    }
    assert!(r.svg("unknown", 1, false).is_err());
    assert!(r.svg("stars", 0, false).is_err());
    let empty = Report::public_snapshot(
        r#"{"account":"octo","year":2025,"partial":false,"repositories":[]}"#,
    )
    .unwrap();
    assert!(
        empty
            .svg("merged", 10, false)
            .unwrap()
            .contains("No visible")
    );
}
