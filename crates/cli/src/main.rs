//! `compute-toll` — local-first governance for your compute.
//!
//! Every command here works against the local configuration and database.
//! Nothing is sent over the network, no workload is executed, and in v0.1 all
//! payments are simulated.

/// All human-readable output goes through these macros (they shadow the std
/// ones for every module below): untrusted text is sanitised for the terminal,
/// and a closed pipe (`compute-toll … | head`) ends output instead of panicking.
macro_rules! println {
    () => { $crate::write_human("\n") };
    ($($arg:tt)*) => { $crate::write_human(&format!("{}\n", format!($($arg)*))) };
}
macro_rules! print {
    ($($arg:tt)*) => { $crate::write_human(&format!($($arg)*)) };
}

mod doctor;
mod render;

static STDOUT_CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn write_stdout(s: &str) {
    use std::io::Write;
    if std::io::stdout().lock().write_all(s.as_bytes()).is_err() {
        STDOUT_CLOSED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub fn write_human(s: &str) {
    write_stdout(&compute_toll_core::text::sanitize_for_terminal(s));
}

/// JSON output: serde_json already escapes C0 controls; also escape C1 and
/// bidi characters (as valid JSON `\uXXXX` escapes) so raw JSON is terminal-safe.
pub fn write_json(v: &impl Serialize, pretty: bool) {
    let text = if pretty {
        serde_json::to_string_pretty(v)
    } else {
        serde_json::to_string(v)
    }
    .unwrap_or_else(|_| "null".into());
    let mut out = String::with_capacity(text.len() + 1);
    for c in text.chars() {
        let risky = (c.is_control() && c != '\n')
            || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        if risky {
            out.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out.push('\n');
    write_stdout(&out);
}

pub fn stdout_closed() -> bool {
    STDOUT_CLOSED.load(std::sync::atomic::Ordering::Relaxed)
}

use clap::{Args, Parser, Subcommand};
use compute_toll_audit::EventFilter;
use compute_toll_broker::{Broker, BrokerError, Paths};
use compute_toll_core::{Category, ErrorCode, RequesterId, parse_duration};
use compute_toll_protocol::{Budget, ComputeRequest, LeaseState};
use serde::Serialize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "compute-toll",
    version,
    about = "Local-first governance for your compute. Your hardware. Your rules. Your rate.",
    long_about = "Compute Toll lets you see your hardware, decide who may use it and on what terms, \
                  and keep an auditable record. v0.1 is a local simulation: no workload is executed \
                  and no money moves."
)]
struct Cli {
    /// Emit JSON instead of human-readable output.
    #[arg(long, global = true)]
    json: bool,
    /// Use this directory for config and data (overrides COMPUTE_TOLL_HOME).
    #[arg(long, global = true, value_name = "DIR")]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create the default policy, settings, trust store and database.
    Init {
        /// Use mock hardware and mock (simulated) payments.
        #[arg(long)]
        simulate: bool,
        /// Overwrite existing configuration files.
        #[arg(long)]
        force: bool,
    },
    /// Summarise sharing, pricing, hardware and open leases.
    Status,
    /// Discover devices and show current telemetry.
    Devices,
    /// Print telemetry repeatedly.
    Watch {
        #[arg(long, default_value = "2s", value_parser = dur)]
        interval: Duration,
        /// Stop after this many samples (default: run until interrupted).
        #[arg(long)]
        count: Option<u64>,
    },
    /// Show, validate or edit the access policy.
    #[command(subcommand)]
    Policy(PolicyCmd),
    /// Manage the requesters you trust (your local trust store).
    #[command(subcommand)]
    Identities(IdentityCmd),
    /// Preview a price. With --requester, also preview the policy decision.
    Quote {
        #[arg(long, value_parser = dur)]
        duration: Duration,
        #[arg(long, default_value_t = 1)]
        quantity: u32,
        #[arg(long)]
        requester: Option<String>,
    },
    /// Submit a simulated cooperative request and show the decision.
    SimulateRequest(SimulateArgs),
    /// Inspect and drive lease lifecycles.
    #[command(subcommand)]
    Leases(LeaseCmd),
    /// Revoke a lease (owner action).
    Revoke {
        lease_id: String,
        #[arg(long)]
        reason: Option<String>,
        /// Simulated elapsed time for an active lease (default: measured).
        #[arg(long, value_parser = dur)]
        elapsed: Option<Duration>,
    },
    /// Inspect the audit log.
    #[command(subcommand)]
    Audit(AuditCmd),
    /// Show configuration locations.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Diagnose configuration, storage and hardware support.
    Doctor,
}

#[derive(Subcommand)]
enum PolicyCmd {
    /// Print the active policy.
    Show,
    /// Validate a policy file (default: the active policy).
    Validate { file: Option<PathBuf> },
    /// Set a value by path, e.g. `pricing.gpu_hour 5.00` or `sharing.enabled true`.
    Set {
        path: String,
        #[arg(allow_hyphen_values = true)]
        value: String,
    },
}

#[derive(Subcommand)]
enum IdentityCmd {
    List,
    /// Trust a requester and assign the category your rules match on.
    Add {
        id: String,
        #[arg(long)]
        category: String,
        #[arg(long)]
        note: Option<String>,
    },
    Remove {
        id: String,
    },
}

#[derive(Args)]
struct SimulateArgs {
    /// Requested duration, e.g. 60m or 1h30m.
    #[arg(long, value_parser = dur, required_unless_present = "request_file")]
    duration: Option<Duration>,
    /// Requester id (verified only if listed in your trust store).
    #[arg(long, default_value = "anonymous")]
    requester: String,
    /// Category the requester claims. Recorded but never trusted.
    #[arg(long)]
    claim_category: Option<String>,
    #[arg(long, default_value_t = 1)]
    quantity: u32,
    #[arg(long)]
    purpose: Option<String>,
    /// Maximum the requester will pay, in the policy currency (e.g. 10.00).
    #[arg(long)]
    max_budget: Option<String>,
    /// Use a protocol request from a JSON file instead of flags.
    #[arg(long, conflicts_with_all = ["duration", "claim_category", "purpose", "max_budget"])]
    request_file: Option<PathBuf>,
    /// Accept the quote immediately (simulated payment if required).
    #[arg(long)]
    accept: bool,
}

#[derive(Subcommand)]
enum LeaseCmd {
    /// List leases, newest first.
    List {
        #[arg(long)]
        state: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Show one lease with its history and receipt.
    Show { lease_id: String },
    /// Approve a request awaiting owner approval.
    Approve { lease_id: String },
    /// Reject a request awaiting owner approval.
    Reject { lease_id: String },
    /// Accept a quote: authorise (simulated) payment and reserve devices.
    Accept { lease_id: String },
    /// Mark an authorised lease active and start metering (nothing executes).
    Start { lease_id: String },
    /// Complete an active lease, bill reserved time and issue a receipt.
    Complete {
        lease_id: String,
        /// Simulated elapsed time (default: wall-clock time since start).
        #[arg(long, value_parser = dur)]
        elapsed: Option<Duration>,
    },
    /// Print the receipt for a finished lease.
    Receipt { lease_id: String },
}

#[derive(Subcommand)]
enum AuditCmd {
    List {
        #[arg(long)]
        lease: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Recompute the audit hash chain and check lease records against it.
    Verify {
        /// A head printed by an earlier `audit verify` (SEQ:HASH), kept
        /// somewhere other than this machine. Detects truncation and rewrites.
        #[arg(long, value_name = "SEQ:HASH")]
        expect_head: Option<String>,
    },
    /// Delete events and finished leases older than audit.retention_days.
    Prune,
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Print config and data locations.
    Path,
}

fn dur(s: &str) -> Result<Duration, String> {
    parse_duration(s).map_err(|e| e.to_string())
}

/// A user-facing error with a stable code.
pub struct CliError {
    pub code: ErrorCode,
    pub message: String,
}

impl From<BrokerError> for CliError {
    fn from(e: BrokerError) -> Self {
        CliError {
            code: e.code(),
            message: e.to_string(),
        }
    }
}

impl CliError {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        CliError {
            code,
            message: message.into(),
        }
    }
}

type CliResult = Result<(), CliError>;

pub struct Out {
    pub json: bool,
}

impl Out {
    /// Print `value` as JSON, or run `human` to print text.
    pub fn emit<T: Serialize>(&self, value: &T, human: impl FnOnce()) {
        if self.json {
            write_json(value, true);
        } else {
            human();
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let out = Out { json: cli.json };
    let paths = match &cli.home {
        Some(h) => Ok(Paths::under(h)),
        None => Paths::resolve(),
    };
    let result = match paths {
        Ok(paths) => run(cli.command, paths, &out),
        Err(e) => Err(CliError::new(ErrorCode::Io, e.to_string())),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if out.json {
                let v = serde_json::json!({"error": {"code": e.code, "message": e.message}});
                write_json(&v, true);
            } else {
                // Error messages may quote untrusted input.
                eprintln!(
                    "error[{}]: {}",
                    e.code,
                    compute_toll_core::text::sanitize_for_terminal(&e.message)
                );
            }
            ExitCode::from(u8::try_from(e.code.exit_code()).unwrap_or(1))
        }
    }
}

fn requester(s: &str) -> Result<RequesterId, CliError> {
    RequesterId::new(s).map_err(|e| CliError::new(ErrorCode::InvalidRequest, e.to_string()))
}

fn run(cmd: Command, paths: Paths, out: &Out) -> CliResult {
    match cmd {
        Command::Init { simulate, force } => {
            let report = Broker::init(&paths, simulate, force)?;
            out.emit(&report, || render::init(&report, &paths));
            Ok(())
        }
        Command::Config(ConfigCmd::Path) => {
            let v = serde_json::json!({
                "config_dir": paths.config_dir,
                "data_dir": paths.data_dir,
                "policy": paths.policy_file(),
                "settings": paths.settings_file(),
                "identities": paths.identities_file(),
                "database": paths.database_file(),
            });
            out.emit(&v, || {
                println!("config dir   {}", paths.config_dir.display());
                println!("data dir     {}", paths.data_dir.display());
                println!("policy       {}", paths.policy_file().display());
                println!("settings     {}", paths.settings_file().display());
                println!("identities   {}", paths.identities_file().display());
                println!("database     {}", paths.database_file().display());
            });
            Ok(())
        }
        Command::Doctor => doctor::run(&paths, out),
        Command::Policy(PolicyCmd::Validate { file: Some(file) }) => {
            let text = std::fs::read_to_string(&file)
                .map_err(|e| CliError::new(ErrorCode::Io, format!("{}: {e}", file.display())))?;
            let v = compute_toll_policy::Policy::from_yaml(&text).map_err(|e| {
                CliError::new(ErrorCode::InvalidPolicy, format!("{}: {e}", file.display()))
            })?;
            render::policy_valid(out, &v);
            Ok(())
        }
        other => {
            let mut broker = Broker::open(paths)?;
            run_with_broker(other, &mut broker, out)
        }
    }
}

fn run_with_broker(cmd: Command, b: &mut Broker, out: &Out) -> CliResult {
    match cmd {
        Command::Status => {
            let s = b.status()?;
            out.emit(&s, || render::status(&s));
        }
        Command::Devices => {
            let (reports, warnings) = b.devices();
            let v = serde_json::json!({"devices": reports, "warnings": warnings, "backends": b.hardware().statuses()});
            out.emit(&v, || {
                render::devices(&reports, &warnings, b.hardware().statuses())
            });
        }
        Command::Watch { interval, count } => {
            let mut n = 0u64;
            loop {
                let (reports, _) = b.devices();
                if out.json {
                    write_json(&reports, false);
                } else {
                    render::watch_line(&reports);
                }
                n += 1;
                if stdout_closed() || count.is_some_and(|c| n >= c) {
                    break;
                }
                std::thread::sleep(interval);
            }
        }
        Command::Policy(PolicyCmd::Show) => {
            let p = b.policy();
            let v =
                serde_json::json!({"policy": p.policy, "digest": p.digest, "warnings": p.warnings});
            out.emit(&v, || {
                print!("{}", p.policy.to_yaml());
                println!("# digest: {}", p.digest);
                for w in &p.warnings {
                    println!("# warning: {w}");
                }
            });
        }
        Command::Policy(PolicyCmd::Validate { file: None }) => {
            render::policy_valid(out, b.policy())
        }
        Command::Policy(PolicyCmd::Set { path, value }) => {
            let v = b.set_policy(&path, &value)?;
            let j = serde_json::json!({"path": path, "value": value, "digest": v.digest, "warnings": v.warnings});
            out.emit(&j, || {
                println!("Set {path} = {value}");
                for w in &v.warnings {
                    println!("warning: {w}");
                }
            });
        }
        Command::Identities(IdentityCmd::List) => {
            let t = b.trust().clone();
            out.emit(&t, || render::identities(&t));
        }
        Command::Identities(IdentityCmd::Add { id, category, note }) => {
            let id = requester(&id)?;
            let cat = Category::new(category)
                .map_err(|e| CliError::new(ErrorCode::InvalidRequest, e.to_string()))?;
            b.add_identity(id.clone(), cat.clone(), note)?;
            out.emit(&serde_json::json!({"trusted": id, "category": cat}), || {
                println!("Trusted {id} as {cat}. Requests from {id} are now verified via your local trust store.");
            });
        }
        Command::Identities(IdentityCmd::Remove { id }) => {
            let id = requester(&id)?;
            if !b.remove_identity(&id)? {
                return Err(CliError::new(
                    ErrorCode::NotFound,
                    format!("`{id}` is not in the trust store"),
                ));
            }
            out.emit(&serde_json::json!({"removed": id}), || {
                println!("Removed {id} from the trust store.")
            });
        }
        Command::Quote {
            duration,
            quantity,
            requester: who,
        } => {
            let who = who.map(|w| requester(&w)).transpose()?;
            let q = b.preview_quote(who, quantity, duration)?;
            out.emit(&q, || render::quote(&q));
        }
        Command::SimulateRequest(args) => simulate(b, args, out)?,
        Command::Leases(cmd) => leases(b, cmd, out)?,
        Command::Revoke {
            lease_id,
            reason,
            elapsed,
        } => {
            let r = b.revoke(&lease_id, reason.as_deref(), elapsed)?;
            out.emit(&r, || render::lease_summary(&r));
        }
        Command::Audit(AuditCmd::List { lease, kind, limit }) => {
            let events = b.audit_events(&EventFilter {
                lease_id: lease,
                kind,
                limit: Some(limit),
            })?;
            out.emit(&events, || render::audit(&events));
        }
        Command::Audit(AuditCmd::Verify { expect_head }) => {
            let head = match &expect_head {
                Some(h) => {
                    let (seq, hash) = h
                        .split_once(':')
                        .and_then(|(s, h)| Some((s.parse::<i64>().ok()?, h)))
                        .filter(|(_, h)| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
                        .ok_or_else(|| {
                            CliError::new(
                                ErrorCode::InvalidRequest,
                                "--expect-head must be SEQ:HASH (64 hex chars)",
                            )
                        })?;
                    Some((seq, hash))
                }
                None => None,
            };
            let r = b.verify_audit(head)?;
            out.emit(&r, || {
                println!("{} ({} events checked)", r.detail, r.events);
                println!(
                    "Lease records checked against the chain: {}{}",
                    r.leases_checked,
                    if r.leases_uncovered > 0 {
                        format!(" ({} older leases predate record hashing and are not covered)", r.leases_uncovered)
                    } else {
                        String::new()
                    }
                );
                if let (Some(s), Some(h)) = (r.head_seq, &r.head_hash) {
                    println!("Head: {s}:{h}");
                    println!("Record the head somewhere off this machine; later run `audit verify --expect-head {s}:{h}`.");
                }
                println!("Note: tamper-evident, not tamper-proof: anyone who can write the database can rebuild the chain");
                println!("unless you compare against a head recorded elsewhere.");
            });
            if !r.ok {
                return Err(CliError::new(
                    ErrorCode::Storage,
                    format!("audit verification failed: {}", r.detail),
                ));
            }
        }
        Command::Audit(AuditCmd::Prune) => {
            let (events, leases) = b.prune()?;
            out.emit(&serde_json::json!({"events_deleted": events, "leases_deleted": leases}), || {
                println!("Pruned {events} audit events and {leases} finished leases older than the retention period.");
            });
        }
        Command::Init { .. }
        | Command::Config(_)
        | Command::Doctor
        | Command::Policy(PolicyCmd::Validate { file: Some(_) }) => {}
    }
    Ok(())
}

fn simulate(b: &mut Broker, args: SimulateArgs, out: &Out) -> CliResult {
    let request: ComputeRequest = match &args.request_file {
        Some(file) => {
            let size = std::fs::metadata(file)
                .map_err(|e| CliError::new(ErrorCode::Io, format!("{}: {e}", file.display())))?
                .len();
            if size > compute_toll_protocol::MAX_REQUEST_BYTES {
                return Err(CliError::new(
                    ErrorCode::InvalidRequest,
                    format!(
                        "request file is {size} bytes; the limit is {}",
                        compute_toll_protocol::MAX_REQUEST_BYTES
                    ),
                ));
            }
            let text = std::fs::read_to_string(file)
                .map_err(|e| CliError::new(ErrorCode::Io, format!("{}: {e}", file.display())))?;
            serde_json::from_str(&text).map_err(|e| {
                CliError::new(
                    ErrorCode::InvalidRequest,
                    format!("{}: {e}", file.display()),
                )
            })?
        }
        None => {
            let duration = args.duration.ok_or_else(|| {
                CliError::new(ErrorCode::InvalidRequest, "--duration is required")
            })?;
            let mut r = b.new_request(
                requester(&args.requester)?,
                args.claim_category.clone(),
                args.quantity,
                duration,
            );
            r.purpose = args.purpose.clone();
            if let Some(budget) = &args.max_budget {
                let amount = budget.parse().map_err(|e: compute_toll_core::MoneyError| {
                    CliError::new(ErrorCode::InvalidRequest, e.to_string())
                })?;
                r.max_budget = Some(Budget {
                    amount,
                    currency: b.policy().policy.pricing.currency,
                });
            }
            r
        }
    };
    let submission = b.submit(request)?;
    let mut record = submission.record.clone();
    let mut accept_error = None;
    if args.accept && record.state == LeaseState::Quoted {
        match b.accept(&record.id) {
            Ok(r) => record = r,
            Err(e) => {
                accept_error = Some(CliError::from(e));
                record = b.lease(&record.id)?;
            }
        }
    }
    let v = serde_json::json!({
        "decision": record.decision.outcome,
        "allocated": record.state.holds_capacity(),
        "idempotent_replay": submission.idempotent_replay,
        "lease": record,
    });
    out.emit(&v, || {
        render::simulation(&record, submission.idempotent_replay)
    });
    match accept_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn leases(b: &mut Broker, cmd: LeaseCmd, out: &Out) -> CliResult {
    let r = match cmd {
        LeaseCmd::List { state, limit } => {
            let state = state
                .map(|s| s.parse::<LeaseState>())
                .transpose()
                .map_err(|e| CliError::new(ErrorCode::InvalidRequest, e))?;
            let list = b.leases(state, limit)?;
            out.emit(&list, || render::lease_table(&list));
            return Ok(());
        }
        LeaseCmd::Show { lease_id } => {
            let r = b.lease(&lease_id)?;
            out.emit(&r, || render::lease_detail(&r));
            return Ok(());
        }
        LeaseCmd::Receipt { lease_id } => {
            let r = b.lease(&lease_id)?;
            let rc = r.receipt.ok_or_else(|| {
                CliError::new(
                    ErrorCode::NotFound,
                    format!("lease `{lease_id}` has no receipt (state: {})", r.state),
                )
            })?;
            out.emit(&rc, || render::receipt(&rc));
            return Ok(());
        }
        LeaseCmd::Approve { lease_id } => b.approve(&lease_id)?,
        LeaseCmd::Reject { lease_id } => b.reject(&lease_id)?,
        LeaseCmd::Accept { lease_id } => b.accept(&lease_id)?,
        LeaseCmd::Start { lease_id } => b.start(&lease_id)?,
        LeaseCmd::Complete { lease_id, elapsed } => b.complete(&lease_id, elapsed)?,
    };
    out.emit(&r, || render::lease_summary(&r));
    Ok(())
}
