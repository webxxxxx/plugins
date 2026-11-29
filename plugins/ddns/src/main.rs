//! ddns — keep a DNS record pointed at this machine's public IP.
//!
//! A port of [ddns-rs](https://github.com/lvillis/ddns-rs) into a svcd plugin:
//! same `ddns.toml`, same detection chain, same Cloudflare and Aliyun
//! providers, minus everything that assumed a dashboard.
//!
//! Deleted from the original: the axum HTTP API, JWT/login, the `[http]`
//! config table, tokio, the cron scheduler crate's job machinery, and the
//! parallel-update semaphore. Added: the svcd protocol shell, two capabilities,
//! and a per-family detection loop.
//!
//! The cycle runs on its own thread (`Cancel::sleep` / condvar, no async), so a
//! slow provider never holds a protocol worker: `update_now` only raises a flag
//! and returns.

mod config;
mod detect;
mod http;
mod providers;

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use cron::Schedule;
use serde_json::{json, Value};
use svcd_plugin::{log_error, log_info, log_warn, Cancel, Context, Exit, Plugin, ToolOutcome};

use config::{AppConfig, Family};
use http::Http;
use providers::Provider;

/// Attempts per provider per cycle.
const RETRIES: u32 = 3;
/// Base for the retry back-off: 5 s, 10 s.
const BACKOFF: Duration = Duration::from_secs(5);
/// How long to wait when a cron expression is missing or unparseable.
const FALLBACK_PERIOD: Duration = Duration::from_secs(300);
/// How soon to retry a config file that failed to load.
const RELOAD_RETRY: Duration = Duration::from_secs(60);

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

pub(crate) fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut: String = text.chars().take(limit).collect();
    format!("{cut}…")
}

/*──────────────────────────── shared state ────────────────────────────*/

#[derive(Default)]
struct ProviderState {
    label: String,
    ok: Option<bool>,
    ip: Option<String>,
    error: Option<String>,
    last_ok: Option<u64>,
}

#[derive(Default)]
struct Status {
    cycles: u64,
    last_cycle: Option<u64>,
    last_v4: Option<String>,
    last_v6: Option<String>,
    last_error: Option<String>,
    next_tick: Option<u64>,
    providers: Vec<ProviderState>,
}

impl Status {
    fn to_json(&self) -> Value {
        json!({
            "cycles": self.cycles,
            "last_cycle": self.last_cycle,
            "last_v4": self.last_v4,
            "last_v6": self.last_v6,
            "last_error": self.last_error,
            "next_tick": self.next_tick,
            "providers": self.providers.iter().map(|p| json!({
                "label": p.label,
                "ok": p.ok,
                "ip": p.ip,
                "error": p.error,
                "last_ok": p.last_ok,
            })).collect::<Vec<_>>(),
        })
    }

    fn summary(&self) -> String {
        let bad = self
            .providers
            .iter()
            .filter(|p| p.ok == Some(false))
            .count();
        match (&self.last_v4, &self.last_v6) {
            (Some(v4), _) => format!("ip={v4} cycles={} failing={bad}", self.cycles),
            (None, Some(v6)) => format!("ip={v6} cycles={} failing={bad}", self.cycles),
            _ => format!("no ip yet cycles={} failing={bad}", self.cycles),
        }
    }
}

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    /// `true` when `update_now` asked for an immediate cycle.
    forced: Mutex<bool>,
    wake: Condvar,
}

impl Shared {
    fn force(&self) {
        *self.forced.lock().unwrap() = true;
        self.wake.notify_all();
    }

    fn take_force(&self) -> bool {
        let mut forced = self.forced.lock().unwrap();
        let value = *forced;
        *forced = false;
        value
    }

    fn set_provider(&self, label: &str, ok: bool, ip: Option<&str>, error: Option<String>) {
        let mut status = self.status.lock().unwrap();
        let Some(entry) = status.providers.iter_mut().find(|p| p.label == label) else {
            return;
        };
        entry.ok = Some(ok);
        if let Some(ip) = ip {
            entry.ip = Some(ip.to_string());
        }
        if ok {
            entry.last_ok = Some(now_secs());
            entry.error = None;
        } else {
            entry.error = error;
        }
    }
}
/*──────────────────────────── the update cycle ────────────────────────*/

struct Loaded {
    cfg: AppConfig,
    providers: Vec<Box<dyn Provider>>,
}

fn build_providers(cfg: &AppConfig, shared: &Shared) -> Result<Vec<Box<dyn Provider>>, String> {
    let mut built: Vec<Box<dyn Provider>> = Vec::new();
    let mut states = Vec::new();
    for entry in &cfg.provider {
        // One block may expand into several records.
        for provider in providers::build(entry)? {
            states.push(ProviderState {
                label: provider.label().to_string(),
                ..ProviderState::default()
            });
            built.push(provider);
        }
    }
    shared.status.lock().unwrap().providers = states;
    Ok(built)
}

fn run_cycle(http: &Http, loaded: &mut Loaded, shared: &Shared, cancel: &Cancel) {
    let cfg = loaded.cfg.clone();

    let mut need_v4 = false;
    let mut need_v6 = false;
    for provider in &loaded.providers {
        match provider.record_type().family() {
            Family::V4 => need_v4 = true,
            Family::V6 => need_v6 = true,
        }
    }

    let mut detected: Vec<(Family, String)> = Vec::new();
    let mut cycle_error: Option<String> = None;
    for family in [Family::V4, Family::V6] {
        let needed = match family {
            Family::V4 => need_v4,
            Family::V6 => need_v6,
        };
        if !needed {
            continue;
        }
        match detect::detect(http, &cfg.detect, family) {
            Ok(ip) => {
                log_info!("detected {} = {ip}", family.label());
                detected.push((family, ip));
            }
            Err(error) => {
                log_warn!("{} detection failed: {error}", family.label());
                cycle_error.get_or_insert(error);
            }
        }
    }

    {
        let mut status = shared.status.lock().unwrap();
        status.cycles += 1;
        status.last_cycle = Some(now_secs());
        status.last_error = cycle_error.clone();
        for (family, ip) in &detected {
            match family {
                Family::V4 => status.last_v4 = Some(ip.clone()),
                Family::V6 => status.last_v6 = Some(ip.clone()),
            }
        }
    }

    for provider in loaded.providers.iter_mut() {
        let label = provider.label().to_string();
        let family = provider.record_type().family();
        let Some(ip) = detected
            .iter()
            .find(|(detected_family, _)| *detected_family == family)
            .map(|(_, ip)| ip.clone())
        else {
            let error = format!("no {} address detected", family.label());
            log_warn!("{label}: {error}");
            shared.set_provider(&label, false, None, Some(error));
            continue;
        };

        let mut attempt = 0;
        loop {
            attempt += 1;
            match provider.upsert(http, &ip) {
                Ok(applied) => {
                    match applied {
                        providers::Applied::Updated => {
                            log_info!("{label}: {} -> {ip}", provider.record_type().as_str())
                        }
                        providers::Applied::Unchanged => {
                            log_info!(
                                "{label}: {} already {ip}, verified",
                                provider.record_type().as_str()
                            )
                        }
                    }
                    shared.set_provider(&label, true, Some(&ip), None);
                    break;
                }
                Err(error) => {
                    if attempt >= RETRIES || cancel.is_cancelled() {
                        log_error!("{label}: {error} (giving up after {attempt} attempts)");
                        shared.set_provider(&label, false, Some(&ip), Some(error));
                        break;
                    }
                    log_warn!(
                        "{label}: {error}; retrying in {}s",
                        BACKOFF.as_secs() * attempt as u64
                    );
                    if cancel.sleep(BACKOFF * attempt) {
                        break;
                    }
                }
            }
        }
    }
}

/*──────────────────────────── scheduling ──────────────────────────────*/

/// Parse a ddns-rs cron expression.
///
/// ddns-rs used `tokio-cron-scheduler`, which reads six fields (sec … dow).
/// The `cron` crate wants seven (it adds a year): pad it rather than making
/// every existing `ddns.toml` invalid.
fn schedule(expression: &str) -> Result<Schedule, String> {
    let fields = expression.split_whitespace().count();
    let normalized = match fields {
        5 => format!("0 {expression} *"),
        6 => format!("{expression} *"),
        _ => expression.to_string(),
    };
    Schedule::from_str(&normalized).map_err(|error| error.to_string())
}

fn next_deadline(cfg: &AppConfig) -> Option<SystemTime> {
    let expression = cfg.scheduler.cron.as_ref()?;
    match schedule(expression) {
        Ok(schedule) => match schedule.upcoming(Utc).next() {
            Some(next) if next.timestamp() > 0 => {
                Some(UNIX_EPOCH + Duration::from_secs(next.timestamp() as u64))
            }
            _ => {
                log_warn!("cron `{expression}` has no upcoming occurrence");
                Some(SystemTime::now() + FALLBACK_PERIOD)
            }
        },
        Err(error) => {
            log_error!("invalid cron `{expression}`: {error}");
            Some(SystemTime::now() + FALLBACK_PERIOD)
        }
    }
}

/// Why the worker woke up.
enum Wake {
    /// `plugin stop` or stdin closed.
    Stop,
    /// `update_now` was called.
    Forced,
    /// The cron deadline passed.
    Due,
}

/// Block until the deadline, a forced update, or cancellation.
///
/// Polls in 250 ms slices so `plugin stop` and `update_now` are prompt without
/// a second thread. Consumes the force flag: the caller must act on `Forced`
/// (putting it back would spin the loop).
fn wait(shared: &Shared, cancel: &Cancel, deadline: Option<SystemTime>) -> Wake {
    loop {
        if cancel.is_cancelled() {
            return Wake::Stop;
        }
        if shared.take_force() {
            return Wake::Forced;
        }
        let now = SystemTime::now();
        let slice = match deadline {
            Some(deadline) if deadline > now => deadline
                .duration_since(now)
                .unwrap_or_default()
                .min(Duration::from_millis(250)),
            // No cron: sleep in slices so stop and force stay prompt.
            _ => Duration::from_millis(250),
        };
        let guard = shared.forced.lock().unwrap();
        let _ = shared.wake.wait_timeout(guard, slice).unwrap();

        if let Some(deadline) = deadline {
            if SystemTime::now() >= deadline {
                return Wake::Due;
            }
        }
    }
}

/*──────────────────────────── worker thread ──────────────────────────*/

/// Where the active config may live, most specific first.
///
/// The host does **not** export `SVCD_CONFIG` on a normal run — only during the
/// config check. The live file is `<plugin dir>/config`, which
/// `plugin editconfig ddns` writes; that is exactly how `plugin-store` reads its
/// own settings. `SVCD_CONFIG` still wins when it is set.
fn config_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(value) = std::env::var("SVCD_CONFIG") {
        if !value.is_empty() {
            candidates.push(PathBuf::from(value));
        }
    }
    if let Some(root) = plugin_root() {
        candidates.push(root.join("config"));
        // Older hosts may have materialised the packaged sub-path instead.
        candidates.push(root.join("config").join("ddns.toml"));
    }
    candidates
}

fn plugin_root() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("SVCD_PLUGIN_DIR") {
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    // Started by hand: `<plugin>/<version>/payload/bin/ddns[.exe]` walks up to
    // the plugin directory (same trick as plugin-store's `plugin_root`).
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?;
    let payload = bin.parent()?;
    let version = payload.parent()?;
    if bin.file_name()? == "bin" && payload.file_name()? == "payload" {
        return Some(version.parent()?.to_path_buf());
    }
    None
}

fn first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|path| path.is_file()).cloned()
}

fn worker(candidates: Vec<PathBuf>, shared: Arc<Shared>, cancel: Cancel) {
    let http = Http::new();
    let mut loaded: Option<Loaded> = None;
    let mut seen_path: Option<PathBuf> = None;
    let mut seen_mtime: Option<SystemTime> = None;
    let mut warned_missing = false;
    let mut retry_at: Option<SystemTime> = None;
    let mut deadline: Option<SystemTime> = Some(SystemTime::now());
    let mut pending_force = false;

    loop {
        if cancel.is_cancelled() {
            log_info!("stopping");
            return;
        }

        match first_existing(&candidates) {
            Some(path) => {
                let mtime = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok();
                let changed = seen_path.as_deref() != Some(path.as_path()) || mtime != seen_mtime;
                let due = retry_at.map(|at| SystemTime::now() >= at).unwrap_or(false);
                if changed || due {
                    seen_path = Some(path.clone());
                    seen_mtime = mtime;
                    warned_missing = false;
                    match config::load(&path) {
                        Ok(cfg) => match build_providers(&cfg, &shared) {
                            Ok(providers) => {
                                log_info!(
                                    "loaded {} provider(s) from {}",
                                    providers.len(),
                                    path.display()
                                );
                                loaded = Some(Loaded { cfg, providers });
                                retry_at = None;
                                deadline = Some(SystemTime::now());
                            }
                            Err(error) => {
                                log_error!("{}: {error}", path.display());
                                shared.status.lock().unwrap().last_error = Some(error);
                                retry_at = Some(SystemTime::now() + RELOAD_RETRY);
                            }
                        },
                        Err(error) => {
                            log_error!("config: {error}");
                            shared.status.lock().unwrap().last_error = Some(error);
                            retry_at = Some(SystemTime::now() + RELOAD_RETRY);
                        }
                    }
                }
            }
            None => {
                if !warned_missing {
                    let looked: Vec<String> = candidates
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect();
                    log_error!(
                        "no config file (looked in {}); run `plugin editconfig ddns` to create one",
                        looked.join(", ")
                    );
                    shared.status.lock().unwrap().last_error = Some("no config file".to_string());
                    warned_missing = true;
                }
                // Stay alive: the user may create the file while we run.
                let now = SystemTime::now();
                if deadline.map(|at| now >= at).unwrap_or(true) {
                    deadline = Some(now + RELOAD_RETRY);
                }
            }
        }

        let forced = pending_force || shared.take_force();
        pending_force = false;
        let due = deadline.map(|at| SystemTime::now() >= at).unwrap_or(false);

        if forced || due {
            match loaded.as_mut() {
                Some(loaded) => {
                    run_cycle(&http, loaded, &shared, &cancel);
                    let next = next_deadline(&loaded.cfg);
                    deadline = next;
                    shared.status.lock().unwrap().next_tick = next.map(|at| {
                        at.duration_since(UNIX_EPOCH)
                            .map(|elapsed| elapsed.as_secs())
                            .unwrap_or(0)
                    });
                    if next.is_none() {
                        log_info!("no cron: waiting for update_now");
                    }
                }
                None => {
                    // Config never loaded: retry instead of spinning.
                    deadline = Some(SystemTime::now() + RELOAD_RETRY);
                }
            }
            continue;
        }

        match wait(&shared, &cancel, deadline) {
            Wake::Stop => {
                log_info!("stopping");
                return;
            }
            Wake::Forced => pending_force = true,
            Wake::Due => {}
        }
    }
}

/*──────────────────────────── capabilities ────────────────────────────*/

struct Ddns {
    shared: Arc<Shared>,
}

impl Plugin for Ddns {
    const CAPABILITIES: &'static [&'static str] = &["status", "update_now"];

    fn call(&mut self, name: &str, _arguments: &Value) -> ToolOutcome {
        match name {
            "status" => ToolOutcome::text(self.shared.status.lock().unwrap().to_json().to_string()),
            "update_now" => {
                self.shared.force();
                ToolOutcome::text(json!({ "queued": true }).to_string())
            }
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(self.shared.status.lock().unwrap().summary())
    }
}

fn main() -> Exit {
    // The host runs the plugin's `configCheck` before it replaces the live
    // config; a non-zero exit keeps `config.last-good` and answers 409. The
    // check lives in the daemon binary on purpose: it parses with the same
    // `AppConfig` and the same `validate` the worker uses, so the check cannot
    // drift from what the plugin actually accepts.
    if std::env::args().any(|arg| arg == "--check-config") {
        return check_config();
    }

    let context = Context::from_env();
    let shared = Arc::new(Shared::default());
    let cancel = context.cancel();
    // Resolved from the environment, not from `Context`: `SVCD_CONFIG` is only
    // exported during the host's config check, so the live path is
    // `<plugin dir>/config`.
    let candidates = config_candidates();

    let worker_shared = Arc::clone(&shared);
    let _ = std::thread::Builder::new()
        .name(format!("{}-ddns", context.id()))
        .spawn(move || worker(candidates, worker_shared, cancel));

    svcd_plugin::serve(context, Ddns { shared })
}

/// `--check-config`: parse and validate, print one line, do nothing else.
///
/// No network, no provider construction, no data directory: the point is to
/// reject a config that the daemon would only discover at the next cycle.
fn check_config() -> Exit {
    let configured = std::env::var("SVCD_CONFIG").ok();
    let Some(path) = check_target(configured.as_deref(), &config_candidates()) else {
        eprintln!(
            "ddns: no config to check: SVCD_CONFIG is unset and <plugin dir>/config does not exist"
        );
        std::process::exit(1);
    };
    match config::load(&path) {
        Ok(cfg) => {
            println!("{}: {}", path.display(), config::summary(&cfg));
            return;
        }
        Err(error) => {
            eprintln!("ddns: {error}");
            std::process::exit(1);
        }
    }
}

/// Which file `--check-config` reads.
///
/// When the host hands over a candidate it is the only answer: falling back to
/// the live config would let a *missing* candidate pass the check.
fn check_target(configured: Option<&str>, candidates: &[PathBuf]) -> Option<PathBuf> {
    if let Some(value) = configured.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(value));
    }
    candidates.iter().find(|path| path.is_file()).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read the manifest");
        declared.sort();

        let mut implemented: Vec<String> = Ddns::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();
        assert_eq!(
            declared, implemented,
            "manifest and code disagree on capabilities"
        );
    }

    #[test]
    fn truncate_keeps_short_text() {
        assert_eq!(truncate("abc", 10), "abc");
        assert!(truncate(&"x".repeat(50), 10).chars().count() <= 11);
    }

    #[test]
    fn cron_accepts_the_six_field_ddns_rs_form() {
        assert!(schedule("0 */5 * * * *").is_ok());
        assert!(schedule("*/30 * * * * *").is_ok());
        assert!(schedule("0 0 * * * * *").is_ok());
        assert!(schedule("not a cron").is_err());
    }

    #[test]
    fn first_existing_skips_missing_candidates() {
        let dir = std::env::temp_dir().join(format!("ddns-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let present = dir.join("config");
        std::fs::write(&present, "[scheduler]\n").unwrap();

        let candidates = vec![dir.join("nope"), present.clone(), dir.join("also-nope")];
        assert_eq!(first_existing(&candidates), Some(present));
        assert_eq!(first_existing(&[dir.join("missing")]), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_reads_the_candidate_the_host_hands_over() {
        let dir = std::env::temp_dir().join(format!("ddns-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join("config");
        std::fs::write(&live, "[scheduler]\n").unwrap();
        let candidate = dir.join("candidate.toml");

        // `SVCD_CONFIG` wins, present or not: a *missing* candidate must fail the
        // check rather than quietly pass on the live config next to it.
        assert_eq!(
            check_target(Some(candidate.to_str().unwrap()), &[live.clone()]),
            Some(candidate.clone())
        );
        assert_eq!(check_target(Some(""), &[live.clone()]), Some(live.clone()));
        assert_eq!(check_target(None, &[live.clone()]), Some(live.clone()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_summary_reports_the_last_ip() {
        let mut status = Status::default();
        status.last_v4 = Some("1.2.3.4".into());
        assert!(status.summary().contains("1.2.3.4"));
        assert!(status.to_json()["cycles"].is_number());
    }
}
