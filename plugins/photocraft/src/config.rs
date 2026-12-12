//! Package config: where the CLI is, which folders it may touch, and the
//! launch options.
//!
//! The config is a plain JSON object. `env` is either an object or a JSON
//! object string, because the host's config schema v2 renders it as one text
//! field (the `mcp` package uses the same shape).
//!
//! The read/write roots are the whole security boundary: they are passed to
//! `photocraft-cli mcp --headless` and enforced by PhotoCraft. The plugin does
//! not canonicalize or resolve document paths on its own.

use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

pub const ID: &str = "photocraft";
pub const CLI_NAME: &str = "photocraft-cli";
pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;
pub const MAX_TIMEOUT_MS: u64 = 300_000;
/// `--headless` (and the `agent_folders` tool) need v0.24.0.
pub const MIN_VERSION: (u64, u64, u64) = (0, 24, 0);

const ALLOWED_KEYS: &[&str] = &[
    "cli_path",
    "read_roots",
    "write_root",
    "timeout_ms",
    "gpu",
    "extra_args",
    "env",
];

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gpu {
    Auto,
    On,
    Off,
}

impl Gpu {
    fn parse(value: &str) -> Result<Gpu, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Gpu::Auto),
            "on" | "true" | "1" => Ok(Gpu::On),
            "off" | "false" | "0" => Ok(Gpu::Off),
            other => Err(format!("gpu must be auto, on or off (got {other:?})")),
        }
    }

    fn flag(self) -> Option<&'static str> {
        match self {
            Gpu::Auto => None,
            Gpu::On => Some("--gpu"),
            Gpu::Off => Some("--no-gpu"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Absolute path to `photocraft-cli`, found or configured.
    pub cli_path: PathBuf,
    /// Ordered read directories, at least one.
    pub read_roots: Vec<PathBuf>,
    pub write_root: PathBuf,
    pub timeout_ms: u64,
    pub gpu: Gpu,
    pub extra_args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// True when the roots came from the empty template and still need to be
    /// created. `--check-config` reports this instead of creating them.
    pub default_roots: bool,
}

impl Config {
    /// Read and validate a config document. A missing file uses the template
    /// defaults, like the other packages.
    pub fn load(path: Option<&Path>) -> Result<Config, String> {
        let text = match path {
            Some(path) => match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Config::parse("{}", None);
                }
                Err(error) => return Err(format!("{}: {error}", path.display())),
            },
            None => "{}".to_string(),
        };
        Config::parse(&text, None)
    }

    /// Parse the document. `plugin_dir` is the install root used for the
    /// default roots; `None` falls back to `SVCD_PLUGIN_DIR`, then the current
    /// directory.
    pub fn parse(text: &str, plugin_dir: Option<&Path>) -> Result<Config, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
        let root = value
            .as_object()
            .ok_or_else(|| "the config root must be a JSON object".to_string())?;
        for key in root.keys() {
            if !ALLOWED_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "unknown key {key}; allowed keys: {}",
                    ALLOWED_KEYS.join(", ")
                ));
            }
        }

        let base = plugin_data_dir(plugin_dir);
        let (read_roots, write_root, default_roots) = roots(root, &base)?;
        let cli_path = match optional_string(root, "cli_path")? {
            Some(value) if !value.trim().is_empty() => resolve_cli(Some(value.trim()))?,
            _ => resolve_cli(None)?,
        };
        let timeout_ms = timeout(root.get("timeout_ms"))?;
        let gpu = match optional_string(root, "gpu")? {
            Some(value) => Gpu::parse(&value)?,
            None => Gpu::Auto,
        };
        let extra_args = string_array(root.get("extra_args"), "extra_args")?;
        for arg in &extra_args {
            if FORBIDDEN_ARGS.iter().any(|forbidden| arg == forbidden) {
                return Err(format!(
                    "extra_args must not contain {arg}: the plugin owns the MCP and root flags"
                ));
            }
        }
        let env = match root.get("env") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(value) => parse_env(value)?,
        };

        Ok(Config {
            cli_path,
            read_roots,
            write_root,
            timeout_ms,
            gpu,
            extra_args,
            env,
            default_roots,
        })
    }

    /// Create the empty-template roots. Explicit roots are never created:
    /// config check already rejected a missing one.
    pub fn ensure_roots(&self) -> Result<(), String> {
        if !self.default_roots {
            return Ok(());
        }
        for dir in self
            .read_roots
            .iter()
            .chain(std::iter::once(&self.write_root))
        {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("create {}: {error}", dir.display()))?;
        }
        Ok(())
    }

    /// Launch arguments for the MCP server. The roots are repeated for the
    /// read side, exactly as the CLI documents.
    pub fn mcp_args(&self) -> Vec<String> {
        let mut args = vec!["mcp".to_string(), "--headless".to_string()];
        for root in &self.read_roots {
            args.push("--automation-read-root".to_string());
            args.push(root.display().to_string());
        }
        args.push("--automation-write-root".to_string());
        args.push(self.write_root.display().to_string());
        if let Some(flag) = self.gpu.flag() {
            args.push(flag.to_string());
        }
        args.extend(self.extra_args.iter().cloned());
        args
    }

    pub fn summary(&self) -> String {
        format!(
            "cli={}; read_roots={}; write_root={}; timeout_ms={}; gpu={:?}; env_keys={}",
            self.cli_path.display(),
            self.read_roots.len(),
            self.write_root.display(),
            self.timeout_ms,
            self.gpu,
            self.env.len()
        )
    }
}

const FORBIDDEN_ARGS: &[&str] = &[
    "mcp",
    "--headless",
    "--bridge",
    "--automation-read-root",
    "--automation-write-root",
    "--control",
    "--control-token",
    "--control-token-file",
];

/// `SVCD_PLUGIN_DIR/data`, with a current-directory fallback for hand runs.
pub fn plugin_data_dir(plugin_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = plugin_dir {
        return dir.join("data");
    }
    if let Some(dir) = env_path("SVCD_PLUGIN_DIR") {
        return dir.join("data");
    }
    env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data")
}

/// Where the active config lives. Mirrors the other packages: `SVCD_CONFIG`
/// points at the candidate during `--check-config`; otherwise the package
/// directory's `config`. The host sets `SVCD_PLUGIN_DIR` to that package
/// directory; the exe-derived fallback goes one level above the version
/// directory because the installed binary lives in `payload/bin`, not next to
/// the file the installer writes.
pub fn config_path() -> Option<PathBuf> {
    let package = install_root().and_then(|version| version.parent().map(Path::to_path_buf));
    config_path_from(
        env_path("SVCD_CONFIG"),
        env_path("SVCD_PLUGIN_DIR"),
        package,
    )
}

fn config_path_from(
    explicit: Option<PathBuf>,
    plugin_dir: Option<PathBuf>,
    package_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path);
    }
    if let Some(dir) = plugin_dir {
        return Some(dir.join("config"));
    }
    package_dir.map(|dir| dir.join("config"))
}

fn install_root() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let bin = exe.parent()?;
    let payload = bin.parent()?;
    let version = payload.parent()?;
    let name = exe.file_stem()?.to_string_lossy();
    if name != ID || bin.file_name()? != "bin" || payload.file_name()? != "payload" {
        return None;
    }
    Some(version.to_path_buf())
}

fn roots(root: &Map<String, Value>, base: &Path) -> Result<(Vec<PathBuf>, PathBuf, bool), String> {
    let reads = string_array(root.get("read_roots"), "read_roots")?;
    let write = optional_string(root, "write_root")?.unwrap_or_default();
    let default_roots = reads.is_empty() && write.trim().is_empty();
    if default_roots {
        return Ok((vec![base.join("read")], base.join("write"), true));
    }
    let mut read_roots = Vec::new();
    for value in reads {
        read_roots.push(existing_dir(&value, "read_roots")?);
    }
    if read_roots.is_empty() {
        return Err("read_roots must list at least one existing folder".to_string());
    }
    let write_root = existing_dir(&write, "write_root")?;
    Ok((read_roots, write_root, false))
}

fn existing_dir(value: &str, key: &str) -> Result<PathBuf, String> {
    if value.trim().is_empty() {
        return Err(format!("{key} must not be empty"));
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(format!(
            "{key} must be an absolute path (got {value:?}); PhotoCraft resolves relative roots against its launch directory"
        ));
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|error| format!("{key}: {}: {error}", path.display()))?;
    let metadata = std::fs::metadata(&canonical)
        .map_err(|error| format!("{key}: {}: {error}", path.display()))?;
    if !metadata.is_dir() {
        return Err(format!("{key}: {} is not a directory", path.display()));
    }
    Ok(without_verbatim(canonical))
}

/// `photocraft-cli` discovery: explicit config, `PHOTOCRAFT_CLI`, `PATH`, then
/// the per-OS install locations. The error lists what was tried.
pub fn resolve_cli(configured: Option<&str>) -> Result<PathBuf, String> {
    if let Some(value) = configured.filter(|value| !value.trim().is_empty()) {
        let path = PathBuf::from(value);
        if path.components().count() > 1 || path.is_absolute() {
            return check_cli_file(&path);
        }
        if let Some(found) = find_on_path(&path.to_string_lossy()) {
            return Ok(found);
        }
        return Err(format!(
            "cli_path is the bare name {:?} but no such executable is on PATH",
            value
        ));
    }
    if let Some(value) = env_path("PHOTOCRAFT_CLI") {
        return check_cli_file(&value);
    }
    // The package ships the CLI downloaded at build time; use it before PATH so
    // an older desktop install cannot shadow the pinned version.
    if let Some(bundled) = bundled_cli() {
        return Ok(bundled);
    }
    if let Some(found) = find_on_path(CLI_NAME) {
        return Ok(found);
    }
    for candidate in platform_candidates() {
        if is_executable(&candidate) {
            return Ok(without_verbatim(candidate));
        }
    }
    Err(format!(
        "no {CLI_NAME} found: this package normally bundles one under payload/bin; rebuild without PHOTOCRAFT_SKIP_PREBUILD, or set cli_path to a PhotoCraft v0.24.0+ CLI"
    ))
}

/// The CLI bundled into the installed package, next to the bridge.
fn bundled_cli() -> Option<PathBuf> {
    bundled_cli_at(&install_root()?)
}

fn bundled_cli_at(root: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "photocraft-cli.exe"
    } else {
        "photocraft-cli"
    };
    let path = root.join("payload").join("bin").join(name);
    is_executable(&path).then_some(without_verbatim(path))
}

fn check_cli_file(path: &Path) -> Result<PathBuf, String> {
    let canonical = std::fs::canonicalize(path)
        .map_err(|error| format!("cli_path: {}: {error}", path.display()))?;
    if !is_executable(&canonical) {
        return Err(format!(
            "cli_path: {} is not an executable file",
            path.display()
        ));
    }
    Ok(without_verbatim(canonical))
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
        for candidate in executable_names(name) {
            let file = dir.join(candidate);
            if is_executable(&file) {
                return Some(without_verbatim(file));
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return metadata.permissions().mode() & 0o111 != 0;
    }
    #[cfg(not(unix))]
    true
}

#[cfg(windows)]
fn executable_names(name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    if !name.to_ascii_lowercase().ends_with(".exe") {
        names.push(format!("{name}.exe"));
    }
    names
}

#[cfg(not(windows))]
fn executable_names(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

fn platform_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = env_path("LOCALAPPDATA") {
            out.push(
                local
                    .join("Programs")
                    .join("ArtCraft")
                    .join("PhotoCraft")
                    .join("photocraft-cli.exe"),
            );
        }
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = env_path(key) {
                out.push(
                    dir.join("ArtCraft")
                        .join("PhotoCraft")
                        .join("photocraft-cli.exe"),
                );
                out.push(dir.join("PhotoCraft").join("photocraft-cli.exe"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        out.push(
            PathBuf::from("/Applications/PhotoCraft.app")
                .join("Contents")
                .join("MacOS")
                .join("photocraft-cli"),
        );
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        out.push(PathBuf::from("/usr/bin/photocraft-cli"));
        out.push(PathBuf::from("/usr/local/bin/photocraft-cli"));
    }
    out
}

/// Run `--version` and require `MIN_VERSION`. This is the one part of config
/// checking that starts a child process; it is bounded because an installer
/// wrapper could otherwise hang the host's save dialog.
pub fn check_version(cli: &Path) -> Result<(u64, u64, u64), String> {
    let mut child = Command::new(cli)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("run {} --version: {error}", cli.display()))?;
    let deadline = Instant::now() + VERSION_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{} --version did not finish within {}s",
                    cli.display(),
                    VERSION_TIMEOUT.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("wait for {}: {error}", cli.display())),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("read {} --version: {error}", cli.display()))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let version = parse_version(&text).ok_or_else(|| {
        format!(
            "{} --version printed no x.y.z version; is this PhotoCraft?",
            cli.display()
        )
    })?;
    if version < MIN_VERSION {
        return Err(format!(
            "PhotoCraft {}.{}.{} is too old; headless MCP needs {}.{}.{}+",
            version.0, version.1, version.2, MIN_VERSION.0, MIN_VERSION.1, MIN_VERSION.2
        ));
    }
    Ok(version)
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    for token in text.split(|ch: char| !(ch.is_ascii_digit() || ch == '.')) {
        let parts: Vec<&str> = token.split('.').filter(|part| !part.is_empty()).collect();
        if parts.len() < 3 {
            continue;
        }
        let parsed: Option<Vec<u64>> = parts
            .iter()
            .take(3)
            .map(|part| part.parse::<u64>().ok())
            .collect();
        if let Some(mut parsed) = parsed {
            return Some((parsed.remove(0), parsed.remove(0), parsed.remove(0)));
        }
    }
    None
}

fn timeout(value: Option<&Value>) -> Result<u64, String> {
    match value {
        None | Some(Value::Null) => Ok(DEFAULT_TIMEOUT_MS),
        Some(Value::Number(number)) => match number.as_u64() {
            Some(ms) if (1..=MAX_TIMEOUT_MS).contains(&ms) => Ok(ms),
            _ => Err(format!("timeout_ms must be 1..={MAX_TIMEOUT_MS}")),
        },
        Some(_) => Err("timeout_ms must be an integer".to_string()),
    }
}

fn optional_string(root: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn string_array(value: Option<&Value>, key: &str) -> Result<Vec<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(format!("{key} must be an array of strings"));
                };
                if text.trim().is_empty() {
                    return Err(format!("{key} must not contain empty strings"));
                }
                out.push(text.to_string());
            }
            Ok(out)
        }
        Some(_) => Err(format!("{key} must be an array of strings")),
    }
}

fn parse_env(value: &Value) -> Result<BTreeMap<String, String>, String> {
    let parsed;
    let object = match value {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text)
                .map_err(|error| format!("env must be a JSON object: {error}"))?;
            parsed
                .as_object()
                .ok_or_else(|| "env must be a JSON object or a JSON object string".to_string())?
        }
        Value::Object(object) => object,
        _ => return Err("env must be a JSON object or a JSON object string".to_string()),
    };
    let mut out = BTreeMap::new();
    for (key, value) in object {
        if key.is_empty() || key.contains('=') || key.contains('\0') {
            return Err(format!("env has an invalid variable name {key:?}"));
        }
        let Some(text) = value.as_str() else {
            return Err(format!("env.{key} must be a string"));
        };
        out.insert(key.clone(), text.to_string());
    }
    Ok(out)
}

fn env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Windows `canonicalize` returns a `\\?\` path; PhotoCraft and the config
/// form are easier to read without it.
fn without_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "photocraft-config-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp");
        dir
    }

    fn exe() -> String {
        env::current_exe()
            .expect("current exe")
            .display()
            .to_string()
    }

    #[test]
    fn empty_template_uses_data_roots_under_the_plugin() {
        let base = temp();
        let json = format!(r#"{{"cli_path": {}}}"#, serde_json::json!(exe()));
        let config = Config::parse(&json, Some(&base)).expect("parse");
        assert!(config.default_roots);
        assert_eq!(config.read_roots, vec![base.join("data").join("read")]);
        assert_eq!(config.write_root, base.join("data").join("write"));
        config.ensure_roots().expect("create");
        assert!(config.read_roots[0].is_dir());
        assert!(config.write_root.is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn roots_are_repeated_and_order_is_kept() {
        let base = temp();
        let read_a = base.join("a");
        let read_b = base.join("b");
        let write = base.join("out");
        for dir in [&read_a, &read_b, &write] {
            std::fs::create_dir_all(dir).expect("dir");
        }
        let json = serde_json::json!({
            "cli_path": exe(),
            "read_roots": [read_a, read_b],
            "write_root": write,
            "gpu": "on",
            "timeout_ms": 1234,
            "env": "{\"PHOTOCRAFT_GPU\":\"1\"}"
        });
        let config = Config::parse(&json.to_string(), Some(&base)).expect("parse");
        let args = config.mcp_args();
        assert_eq!(args[0], "mcp");
        assert_eq!(args[1], "--headless");
        assert!(args
            .windows(2)
            .any(|pair| pair[0] == "--automation-read-root"));
        assert_eq!(
            args.iter()
                .filter(|arg| *arg == "--automation-read-root")
                .count(),
            2
        );
        assert_eq!(
            args.iter()
                .filter(|arg| *arg == "--automation-write-root")
                .count(),
            1
        );
        assert!(args.contains(&"--gpu".to_string()));
        assert_eq!(config.timeout_ms, 1234);
        assert_eq!(
            config.env.get("PHOTOCRAFT_GPU").map(String::as_str),
            Some("1")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn relative_roots_are_rejected() {
        let base = temp();
        let json = serde_json::json!({
            "cli_path": exe(),
            "read_roots": ["relative"],
            "write_root": base.join("out")
        });
        std::fs::create_dir_all(base.join("out")).expect("dir");
        let error = Config::parse(&json.to_string(), Some(&base)).expect_err("reject");
        assert!(error.contains("absolute"), "{error}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn unknown_keys_and_forbidden_args_are_rejected() {
        let base = temp();
        let json = serde_json::json!({"cli_path": exe(), "nope": 1});
        let error = Config::parse(&json.to_string(), Some(&base)).expect_err("reject");
        assert!(error.contains("unknown key nope"), "{error}");

        let json = serde_json::json!({
            "cli_path": exe(),
            "extra_args": ["--automation-write-root", "/tmp"]
        });
        let error = Config::parse(&json.to_string(), Some(&base)).expect_err("reject");
        assert!(error.contains("extra_args"), "{error}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn bad_enums_and_timeouts_are_rejected() {
        let base = temp();
        let json = serde_json::json!({"cli_path": exe(), "gpu": "maybe"});
        assert!(Config::parse(&json.to_string(), Some(&base)).is_err());
        let json = serde_json::json!({"cli_path": exe(), "timeout_ms": 0});
        assert!(Config::parse(&json.to_string(), Some(&base)).is_err());
        let json = serde_json::json!({"cli_path": exe(), "timeout_ms": 300001});
        assert!(Config::parse(&json.to_string(), Some(&base)).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn version_parser_ignores_prefixes() {
        assert_eq!(parse_version("photocraft-cli 0.24.6"), Some((0, 24, 6)));
        assert_eq!(parse_version("PhotoCraft v1.2.3-beta"), Some((1, 2, 3)));
        assert_eq!(parse_version("no version here"), None);
    }

    #[cfg(windows)]
    #[test]
    fn verbatim_prefixes_are_stripped() {
        assert_eq!(
            without_verbatim(PathBuf::from(r"\\?\D:\shots")),
            PathBuf::from(r"D:\shots")
        );
        assert_eq!(
            without_verbatim(PathBuf::from(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\server\share")
        );
    }

    #[test]
    fn a_bundled_cli_is_found_next_to_the_bridge() {
        let root = temp();
        let bin = root.join("payload").join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let name = if cfg!(windows) {
            "photocraft-cli.exe"
        } else {
            "photocraft-cli"
        };
        let path = bin.join(name);
        std::fs::write(&path, b"#!/bin/sh\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        assert_eq!(bundled_cli_at(&root), Some(path));
        std::fs::remove_file(bin.join(name)).expect("remove");
        assert_eq!(bundled_cli_at(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn config_path_uses_the_package_dir_the_host_provides() {
        let package = PathBuf::from("/srv/svcd/plugins/photocraft");
        assert_eq!(
            config_path_from(None, Some(package.clone()), Some(package.clone())),
            Some(package.join("config"))
        );
        assert_eq!(
            config_path_from(
                Some(PathBuf::from("/tmp/candidate")),
                Some(package.clone()),
                Some(package.clone()),
            ),
            Some(PathBuf::from("/tmp/candidate"))
        );
        let version = Path::new("/srv/svcd/plugins/photocraft/0.1.3");
        assert_eq!(
            config_path_from(None, None, version.parent().map(Path::to_path_buf)),
            Some(package.join("config"))
        );
    }
}
