//! The pinned Node and Rust versions, and the CI jobs that read them, checked as text.

const CI: &str = include_str!("../../../.github/workflows/ci.yml");

/// A file at the repository root. Read when the test runs, not with `include_str!`, so a
/// missing pin fails its own test instead of the build.
fn root_file(name: &str) -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    std::fs::read_to_string(std::path::Path::new(path).join(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The text of the CI job `name`, up to the job named `next`.
fn job(name: &str, next: &str) -> &'static str {
    let from = CI.find(&format!("\n  {name}:\n")).expect(name);
    let rest = &CI[from + 1..];
    &rest[..rest.find(&format!("\n  {next}:\n")).expect(next)]
}

/// The quoted value of the one `key = "…"` line in `text`.
fn value(text: &str, key: &str) -> String {
    let prefix = format!("{key} = \"");
    let found: Vec<_> = text
        .lines()
        .filter_map(|l| l.strip_prefix(&prefix)?.split('"').next())
        .collect();
    assert_eq!(found.len(), 1, "one {key} line");
    found[0].to_string()
}

/// Whether `version` is three numbers, so it can only mean one release.
fn is_exact(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok())
}

// @spec DEPLOY-CI-021
#[test]
fn the_frontend_job_runs_on_the_pinned_node() {
    let node = value(&root_file("mise.toml"), "node");
    assert!(is_exact(&node), "{node} is not an exact version");
    let frontend = job("frontend", "supply-chain");
    assert!(frontend.contains("node-version-file: mise.toml\n"));
    assert!(
        !frontend.contains("node-version:"),
        "setup-node prefers node-version to the file"
    );
}

// @spec DEPLOY-CI-022
#[test]
fn the_backend_job_runs_on_the_pinned_rust() {
    let pin = root_file("rust-toolchain.toml");
    let rust = value(&pin, "channel");
    assert!(is_exact(&rust), "{rust} is not an exact version");
    for component in [r#""clippy""#, r#""rustfmt""#] {
        assert!(pin.contains(component), "{component}");
    }
    let backend = job("backend", "frontend");
    assert!(backend.contains("run: rustup toolchain install\n"));
    for other in [
        "toolchain:",
        "rustup default",
        "RUSTUP_TOOLCHAIN",
        "cargo +",
    ] {
        assert!(!backend.contains(other), "{other} overrides the file");
    }
}
