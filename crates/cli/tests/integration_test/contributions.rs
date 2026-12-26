use std::{fs, process::Command};

#[test]
fn public_card_and_snapshot_exclude_private_rows() {
    let output = std::env::temp_dir().join(format!("stats-card-{}.svg", std::process::id()));
    let data = output.with_extension("json");
    let run = Command::new(env!("CARGO_BIN_EXE_github-personal-stats"))
        .args([
            "generate",
            "--user",
            "octo",
            "--card",
            "contributions",
            "--year",
            "2025",
            "--fixture",
        ])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/integration_test/window.json"
        ))
        .arg("--output")
        .arg(&output)
        .arg("--json")
        .arg(&data)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    for path in [output, data] {
        let content = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert!(content.contains("demo/forest"));
        if content.starts_with("<svg") {
            let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap()
                .join("examples/contributions.svg");
            assert_eq!(content, fs::read_to_string(sample).unwrap());
        }
        assert!(!content.contains("SECRET"));
    }
}
