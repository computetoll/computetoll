//! `compute-toll doctor`: check each piece independently so one failure
//! doesn't hide the others.

use crate::{CliError, Out};
use compute_toll_broker::{Broker, Paths};
use compute_toll_core::ErrorCode;
use compute_toll_hardware::BackendState;
use serde::Serialize;

#[derive(Serialize)]
struct Check {
    name: String,
    status: &'static str,
    detail: String,
}

fn check(name: &str, status: &'static str, detail: impl Into<String>) -> Check {
    Check {
        name: name.into(),
        status,
        detail: detail.into(),
    }
}

#[cfg(unix)]
fn mode(p: &std::path::Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}
#[cfg(not(unix))]
fn mode(_p: &std::path::Path) -> Option<u32> {
    None
}

pub fn run(paths: &Paths, out: &Out) -> Result<(), CliError> {
    let mut checks = Vec::new();

    if !paths.is_initialized() {
        checks.push(check(
            "config",
            "fail",
            format!(
                "not initialised in {}; run `compute-toll init`",
                paths.config_dir.display()
            ),
        ));
    } else {
        checks.push(check(
            "config",
            "ok",
            paths.config_dir.display().to_string(),
        ));
        for p in [
            paths.policy_file(),
            paths.settings_file(),
            paths.identities_file(),
            paths.database_file(),
        ] {
            match mode(&p) {
                Some(m) if m & 0o077 != 0 => checks.push(check(
                    "permissions",
                    "warn",
                    format!("{} is mode {m:o}; expected 600 (owner only)", p.display()),
                )),
                _ => {}
            }
        }
        match Broker::open(paths.clone()) {
            Err(e) => checks.push(check("load", "fail", e.to_string())),
            Ok(b) => {
                let p = b.policy();
                checks.push(check(
                    "policy",
                    "ok",
                    format!("valid, digest {}", &p.digest[..16]),
                ));
                for w in &p.warnings {
                    checks.push(check("policy", "warn", w.clone()));
                }
                checks.push(check(
                    "sharing",
                    "ok",
                    format!(
                        "sharing {}, monetisation {}",
                        if p.policy.sharing.enabled {
                            "enabled"
                        } else {
                            "disabled"
                        },
                        if p.policy.pricing.enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    ),
                ));
                match b.verify_audit(None) {
                    Ok(r) if r.ok => checks.push(check(
                        "audit",
                        "ok",
                        format!("hash chain intact ({} events)", r.events),
                    )),
                    Ok(r) => checks.push(check(
                        "audit",
                        "fail",
                        format!("{} at event {:?}", r.detail, r.first_bad_seq),
                    )),
                    Err(e) => checks.push(check("audit", "fail", e.to_string())),
                }
                let pay = b.payments_adapter();
                checks.push(check(
                    "payments",
                    "ok",
                    format!(
                        "{}{}",
                        pay.name(),
                        if pay.is_simulated() {
                            " (simulated; no money moves)"
                        } else {
                            ""
                        }
                    ),
                ));
                for s in b.hardware().statuses() {
                    let status = match s.state {
                        BackendState::Active => "ok",
                        BackendState::Unavailable => "info",
                        _ => "info",
                    };
                    checks.push(check(
                        &format!("hw:{}", s.name),
                        status,
                        format!("{}: {}", format!("{:?}", s.state).to_lowercase(), s.detail),
                    ));
                }
                let (devices, warnings) = b.hardware().devices();
                checks.push(check(
                    "devices",
                    if devices.is_empty() { "warn" } else { "ok" },
                    if devices.is_empty() {
                        "no supported devices found (set hardware.backend: mock in config.yaml to simulate)".to_string()
                    } else {
                        format!("{} found", devices.len())
                    },
                ));
                for w in warnings {
                    checks.push(check("devices", "warn", w));
                }
            }
        }
    }
    checks.push(check(
        "daemon",
        "info",
        "not part of v0.1; planned for v0.2",
    ));
    checks.push(check(
        "enforcement",
        "info",
        "v0.1 observes and authorises cooperatively; it does not enforce at the OS level",
    ));

    let failed = checks.iter().any(|c| c.status == "fail");
    out.emit(&checks, || {
        for c in &checks {
            println!("{:<5} {:<12} {}", c.status.to_uppercase(), c.name, c.detail);
        }
    });
    if failed {
        let code = if paths.is_initialized() {
            ErrorCode::InvalidConfig
        } else {
            ErrorCode::NotInitialized
        };
        return Err(CliError {
            code,
            message: "doctor found problems".into(),
        });
    }
    Ok(())
}
