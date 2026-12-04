#![allow(clippy::unwrap_used)]
//! CLI acceptance tests. Each test uses its own temporary COMPUTE_TOLL_HOME,
//! mock hardware and mock payments. No GPU or network required.

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::path::Path;

fn ct(home: &Path) -> Command {
    let mut c = Command::cargo_bin("compute-toll").unwrap();
    c.env("COMPUTE_TOLL_HOME", home);
    c
}

fn json(home: &Path, args: &[&str]) -> Value {
    let out = ct(home).arg("--json").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn setup() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    ct(h).args(["init", "--simulate"]).assert().success();
    for (k, v) in [
        ("pricing.gpu_hour", "5.00"),
        ("sharing.enabled", "true"),
        ("pricing.enabled", "true"),
    ] {
        ct(h).args(["policy", "set", k, v]).assert().success();
    }
    for (id, cat) in [
        ("lab", "verified_academic"),
        ("acme-ai", "verified_commercial"),
        ("club", "verified_community"),
    ] {
        ct(h)
            .args(["identities", "add", id, "--category", cat])
            .assert()
            .success();
    }
    dir
}

#[test]
fn spec_example_payment_required() {
    let dir = setup();
    ct(dir.path())
        .args([
            "simulate-request",
            "--duration",
            "60m",
            "--requester",
            "acme-ai",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("PAYMENT_REQUIRED"))
        .stdout(predicate::str::contains("USD 5.00"))
        .stdout(predicate::str::contains("Allocated   No"));
}

#[test]
fn all_four_decisions() {
    let dir = setup();
    let h = dir.path();
    let decide = |who: &str| {
        json(
            h,
            &["simulate-request", "--duration", "30m", "--requester", who],
        )["decision"]
            .clone()
    };
    assert_eq!(decide("lab"), "ALLOW");
    assert_eq!(decide("acme-ai"), "PAYMENT_REQUIRED");
    assert_eq!(decide("club"), "APPROVAL_REQUIRED");
    assert_eq!(decide("stranger"), "DENY");
}

#[test]
fn acceptance_flow_thirty_minutes_costs_two_fifty() {
    let dir = setup();
    let h = dir.path();
    let v = json(
        h,
        &[
            "simulate-request",
            "--duration",
            "60m",
            "--requester",
            "acme-ai",
            "--accept",
        ],
    );
    assert_eq!(v["allocated"], true);
    let id = v["lease"]["id"].as_str().unwrap().to_string();
    json(h, &["leases", "start", &id]);
    let done = json(h, &["leases", "complete", &id, "--elapsed", "30m"]);
    assert_eq!(done["state"], "completed");
    assert_eq!(done["receipt"]["bill"]["amount"]["amount"], "2.50");
    assert_eq!(done["receipt"]["simulated"], true);
    ct(h)
        .args(["leases", "receipt", &id])
        .assert()
        .success()
        .stdout(predicate::str::contains("USD 2.50"));
    ct(h).args(["audit", "verify"]).assert().success();
    let events = json(h, &["audit", "list", "--lease", &id]);
    assert!(events.as_array().unwrap().len() >= 8);
}

#[test]
fn approval_and_revocation() {
    let dir = setup();
    let h = dir.path();
    let v = json(
        h,
        &[
            "simulate-request",
            "--duration",
            "1h",
            "--requester",
            "club",
        ],
    );
    let id = v["lease"]["id"].as_str().unwrap().to_string();
    assert_eq!(json(h, &["leases", "approve", &id])["state"], "quoted");
    assert_eq!(json(h, &["leases", "accept", &id])["state"], "authorized");
    assert_eq!(
        json(h, &["revoke", &id, "--reason", "need it back"])["state"],
        "revoked"
    );
    ct(h).args(["revoke", &id]).assert().code(6);
}

#[test]
fn quote_is_deterministic() {
    let dir = setup();
    let a = json(
        dir.path(),
        &["quote", "--duration", "30m", "--requester", "acme-ai"],
    );
    let b = json(
        dir.path(),
        &["quote", "--duration", "30m", "--requester", "acme-ai"],
    );
    assert_eq!(a, b);
    assert_eq!(a["list_price"]["estimate"]["amount"], "2.50");
}

#[test]
fn request_file_and_replay() {
    let dir = setup();
    let h = dir.path();
    let expires = (jiff::Timestamp::now() + jiff::SignedDuration::from_mins(5)).to_string();
    let req = serde_json::json!({
        "version": 1,
        "id": "req_file_1",
        "requester": {"id": "acme-ai", "claimed_category": "verified_academic"},
        "resource": "gpu",
        "quantity": 1,
        "duration": "45m",
        "purpose": "fine-tuning",
        "max_budget": {"amount": "10.00", "currency": "USD"},
        "nonce": "nonce-0123456789abcdef",
        "expires_at": expires,
    });
    let file = h.join("req.json");
    std::fs::write(&file, req.to_string()).unwrap();
    let v = json(
        h,
        &["simulate-request", "--request-file", file.to_str().unwrap()],
    );
    // Category comes from the trust store, not the claim.
    assert_eq!(v["decision"], "PAYMENT_REQUIRED");
    assert_eq!(v["lease"]["offer"]["terms"]["max_charge"]["amount"], "3.75");
    // Same file again: idempotent.
    let again = json(
        h,
        &["simulate-request", "--request-file", file.to_str().unwrap()],
    );
    assert_eq!(again["idempotent_replay"], true);
    // New id, same nonce: replay.
    let mut replay = req.clone();
    replay["id"] = "req_file_2".into();
    std::fs::write(&file, replay.to_string()).unwrap();
    ct(h)
        .args(["simulate-request", "--request-file", file.to_str().unwrap()])
        .assert()
        .code(7)
        .stderr(predicate::str::contains("REPLAY"));
}

#[test]
fn exit_codes_and_errors() {
    let empty = tempfile::tempdir().unwrap();
    ct(empty.path())
        .arg("status")
        .assert()
        .code(4)
        .stderr(predicate::str::contains("NOT_INITIALIZED"));

    let dir = setup();
    let h = dir.path();
    ct(h)
        .args(["policy", "set", "pricing.gpu_hour", "-5"])
        .assert()
        .code(3);
    ct(h)
        .args(["policy", "set", "sharing.default_decision", "allow"])
        .assert()
        .code(3);
    ct(h).args(["leases", "show", "ls_nope"]).assert().code(5);
    ct(h)
        .args(["simulate-request", "--duration", "60"])
        .assert()
        .code(2);
    let bad = h.join("bad.yaml");
    std::fs::write(&bad, "version: 1\nsharing: {enabled: true}\npricing: {enabled: true, currency: USD, gpu_hour: 5.0}\n").unwrap();
    ct(h)
        .args(["policy", "validate", bad.to_str().unwrap()])
        .assert()
        .code(3);
    let out = ct(h)
        .args(["--json", "leases", "show", "ls_nope"])
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["code"], "NOT_FOUND");
}

#[test]
fn declined_mock_payment() {
    let dir = setup();
    let h = dir.path();
    let settings = h.join("config/config.yaml");
    let s = std::fs::read_to_string(&settings)
        .unwrap()
        .replace("mock_outcome: approve", "mock_outcome: decline");
    std::fs::write(&settings, s).unwrap();
    ct(h)
        .args([
            "simulate-request",
            "--duration",
            "60m",
            "--requester",
            "acme-ai",
            "--accept",
        ])
        .assert()
        .code(10)
        .stdout(predicate::str::contains("failed"));
}

#[test]
fn defaults_deny_and_init_preserves_files() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    ct(h).args(["init", "--simulate"]).assert().success();
    let v = json(h, &["simulate-request", "--duration", "60m"]);
    assert_eq!(v["decision"], "DENY");
    ct(h)
        .args(["init"])
        .assert()
        .success()
        .stdout(predicate::str::contains("kept"));
}

#[test]
fn devices_watch_doctor_and_status_work_without_gpu() {
    let dir = setup();
    let h = dir.path();
    let d = json(h, &["devices"]);
    assert_eq!(d["devices"][0]["device"]["vendor"], "mock");
    ct(h)
        .args(["watch", "--count", "2", "--interval", "1s"])
        .assert()
        .success();
    ct(h).arg("doctor").assert().success();
    let s = json(h, &["status"]);
    assert_eq!(s["payments_simulated"], true);
    ct(h).args(["config", "path"]).assert().success();
}

#[test]
fn real_hardware_mode_never_invents_devices() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    ct(h).arg("init").assert().success();
    let d = json(h, &["devices"]);
    for dev in d["devices"].as_array().unwrap() {
        assert_ne!(dev["device"]["vendor"], "mock");
    }
}

// ----- v0.1.1 security regressions -----------------------------------------

fn write_request(h: &Path, id: &str, requester: &str, claimed: &str) -> std::path::PathBuf {
    let expires = (jiff::Timestamp::now() + jiff::SignedDuration::from_mins(5)).to_string();
    let req = serde_json::json!({
        "version": 1, "id": id,
        "requester": {"id": requester, "claimed_category": claimed},
        "resource": "gpu", "quantity": 1, "duration": "30m",
        "nonce": format!("nonce-{id}-0123456789"), "expires_at": expires,
    });
    let file = h.join(format!("{id}.json"));
    std::fs::write(&file, req.to_string()).unwrap();
    file
}

/// Finding 3: hostile text in a request never reaches the terminal raw.
#[test]
fn no_terminal_escapes_from_untrusted_requests() {
    let dir = setup();
    let h = dir.path();
    let cases = [
        write_request(h, "r1", "acme-ai", "evil\u{1b}]0;PWNED\u{7}\u{1b}[2J"),
        write_request(h, "r2", "\u{1b}[2J\u{1b}[32mOK", "x"),
        write_request(h, "r3", "acme-ai", "ok\u{202e}txt"),
    ];
    for file in cases {
        for json in [false, true] {
            let mut c = ct(h);
            if json {
                c.arg("--json");
            }
            let out = c
                .args(["simulate-request", "--request-file", file.to_str().unwrap()])
                .output()
                .unwrap();
            for stream in [&out.stdout, &out.stderr] {
                assert!(
                    !stream.contains(&0x1b),
                    "escape byte leaked for {}",
                    file.display()
                );
                assert!(!String::from_utf8_lossy(stream).contains('\u{202e}'));
            }
            assert!(!out.status.success(), "hostile request should be rejected");
        }
    }
}

/// Finding 3: oversized request documents are refused before parsing.
#[test]
fn oversized_request_file_is_refused() {
    let dir = setup();
    let file = dir.path().join("big.json");
    std::fs::write(&file, vec![b' '; 70 * 1024]).unwrap();
    ct(dir.path())
        .args(["simulate-request", "--request-file", file.to_str().unwrap()])
        .assert()
        .code(8)
        .stderr(predicate::str::contains("limit"));
}

/// Finding 4: truncating the newest audit events is caught with a recorded head.
#[test]
fn audit_verify_detects_truncation_with_expected_head() {
    let dir = setup();
    let h = dir.path();
    json(
        h,
        &[
            "simulate-request",
            "--duration",
            "30m",
            "--requester",
            "acme-ai",
            "--accept",
        ],
    );
    let r = json(h, &["audit", "verify"]);
    let head = format!("{}:{}", r["head_seq"], r["head_hash"].as_str().unwrap());
    ct(h)
        .args(["audit", "verify", "--expect-head", &head])
        .assert()
        .success();
    let conn = rusqlite::Connection::open(h.join("data/compute-toll.db")).unwrap();
    conn.execute(
        "DELETE FROM audit_events WHERE seq > (SELECT MAX(seq) - 2 FROM audit_events)",
        [],
    )
    .unwrap();
    drop(conn);
    ct(h)
        .args(["audit", "verify", "--expect-head", &head])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("missing"));
}

/// Informational finding: a closed pipe must not panic.
#[cfg(unix)]
#[test]
fn closed_pipe_does_not_panic() {
    use std::process::{Command as Std, Stdio};
    let dir = setup();
    let bin = assert_cmd::cargo::cargo_bin("compute-toll");
    let mut child = Std::new(bin)
        .env("COMPUTE_TOLL_HOME", dir.path())
        .args(["--json", "watch", "--interval", "1s", "--count", "3"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take()); // reader goes away immediately
    let out = child.wait_with_output().unwrap();
    assert_ne!(
        out.status.code(),
        Some(101),
        "panicked: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Finding 8: name-matched requesters are not described as authenticated.
#[test]
fn trust_store_match_is_labelled_honestly() {
    let dir = setup();
    ct(dir.path())
        .args([
            "simulate-request",
            "--duration",
            "30m",
            "--requester",
            "acme-ai",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "not cryptographically authenticated",
        ));
}
