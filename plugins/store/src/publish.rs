//! Publishing for the store: resolve a target and the next version, sign a
//! private-local package with the host's `plugin bundle`, update a local
//! catalog, or commit a project to GitHub/Gitee (official direct, otherwise
//! fork + PR).
//!
//! This module never implements tar/manifest/signature formats itself: signing
//! and verification call the host CLI's `plugin bundle --key` / `plugin verify`.
//! Remote publishing only commits the exported source project; CI owns the
//! official signed `.spk` and generated catalog documents.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use ed25519_dalek::SigningKey;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::settings::{self, PublishTargetKind, Settings};

const PUBLISH_PACKAGES: &str = "packages";
const PUBLISH_DETAILS: &str = "details";
const PUBLISH_CHANGELOG: &str = "changelog";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Local,
    Github,
    Gitee,
}

impl Kind {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "local" => Some(Kind::Local),
            "github" => Some(Kind::Github),
            "gitee" => Some(Kind::Gitee),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Kind::Local => "local",
            Kind::Github => "github",
            Kind::Gitee => "gitee",
        }
    }
}

#[derive(Debug, Clone)]
struct Target {
    kind: Kind,
    local_dir: Option<PathBuf>,
    repo: Option<String>,
    branch: String,
    official: bool,
    official_repo: Option<String>,
}

impl Target {
    fn json(&self) -> Value {
        json!({
            "kind": self.kind.as_str(),
            "path": self.local_dir.as_ref().map(|path| path.to_string_lossy().to_string()),
            "repo": self.repo,
            "branch": self.branch,
            "official": self.official,
            "officialRepo": self.official_repo,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Option<String>,
    original: String,
}

impl Version {
    fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim();
        if raw.is_empty()
            || raw.len() > 64
            || raw
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(format!("版本号不合法：{raw:?}"));
        }
        let without_build = raw.split('+').next().unwrap_or(raw);
        let (core, pre) = match without_build.split_once('-') {
            Some((core, pre)) => (core, Some(pre.to_string())),
            None => (without_build, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err(format!("版本号必须是 major.minor.patch：{raw:?}"));
        }
        let mut values = [0u64; 3];
        for (index, part) in parts.iter().enumerate() {
            if part.is_empty() || !part.chars().all(|character| character.is_ascii_digit()) {
                return Err(format!("版本号必须是 major.minor.patch：{raw:?}"));
            }
            values[index] = part
                .parse()
                .map_err(|_| format!("版本号数字过大：{raw:?}"))?;
        }
        Ok(Version {
            core: values,
            pre,
            original: raw.to_string(),
        })
    }

    fn bump_patch(&self) -> String {
        format!("{}.{}.{}", self.core[0], self.core[1], self.core[2] + 1)
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(left), Some(right)) => left.cmp(right),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Public entry: resolve target, existing version and the next version.
pub fn plan(settings: &Settings, data_dir: &Path, arguments: &Value) -> Result<Value, String> {
    let app_id = required_str(arguments, "appId")?;
    validate_app_id(app_id)?;
    let target = resolve_target(settings, data_dir, arguments.get("target"))?;
    let current = match optional_str(arguments, "version")? {
        Some(value) => Some(Version::parse(value)?),
        None => None,
    };
    if let Some(explicit) = optional_str(arguments, "nextVersion")? {
        Version::parse(explicit)?;
    }
    let existing = existing_version(settings, data_dir, &target, app_id)?;
    let existing_version = match &existing {
        Some(version) => Some(version.original.clone()),
        None => None,
    };
    let next = next_version(existing.as_ref(), current.as_ref(), optional_str(arguments, "nextVersion")?)?;
    let auto_bumped = existing.as_ref().is_some_and(|existing| {
        current.as_ref().is_none_or(|current| current <= existing)
            && next == existing.bump_patch()
    });
    Ok(json!({
        "ok": true,
        "appId": app_id,
        "target": target.json(),
        "existingVersion": existing_version,
        "currentVersion": current.as_ref().map(|version| version.original.clone()),
        "nextVersion": next,
        "autoBumped": auto_bumped,
        "targets": configured_targets(settings, data_dir),
    }))
}

/// Public entry: execute one publish. Version equality/downgrade and same
/// version overwrite are rejected before anything is written.
pub fn publish(settings: &Settings, data_dir: &Path, arguments: &Value) -> Result<Value, String> {
    let app_id = required_str(arguments, "appId")?;
    validate_app_id(app_id)?;
    let target = resolve_target(settings, data_dir, arguments.get("target"))?;
    let version_raw = required_str(arguments, "version")?;
    let version = Version::parse(version_raw)?;
    let existing = existing_version(settings, data_dir, &target, app_id)?;
    if let Some(existing) = &existing {
        if version <= *existing {
            return Err(format!(
                "版本冲突：目标是 {existing}，发布版本 {version_raw} 必须更高（不能等于或覆盖已完成版本）",
                existing = existing.original
            ));
        }
    }
    let existing_text = existing.as_ref().map(|value| value.original.clone());
    let project_dir = optional_str(arguments, "projectDir")?
        .map(|raw| resolve_data_path(data_dir, raw))
        .ok_or_else(|| "publish 需要 projectDir（导出的应用工程目录）".to_string())?;
    validate_project_manifest(&project_dir, app_id, version_raw)?;
    let metadata = project_metadata(&project_dir)?;
    match target.kind {
        Kind::Local => publish_local(
            settings,
            data_dir,
            arguments,
            &target,
            app_id,
            version_raw,
            existing_text,
            &project_dir,
            &metadata,
        ),
        Kind::Github | Kind::Gitee => publish_remote(
            settings,
            data_dir,
            arguments,
            &target,
            app_id,
            version_raw,
            &project_dir,
        ),
    }
}

fn configured_targets(settings: &Settings, data_dir: &Path) -> Value {
    let mut targets = vec![json!({
        "kind": "local",
        "available": settings.publish_local_dir.is_some(),
        "path": settings.publish_local_dir.as_deref().map(|raw| settings::resolve_path(data_dir, raw).to_string_lossy().to_string()),
    })];
    if let Some(repo) = settings
        .official_github_repo()
        .or_else(|| settings.publish_github_repo.clone())
    {
        targets.push(json!({
            "kind": "github",
            "repo": repo,
            "branch": settings.publish_branch,
            "official": true,
        }));
    }
    if let Some(repo) = settings
        .official_gitee_repo()
        .or_else(|| settings.publish_gitee_repo.clone())
    {
        targets.push(json!({
            "kind": "gitee",
            "repo": repo,
            "branch": settings.publish_branch,
            "official": true,
            "apiToken": settings.gitee_token.is_some(),
        }));
    }
    Value::Array(targets)
}

fn resolve_target(
    settings: &Settings,
    data_dir: &Path,
    raw: Option<&Value>,
) -> Result<Target, String> {
    let (kind, object) = match raw {
        None | Some(Value::Null) => (map_publish_target(settings.publish_target), None),
        Some(Value::String(kind)) => (map_publish_kind(kind)?, None),
        Some(Value::Object(map)) => {
            let kind = match map.get("kind").and_then(Value::as_str) {
                Some(raw) => map_publish_kind(raw)?,
                None => map_publish_target(settings.publish_target),
            };
            (kind, Some(map))
        }
        Some(other) => return Err(format!("target 必须是对象或字符串（是 {other}）")),
    };
    let field = |keys: &[&str]| -> Option<String> {
        let map = object?;
        for key in keys {
            if let Some(value) = map.get(*key).and_then(Value::as_str) {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
        None
    };
    let official_field = object.and_then(|map| map.get("official")).and_then(Value::as_bool);
    let branch = field(&["branch"])
        .or_else(|| Some(settings.publish_branch.clone()))
        .unwrap_or_else(|| "main".into());
    validate_branch(&branch)?;
    match kind {
        Kind::Local => {
            let raw = field(&["path", "dir"])
                .or_else(|| settings.publish_local_dir.clone())
                .unwrap_or_else(|| "catalog".into());
            let local_dir = resolve_data_path(data_dir, &raw);
            if local_dir.exists() && !local_dir.is_dir() {
                return Err(format!("本地发布目录不是目录：{}", local_dir.display()));
            }
            Ok(Target {
                kind,
                local_dir: Some(local_dir),
                repo: None,
                branch,
                official: true,
                official_repo: None,
            })
        }
        Kind::Github | Kind::Gitee => {
            let official_repo = match kind {
                Kind::Github => settings.official_github_repo(),
                Kind::Gitee => settings.official_gitee_repo(),
                Kind::Local => None,
            };
            let default_repo = match kind {
                Kind::Github => settings.publish_github_repo.clone(),
                Kind::Gitee => settings.publish_gitee_repo.clone(),
                Kind::Local => None,
            };
            let repo = field(&["repo"]).or(default_repo).or_else(|| official_repo.clone()).ok_or_else(|| {
                format!("{} 发布目标缺少 repo，且无法从仓库地址推断官方仓", kind.as_str())
            })?;
            validate_repo(&repo)?;
            let official = match official_field {
                Some(value) => value,
                None => official_repo.as_deref() == Some(repo.as_str()),
            };
            // `official` chooses the delivery mode, not a repo whitelist:
            // official=true commits directly to the chosen repo; official=false
            // forks that repo and opens a PR against it (including the official
            // repository itself).
            Ok(Target {
                kind,
                local_dir: None,
                repo: Some(repo),
                branch,
                official,
                official_repo,
            })
        }
    }
}

fn map_publish_kind(raw: &str) -> Result<Kind, String> {
    Kind::parse(raw).ok_or_else(|| format!("发布目标只能是 local / github / gitee（是 {raw:?}）"))
}

fn next_version(
    existing: Option<&Version>,
    current: Option<&Version>,
    explicit: Option<&str>,
) -> Result<String, String> {
    if let Some(explicit) = explicit {
        let parsed = Version::parse(explicit)?;
        if let Some(existing) = existing {
            if parsed <= *existing {
                return Err(format!(
                    "显式版本 {} 必须高于目标已有版本 {}",
                    parsed.original, existing.original
                ));
            }
        }
        return Ok(parsed.original);
    }
    match (existing, current) {
        (None, Some(current)) => Ok(current.original.clone()),
        (None, None) => Ok("0.1.0".into()),
        (Some(existing), None) => Ok(existing.bump_patch()),
        (Some(existing), Some(current)) => {
            if current <= existing {
                Ok(existing.bump_patch())
            } else {
                Ok(current.original.clone())
            }
        }
    }
}

fn existing_version(
    _settings: &Settings,
    data_dir: &Path,
    target: &Target,
    app_id: &str,
) -> Result<Option<Version>, String> {
    let found = match target.kind {
        Kind::Local => {
            let dir = target
                .local_dir
                .as_ref()
                .ok_or_else(|| "本地发布目标缺少目录".to_string())?;
            local_catalog_versions(dir, app_id)?
        }
        Kind::Github | Kind::Gitee => remote_catalog_versions(target, data_dir, app_id)?,
    };
    let mut newest: Option<Version> = None;
    for raw in found {
        let version = Version::parse(&raw)?;
        if newest.as_ref().is_none_or(|current| version > *current) {
            newest = Some(version);
        }
    }
    Ok(newest)
}

fn local_catalog_versions(dir: &Path, app_id: &str) -> Result<Vec<String>, String> {
    let file = dir.join("index.json");
    if !file.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&file)
        .map_err(|error| format!("读取 {} 失败：{error}", file.display()))?;
    let document: Value = serde_json::from_str(&text)
        .map_err(|error| format!("{} 不是合法 JSON：{error}", file.display()))?;
    let rows = document
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{} 缺少 packages 数组", file.display()))?;
    Ok(rows
        .iter()
        .filter(|row| row.get("plugin").and_then(Value::as_str) == Some(app_id))
        .filter(|row| row.get("kind").and_then(Value::as_str).unwrap_or("plugin") == "plugin")
        .filter_map(|row| {
            row.get("version")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect())
}

/// Read `plugins/<id>/package/manifest.json` from the target branch of a
/// remote repository. A missing file means "not published yet"; clone/fetch
/// failures stay errors.
fn remote_catalog_versions(
    target: &Target,
    data_dir: &Path,
    app_id: &str,
) -> Result<Vec<String>, String> {
    let repo = target.repo.as_deref().ok_or_else(|| "远程目标缺少 repo".to_string())?;
    let url = remote_url(target.kind, repo);
    let cache = data_dir
        .join("publish-cache")
        .join(remote_cache_name(target.kind, repo, &target.branch));
    let fresh_ref = if cache.join(".git").is_dir() {
        fetch_branch(&cache, &target.branch)?;
        "FETCH_HEAD".to_string()
    } else {
        if let Some(parent) = cache.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
        let _ = fs::remove_dir_all(&cache);
        let mut command = git_command();
        command.args([
            "clone",
            "--depth",
            "1",
            "--branch",
            &target.branch,
            &url,
            cache.to_string_lossy().as_ref(),
        ]);
        run_git(command, &format!("git clone {url}"))?;
        "HEAD".to_string()
    };
    let spec = format!("{fresh_ref}:plugins/{app_id}/package/manifest.json");
    let (ok, stdout, _stderr) = git_output(Some(&cache), &["show", &spec])?;
    if !ok {
        return Ok(Vec::new());
    }
    let manifest: Value = serde_json::from_str(stdout.trim())
        .map_err(|error| format!("远程工程 manifest 不是合法 JSON：{error}"))?;
    Ok(manifest
        .get("version")
        .and_then(Value::as_str)
        .map(|version| vec![version.to_string()])
        .unwrap_or_default())
}

fn fetch_branch(repo: &Path, branch: &str) -> Result<(), String> {
    let mut command = git_command();
    command.arg("-C").arg(repo).args([
        "fetch",
        "--depth",
        "1",
        "origin",
        branch,
    ]);
    run_git(command, &format!("git fetch origin {branch}"))
}

fn publish_local(
    settings: &Settings,
    data_dir: &Path,
    arguments: &Value,
    target: &Target,
    app_id: &str,
    version: &str,
    existing_version: Option<String>,
    _project_dir: &Path,
    metadata: &ProjectMetadata,
) -> Result<Value, String> {
    let local_dir = target
        .local_dir
        .as_ref()
        .ok_or_else(|| "本地发布目标缺少目录".to_string())?;
    let artifacts = local_artifacts(arguments, data_dir)?;
    if artifacts.is_empty() {
        return Err("本地发布需要 artifacts（至少一个带 stage 的平台包）".into());
    }
    let key_raw = settings
        .signing_key_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "私有本地发布需要配置 signing_key_path（签名私钥文件路径）".to_string())?;
    let key_path = settings::resolve_path(data_dir, key_raw);
    let key_path = fs::canonicalize(&key_path)
        .map_err(|error| format!("签名密钥文件不可用（{}）：{error}", key_path.display()))?;
    if !key_path.is_file() {
        return Err(format!("签名密钥不是文件：{}", key_path.display()));
    }
    fs::create_dir_all(local_dir)
        .map_err(|error| format!("创建 {} 失败：{error}", local_dir.display()))?;
    let local_canon = fs::canonicalize(local_dir)
        .map_err(|error| format!("{}: {error}", local_dir.display()))?;
    if key_path.starts_with(&local_canon) {
        return Err("签名密钥不能放在本地发布目录 / catalog 目录里".into());
    }

    let catalog_file = local_dir.join("index.json");
    let existing_text = match fs::read_to_string(&catalog_file) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("读取 {} 失败：{error}", catalog_file.display())),
    };
    let mut document = match existing_text {
        Some(text) => {
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("{} 不是合法 JSON：{error}", catalog_file.display()))?;
            let Some(object) = value.as_object() else {
                return Err(format!("{} 顶层必须是对象", catalog_file.display()));
            };
            object.clone()
        }
        None => {
            let mut object = Map::new();
            object.insert("schema".into(), json!(1));
            object.insert("packages".into(), Value::Array(Vec::new()));
            object
        }
    };
    document.insert("generated_at".into(), json!(now_iso8601()));
    let packages = document
        .entry("packages".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    let rows = packages
        .as_array_mut()
        .ok_or_else(|| format!("{} 的 packages 不是数组", catalog_file.display()))?;
    if rows.iter().any(|row| {
        row.get("plugin").and_then(Value::as_str) == Some(app_id)
            && row.get("version").and_then(Value::as_str) == Some(version)
    }) {
        return Err(format!("版本 {app_id}@{version} 已存在于本地 catalog，不能覆盖"));
    }

    let stamp = format!("{}-{}", std::process::id(), now_millis());
    let temp_dir = local_dir.join(format!(".publish-tmp-{stamp}"));
    fs::create_dir_all(&temp_dir)
        .map_err(|error| format!("create {}: {error}", temp_dir.display()))?;
    let cleanup = |temp: &Path| {
        let _ = fs::remove_dir_all(temp);
    };

    let platform_list: Vec<&str> = artifacts.iter().map(|artifact| artifact.platform.as_str()).collect();
    if platform_list
        .iter()
        .enumerate()
        .any(|(index, platform)| platform_list[..index].contains(platform) && artifacts[index].device.is_none())
    {
        return Err("同一平台重复发布同一个包".into());
    }

    let mut signed = Vec::new();
    for artifact in &artifacts {
        if let Err(error) = ensure_release_version(&artifact.stage, app_id, version) {
            cleanup(&temp_dir);
            return Err(error);
        }
        let file = artifact_name(app_id, version, &artifact.platform, artifact.device.as_deref());
        let output = temp_dir.join(&file);
        if let Err(error) = sign_stage(
            settings,
            data_dir,
            &key_path,
            &artifact.stage,
            app_id,
            version,
            &artifact.platform,
            artifact.device.as_deref(),
            artifact.fat,
            &output,
            &local_canon,
        ) {
            cleanup(&temp_dir);
            return Err(error);
        }
        let checksum = match sha256_file(&output) {
            Ok(checksum) => checksum,
            Err(error) => {
                cleanup(&temp_dir);
                return Err(error);
            }
        };
        signed.push((artifact, file, output, checksum));
    }

    let details_dir = local_dir.join(PUBLISH_DETAILS);
    let changelog_dir = local_dir.join(PUBLISH_CHANGELOG);
    let packages_dir = local_dir.join(PUBLISH_PACKAGES);
    if let Err(error) = fs::create_dir_all(&packages_dir)
        .and_then(|_| fs::create_dir_all(&details_dir))
        .and_then(|_| fs::create_dir_all(&changelog_dir))
    {
        cleanup(&temp_dir);
        return Err(format!("创建本地发布目录失败：{error}"));
    }
    let readme = arguments
        .get("readme")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| metadata.readme.clone())
        .unwrap_or_else(|| format!("# {}\n\n{}\n", metadata.name, metadata.desc));
    let detail_file = details_dir.join(format!("{app_id}.md"));
    let changelog_file = changelog_dir.join(format!("{app_id}.json"));
    let notes = arguments
        .get("notes")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| metadata.desc.clone());
    let released = now_iso8601();
    let mut changelog = match fs::read_to_string(&changelog_file) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({"schema": 1, "id": app_id, "releases": []})),
        Err(_) => json!({"schema": 1, "id": app_id, "releases": []}),
    };
    changelog["schema"] = json!(1);
    changelog["id"] = json!(app_id);
    let releases = changelog
        .get_mut("releases")
        .and_then(Value::as_array_mut);
    match releases {
        Some(list) => {
            list.retain(|row| row.get("version").and_then(Value::as_str) != Some(version));
            list.insert(0, json!({"version": version, "released": released, "notes": notes}));
        }
        None => changelog["releases"] = json!([{"version": version, "released": released, "notes": notes}]),
    }

    // Write the new index rows in memory, then move signed files and metadata.
    let mut new_rows = Vec::new();
    for (artifact, file, _, checksum) in &signed {
        let size = fs::metadata(&temp_dir.join(file))
            .map(|meta| meta.len())
            .unwrap_or(0);
        new_rows.push(json!({
            "plugin": app_id,
            "version": version,
            "platform": artifact.platform,
            "device": artifact.device,
            "file": file,
            "size": size,
            "sha256": checksum,
            "url": format!("{PUBLISH_PACKAGES}/{file}"),
            "released": released,
            "id": app_id,
            "name": metadata.name,
            "desc": metadata.desc,
            "ui": metadata.has_ui,
            "category": metadata.category,
            "author": metadata.author,
            "homepage": metadata.homepage,
            "license": metadata.license,
            "kind": "plugin",
        }));
    }
    // The catalog shows one version per identity; older package files stay in
    // packages/ for traceability, but their rows leave the index.
    rows.retain(|row| row.get("plugin").and_then(Value::as_str) != Some(app_id));
    rows.extend(new_rows);

    // Stage metadata next to its targets, then commit packages and files.
    let index_tmp = local_dir.join(format!(".index-{stamp}.tmp"));
    let detail_tmp = details_dir.join(format!(".{app_id}-{stamp}.tmp"));
    let changelog_tmp = changelog_dir.join(format!(".{app_id}-{stamp}.tmp"));
    let index_text = serde_json::to_string_pretty(&Value::Object(document))
        .map_err(|error| error.to_string());
    let write_result = (|| -> Result<(), String> {
        let index_text = index_text? + "\n";
        fs::write(&index_tmp, index_text).map_err(|error| format!("write {}: {error}", index_tmp.display()))?;
        fs::write(&detail_tmp, readme).map_err(|error| format!("write {}: {error}", detail_tmp.display()))?;
        fs::write(
            &changelog_tmp,
            format!("{}\n", serde_json::to_string_pretty(&changelog).map_err(|error| error.to_string())?),
        )
        .map_err(|error| format!("write {}: {error}", changelog_tmp.display()))?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&index_tmp);
        let _ = fs::remove_file(&detail_tmp);
        let _ = fs::remove_file(&changelog_tmp);
        cleanup(&temp_dir);
        return Err(error);
    }

    let mut moved: Vec<PathBuf> = Vec::new();
    let mut commit_result = (|| -> Result<(), String> {
        for (_, file, source, _) in &signed {
            let dest = packages_dir.join(file);
            if dest.exists() {
                return Err(format!("本地包文件已存在，不能覆盖：{}", dest.display()));
            }
            fs::rename(source, &dest).map_err(|error| format!("写入 {} 失败：{error}", dest.display()))?;
            moved.push(dest);
        }
        for (tmp, dest) in [
            (&index_tmp, &catalog_file),
            (&detail_tmp, &detail_file),
            (&changelog_tmp, &changelog_file),
        ] {
            #[cfg(windows)]
            let _ = fs::remove_file(dest);
            fs::rename(tmp, dest).map_err(|error| format!("写入 {} 失败：{error}", dest.display()))?;
        }
        Ok(())
    })();
    if let Err(error) = commit_result {
        for path in &moved {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_file(&index_tmp);
        let _ = fs::remove_file(&detail_tmp);
        let _ = fs::remove_file(&changelog_tmp);
        cleanup(&temp_dir);
        return Err(error);
    }
    commit_result = Ok(());
    let _ = commit_result;
    cleanup(&temp_dir);

    let packages_json: Vec<Value> = signed
        .iter()
        .map(|(artifact, file, _, checksum)| {
            let path = packages_dir.join(file);
            let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
            json!({
                "platform": artifact.platform,
                "device": artifact.device,
                "file": file,
                "path": path.to_string_lossy(),
                "size": size,
                "sha256": checksum,
            })
        })
        .collect();
    Ok(json!({
        "ok": true,
        "appId": app_id,
        "version": version,
        "target": target.json(),
        "existingVersion": existing_version,
        "catalog": catalog_file.to_string_lossy(),
        "detail": detail_file.to_string_lossy(),
        "changelog": changelog_file.to_string_lossy(),
        "packages": packages_json,
        "signed": true,
    }))
}

struct LocalArtifact {
    platform: String,
    device: Option<String>,
    stage: PathBuf,
    fat: bool,
}

fn local_artifacts(arguments: &Value, data_dir: &Path) -> Result<Vec<LocalArtifact>, String> {
    let mut artifacts = Vec::new();
    if let Some(list) = arguments.get("artifacts") {
        let items = list
            .as_array()
            .ok_or_else(|| "artifacts 必须是数组".to_string())?;
        for item in items {
            let platform = required_str(item, "platform")?.to_string();
            validate_platform(&platform)?;
            let stage = required_str(item, "stage")?;
            let stage = resolve_data_path(data_dir, stage);
            artifacts.push(LocalArtifact {
                platform,
                device: optional_str(item, "device")?.map(str::to_string),
                stage,
                fat: item.get("fat").and_then(Value::as_bool).unwrap_or(false),
            });
        }
        return Ok(artifacts);
    }
    if let Some(stage) = optional_str(arguments, "stage")? {
        let platform = required_str(arguments, "platform")?.to_string();
        validate_platform(&platform)?;
        artifacts.push(LocalArtifact {
            platform,
            device: optional_str(arguments, "device")?.map(str::to_string),
            stage: resolve_data_path(data_dir, stage),
            fat: arguments.get("fat").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    Ok(artifacts)
}

fn sign_stage(
    settings: &Settings,
    data_dir: &Path,
    key: &Path,
    stage: &Path,
    app_id: &str,
    version: &str,
    platform: &str,
    device: Option<&str>,
    fat: bool,
    out: &Path,
    local_canon: &Path,
) -> Result<(), String> {
    let stage = fs::canonicalize(stage)
        .map_err(|error| format!("stage 目录不可用（{}）：{error}", stage.display()))?;
    if !stage.join("manifest.json").is_file() {
        return Err(format!("stage 目录缺少 manifest.json：{}", stage.display()));
    }
    if key.starts_with(&stage) {
        return Err("签名密钥不能放在包 / stage 目录里".into());
    }
    if key.starts_with(local_canon) {
        return Err("签名密钥不能放在本地 catalog 目录里".into());
    }
    let bin = host_bin(settings, data_dir);
    let mut args: Vec<String> = vec![
        "bundle".into(),
        stage.to_string_lossy().to_string(),
        "--platform".into(),
        platform.into(),
        "--id".into(),
        app_id.into(),
        "--version".into(),
        version.into(),
        "-o".into(),
        out.to_string_lossy().to_string(),
        "--key".into(),
        key.to_string_lossy().to_string(),
    ];
    if let Some(key_id) = settings.signing_key_id.as_deref().filter(|value| !value.trim().is_empty()) {
        args.push("--key-id".into());
        args.push(key_id.trim().to_string());
    }
    if fat {
        args.push("--fat".into());
    }
    if let Some(device) = device.filter(|value| !value.is_empty()) {
        args.push("--compat".into());
        args.push(device.to_string());
    }
    let mut command = Command::new(&bin);
    command.args(&args);
    let output = command
        .output()
        .map_err(|error| format!("{bin}: {error}（宿主 plugin CLI 不可用，可在 store 配置 host_plugin_bin）"))?;
    if !output.status.success() {
        let detail = sanitized_output(&output, key);
        return Err(format!("宿主签名失败（{bin} bundle）：{detail}"));
    }
    if !out.is_file() || out.metadata().map(|meta| meta.len()).unwrap_or(0) == 0 {
        return Err(format!("宿主签名没有产出文件：{}", out.display()));
    }
    let public_key = public_key_pem(key)?;
    verify_signed(&bin, out, key, &public_key, data_dir)
}

/// Temporary files for verification belong in the host's temp root
/// (`SVCD_TEMP_DIR`, normally `<data>/temp`), not the OS temp directory: a
/// host-managed service may not have a writable `%TEMP%` (Windows service
/// accounts and sandboxes) and the host already owns cleanup/retention there.
fn verify_temp_dir(data_dir: &Path) -> PathBuf {
    if let Some(value) = std::env::var_os("SVCD_TEMP_DIR") {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    data_dir.join("temp")
}

/// Derive the Ed25519 public key PEM from the configured PKCS#8 private key
/// so `plugin verify --pubkey` actually checks the signature instead of
/// reporting `unknown-key` for a key that is not in trust.d.
fn sha256_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = fs::File::open(path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn public_key_pem(private_key: &Path) -> Result<String, String> {
    let text = fs::read_to_string(private_key).map_err(|error| {
        format!("读取签名密钥失败（{}）：{error}", private_key.display())
    })?;
    let body = pem_body(&text, "PRIVATE KEY")
        .ok_or_else(|| "签名密钥不是 Ed25519 PKCS#8 PEM".to_string())?;
    let der = BASE64
        .decode(body.lines().map(str::trim).collect::<String>())
        .map_err(|_| "签名密钥不是合法的 PKCS#8 PEM".to_string())?;
    const PREFIX: [u8; 16] = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    if der.len() != 48 || !der.starts_with(&PREFIX) {
        return Err("签名密钥不是 Ed25519 PKCS#8 PEM".to_string());
    }
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&der[16..48]);
    let public = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    const PUBLIC_PREFIX: [u8; 12] = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    let mut public_der = PUBLIC_PREFIX.to_vec();
    public_der.extend_from_slice(&public);
    let encoded = BASE64.encode(public_der);
    let mut pem = String::from("-----BEGIN PUBLIC KEY-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        pem.push('\n');
    }
    pem.push_str("-----END PUBLIC KEY-----\n");
    Ok(pem)
}

fn pem_body<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let start = text.find(&begin)? + begin.len();
    let stop = text[start..].find(&end)? + start;
    Some(text[start..stop].trim())
}

fn verify_signed(
    bin: &str,
    out: &Path,
    key: &Path,
    public_key: &str,
    data_dir: &Path,
) -> Result<(), String> {
    let temp_dir = verify_temp_dir(data_dir);
    fs::create_dir_all(&temp_dir)
        .map_err(|error| format!("创建临时目录失败（{}）：{error}", temp_dir.display()))?;
    let pubkey_path = temp_dir.join(format!(
        "store-verify-{}-{}.pub",
        std::process::id(),
        now_millis()
    ));
    fs::write(&pubkey_path, public_key)
        .map_err(|error| format!("写入临时公钥失败（{}）：{error}", pubkey_path.display()))?;
    let mut command = Command::new(bin);
    command.args([
        "verify",
        out.to_string_lossy().as_ref(),
        "--json",
        "--pubkey",
        pubkey_path.to_string_lossy().as_ref(),
    ]);
    let output = command.output();
    let _ = fs::remove_file(&pubkey_path);
    let output = output.map_err(|error| format!("{bin}: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let mut detail = format!("{}{}", stdout.trim(), stderr.trim());
        if let Ok(key) = fs::canonicalize(key) {
            detail = detail.replace(&key.to_string_lossy().to_string(), "<signing-key>");
        }
        return Err(format!("签名产物校验失败：{detail}"));
    }
    if let Ok(value) = serde_json::from_str::<Value>(stdout.trim()) {
        if value.get("ok").and_then(Value::as_bool) == Some(false) {
            return Err("签名产物校验失败：宿主校验结果 ok=false".into());
        }
    }
    Ok(())
}

fn sanitized_output(output: &std::process::Output, key: &Path) -> String {
    let mut text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if let Ok(key) = fs::canonicalize(key) {
        text = text.replace(&key.to_string_lossy().to_string(), "<signing-key>");
    }
    text.trim().chars().take(4000).collect()
}

fn host_bin(settings: &Settings, data_dir: &Path) -> String {
    if let Some(value) = settings
        .host_plugin_bin
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let resolved = if value.contains(['/', '\\']) && Path::new(value).is_relative() {
            settings::resolve_path(data_dir, value)
                .to_string_lossy()
                .to_string()
        } else {
            value.to_string()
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
    discovered_host_bin(data_dir)
}

/// Find the host's `plugin` alias without requiring `host_plugin_bin` to be
/// configured: the hook/plugin exe lives under the host install tree, so walk
/// its ancestors (and the host config's `install_dir`) for the alias. Falls
/// back to PATH by returning the alias name.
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

/// The host multicall binary dispatches on argv[0]; pointing config at
/// `svcd` would run the daemon CLI instead of `plugin bundle`. Use the sibling
/// `plugin` alias when present.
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

fn publish_remote(
    settings: &Settings,
    data_dir: &Path,
    _arguments: &Value,
    target: &Target,
    app_id: &str,
    version: &str,
    project_dir: &Path,
) -> Result<Value, String> {
    let repo = target.repo.as_deref().ok_or_else(|| "远程目标缺少 repo".to_string())?;
    let url = remote_url(target.kind, repo);
    let stamp = format!("{}-{}", std::process::id(), now_millis());
    let work_parent = data_dir.join("publish-work");
    fs::create_dir_all(&work_parent).map_err(|error| format!("创建 {} 失败：{error}", work_parent.display()))?;
    let work = work_parent.join(format!("{}-{stamp}", slug(repo)));
    let _ = fs::remove_dir_all(&work);
    let guard = RemoveOnDrop(work.clone());
    let mut command = git_command();
    command.args([
        "clone",
        "--depth",
        "1",
        "--branch",
        &target.branch,
        &url,
        work.to_string_lossy().as_ref(),
    ]);
    run_git(command, &format!("git clone {url}"))?;

    let plugin_dir = work.join("plugins").join(app_id);
    if plugin_dir.exists() {
        fs::remove_dir_all(&plugin_dir)
            .map_err(|error| format!("清理 {} 失败：{error}", plugin_dir.display()))?;
    }
    copy_project(project_dir, &plugin_dir)?;
    let plugin_rel = format!("plugins/{app_id}");
    git_ok(&work, &["add", "--", &plugin_rel])?;
    let status = git_output(Some(&work), &["status", "--porcelain"])?;
    if !status.0 || status.1.trim().is_empty() {
        return Err("发布后没有可提交的变化（工程内容与目标仓库一致）".into());
    }
    let message = format!("chore(plugins): publish {app_id} v{version}");
    commit_worktree(&work, &message)?;
    let commit = git_output(Some(&work), &["rev-parse", "HEAD"])?.1.trim().to_string();
    let title = format!("Publish {app_id} v{version}");

    if target.official {
        git_ok(
            &work,
            &["push", "origin", &format!("HEAD:refs/heads/{}", target.branch)],
        )?;
        drop(guard);
        return Ok(json!({
            "ok": true,
            "appId": app_id,
            "version": version,
            "target": target.json(),
            "mode": "direct",
            "commit": commit,
            "branch": target.branch,
            "url": repo_url(target.kind, repo),
            "signed": false,
        }));
    }

    let head_branch = format!("publish/{app_id}-v{version}");
    match target.kind {
        Kind::Github => {
            let login = gh_login()?;
            let fork = format!("{login}/{}", repo_name(repo));
            ensure_github_fork(repo, &fork)?;
            let fork_url = format!("https://github.com/{fork}.git");
            git_ok(&work, &["remote", "add", "fork", &fork_url])?;
            git_ok(
                &work,
                &["push", "fork", &format!("HEAD:refs/heads/{head_branch}")],
            )
            .map_err(|error| format!("推送 fork 分支失败：{error}"))?;
            let output = run_capture(
                Command::new("gh").args([
                    "pr",
                    "create",
                    "--repo",
                    repo,
                    "--base",
                    &target.branch,
                    "--head",
                    &format!("{login}:{head_branch}"),
                    "--title",
                    &title,
                    "--body",
                    &format!("Publish {app_id} v{version} from WebXUI.\n\n- app: `{app_id}`\n- version: `{version}`"),
                ]),
            )?;
            if !output.status.success() {
                return Err(format!(
                    "创建 GitHub PR 失败：{}（分支已推到 fork {fork}:{head_branch}）",
                    combined(&output)
                ));
            }
            let pr_url = String::from_utf8_lossy(&output.stdout).trim().to_string();
            drop(guard);
            Ok(json!({
                "ok": true,
                "appId": app_id,
                "version": version,
                "target": target.json(),
                "mode": "pr",
                "commit": commit,
                "branch": head_branch,
                "fork": fork,
                "url": pr_url,
                "signed": false,
            }))
        }
        Kind::Gitee => {
            let token = gitee_token(settings).ok_or_else(|| {
                "非官方 Gitee 发布需要 gitee_token（配置或 GITEE_TOKEN 环境变量）用于 fork 与创建 PR".to_string()
            })?;
            let login = gitee_login(&token)?;
            let fork = format!("{login}/{}", repo_name(repo));
            ensure_gitee_fork(repo, &fork, &token)?;
            let fork_url = format!("https://gitee.com/{fork}.git");
            git_ok(&work, &["remote", "add", "fork", &fork_url])?;
            git_ok(
                &work,
                &["push", "fork", &format!("HEAD:refs/heads/{head_branch}")],
            )
            .map_err(|error| format!("推送 Gitee fork 分支失败：{error}（需要本机 git 凭据能推送到 {fork}）"))?;
            let pr_url = gitee_create_pr(
                repo,
                &target.branch,
                &login,
                &head_branch,
                &title,
                &format!("Publish {app_id} v{version} from WebXUI."),
                &token,
            )?;
            drop(guard);
            Ok(json!({
                "ok": true,
                "appId": app_id,
                "version": version,
                "target": target.json(),
                "mode": "pr",
                "commit": commit,
                "branch": head_branch,
                "fork": fork,
                "url": pr_url,
                "signed": false,
            }))
        }
        Kind::Local => unreachable!(),
    }
}

fn gh_login() -> Result<String, String> {
    let output = run_capture(Command::new("gh").args(["api", "user", "--jq", ".login"]))?;
    if !output.status.success() {
        return Err(format!(
            "非官方 GitHub 发布需要可用的 gh 登录：{}（先执行 gh auth login）",
            combined(&output)
        ));
    }
    let login = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if login.is_empty() {
        return Err("gh api user 没有返回登录名".into());
    }
    Ok(login)
}

fn ensure_github_fork(repo: &str, fork: &str) -> Result<(), String> {
    let view = run_capture(Command::new("gh").args(["repo", "view", fork, "--json", "nameWithOwner"]))?;
    if view.status.success() {
        return Ok(());
    }
    let output = run_capture(Command::new("gh").args([
        "repo",
        "fork",
        repo,
        "--clone=false",
        "--remote=false",
    ]))?;
    if !output.status.success() {
        return Err(format!(
            "创建 GitHub fork 失败：{}（需要 gh 登录）",
            combined(&output)
        ));
    }
    Ok(())
}

fn gitee_token(settings: &Settings) -> Option<String> {
    settings
        .gitee_token
        .as_deref()
        .and_then(crate::net::clean_token)
        .or_else(|| {
            std::env::var("GITEE_TOKEN")
                .ok()
                .as_deref()
                .and_then(crate::net::clean_token)
        })
}

fn gitee_login(token: &str) -> Result<String, String> {
    let url = format!(
        "https://gitee.com/api/v5/user?access_token={}",
        percent_encode(token)
    );
    let body = http_json("GET", &url, &[])?;
    let login = body
        .get("login")
        .or_else(|| body.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Gitee API 没有返回用户登录名（gitee_token 可能无权限）".to_string())?;
    Ok(login.to_string())
}

fn ensure_gitee_fork(repo: &str, fork: &str, token: &str) -> Result<(), String> {
    let fork_url = format!(
        "https://gitee.com/api/v5/repos/{repo}/forks?access_token={}",
        percent_encode(token)
    );
    if http_json("POST", &fork_url, &[]).is_ok() {
        return Ok(());
    }
    let check = format!(
        "https://gitee.com/api/v5/repos/{fork}?access_token={}",
        percent_encode(token)
    );
    if http_json("GET", &check, &[]).is_ok() {
        return Ok(());
    }
    Err(format!(
        "创建 Gitee fork 失败：需要在 Gitee 上允许 gitee_token 创建 {fork}"
    ))
}

fn gitee_create_pr(
    repo: &str,
    base: &str,
    login: &str,
    head: &str,
    title: &str,
    body: &str,
    token: &str,
) -> Result<String, String> {
    let url = format!(
        "https://gitee.com/api/v5/repos/{repo}/pulls?access_token={}&title={}&head={}&base={}&body={}",
        percent_encode(token),
        percent_encode(title),
        percent_encode(&format!("{login}:{head}")),
        percent_encode(base),
        percent_encode(body),
    );
    let value = http_json("POST", &url, &[]).map_err(|error| format!("创建 Gitee PR 失败：{error}"))?;
    value
        .get("html_url")
        .or_else(|| value.get("url"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Gitee PR 接口没有返回链接".to_string())
}

/// A small JSON HTTP helper used only for Gitee's REST API. Error messages
/// never include the request URL (which carries the token).
fn http_json(method: &str, url: &str, _fields: &[(&str, &str)]) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout_read(std::time::Duration::from_secs(15))
        .timeout_write(std::time::Duration::from_secs(15))
        .build();
    let response = match method {
        "GET" => agent.get(url).call(),
        "POST" => agent.post(url).send_string(""),
        other => return Err(format!("unsupported method {other}")),
    };
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("Gitee API 返回 HTTP {code}"));
        }
        Err(ureq::Error::Transport(error)) => return Err(format!("Gitee API 请求失败：{error}")),
    };
    let mut text = String::new();
    use std::io::Read;
    response
        .into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut text)
        .map_err(|error| format!("读取 Gitee API 响应失败：{error}"))?;
    serde_json::from_str(&text).map_err(|error| format!("Gitee API 返回非 JSON：{error}"))
}

fn percent_encode(raw: &str) -> String {
    let mut out = String::new();
    for byte in raw.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn remote_url(kind: Kind, repo: &str) -> String {
    match kind {
        Kind::Github => format!("https://github.com/{repo}.git"),
        Kind::Gitee => format!("https://gitee.com/{repo}.git"),
        Kind::Local => String::new(),
    }
}

fn repo_url(kind: Kind, repo: &str) -> String {
    match kind {
        Kind::Github => format!("https://github.com/{repo}"),
        Kind::Gitee => format!("https://gitee.com/{repo}"),
        Kind::Local => String::new(),
    }
}

fn remote_cache_name(kind: Kind, repo: &str, branch: &str) -> String {
    format!("{}-{}-{}", kind.as_str(), slug(repo), short_hash(&format!("{repo}\0{branch}")))
}

fn slug(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "repo".into()
    } else {
        cleaned
    }
}

fn short_hash(raw: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in raw.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn repo_name(repo: &str) -> &str {
    repo.split('/').next_back().unwrap_or(repo)
}

/// 宿主服务进程的 PATH 未必包含用户安装的 Git（尤其是 Windows 的
/// `D:\soft\Git\bin`）。先吃环境变量覆盖，再试 PATH，最后找常见安装目录，
/// 避免发布计划在 `git clone` 这一步因 “program not found” 整体失败。
fn git_command() -> Command {
    Command::new(git_program())
}

fn git_program() -> String {
    static RESOLVED: OnceLock<String> = OnceLock::new();
    RESOLVED
        .get_or_init(|| {
            if let Ok(raw) = std::env::var("SVCD_GIT_BIN") {
                let raw = raw.trim();
                if !raw.is_empty() {
                    return raw.to_string();
                }
            }
            if Command::new("git")
                .arg("--version")
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false)
            {
                return "git".to_string();
            }
            if cfg!(windows) {
                if let Ok(output) = Command::new("where.exe").arg("git").output() {
                    if output.status.success() {
                        let text = String::from_utf8_lossy(&output.stdout);
                        if let Some(found) = text
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty() && Path::new(line).is_file())
                        {
                            return found.to_string();
                        }
                    }
                }
                let mut candidates = Vec::new();
                for key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
                    if let Ok(base) = std::env::var(key) {
                        candidates.push(format!("{base}\\Git\\cmd\\git.exe"));
                        candidates.push(format!("{base}\\Git\\bin\\git.exe"));
                    }
                }
                if let Ok(base) = std::env::var("LOCALAPPDATA") {
                    candidates.push(format!("{base}\\Programs\\Git\\cmd\\git.exe"));
                }
                for drive in ["C", "D", "E", "F"] {
                    for tail in [
                        "Git\\cmd\\git.exe",
                        "Git\\bin\\git.exe",
                        "soft\\Git\\cmd\\git.exe",
                        "soft\\Git\\bin\\git.exe",
                        "soft\\Git\\mingw64\\bin\\git.exe",
                    ] {
                        candidates.push(format!("{drive}:\\{tail}"));
                    }
                }
                for candidate in candidates {
                    if Path::new(&candidate).is_file() {
                        return candidate;
                    }
                }
            }
            "git".to_string()
        })
        .clone()
}

fn git_output(cwd: Option<&Path>, args: &[&str]) -> Result<(bool, String, String), String> {
    let mut command = git_command();
    if let Some(cwd) = cwd {
        command.arg("-C").arg(cwd);
    }
    command.args(args);
    let output = command.output().map_err(|error| format!("git: {error}"))?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
    ))
}

fn git_ok(cwd: &Path, args: &[&str]) -> Result<(), String> {
    let (ok, stdout, stderr) = git_output(Some(cwd), args)?;
    if ok {
        Ok(())
    } else {
        Err(format!(
            "git {} 失败：{}",
            args.first().copied().unwrap_or(""),
            format!("{}{}", stdout.trim(), stderr.trim())
        ))
    }
}

fn run_git(mut command: Command, label: &str) -> Result<(), String> {
    let output = command.output().map_err(|error| format!("{label}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("{label} 失败：{}", combined(&output)))
    }
}

fn run_capture(command: &mut Command) -> Result<std::process::Output, String> {
    command.output().map_err(|error| error.to_string())
}

fn combined(output: &std::process::Output) -> String {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    text.trim().chars().take(4000).collect()
}

fn commit_worktree(work: &Path, message: &str) -> Result<(), String> {
    let name = git_output(Some(work), &["config", "--get", "user.name"])
        .ok()
        .map(|(_, stdout, _)| stdout.trim().to_string())
        .filter(|value| !value.is_empty());
    let email = git_output(Some(work), &["config", "--get", "user.email"])
        .ok()
        .map(|(_, stdout, _)| stdout.trim().to_string())
        .filter(|value| !value.is_empty());
    let mut command = git_command();
    command.arg("-C").arg(work);
    if name.is_none() {
        command.args(["-c", "user.name=webxui-publisher"]);
    }
    if email.is_none() {
        command.args(["-c", "user.email=webxui@localhost"]);
    }
    command.args(["commit", "-m", message]);
    run_git(command, "git commit")
}

fn copy_project(from: &Path, to: &Path) -> Result<(), String> {
    fn copy(
        root_from: &Path,
        current: &Path,
        root_to: &Path,
        to: &Path,
        depth: usize,
    ) -> Result<(), String> {
        fs::create_dir_all(to).map_err(|error| format!("create {}: {error}", to.display()))?;
        let entries = fs::read_dir(current)
            .map_err(|error| format!("read {}: {error}", current.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let source = entry.path();
            if source.is_dir() {
                if name == ".git" || (depth == 0 && matches!(name.as_str(), "target" | "dist" | "out" | "node_modules")) {
                    continue;
                }
                copy(root_from, &source, root_to, &to.join(&name), depth + 1)?;
            } else if source.is_file() {
                let _ = root_from;
                let _ = root_to;
                fs::copy(&source, to.join(&name))
                    .map_err(|error| format!("copy {}: {error}", source.display()))?;
            }
        }
        Ok(())
    }
    copy(from, from, to, to, 0)
}

fn validate_project_manifest(project_dir: &Path, app_id: &str, version: &str) -> Result<(), String> {
    let file = project_dir.join("package/manifest.json");
    let manifest = read_manifest(&file)?;
    let got_id = manifest.get("id").and_then(Value::as_str).unwrap_or("");
    let got_version = manifest.get("version").and_then(Value::as_str).unwrap_or("");
    if got_id != app_id {
        return Err(format!(
            "应用工程 manifest id 是 {got_id:?}，不是发布目标 {app_id:?}"
        ));
    }
    if got_version != version {
        return Err(format!(
            "应用工程 manifest 版本是 {got_version}，与要发布的版本 {version} 不一致（先更新应用元数据再导出工程）"
        ));
    }
    Ok(())
}

fn ensure_release_version(stage: &Path, app_id: &str, version: &str) -> Result<(), String> {
    let manifest = read_manifest(&stage.join("manifest.json"))?;
    let got_id = manifest.get("id").and_then(Value::as_str).unwrap_or("");
    let got_version = manifest.get("version").and_then(Value::as_str).unwrap_or("");
    if got_id != app_id || got_version != version {
        return Err(format!(
            "stage manifest 是 {got_id}@{got_version}，不是要发布的 {app_id}@{version}"
        ));
    }
    Ok(())
}

fn read_manifest(file: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(file).map_err(|error| format!("读取 {} 失败：{error}", file.display()))?;
    let value: Value = serde_json::from_str(&text).map_err(|error| format!("{} 不是合法 JSON：{error}", file.display()))?;
    if !value.is_object() {
        return Err(format!("{} 顶层必须是对象", file.display()));
    }
    Ok(value)
}

struct ProjectMetadata {
    name: String,
    desc: String,
    readme: Option<String>,
    has_ui: bool,
    category: Option<String>,
    author: Option<Value>,
    homepage: Option<String>,
    license: Option<String>,
}

fn project_metadata(project_dir: &Path) -> Result<ProjectMetadata, String> {
    let manifest = read_manifest(&project_dir.join("package/manifest.json"))?;
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let desc = manifest
        .get("desc")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let readme = fs::read_to_string(project_dir.join("README.md")).ok();
    let has_ui = manifest
        .get("ui")
        .and_then(|ui| ui.get("type"))
        .and_then(Value::as_str)
        .map(|kind| kind != "headerless")
        .unwrap_or(false);
    let category = manifest
        .get("category")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 32)
        .map(str::to_string);
    let author = manifest.get("author").cloned().filter(|value| value.is_object());
    let homepage = manifest
        .get("homepage")
        .and_then(Value::as_str)
        .filter(|value| value.starts_with("https://") || value.starts_with("http://"))
        .map(str::to_string);
    let license = manifest
        .get("license")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 64)
        .map(str::to_string);
    Ok(ProjectMetadata {
        name: if name.is_empty() { "app".into() } else { name },
        desc,
        readme,
        has_ui,
        category,
        author,
        homepage,
        license,
    })
}

fn artifact_name(app_id: &str, version: &str, platform: &str, device: Option<&str>) -> String {
    match device.filter(|value| !value.is_empty()) {
        Some(device) => format!("{app_id}-{version}-{platform}-{device}.spk"),
        None => format!("{app_id}-{version}-{platform}.spk"),
    }
}

fn validate_app_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 64
        || matches!(id, "svc" | "svcd")
        || !id.starts_with(|character: char| character.is_ascii_lowercase() || character.is_ascii_digit())
        || !id
            .chars()
            .all(|character| character.is_ascii_lowercase() || character.is_ascii_digit() || matches!(character, '_' | '-'))
    {
        return Err(format!("应用 id 不合法：{id:?}"));
    }
    Ok(())
}

fn validate_repo(repo: &str) -> Result<(), String> {
    let mut parts = repo.split('/');
    let owner = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or("");
    if parts.next().is_some()
        || owner.is_empty()
        || name.is_empty()
        || owner.len() > 64
        || name.len() > 100
        || !owner.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
        || !name.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
    {
        return Err(format!("目标仓库必须是 owner/repo（是 {repo:?}）"));
    }
    Ok(())
}

fn validate_branch(branch: &str) -> Result<(), String> {
    if branch.is_empty()
        || branch.len() > 128
        || branch.starts_with('-')
        || branch.contains("..")
        || branch.ends_with('/')
        || !branch
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '/'))
    {
        return Err(format!("发布分支不合法：{branch:?}"));
    }
    Ok(())
}

const PLATFORMS: [&str; 7] = [
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "armv7-unknown-linux-musleabihf",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];

fn validate_platform(platform: &str) -> Result<(), String> {
    if !PLATFORMS.contains(&platform) {
        return Err(format!(
            "平台三元组不合法：{platform:?}（支持 {}）",
            PLATFORMS.join(", ")
        ));
    }
    Ok(())
}

fn resolve_data_path(data_dir: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        data_dir.join(path)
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

fn optional_str<'a>(arguments: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.trim())),
        Some(Value::String(_)) => Err(format!("{key} 不能为空字符串")),
        Some(other) => Err(format!("{key} 必须是字符串（是 {other}）")),
    }
}

fn map_publish_target(kind: PublishTargetKind) -> Kind {
    match kind {
        PublishTargetKind::Local => Kind::Local,
        PublishTargetKind::Github => Kind::Github,
        PublishTargetKind::Gitee => Kind::Gitee,
    }
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

/// ISO-8601 UTC timestamp without pulling in a date crate.
fn now_iso8601() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let secs = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copy_local_package;
    use crate::settings::Mode;

    fn version(raw: &str) -> Version {
        Version::parse(raw).unwrap()
    }

    #[test]
    fn version_ordering_and_patch_bump() {
        assert!(version("0.2.0") > version("0.1.9"));
        assert!(version("1.0.0") > version("1.0.0-rc1"));
        assert_eq!(version("0.1.0").bump_patch(), "0.1.1");
        assert!(Version::parse("1.2").is_err());
        assert!(Version::parse("1.2.x").is_err());
        assert!(Version::parse("1.2.3 bad").is_err());
    }

    #[test]
    fn next_version_defaults_to_patch_and_allows_a_higher_manual_bump() {
        let existing = version("0.1.0");
        assert_eq!(next_version(Some(&existing), Some(&version("0.1.0")), None).unwrap(), "0.1.1");
        assert_eq!(next_version(Some(&existing), Some(&version("0.2.0")), None).unwrap(), "0.2.0");
        assert!(next_version(Some(&existing), None, Some("0.1.0")).is_err());
        assert!(next_version(Some(&existing), None, Some("0.0.9")).is_err());
        assert_eq!(next_version(Some(&existing), None, Some("0.3.0")).unwrap(), "0.3.0");
        assert!(next_version(None, Some(&version("0.1.0")), None).is_ok());
    }

    #[test]
    fn a_lagging_current_version_auto_bumps_and_explicit_downgrade_is_rejected() {
        let existing = version("1.0.0");
        assert_eq!(
            next_version(Some(&existing), Some(&version("0.9.0")), None).unwrap(),
            "1.0.1"
        );
        let error = next_version(Some(&existing), None, Some("0.9.0")).unwrap_err();
        assert!(error.contains("高于"), "{error}");
    }

    #[test]
    fn target_resolution_uses_defaults_and_allows_a_fork_pr_against_the_official_repo() {
        let data = std::env::temp_dir().join("store-publish-target");
        let mut settings = Settings::default();
        settings.publish_local_dir = Some("local-catalog".into());
        let target = resolve_target(&settings, &data, None).unwrap();
        assert_eq!(target.kind, Kind::Local);
        assert_eq!(target.local_dir.unwrap(), data.join("local-catalog"));

        // An unset publish_local_dir defaults to `<svcd data>/catalog`.
        let fresh = Settings::default();
        let target = resolve_target(
            &fresh,
            &data,
            Some(&json!({"kind":"local"})),
        )
        .unwrap();
        assert_eq!(target.local_dir.unwrap(), data.join("catalog"));

        let target = resolve_target(
            &settings,
            &data,
            Some(&json!({"kind":"github","repo":"webxxxxx/plugins","official":false})),
        )
        .expect("fork + PR against the official repo");
        assert_eq!(target.kind, Kind::Github);
        assert_eq!(target.repo.as_deref(), Some("webxxxxx/plugins"));
        assert!(!target.official);
    }

    #[test]
    fn target_json_lists_configured_defaults() {
        let settings = Settings::default();
        let targets = configured_targets(&settings, Path::new("data"));
        let kinds: Vec<&str> = targets
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row.get("kind").and_then(Value::as_str))
            .collect();
        assert!(kinds.contains(&"local"));
        assert!(kinds.contains(&"github"));
        assert!(kinds.contains(&"gitee"));
    }

    #[test]
    fn local_catalog_version_reads_only_matching_plugin_rows() {
        let dir = std::env::temp_dir().join(format!("store-publish-cat-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("index.json"),
            serde_json::json!({
                "schema": 1,
                "packages": [
                    {"plugin":"demo","version":"0.1.0","kind":"plugin"},
                    {"plugin":"demo","version":"0.2.0","kind":"plugin"},
                    {"plugin":"other","version":"9.0.0","kind":"plugin"}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let versions = local_catalog_versions(&dir, "demo").unwrap();
        assert_eq!(versions, vec!["0.1.0", "0.2.0"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamps_are_iso_utc() {
        let stamp = now_iso8601();
        assert!(stamp.len() == 20, "{stamp}");
        assert!(stamp.ends_with('Z'), "{stamp}");
        assert!(stamp.contains('T'), "{stamp}");
    }

    #[test]
    fn paths_do_not_escape_the_local_catalog() {
        let dir = std::env::temp_dir().join(format!("store-publish-escape-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut progress = |_: u64, _: Option<u64>| {};
        let cancelled = || false;
        let error = copy_local_package(&dir, "../outside.spk", &dir.join("x"), 0, &mut progress, &cancelled)
            .unwrap_err();
        assert!(error.contains("越界") || error.contains("不存在"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    fn fake_host() -> PathBuf {
        use std::sync::OnceLock;
        static HOST: OnceLock<PathBuf> = OnceLock::new();
        HOST.get_or_init(|| {
            let source = std::env::temp_dir().join(format!("store-fake-host-{}.rs", std::process::id()));
            let exe = std::env::temp_dir().join(if cfg!(windows) {
                format!("store-fake-host-{}.exe", std::process::id())
            } else {
                format!("store-fake-host-{}", std::process::id())
            });
            fs::write(
                &source,
                r#"
use std::{env, fs};
fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let first = args.first().map(String::as_str).unwrap_or("");
    if first == "bundle" {
        let mut out = None;
        let mut key = None;
        let mut index = 1;
        while index < args.len() {
            match args[index].as_str() {
                "-o" | "--out" => { index += 1; out = args.get(index).cloned(); }
                "--key" => { index += 1; key = args.get(index).cloned(); }
                _ => {}
            }
            index += 1;
        }
        let Some(out) = out else { eprintln!("no -o"); std::process::exit(2); };
        let Some(key) = key else { eprintln!("no --key"); std::process::exit(2); };
        if !std::path::Path::new(&key).is_file() { eprintln!("missing key"); std::process::exit(2); }
        fs::write(&out, b"signed-spk").unwrap();
        println!("{out}");
    } else if first == "verify" {
        let file = args.get(1).cloned().unwrap_or_default();
        if !std::path::Path::new(&file).is_file() {
            println!("{{\"ok\":false}}");
            std::process::exit(1);
        }
        println!("{{\"ok\":true,\"signature\":\"valid\"}}");
    } else {
        std::process::exit(2);
    }
}
"#,
            )
            .unwrap();
            let status = Command::new("rustc")
                .args(["--edition", "2021", "-O"])
                .arg(&source)
                .arg("-o")
                .arg(&exe)
                .status()
                .expect("rustc must be on PATH");
            assert!(status.success(), "compile fake host");
            exe
        })
        .clone()
    }

    fn test_private_pem() -> String {
        let mut der = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        der.extend_from_slice(&[7u8; 32]);
        let body = BASE64.encode(&der);
        let mut pem = String::from("-----BEGIN PRIVATE KEY-----\n");
        for chunk in body.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(chunk).unwrap());
            pem.push('\n');
        }
        pem.push_str("-----END PRIVATE KEY-----\n");
        pem
    }

    fn local_fixture(tag: &str, version: &str) -> (PathBuf, Settings, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("store-publish-{tag}-{}-{}", std::process::id(), now_millis()));
        let _ = fs::remove_dir_all(&root);
        let data = root.join("data");
        let catalog = root.join("catalog");
        let project = root.join("project");
        let stage = root.join("stage");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&catalog).unwrap();
        fs::create_dir_all(project.join("package")).unwrap();
        fs::create_dir_all(stage.join("package")).unwrap();
        let manifest = json!({"schema":1,"id":"demo","name":"Demo","version":version,"desc":"demo app"});
        fs::write(project.join("package/manifest.json"), manifest.to_string()).unwrap();
        fs::write(project.join("README.md"), "# Demo\n").unwrap();
        fs::write(stage.join("package/manifest.json"), manifest.to_string()).unwrap();
        let key = root.join("signing.pem");
        fs::write(&key, test_private_pem()).unwrap();
        let mut settings = Settings::default();
        settings.mode = Mode::Local;
        settings.catalog_path = Some(catalog.to_string_lossy().to_string());
        settings.publish_local_dir = Some(catalog.to_string_lossy().to_string());
        settings.signing_key_path = Some(key.to_string_lossy().to_string());
        settings.host_plugin_bin = Some(fake_host().to_string_lossy().to_string());
        (root, settings, project, stage)
    }

    #[test]
    fn local_publish_signs_updates_catalog_and_never_overwrites_a_version() {
        let (root, settings, project, stage) = local_fixture("local", "0.1.1");
        let data = root.join("data");
        let target = json!({"kind":"local"});
        let result = publish(
            &settings,
            &data,
            &json!({
                "appId":"demo",
                "version":"0.1.1",
                "projectDir": project,
                "target": target,
                "artifacts":[{"platform":"x86_64-pc-windows-msvc","stage":stage.join("package")}],
                "notes":"first"
            }),
        )
        .expect("publish");
        assert_eq!(result["version"], "0.1.1");
        assert_eq!(result["signed"], true);
        let catalog = root.join("catalog");
        let document: Value = serde_json::from_str(&fs::read_to_string(catalog.join("index.json")).unwrap()).unwrap();
        let rows = document["packages"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["plugin"], "demo");
        assert_eq!(rows[0]["url"], "packages/demo-0.1.1-x86_64-pc-windows-msvc.spk");
        assert!(catalog.join("packages/demo-0.1.1-x86_64-pc-windows-msvc.spk").is_file());
        assert!(catalog.join("details/demo.md").is_file());
        assert!(catalog.join("changelog/demo.json").is_file());

        // Same version is refused, not overwritten.
        let error = publish(
            &settings,
            &data,
            &json!({
                "appId":"demo",
                "version":"0.1.1",
                "projectDir": project,
                "target": target,
                "artifacts":[{"platform":"x86_64-pc-windows-msvc","stage":stage.join("package")}]
            }),
        )
        .unwrap_err();
        assert!(error.contains("版本冲突"), "{error}");

        // A second publish keeps the old package file but the catalog shows
        // only the newest version.
        let project2 = root.join("project2");
        let stage2 = root.join("stage2");
        fs::create_dir_all(project2.join("package")).unwrap();
        fs::create_dir_all(stage2.join("package")).unwrap();
        let manifest2 = json!({"schema":1,"id":"demo","name":"Demo","version":"0.1.2","desc":"demo app"});
        fs::write(project2.join("package/manifest.json"), manifest2.to_string()).unwrap();
        fs::write(stage2.join("package/manifest.json"), manifest2.to_string()).unwrap();
        let result2 = publish(
            &settings,
            &data,
            &json!({
                "appId":"demo",
                "version":"0.1.2",
                "projectDir": project2,
                "target": target,
                "artifacts":[{"platform":"x86_64-pc-windows-msvc","stage":stage2.join("package")}]
            }),
        )
        .expect("second publish");
        assert_eq!(result2["existingVersion"], "0.1.1");
        let document: Value = serde_json::from_str(&fs::read_to_string(catalog.join("index.json")).unwrap()).unwrap();
        let rows = document["packages"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["version"], "0.1.2");
        assert!(catalog.join("packages/demo-0.1.1-x86_64-pc-windows-msvc.spk").is_file());
        assert!(catalog.join("packages/demo-0.1.2-x86_64-pc-windows-msvc.spk").is_file());

        // The same catalog drives plan's existing/next version.
        let plan = plan(
            &settings,
            &data,
            &json!({"appId":"demo","version":"0.1.0","target":target}),
        )
        .unwrap();
        assert_eq!(plan["existingVersion"], "0.1.2");
        assert_eq!(plan["nextVersion"], "0.1.3");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_publish_refuses_a_key_inside_the_catalog() {
        let (root, mut settings, project, stage) = local_fixture("key", "0.1.1");
        let data = root.join("data");
        let inside = root.join("catalog/signing.pem");
        fs::write(&inside, "test-key").unwrap();
        settings.signing_key_path = Some(inside.to_string_lossy().to_string());
        let error = publish(
            &settings,
            &data,
            &json!({
                "appId":"demo",
                "version":"0.1.1",
                "projectDir": project,
                "target":{"kind":"local"},
                "artifacts":[{"platform":"x86_64-pc-windows-msvc","stage":stage.join("package")}]
            }),
        )
        .unwrap_err();
        assert!(error.contains("签名密钥"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_publish_rejects_a_project_version_mismatch_before_writing() {
        let (root, settings, project, stage) = local_fixture("mismatch", "0.1.1");
        let data = root.join("data");
        let error = publish(
            &settings,
            &data,
            &json!({
                "appId":"demo",
                "version":"0.1.2",
                "projectDir": project,
                "target":{"kind":"local"},
                "artifacts":[{"platform":"x86_64-pc-windows-msvc","stage":stage.join("package")}]
            }),
        )
        .unwrap_err();
        assert!(error.contains("manifest 版本"), "{error}");
        assert!(!root.join("catalog/index.json").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn host_plugin_bin_is_discovered_from_the_install_tree() {
        let root = std::env::temp_dir().join(format!(
            "store-host-discovery-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let alias = root.join(if cfg!(windows) { "plugin.exe" } else { "plugin" });
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(&alias, "fixture").unwrap();
        let found = discovered_host_bin(&root.join("data"));
        assert_eq!(PathBuf::from(found), alias);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn public_key_is_derived_from_the_private_key_for_verification() {
        let root = std::env::temp_dir().join(format!(
            "store-publish-pubkey-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&root).unwrap();
        let mut der = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        der.extend_from_slice(&[7u8; 32]);
        let body = BASE64.encode(&der);
        let mut pem = String::from("-----BEGIN PRIVATE KEY-----\n");
        for chunk in body.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(chunk).unwrap());
            pem.push('\n');
        }
        pem.push_str("-----END PRIVATE KEY-----\n");
        let key = root.join("key.pem");
        fs::write(&key, pem).unwrap();
        let public = public_key_pem(&key).unwrap();
        assert!(public.contains("BEGIN PUBLIC KEY"), "{public}");
        assert!(public.contains("END PUBLIC KEY"), "{public}");
        let bad = root.join("bad.pem");
        fs::write(&bad, "not a key").unwrap();
        assert!(public_key_pem(&bad).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_commit_does_not_need_global_git_identity_and_skips_build_output() {
        let root = std::env::temp_dir().join(format!(
            "store-publish-git-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let _ = fs::remove_dir_all(&root);
        let source = root.join("source");
        fs::create_dir_all(source.join("package")).unwrap();
        fs::write(source.join("package/manifest.json"), "{}").unwrap();
        fs::write(source.join("README.md"), "# demo").unwrap();
        fs::create_dir_all(source.join("dist")).unwrap();
        fs::write(source.join("dist/demo.spk"), "build").unwrap();
        fs::create_dir_all(source.join("target")).unwrap();
        fs::write(source.join("target/x"), "build").unwrap();
        let copied = root.join("copied");
        copy_project(&source, &copied).unwrap();
        assert!(copied.join("package/manifest.json").is_file());
        assert!(copied.join("README.md").is_file());
        assert!(!copied.join("dist").exists());
        assert!(!copied.join("target").exists());

        let work = root.join("work");
        fs::create_dir_all(&work).unwrap();
        run_git(
            {
                let mut command = git_command();
                command.arg("-C").arg(&work).args(["init"]);
                command
            },
            "git init",
        )
        .unwrap();
        fs::write(work.join("file.txt"), "x").unwrap();
        git_ok(&work, &["add", "file.txt"]).unwrap();
        commit_worktree(&work, "first").unwrap();
        let head = git_output(Some(&work), &["rev-parse", "HEAD"]).unwrap();
        assert!(head.0 && head.1.trim().len() >= 7);
        let _ = fs::remove_dir_all(&root);
    }
}
