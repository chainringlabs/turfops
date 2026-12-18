//! The supported PostgreSQL majors, checked as text in the files that name them.

const CI: &str = include_str!("../../../.github/workflows/ci.yml");
const RENOVATE: &str = include_str!("../../../renovate.json5");
const README: &str = include_str!("../../../README.md");

/// The majors CI tests, each with the host port its service is published on.
const TESTED: [(u32, u32); 2] = [(19, 5432), (18, 5433)];

/// The text of the backend job, from its key to the next job's.
fn backend_job() -> &'static str {
    let from = CI.find("\n  backend:\n").expect("a backend job");
    let rest = &CI[from + 1..];
    let to = rest
        .find("\n  frontend:\n")
        .expect("a frontend job after it");
    &rest[..to]
}

/// The lines of the service whose image is PostgreSQL `major`, up to the next service or the steps.
fn service(major: u32) -> Vec<&'static str> {
    let image = format!("image: postgres:{major}@sha256:");
    backend_job()
        .lines()
        .skip_while(|l| !l.trim().starts_with(&image))
        .skip(1)
        .take_while(|l| !l.trim().starts_with("image:") && l.trim() != "steps:")
        .collect()
}

/// The lines of each step of the backend job that runs the PostgreSQL-backed tests.
fn db_test_steps() -> Vec<Vec<&'static str>> {
    let steps = backend_job().split_once("\n    steps:\n").expect("steps").1;
    steps
        .split("\n      - ")
        .map(|step| step.lines().collect::<Vec<_>>())
        .filter(|step| {
            step.iter()
                .any(|l| l.trim() == "run: cargo test --features db-tests")
        })
        .collect()
}

// @spec DEPLOY-CI-001, DEPLOY-START-008
#[test]
fn ci_runs_the_postgres_backed_tests_on_each_supported_major() {
    assert!(CI.contains("  push:\n    branches: [main]\n  pull_request:\n    branches: [main]\n"));
    let job = backend_job();
    for gate in ["run: cargo fmt --check", "run: cargo clippy -- -D warnings"] {
        assert!(job.contains(gate), "{gate}");
    }
    for gate in [
        "run: npm ci",
        "run: npx tsc -b",
        "run: npm run lint",
        "run: npm test",
    ] {
        assert!(CI.contains(gate), "{gate}");
    }

    let steps = db_test_steps();
    assert_eq!(steps.len(), TESTED.len(), "one test run for each major");
    for (major, port) in TESTED {
        let published = format!("- {port}:5432");
        assert!(
            service(major).iter().any(|l| l.trim() == published),
            "a postgres:{major} service pinned by digest, published on {port}"
        );
        let url = format!("DATABASE_URL: postgres://postgres@localhost:{port}/postgres");
        assert!(
            steps
                .iter()
                .any(|step| step.iter().any(|l| l.trim() == url)),
            "a test run against the PostgreSQL {major} service"
        );
    }
}

// @spec DEPLOY-CI-001
#[test]
fn a_failure_on_one_major_does_not_skip_the_other() {
    let steps = db_test_steps();
    let later = steps.last().expect("a later test run");
    assert!(later.iter().any(|l| l.trim() == "if: ${{ !cancelled() }}"));
}

// @spec DEPLOY-CI-013
#[test]
fn renovate_holds_the_oldest_supported_postgres_at_its_major() {
    let squeezed: String = RENOVATE.split_whitespace().collect();
    assert!(squeezed.contains(r#""extends":["github>chainringlabs/renovate-config"]"#));
    let rules = squeezed.split_once(r#""packageRules":["#).expect("rules").1;
    let rule = rules.split('}').next().unwrap();
    for part in [
        r#""matchDatasources":["docker"]"#,
        r#""matchPackageNames":["postgres"]"#,
        r#""matchCurrentValue":"/^18([.-]|$)/""#,
        r#""matchUpdateTypes":["major"]"#,
        r#""enabled":false"#,
    ] {
        assert!(rule.contains(part), "{part}");
    }
    assert_eq!(
        rules.matches('{').count(),
        1,
        "the one rule of this repository's own"
    );
}

// @spec DEPLOY-COMPOSE-012
#[test]
fn the_readme_says_how_to_carry_data_to_a_new_postgres_major() {
    let section = README
        .split_once("\n### Upgrading PostgreSQL\n")
        .expect("an Upgrading PostgreSQL section")
        .1;
    let section = section.split("\n## ").next().unwrap();
    assert!(section.contains("refuses to start"));
    let mut rest = section;
    for step in [
        "pg_dump ",
        "mv /var/lib/postgresql/18 /var/lib/postgresql/old/18",
        "docker compose up -d db",
        "pg_restore ",
    ] {
        let at = rest
            .find(step)
            .unwrap_or_else(|| panic!("{step}, in order"));
        rest = &rest[at + step.len()..];
    }
}
