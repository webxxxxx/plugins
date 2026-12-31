//! template — the tool-mode core component that creates projects from the
//! plugin repository's templates and builds them through the host's
//! `plugin bundle --unsigned`.
//!
//! One process per capability call:
//!
//! ```text
//! template <templates|create|build|units|verify> < arguments.json > result.json
//! template --check-config
//! ```
//!
//! stdout is the result channel. Every diagnostic and every child command's
//! chatter goes to stderr, because a hook's stdout is parsed as the result.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, SystemTime};

use plugin_tools::{
    artifact_name, check_variant_dirs, host_triple, is_git_spec, languages_for, parse_meta,
    plugin_id_of, read_base, resolve_units, variant_overlay, BuildRequest, Repo, Ui, FAMILIES,
    FrontendMode, LANGUAGES, PLATFORMS,
};
use serde_json::{json, Value};
use svcd_plugin::{oneshot, Plugin, ToolOutcome};

mod config;

use config::{resolve_against, Config};

const CAPABILITIES: &[&str] = &["templates", "create", "build", "units", "verify"];
const RESERVED: &[&str] = &["svc", "svcd", "mcp", "plugin", "core", "system", "svcd-plugin"];

struct Template {
    config: Config,
    data_dir: PathBuf,
}

impl Plugin for Template {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "templates" => self.templates(arguments),
            "create" => self.create(arguments),
            "build" => self.build(arguments),
            "units" => self.units(arguments),
            "verify" => self.verify(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

impl Template {
    fn open_repo(&self, refresh: bool) -> Result<(Repo, String), String> {
        let spec = self.config.template_repo.trim();
        if spec.is_empty() {
            let root = bundled_repo_root();
            plugin_tools::check_layout(&root).map_err(|error| {
                format!(
                    "内置模板仓库不可用（{}）: {error}",
                    root.display()
                )
            })?;
            return Ok((
                Repo { root: root.clone() },
                format!("bundled:{}", root.display()),
            ));
        }
        if is_git_spec(spec) {
            let target = self.git_repo(spec, refresh)?;
            return Ok((Repo { root: target.clone() }, format!("git:{spec}@{}", self.config.template_ref)));
        }
        let root = resolve_against(&self.data_dir, spec);
        plugin_tools::check_layout(&root).map_err(|error| {
            format!(
                "template_repo 不是模板仓库（{}）: {error}",
                root.display()
            )
        })?;
        Ok((Repo { root: root.clone() }, format!("local:{}", root.display())))
    }

    fn git_repo(&self, spec: &str, refresh: bool) -> Result<PathBuf, String> {
        let cache_root = if self.config.template_cache_dir.trim().is_empty() {
            self.data_dir.join("template-cache")
        } else {
            resolve_against(&self.data_dir, self.config.template_cache_dir.trim())
        };
        let target = cache_root.join(git_cache_name(spec, &self.config.template_ref));
        let marker = target.join(".template-fetched");
        let layout_ok = target.join("templates").is_dir() && target.join("sdk").is_dir();
        let fresh = !refresh
            && self.config.cache_refresh_minutes > 0
            && layout_ok
            && fs::metadata(&marker)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .map(|age| age < Duration::from_secs(self.config.cache_refresh_minutes * 60))
                .unwrap_or(false);
        if fresh {
            return Ok(target);
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {}", parent.display(), error))?;
        }
        if target.join(".git").is_dir() && layout_ok {
            let reference = if self.config.template_ref.is_empty() {
                "HEAD"
            } else {
                self.config.template_ref.as_str()
            };
            git(&target, &["fetch", "--depth", "1", "origin", reference])?;
            git(&target, &["checkout", "--force", "FETCH_HEAD"])?;
        } else {
            let _ = fs::remove_dir_all(&target);
            let mut command = Command::new("git");
            command.args(["clone", "--depth", "1"]);
            if !self.config.template_ref.is_empty() {
                command.args(["--branch", self.config.template_ref.as_str()]);
            }
            command.args([spec, target.to_string_lossy().as_ref()]);
            run_quiet(command, "git clone")?;
        }
        plugin_tools::check_layout(&target).map_err(|error| {
            format!("模板仓库布局不合法（{}）: {error}", target.display())
        })?;
        fs::write(&marker, b"ok\n").map_err(|error| format!("write {}: {error}", marker.display()))?;
        Ok(target)
    }

    fn templates(&self, arguments: &Value) -> ToolOutcome {
        let refresh = match opt_bool(arguments, "refresh") {
            Ok(value) => value.unwrap_or(false),
            Err(error) => return ToolOutcome::error(error),
        };
        let (repo, source) = match self.open_repo(refresh) {
            Ok(pair) => pair,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut templates = Vec::new();
        let entries = match fs::read_dir(repo.template_dir()) {
            Ok(entries) => entries,
            Err(error) => {
                return ToolOutcome::error(format!(
                    "读取 {} 失败: {error}",
                    repo.template_dir().display()
                ))
            }
        };
        let mut languages: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| LANGUAGES.contains(&name))
            })
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .collect();
        languages.sort();
        for language in languages {
            let dir = repo.template(&language);
            let platforms: Vec<&str> = PLATFORMS
                .iter()
                .filter(|platform| {
                    languages_for(&[platform.to_string()]).contains(&language.as_str())
                })
                .copied()
                .collect();
            let has_web = dir.join("package/payload/web").is_dir();
            let ui: Vec<&str> = if language == "app" {
                vec!["web", "gui"]
            } else if has_web {
                vec!["headerless", "web", "gui"]
            } else {
                vec!["headerless"]
            };
            templates.push(json!({
                "language": language,
                "description": template_description(&language),
                "platforms": platforms,
                "ui": ui,
                "has_build": dir.join("build.json").is_file(),
                "composite": language == "app",
            }));
        }
        ToolOutcome::text(
            json!({
                "ok": true,
                "source": source,
                "repo": repo.root.to_string_lossy(),
                "defaults": {
                    "language": self.config.default_language,
                    "platforms": self.config.default_platforms,
                    "ui": self.config.default_ui,
                    "projects_root": self.config.projects_root,
                },
                "templates": templates,
                "parameters": {
                    "create": ["name", "dir", "language", "platforms", "ui", "desc", "force", "refresh"],
                    "build": ["dir", "platform", "platforms", "device", "fat", "stage", "out", "verify"],
                },
            })
            .to_string(),
        )
    }

    fn create(&self, arguments: &Value) -> ToolOutcome {
        match self.create_result(arguments) {
            Ok(value) => ToolOutcome::text(value.to_string()),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn create_result(&self, arguments: &Value) -> Result<Value, String> {
        let name = required_str(arguments, "name")?;
        if RESERVED.contains(&name) {
            return Err(format!("\"{name}\" is reserved"));
        }
        let language = opt_str(arguments, "language")?
            .map(str::to_string)
            .unwrap_or_else(|| self.config.default_language.clone());
        if !LANGUAGES.contains(&language.as_str()) {
            return Err(format!(
                "unknown language \"{language}\" (one of: {})",
                LANGUAGES.join(", ")
            ));
        }
        let platforms = match opt_platforms(arguments)? {
            Some(list) if !list.is_empty() => list,
            _ if !self.config.default_platforms.is_empty() => self.config.default_platforms.clone(),
            _ => vec![host_triple()?.to_string()],
        };
        for platform in &platforms {
            if !PLATFORMS.contains(&platform.as_str()) {
                return Err(format!(
                    "unknown platform \"{platform}\" (one of: {})",
                    PLATFORMS.join(", ")
                ));
            }
        }
        let available = languages_for(&platforms);
        if !available.iter().any(|allowed| *allowed == language) {
            return Err(format!(
                "language \"{language}\" cannot target {} (this platform set allows: {})",
                platforms.join(", "),
                available.join(", ")
            ));
        }
        let ui = match opt_str(arguments, "ui")? {
            Some(text) => Ui::parse(text)?,
            None => Ui::parse(&self.config.default_ui)?,
        };
        let force = opt_bool(arguments, "force")?.unwrap_or(self.config.allow_overwrite);
        let refresh = opt_bool(arguments, "refresh")?.unwrap_or(false);
        let dir = match opt_str(arguments, "dir")? {
            Some(raw) => absolute_from_cwd(Path::new(raw))?,
            None if !self.config.projects_root.is_empty() => {
                resolve_against(&self.data_dir, self.config.projects_root.trim())
            }
            None => self.data_dir.join("projects"),
        };
        fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
        let desc = opt_str(arguments, "desc")?
            .map(str::to_string)
            .unwrap_or_else(|| format!("{name} plugin"));
        let (repo, source) = self.open_repo(refresh)?;
        let project = plugin_tools::scaffold(
            &repo,
            name,
            &language,
            &platforms,
            ui,
            &desc,
            &dir,
            force,
        )?;
        Ok(json!({
            "ok": true,
            "name": name,
            "language": language,
            "platforms": platforms,
            "ui": ui.kind(),
            "path": project.to_string_lossy(),
            "source": source,
            "files": count_files(&project),
            "next": format!("template build dir={}", project.display()),
        }))
    }

    fn build(&self, arguments: &Value) -> ToolOutcome {
        match self.build_result(arguments) {
            Ok(value) => ToolOutcome::text(value.to_string()),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn build_result(&self, arguments: &Value) -> Result<Value, String> {
        let raw_dir = required_str(arguments, "dir")?;
        let dir = absolute_from_cwd(Path::new(raw_dir))?;
        if !dir.join("package/manifest.json").is_file() {
            return Err(format!(
                "{} 不是插件工程（缺 package/manifest.json）",
                dir.display()
            ));
        }
        if needs_rust_sdk_vendor(&dir) {
            let (repo, _) = self.open_repo(false)?;
            plugin_tools::vendor_sdk(&repo, &dir, "rust")?;
        }
        let single_platform = opt_str(arguments, "platform")?.map(str::to_string);
        let platforms = opt_platforms(arguments)?;
        if single_platform.is_some() && platforms.as_ref().is_some_and(|list| !list.is_empty()) {
            return Err("platform 与 platforms 只能给一个".into());
        }
        let platforms: Vec<String> = if let Some(platform) = single_platform {
            vec![platform]
        } else {
            platforms.unwrap_or_default()
        };
        if platforms.is_empty() {
            // Declared units: build_project resolves them itself.
        }
        let device = opt_str(arguments, "device")?.map(str::to_string);
        let fat = opt_bool(arguments, "fat")?;
        let frontend = match opt_str(arguments, "frontend")? {
            Some(value) => FrontendMode::parse(value)?,
            None => FrontendMode::Auto,
        };
        let verify = opt_bool(arguments, "verify")?.unwrap_or(true);
        let stage = opt_str(arguments, "stage")?.map(PathBuf::from);
        let out = opt_str(arguments, "out")?.map(PathBuf::from);
        let stage = match stage {
            Some(path) => Some(absolute_from_cwd(&path)?),
            None => None,
        };
        let out = match out {
            Some(path) => Some(absolute_from_cwd(&path)?),
            None => None,
        };
        let total = if platforms.is_empty() { 1 } else { platforms.len() };
        if (stage.is_some() || out.is_some()) && total > 1 {
            return Err(
                "stage/out 只能用于一个包：传 platform 固定一个平台（设备变体另传 device）".into(),
            );
        }
        let host_bin = if self.config.host_plugin_bin.trim().is_empty() {
            None
        } else {
            Some(self.host_bin())
        };
        let timeout = Duration::from_secs(self.config.build_timeout_seconds);
        let mut packages = Vec::new();
        let mut frontend_mode: Option<String> = None;
        let selected: Vec<Option<&str>> = if platforms.is_empty() {
            vec![None]
        } else {
            platforms.iter().map(|platform| Some(platform.as_str())).collect()
        };
        for platform in selected {
            let built = plugin_tools::build_project(BuildRequest {
                root: &dir,
                platform,
                device: device.as_deref(),
                stage: stage.as_deref(),
                out: out.as_deref(),
                fat,
                verify,
                host_bin: host_bin.as_deref(),
                timeout: Some(timeout),
                frontend,
            })?;
            for package in built {
                if frontend_mode.is_none() {
                    frontend_mode = Some(package.frontend.clone());
                }
                packages.push(json!({
                    "id": package.id,
                    "version": package.version,
                    "platform": package.platform,
                    "device": package.device,
                    "spk": package.spk.to_string_lossy(),
                    "stage": package.stage.as_ref().map(|path| path.to_string_lossy().to_string()),
                    "fat": package.fat,
                    "signed": package.signed,
                    "frontend": package.frontend,
                }));
            }
        }
        Ok(json!({
            "ok": true,
            "dir": dir.to_string_lossy(),
            "packages": packages,
            "unsigned": true,
            "frontend": frontend_mode.unwrap_or_else(|| frontend.as_str().to_string()),
        }))
    }

    fn units(&self, arguments: &Value) -> ToolOutcome {
        match self.units_result(arguments) {
            Ok(value) => ToolOutcome::text(value.to_string()),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn units_result(&self, arguments: &Value) -> Result<Value, String> {
        let dir = absolute_from_cwd(Path::new(required_str(arguments, "dir")?))?;
        let base = read_base(&dir)?;
        let meta = parse_meta(&base)?;
        let id = plugin_id_of(&dir, meta.id.as_deref())?;
        check_variant_dirs(&dir)?;
        let units = match opt_str(arguments, "platform")? {
            Some(platform) => vec![plugin_tools::BuildUnit {
                platform: platform.to_string(),
                device: opt_str(arguments, "device")?.map(str::to_string),
            }],
            None => resolve_units(&dir, None, None)?,
        };
        let mut rows = Vec::new();
        for unit in units {
            let artifact = artifact_name(
                &id,
                &meta.version,
                &unit.platform,
                unit.device.as_deref(),
            );
            let overlay = variant_overlay(&dir, unit.device.as_deref()).and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().to_string())
            });
            rows.push(json!({
                "plugin": id,
                "platform": unit.platform,
                "device": unit.device,
                "artifact": artifact,
                "overlay": overlay,
            }));
        }
        Ok(json!({
            "ok": true,
            "plugin": id,
            "version": meta.version,
            "units": rows,
            "families": FAMILIES,
        }))
    }

    fn verify(&self, arguments: &Value) -> ToolOutcome {
        match self.verify_result(arguments) {
            Ok(value) => ToolOutcome::text(value.to_string()),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn host_bin(&self) -> String {
        let configured = self.config.host_plugin_bin.trim();
        if !configured.is_empty() {
            let resolved = if configured.contains(['/', '\\']) && Path::new(configured).is_relative() {
                resolve_against(&self.data_dir, configured)
                    .to_string_lossy()
                    .to_string()
            } else {
                configured.to_string()
            };
            return plugin_alias(resolved);
        }
        if let Some(value) = std::env::var("SVCD_PLUGIN_BIN")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
        {
            return plugin_alias(value);
        }
        discovered_host_bin(&self.data_dir)
    }

    fn verify_result(&self, arguments: &Value) -> Result<Value, String> {
        let file = absolute_from_cwd(Path::new(required_str(arguments, "file")?))?;
        if !file.is_file() {
            return Err(format!("{} 不存在", file.display()));
        }
        let bin = self.host_bin();
        let output = Command::new(&bin)
            .args(["verify", file.to_string_lossy().as_ref(), "--json"])
            .output()
            .map_err(|error| format!("{bin}: {error}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if !output.status.success() {
            return Err(format!(
                "{bin} verify 失败（退出 {}）：{}{}",
                output.status.code().unwrap_or(-1),
                stdout.trim(),
                stderr.trim()
            ));
        }
        let parsed: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| {
            json!({ "ok": true, "file": file.to_string_lossy(), "raw": stdout.trim() })
        });
        Ok(json!({
            "ok": true,
            "file": file.to_string_lossy(),
            "verified": true,
            "result": parsed,
        }))
    }
}

/// The host multicall binary dispatches on argv[0]; configured `svcd` must use
/// its sibling `plugin` alias to reach `plugin bundle` / `plugin verify`.
fn plugin_alias(raw: String) -> String {
    let path = Path::new(&raw);
    let is_svcd = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case("svcd"));
    if !is_svcd {
        return raw;
    }
    let alias_name = if cfg!(windows) { "plugin.exe" } else { "plugin" };
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            let alias = parent.join(alias_name);
            if alias.is_file() {
                alias.to_string_lossy().to_string()
            } else {
                raw
            }
        }
        _ => alias_name.to_string(),
    }
}

/// Locate the host's `plugin` alias from the install tree without requiring
/// `host_plugin_bin`: the running binary lives under the host install/data
/// tree, so ancestors and the host config's `install_dir` usually hold it.
/// Falls back to the alias name on PATH.
fn discovered_host_bin(data_dir: &Path) -> String {
    let alias = if cfg!(windows) { "plugin.exe" } else { "plugin" };
    if let Some(value) = std::env::var("SVCD_HOST_BIN")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        return plugin_alias(value);
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for key in [
        "SVCD_INSTALL_DIR",
        "SVCD_DATA_DIR",
        "SVCD_TEMP_DIR",
        "SVCD_PLUGIN_DIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            if !value.is_empty() {
                roots.push(PathBuf::from(value));
            }
        }
    }
    roots.push(data_dir.to_path_buf());
    if let Ok(exe) = std::env::current_exe() {
        roots.push(exe);
    }
    for root in &roots {
        if let Some(found) = alias_in_ancestors(root, alias) {
            return found;
        }
    }
    let mut configs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("SVCD_CONFIG_DIR") {
        if !dir.is_empty() {
            configs.push(PathBuf::from(dir).join("svcd.conf"));
        }
    }
    for root in &roots {
        let mut current = if root.is_file() {
            root.parent().map(Path::to_path_buf)
        } else {
            Some(root.clone())
        };
        while let Some(dir) = current {
            for candidate in [dir.join("config").join("svcd.conf"), dir.join("svcd.conf")] {
                if candidate.is_file() && !configs.contains(&candidate) {
                    configs.push(candidate);
                }
            }
            current = dir.parent().map(Path::to_path_buf);
        }
    }
    for config in configs {
        let Ok(text) = fs::read_to_string(&config) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if key.trim() != "install_dir" {
                continue;
            }
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            let path = PathBuf::from(value);
            let dir = if path.is_absolute() {
                path
            } else {
                config
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(path)
            };
            let candidate = dir.join(alias);
            if candidate.is_file() {
                return candidate.to_string_lossy().to_string();
            }
        }
        if let Some(found) = config
            .parent()
            .and_then(|dir| alias_in_ancestors(dir, alias))
        {
            return found;
        }
    }
    alias.to_string()
}

fn alias_in_ancestors(path: &Path, alias: &str) -> Option<String> {
    let mut current = if path.is_file() {
        path.parent()?.to_path_buf()
    } else {
        path.to_path_buf()
    };
    loop {
        let candidate = current.join(alias);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().to_string());
        }
        if !current.pop() {
            return None;
        }
    }
}

fn bundled_repo_root() -> PathBuf {
    if let Ok(value) = std::env::var("TEMPLATE_CORE_REPO") {
        if !value.trim().is_empty() {
            return PathBuf::from(value.trim());
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent()?.parent().map(|payload| payload.join("template-repo")))
        .unwrap_or_else(|| PathBuf::from("template-repo"))
}

/// Svcd's data root: env `SVCD_DATA_DIR` for hooks/config-check, otherwise
/// derive it from `<data>/cores/<id>`; a hand-built binary falls back to the
/// plugin data directory.
fn svcd_data_dir(plugin_dir: &Path) -> PathBuf {
    if let Some(value) = std::env::var_os("SVCD_DATA_DIR") {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    if let Some(container) = plugin_dir.parent() {
        if matches!(
            container.file_name().and_then(|name| name.to_str()),
            Some("cores" | "plugins")
        ) {
            if let Some(root) = container.parent() {
                return root.to_path_buf();
            }
        }
    }
    plugin_dir.join("data")
}

fn installed_plugin_root(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    let payload = bin.parent()?;
    let version = payload.parent()?;
    if bin.file_name()? != "bin" || payload.file_name()? != "payload" {
        return None;
    }
    version.parent().map(Path::to_path_buf)
}

fn plugin_dir() -> PathBuf {
    if let Ok(value) = std::env::var("SVCD_PLUGIN_DIR") {
        if !value.trim().is_empty() {
            return PathBuf::from(value.trim());
        }
    }
    if let Some(root) = std::env::current_exe().ok().and_then(|exe| installed_plugin_root(&exe)) {
        if root.file_name().and_then(|name| name.to_str()) == Some("template") {
            return root;
        }
    }
    std::env::temp_dir().join("template")
}

fn config_path() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("SVCD_CONFIG") {
        if !value.trim().is_empty() {
            return Some(PathBuf::from(value.trim()));
        }
    }
    if let Ok(value) = std::env::var("SVCD_PLUGIN_DIR") {
        if !value.trim().is_empty() {
            return Some(PathBuf::from(value.trim()).join(config::CONFIG_NAME));
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| installed_plugin_root(&exe))
        .filter(|root| root.file_name().and_then(|name| name.to_str()) == Some("template"))
        .map(|root| root.join(config::CONFIG_NAME))
}

fn absolute_from_cwd(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|error| error.to_string())
    }
}

fn count_files(root: &Path) -> usize {
    fn walk(dir: &Path) -> usize {
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        entries
            .flatten()
            .map(|entry| {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path)
                } else if path.is_file() {
                    1
                } else {
                    0
                }
            })
            .sum()
    }
    walk(root)
}

fn template_description(language: &str) -> &'static str {
    match language {
        "rust" => "Rust 能力插件（svcd-plugin SDK、通知就绪）",
        "c" => "C 单头文件能力插件",
        "shell" => "POSIX shell 能力插件",
        "powershell" => "PowerShell 能力插件",
        "script" => "跨平台脚本插件（unix 用 sh、windows 用 PowerShell）",
        "app" => "复合应用工程（静态 UI、flow 与依赖组件引用）",
        _ => "模板工程",
    }
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("缺少参数 {key}"))
}

fn opt_str<'a>(arguments: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.trim())),
        Some(Value::String(_)) => Err(format!("{key} 不能为空字符串")),
        Some(other) => Err(format!("{key} 必须是字符串（是 {other}）")),
    }
}

fn opt_bool(arguments: &Value, key: &str) -> Result<Option<bool>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(other) => Err(format!("{key} 必须是布尔（是 {other}）")),
    }
}

fn opt_platforms(arguments: &Value) -> Result<Option<Vec<String>>, String> {
    match arguments.get("platforms") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                let Some(value) = item.as_str() else {
                    return Err(format!("platforms 的项必须是字符串（是 {item}）"));
                };
                let value = value.trim();
                if value.is_empty() {
                    return Err("platforms 不能含空字符串".into());
                }
                out.push(value.to_string());
            }
            Ok(Some(out))
        }
        Some(Value::String(raw)) => Ok(Some(
            raw.split([',', '，', ' '])
                .filter(|part| !part.trim().is_empty())
                .map(|part| part.trim().to_string())
                .collect(),
        )),
        Some(other) => Err(format!("platforms 必须是字符串数组（是 {other}）")),
    }
}

fn git_cache_name(spec: &str, reference: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in spec.as_bytes().iter().chain(b"\0").chain(reference.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let slug: String = spec
        .trim_end_matches(".git")
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repo")
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect();
    format!("{slug}-{hash:016x}")
}

fn git(cwd: &Path, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(cwd).args(args);
    run_quiet(command, &format!("git {}", args.join(" ")))
}

fn run_quiet(mut command: Command, label: &str) -> Result<(), String> {
    command.stdout(Stdio::null());
    let status = command
        .status()
        .map_err(|error| format!("{label}: {error}"))?;
    if !status.success() {
        return Err(format!("{label} exited {}", status.code().unwrap_or(-1)));
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let plugin_dir = plugin_dir();
    let data_dir = svcd_data_dir(&plugin_dir);
    if args.iter().any(|arg| arg == "--check-config") {
        let path = match config_path() {
            Some(path) => path,
            None => {
                eprintln!("template: no config to check: SVCD_CONFIG is unset and <plugin dir>/config does not exist");
                return ExitCode::FAILURE;
            }
        };
        match Config::check(&path, &bundled_repo_root(), &data_dir) {
            Ok(summary) => {
                println!("{}: {summary}", path.display());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("template: {error}");
                ExitCode::FAILURE
            }
        }
    } else {
        let Some(capability) = args.first().map(String::as_str) else {
            eprintln!(
                "template: this is a tool-mode core component; usage: template <{}> (or --check-config)",
                CAPABILITIES.join("|")
            );
            return ExitCode::from(2);
        };
        if !CAPABILITIES.contains(&capability) {
            eprintln!(
                "template: unknown capability {capability}; expected one of: {}",
                CAPABILITIES.join(", ")
            );
            return ExitCode::from(2);
        }
        let config = match Config::load(config_path().as_deref()) {
            Ok(config) => config,
            Err(error) => {
                eprintln!("template: invalid config: {error}");
                return ExitCode::FAILURE;
            }
        };
        let template = Template { config, data_dir };
        match oneshot(template, capability) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let line = format!("template.{capability}: {error}");
                println!("{line}");
                eprintln!("template: {line}");
                ExitCode::FAILURE
            }
        }
    }
}

/// 仓库外 Rust 工程：Cargo.toml 仍写 `../../sdk/rust`，但对应 sdk 不存在时需要先 vendor。
fn needs_rust_sdk_vendor(dir: &Path) -> bool {
    let Ok(cargo) = fs::read_to_string(dir.join("Cargo.toml")) else {
        return false;
    };
    if !cargo.contains("../../sdk/rust") {
        return false;
    }
    let resolved = dir
        .parent()
        .and_then(Path::parent)
        .map(|base| base.join("sdk").join("rust").join("Cargo.toml"));
    !resolved.is_some_and(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_names_are_stable_and_separate_refs() {
        let a = git_cache_name("https://github.com/x/y.git", "main");
        assert_eq!(a, git_cache_name("https://github.com/x/y.git", "main"));
        assert_ne!(a, git_cache_name("https://github.com/x/y.git", "dev"));
    }

    #[test]
    fn template_descriptions_cover_every_language() {
        for language in LANGUAGES {
            assert!(!template_description(language).is_empty());
        }
    }

    #[test]
    fn platform_arguments_accept_lists_and_commas() {
        let args = json!({"platforms": ["x86_64-unknown-linux-musl", "x86_64-pc-windows-msvc"]});
        assert_eq!(opt_platforms(&args).unwrap().unwrap().len(), 2);
        let args = json!({"platforms": "x86_64-unknown-linux-musl, x86_64-pc-windows-msvc"});
        assert_eq!(opt_platforms(&args).unwrap().unwrap().len(), 2);
        let args = json!({"platforms": 1});
        assert!(opt_platforms(&args).is_err());
    }

    #[test]
    fn required_and_optional_arguments_report_the_key() {
        assert!(required_str(&json!({}), "dir").unwrap_err().contains("dir"));
        assert!(opt_str(&json!({"ui": ""}), "ui").is_err());
        assert!(opt_bool(&json!({"force": "yes"}), "force").is_err());
    }

    #[test]
    fn host_plugin_bin_is_discovered_from_the_install_tree() {
        let root = std::env::temp_dir().join(format!(
            "template-host-discovery-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        let alias = root.join(if cfg!(windows) { "plugin.exe" } else { "plugin" });
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(&alias, "fixture").unwrap();
        let found = discovered_host_bin(&root.join("data"));
        assert_eq!(PathBuf::from(found), alias);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn config_defaults_still_cover_the_tool_contract() {
        let config = Config::default();
        assert_eq!(config.default_language, "rust");
        assert_eq!(config.default_ui, "headerless");
        assert_eq!(config.build_timeout_seconds, 300);
    }

    #[test]
    fn rust_sdk_vendor_detects_external_projects_only() {
        let root = std::env::temp_dir().join(format!(
            "template-sdk-vendor-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        let external = root.join("publish-temp").join("todo");
        std::fs::create_dir_all(&external).unwrap();
        std::fs::write(
            external.join("Cargo.toml"),
            "[dependencies]\nsvcd-plugin = { path = \"../../sdk/rust\" }\n",
        )
        .unwrap();
        assert!(needs_rust_sdk_vendor(&external));
        let repo_project = root.join("plugins").join("app");
        std::fs::create_dir_all(&repo_project).unwrap();
        std::fs::create_dir_all(root.join("sdk").join("rust")).unwrap();
        std::fs::write(root.join("sdk").join("rust").join("Cargo.toml"), "[]\n").unwrap();
        std::fs::write(
            repo_project.join("Cargo.toml"),
            "[dependencies]\nsvcd-plugin = { path = \"../../sdk/rust\" }\n",
        )
        .unwrap();
        assert!(!needs_rust_sdk_vendor(&repo_project));
        let _ = std::fs::remove_dir_all(&root);
    }
}
