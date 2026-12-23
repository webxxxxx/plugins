//! GitHub / GitLab / Gitee Issues 托管 tracker 后端。
//!
//! 远端平台只作为 issue 存储；Deck 的 effort、地图/规格角色、父子与阻塞关系、
//! 进度与原话统一通过 `conventions` 里的标签 + 正文约定表达。本地 Markdown
//! 后端保持不变。

mod api;
mod cache;
mod conventions;
mod provider;
mod transport;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::backend::{
    BackendRequest, CommentAdd, DocumentCreate, DocumentUpdate, IssueCreate, IssuePatch,
    IssueUpdate, TrackerBackend,
};
use crate::config::Config;
use crate::domain::{
    BlockEdge, Capabilities, Comment, CommentList, Document, Effort, IssueDetail, IssueSummary,
    MapView, OpenInfo, Snapshot, SnapshotPagination,
};
use crate::markdown::is_open_status;
use crate::markdown_write::{add_original_words, add_progress, replace_body, FieldValue};
use crate::workspace::Workspace;

use api::{IssuesApi, Provider, RemoteDraft, RemoteIssue, RemotePatch, ISSUE_PAGE_SIZE};
use conventions::{
    apply_fields, format_ref, normalize_ref, ref_list, ParsedRemote, MAP_LABEL, SPEC_LABEL,
};
use provider::HttpIssuesApi;
use transport::UreqTransport;

const MAX_TITLE_CHARS: usize = 200;
const MAX_BODY_BYTES: usize = 512 * 1024;
const MAX_LABEL_CHARS: usize = 64;
const MAX_REF_CHARS: usize = 128;
const INBOX_SLUG: &str = "inbox";

pub fn open_github(request: &BackendRequest) -> Result<Box<dyn TrackerBackend>, String> {
    open(request, Provider::GitHub, None)
}

pub fn open_gitlab(request: &BackendRequest) -> Result<Box<dyn TrackerBackend>, String> {
    open(request, Provider::GitLab, None)
}

pub fn open_gitee(request: &BackendRequest) -> Result<Box<dyn TrackerBackend>, String> {
    open(request, Provider::Gitee, None)
}

fn open(
    request: &BackendRequest,
    provider: Provider,
    transport: Option<Box<dyn transport::HttpTransport>>,
) -> Result<Box<dyn TrackerBackend>, String> {
    let config = &request.config;
    let remote = remote_from_git(&request.workspace);
    let (repo, host) = resolve_repo(provider, config, &remote)?;
    let token = resolve_token(provider, config)?;
    let api_base = provider.api_base(host.as_deref(), config.issues_api_base.as_deref());
    let web_base = provider.web_base(host.as_deref(), &repo);
    let transport = transport.unwrap_or_else(|| Box::new(UreqTransport::new()));
    let cache = cache::cache_for_workspace(&request.workspace);
    let api: Arc<dyn IssuesApi> = Arc::new(
        HttpIssuesApi::new(
            provider,
            repo.clone(),
            token,
            api_base.clone(),
            web_base.clone(),
            transport,
        )
        .with_cache(cache.clone()),
    );
    Ok(Box::new(HostedIssuesBackend {
        workspace: request.workspace.clone(),
        read_only: request.read_only,
        api,
        provider,
        repo,
        web_base,
        api_base,
        cache: Some(cache),
    }))
}

fn resolve_token(provider: Provider, config: &Config) -> Result<String, String> {
    if let Some(token) = provider
        .config_token(config)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Ok(token.to_string());
    }
    for key in provider.token_env() {
        if let Ok(token) = std::env::var(key) {
            let token = token.trim();
            if !token.is_empty() {
                return Ok(token.to_string());
            }
        }
    }
    let envs = provider.token_env().join(" 或 ");
    let config_key = match provider {
        Provider::GitHub => "github_token",
        Provider::GitLab => "gitlab_token",
        Provider::Gitee => "gitee_token",
    };
    Err(format!(
        "使用 {} 需要访问令牌：在 Deck 配置里设置 {config_key}，或设置环境变量 {envs}",
        provider.id()
    ))
}

#[derive(Debug, Clone)]
struct GitRemote {
    host: String,
    path: String,
}

fn remote_from_git(workspace: &Workspace) -> Option<GitRemote> {
    for remote in ["origin"] {
        if let Ok(url) = crate::git::run_git(workspace.root(), &["remote", "get-url", remote]) {
            if let Some(parsed) = parse_remote_url(url.trim()) {
                return Some(parsed);
            }
        }
    }
    let remotes = crate::git::run_git(workspace.root(), &["remote"]).ok()?;
    for remote in remotes.split_whitespace() {
        if let Ok(url) = crate::git::run_git(workspace.root(), &["remote", "get-url", remote]) {
            if let Some(parsed) = parse_remote_url(url.trim()) {
                return Some(parsed);
            }
        }
    }
    None
}

fn parse_remote_url(raw: &str) -> Option<GitRemote> {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() {
        return None;
    }
    let (host, path) = if let Some(rest) = raw.split_once("://").map(|(_, rest)| rest) {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next().unwrap_or(authority);
        (host.to_string(), path.to_string())
    } else {
        let (authority, path) = raw.split_once(':')?;
        let host = authority.rsplit('@').next().unwrap_or(authority);
        (host.to_string(), path.to_string())
    };
    let host = host.trim().trim_matches('/').to_string();
    let path = path
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .trim_matches('/')
        .to_string();
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(GitRemote { host, path })
}

fn resolve_repo(
    provider: Provider,
    config: &Config,
    remote: &Option<GitRemote>,
) -> Result<(String, Option<String>), String> {
    let host = remote.as_ref().map(|item| item.host.clone());
    if let Some(repo) = config
        .issues_repo
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let repo = repo.trim_matches('/').trim_end_matches(".git").to_string();
        if repo.is_empty()
            || repo.contains(char::is_whitespace)
            || repo.contains(['\\', '?', '#', ':', '~'])
            || repo.starts_with('/')
        {
            return Err(format!("issues_repo 不是合法的仓库路径：{repo}"));
        }
        if !repo.contains('/') {
            return Err("issues_repo 必须是 owner/repo 形式".to_string());
        }
        if provider != Provider::GitLab {
            let segments = repo
                .split('/')
                .filter(|segment| !segment.is_empty())
                .count();
            if segments != 2 {
                return Err(format!(
                    "{} 的 issues_repo 必须是 owner/repo 形式：{repo}",
                    provider.id()
                ));
            }
        }
        return Ok((repo, host));
    }
    let Some(remote) = remote else {
        return Err(format!(
            "无法从 git remote 推断 {} 仓库：请设置 issues_repo（owner/repo），或在配置了 remote 的仓库里使用",
            provider.id()
        ));
    };
    let lower_host = remote.host.to_ascii_lowercase();
    let mismatch = match provider {
        Provider::GitHub => lower_host == "gitee.com" || lower_host == "gitlab.com",
        Provider::GitLab => lower_host == "github.com" || lower_host == "gitee.com",
        Provider::Gitee => !lower_host.contains("gitee"),
    };
    if mismatch {
        return Err(format!(
            "git remote 主机 {} 与后端 {} 不匹配：请切换后端或设置 issues_repo",
            remote.host,
            provider.id()
        ));
    }
    let repo = match provider {
        Provider::GitLab => remote.path.clone(),
        Provider::GitHub | Provider::Gitee => {
            let segments: Vec<&str> = remote
                .path
                .split('/')
                .filter(|segment| !segment.is_empty())
                .collect();
            if segments.len() < 2 {
                return Err(format!("无法从 git remote 推断仓库路径：{}", remote.path));
            }
            format!(
                "{}/{}",
                segments[segments.len() - 2],
                segments[segments.len() - 1]
            )
        }
    };
    Ok((repo, Some(remote.host.clone())))
}

#[derive(Clone)]
struct HostedIssuesBackend {
    workspace: Workspace,
    read_only: bool,
    api: Arc<dyn IssuesApi>,
    provider: Provider,
    repo: String,
    web_base: String,
    api_base: String,
    cache: Option<Arc<cache::IssueCache>>,
}

struct RemoteModel {
    snapshot: Snapshot,
    details: HashMap<String, IssueDetail>,
    map_keys: HashMap<String, String>,
    spec_keys: HashMap<String, String>,
    map_by_key: HashMap<String, String>,
    spec_by_key: HashMap<String, String>,
}

impl HostedIssuesBackend {
    fn capabilities(&self) -> Capabilities {
        if self.read_only {
            return Capabilities::read_only();
        }
        Capabilities {
            read: true,
            write: true,
            comments: true,
            labels: true,
            create: true,
            blocked_by: true,
        }
    }

    fn ensure_writable(&self) -> Result<(), String> {
        if self.read_only {
            Err("当前 Deck 配置为只读，远端 Issues 后端拒绝写入".to_string())
        } else {
            Ok(())
        }
    }

    fn invalidate_cache(&self) {
        if let Some(cache) = &self.cache {
            cache.invalidate_repo(self.provider, &self.api_base, &self.repo);
        }
    }

    fn load_model(&self) -> Result<RemoteModel, String> {
        let issues = self.api.list_issues()?;
        Ok(self.build_model(issues))
    }

    fn build_model(&self, issues: Vec<RemoteIssue>) -> RemoteModel {
        let parsed: Vec<ParsedRemote> = issues.iter().map(ParsedRemote::from_issue).collect();
        let mut key_index: HashMap<String, usize> = HashMap::new();
        for (index, issue) in issues.iter().enumerate() {
            key_index.insert(issue.key.to_ascii_lowercase(), index);
        }
        let mut resolved: Vec<Option<String>> = vec![None; issues.len()];
        let mut visiting = HashSet::new();
        for index in 0..issues.len() {
            resolved[index] = resolve_effort(index, &issues, &parsed, &key_index, &mut visiting);
        }

        let mut builders: BTreeMap<String, EffortBuilder> = BTreeMap::new();
        let mut warnings = Vec::new();
        let mut map_keys = HashMap::new();
        let mut spec_keys = HashMap::new();
        let mut map_by_key = HashMap::new();
        let mut spec_by_key = HashMap::new();
        let mut details = HashMap::new();

        // 先放容器（地图/规格），再挂任务票，保证同一 effort 的 map/spec 先就位。
        for index in 0..issues.len() {
            let Some(role) = parsed[index].role.as_deref() else {
                continue;
            };
            let effort_slug = resolved[index]
                .clone()
                .unwrap_or_else(|| format!("{role}-{}", issues[index].key));
            let builder = builders
                .entry(effort_slug.clone())
                .or_insert_with(|| EffortBuilder::new(effort_slug.clone()));
            let document = document_from_issue(&issues[index], &parsed[index]);
            match role {
                "map" => {
                    if builder.map.is_none() {
                        builder.map = Some(document);
                        map_keys.insert(effort_slug.clone(), issues[index].key.clone());
                        map_by_key.insert(issues[index].key.to_ascii_lowercase(), effort_slug);
                    } else {
                        warnings.push(format!(
                            "effort {effort_slug} 有多个地图 issue，已采用第一个：{}",
                            issues[index].key
                        ));
                    }
                }
                "spec" => {
                    if builder.spec.is_none() {
                        builder.spec = Some(document);
                        spec_keys.insert(effort_slug.clone(), issues[index].key.clone());
                        spec_by_key.insert(issues[index].key.to_ascii_lowercase(), effort_slug);
                    } else {
                        warnings.push(format!(
                            "effort {effort_slug} 有多个规格 issue，已采用第一个：{}",
                            issues[index].key
                        ));
                    }
                }
                _ => {}
            }
        }
        let mut container_canonical: HashMap<String, String> = HashMap::new();
        for (key, effort) in &map_by_key {
            container_canonical.insert(key.clone(), effort.clone());
        }
        for (key, effort) in &spec_by_key {
            container_canonical.insert(key.clone(), format!("{effort}/spec"));
        }
        for index in 0..issues.len() {
            if parsed[index].role.is_some() {
                continue;
            }
            let effort_slug = resolved[index]
                .clone()
                .unwrap_or_else(|| INBOX_SLUG.to_string());
            let builder = builders
                .entry(effort_slug.clone())
                .or_insert_with(|| EffortBuilder::new(effort_slug.clone()));
            let summary = summary_from_issue(
                &issues[index],
                &parsed[index],
                &effort_slug,
                &issues,
                &key_index,
                &container_canonical,
            );
            let detail = IssueDetail {
                summary: summary.clone(),
                body: parsed[index].body.clone(),
                frontmatter: parsed[index].parsed.frontmatter.clone(),
                comments: Vec::new(),
            };
            details.insert(summary.id.clone(), detail);
            builder.issues.push(summary);
        }
        for builder in builders.values_mut() {
            builder.issues.sort_by(|left, right| {
                left.number
                    .cmp(&right.number)
                    .then_with(|| left.slug.cmp(&right.slug))
            });
        }
        let efforts: Vec<Effort> = builders
            .into_values()
            .map(|builder| {
                let title = builder
                    .map
                    .as_ref()
                    .map(|doc| doc.title.clone())
                    .or_else(|| builder.spec.as_ref().map(|doc| doc.title.clone()))
                    .unwrap_or_else(|| {
                        if builder.slug == INBOX_SLUG {
                            "未分组".to_string()
                        } else {
                            builder.slug.clone()
                        }
                    });
                let path = builder
                    .map
                    .as_ref()
                    .map(|doc| doc.path.clone())
                    .or_else(|| builder.spec.as_ref().map(|doc| doc.path.clone()))
                    .unwrap_or_else(|| format!("#{}", builder.slug));
                let open = builder
                    .map
                    .as_ref()
                    .map(|doc| doc.open.clone())
                    .or_else(|| builder.spec.as_ref().map(|doc| doc.open.clone()))
                    .unwrap_or_else(|| OpenInfo {
                        kind: "url".to_string(),
                        path: None,
                        url: Some(self.web_base.clone()),
                    });
                Effort {
                    slug: builder.slug,
                    title,
                    path,
                    open,
                    map: builder.map,
                    spec: builder.spec,
                    issues: builder.issues,
                }
            })
            .collect();
        let capabilities = self.capabilities();
        RemoteModel {
            snapshot: Snapshot {
                backend: self.provider.id().to_string(),
                workspace: self.workspace.display(),
                tracker_root: format!("{}:{}", self.provider.id(), self.repo),
                writable: !self.read_only,
                capabilities,
                efforts,
                pagination: None,
                warnings,
            },
            details,
            map_keys,
            spec_keys,
            map_by_key,
            spec_by_key,
        }
    }

    fn load_detail(&self, id: &str, refresh: bool) -> Result<IssueDetail, String> {
        let key = id.trim().trim_start_matches('#');
        if key.is_empty() {
            return Err("找不到远端 issue：id 为空".to_string());
        }
        if !refresh {
            if let Some(cache) = &self.cache {
                if let Some(detail) =
                    cache.get_detail(self.provider, &self.api_base, &self.repo, key)
                {
                    return Ok(detail);
                }
            }
        }
        let root = self.api.get_issue(key)?;
        let root_parsed = ParsedRemote::from_issue(&root);
        let mut related = vec![root.clone()];
        let mut seen = HashSet::new();
        seen.insert(root.key.to_ascii_lowercase());

        // 单票详情只补拉父引用链和直接阻塞项，用于还原 effort / part_of / blocked_by；
        // 不为一张票拉取整个仓库的 issue 列表。
        let mut parent_ref = root_parsed.part_of.clone();
        for _ in 0..8 {
            let Some(raw) = parent_ref.take() else {
                break;
            };
            let parent_key = normalize_ref(&raw);
            if parent_key.is_empty() || !seen.insert(parent_key.to_ascii_lowercase()) {
                break;
            }
            let Ok(parent) = self.api.get_issue(&parent_key) else {
                break;
            };
            parent_ref = ParsedRemote::from_issue(&parent).part_of;
            related.push(parent);
        }
        for raw in &root_parsed.blocked_by {
            let target_key = normalize_ref(raw);
            if target_key.is_empty() || !seen.insert(target_key.to_ascii_lowercase()) {
                continue;
            }
            if let Ok(blocker) = self.api.get_issue(&target_key) {
                related.push(blocker);
            }
        }

        let model = self.build_model(related);
        let normalized = format!("#{}", root.key);
        let mut detail = model
            .details
            .get(&normalized)
            .cloned()
            .or_else(|| {
                let role = root_parsed.role.as_deref()?;
                let effort_slug = model
                    .map_keys
                    .iter()
                    .find(|(_, key)| key.as_str() == root.key)
                    .map(|(slug, _)| slug.clone())
                    .or_else(|| {
                        model
                            .spec_keys
                            .iter()
                            .find(|(_, key)| key.as_str() == root.key)
                            .map(|(slug, _)| slug.clone())
                    })
                    .or_else(|| root_parsed.effort.clone())
                    .unwrap_or_else(|| format!("{role}-{}", root.key));
                Some(IssueDetail {
                    summary: IssueSummary {
                        id: normalized.clone(),
                        path: normalized.clone(),
                        effort: effort_slug,
                        number: root.key.parse::<u32>().ok(),
                        slug: root.key.clone(),
                        title: root.title.clone(),
                        status: root_parsed.status.clone(),
                        progress: root_parsed.progress,
                        is_open: root_parsed.is_open,
                        issue_type: root_parsed
                            .issue_type
                            .clone()
                            .or_else(|| Some(role.to_string())),
                        labels: root_parsed.labels.clone(),
                        assignees: root_parsed.assignees.clone(),
                        blocked_by: root_parsed.blocked_by.clone(),
                        blocked_by_ids: Vec::new(),
                        part_of: root_parsed.part_of.clone(),
                        comments_count: root.comments_count,
                        created_at: None,
                        updated_at: root.updated_at,
                        open: OpenInfo {
                            kind: "url".to_string(),
                            path: None,
                            url: Some(root.url.clone()),
                        },
                    },
                    body: root_parsed.body.clone(),
                    frontmatter: root_parsed.parsed.frontmatter.clone(),
                    comments: Vec::new(),
                })
            })
            .or_else(|| {
                model
                    .details
                    .values()
                    .find(|item| item.summary.id == normalized)
                    .cloned()
            })
            .ok_or_else(|| format!("找不到远端 issue：{id}"))?;
        let comments = self.api.list_comments(&root.key)?;
        detail.summary.comments_count = comments.len();
        detail.comments = comments;
        if let Some(cache) = &self.cache {
            cache.put_detail(
                self.provider,
                &self.api_base,
                &self.repo,
                &root.key,
                detail.clone(),
            );
        }
        Ok(detail)
    }

    fn find_summary<'a>(model: &'a RemoteModel, key: &str) -> Result<&'a IssueSummary, String> {
        let normalized = normalize_ref(key);
        model
            .details
            .values()
            .map(|detail| &detail.summary)
            .find(|summary| {
                summary.id.trim_start_matches('#') == normalized
                    || summary.slug.eq_ignore_ascii_case(&normalized)
                    || summary.number.map(|number| number.to_string()).as_deref()
                        == Some(normalized.as_str())
            })
            .ok_or_else(|| format!("找不到远端 issue：{key}"))
    }

    fn resolve_parent_ref(&self, model: &RemoteModel, raw: &str) -> Result<Option<String>, String> {
        let normalized = normalize_ref(raw);
        if normalized.is_empty() {
            return Ok(None);
        }
        let lower = normalized.to_ascii_lowercase();
        if let Some(effort_slug) = model.map_by_key.get(&lower) {
            return Ok(model.map_keys.get(effort_slug).cloned());
        }
        if let Some(effort_slug) = model.spec_by_key.get(&lower) {
            return Ok(model.spec_keys.get(effort_slug).cloned());
        }
        if let Some((effort, suffix)) = normalized.split_once('/') {
            let map_key = if suffix.eq_ignore_ascii_case("spec") {
                model.spec_keys.get(effort)
            } else {
                None
            };
            if let Some(key) = map_key.or_else(|| model.map_keys.get(effort)) {
                return Ok(Some(key.clone()));
            }
        }
        if let Some(key) = model.map_keys.get(&normalized) {
            return Ok(Some(key.clone()));
        }
        if let Some(key) = model.spec_keys.get(&normalized) {
            return Ok(Some(key.clone()));
        }
        if let Ok(summary) = Self::find_summary(model, &normalized) {
            return Ok(Some(summary.id.trim_start_matches('#').to_string()));
        }
        Err(format!("找不到父票或地图/规格：{raw}"))
    }

    fn resolve_issue_ref(&self, model: &RemoteModel, raw: &str) -> Result<String, String> {
        let normalized = normalize_ref(raw);
        Self::find_summary(model, &normalized)
            .map(|summary| summary.id.trim_start_matches('#').to_string())
    }

    fn resolve_blockers(
        &self,
        model: &RemoteModel,
        refs: &[String],
    ) -> Result<Vec<String>, String> {
        let mut keys = Vec::new();
        for raw in refs {
            let key = self.resolve_issue_ref(model, raw)?;
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        Ok(keys)
    }

    fn create_issue_with_model(
        &self,
        request: &IssueCreate,
    ) -> Result<(String, IssueSummary), String> {
        self.ensure_writable()?;
        self.invalidate_cache();
        let effort = validate_required(request.effort.trim(), "effort", 128)?;
        let title = validate_required(request.title.trim(), "title", MAX_TITLE_CHARS)?;
        let body = validate_body(request.body.as_deref().unwrap_or(""))?;
        let labels = validate_labels(&request.labels)?;
        let assignees = validate_refs(&request.assignees)?;
        let needs_model = request.part_of.is_some() || !request.blocked_by.is_empty();
        let model = if needs_model {
            Some(self.load_model()?)
        } else {
            None
        };
        let part_of = match request.part_of.as_deref() {
            Some(raw) => {
                self.resolve_parent_ref(model.as_ref().expect("model for part_of"), raw)?
            }
            None => None,
        };
        let blockers = if request.blocked_by.is_empty() {
            Vec::new()
        } else {
            self.resolve_blockers(
                model.as_ref().expect("model for blockers"),
                &request.blocked_by,
            )?
        };
        let status = request
            .status
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let closed = status.is_some_and(|value| !is_open_status(Some(value)));
        let mut updates: Vec<(&'static str, Option<FieldValue>)> =
            vec![("effort", Some(FieldValue::Text(effort)))];
        if let Some(issue_type) = request
            .issue_type
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            updates.push((
                "type",
                Some(FieldValue::Text(validate_required(issue_type, "type", 64)?)),
            ));
        }
        if let Some(part_of) = part_of.as_deref() {
            updates.push(("part_of", Some(FieldValue::Text(format_ref(part_of)))));
        }
        if !blockers.is_empty() {
            updates.push(("blocked_by", Some(ref_list(&blockers))));
        }
        if let Some(status) = status {
            if !closed && !status.eq_ignore_ascii_case("open") {
                updates.push(("status", Some(FieldValue::Text(status.to_string()))));
            }
        }
        let raw_body = apply_fields(&body, &updates);
        let created = self.api.create_issue(&RemoteDraft {
            title: title.clone(),
            body: raw_body,
            labels,
            assignees,
            closed,
        })?;
        let key = created.key.clone();
        let summary = self.load_detail(&format!("#{key}"), false)?.summary;
        Ok((key, summary))
    }
}

struct EffortBuilder {
    slug: String,
    map: Option<Document>,
    spec: Option<Document>,
    issues: Vec<IssueSummary>,
}

impl EffortBuilder {
    fn new(slug: String) -> Self {
        Self {
            slug,
            map: None,
            spec: None,
            issues: Vec::new(),
        }
    }
}

fn resolve_effort(
    index: usize,
    issues: &[RemoteIssue],
    parsed: &[ParsedRemote],
    key_index: &HashMap<String, usize>,
    visiting: &mut HashSet<usize>,
) -> Option<String> {
    if let Some(effort) = parsed[index]
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(effort.to_string());
    }
    if parsed[index].role.as_deref() == Some("map") {
        return Some(format!("map-{}", issues[index].key));
    }
    if let Some(parent) = parsed[index].part_of.as_deref() {
        let parent_key = normalize_ref(parent).to_ascii_lowercase();
        if let Some(parent_index) = key_index.get(&parent_key).copied() {
            if !visiting.insert(index) {
                return None;
            }
            let inherited = resolve_effort(parent_index, issues, parsed, key_index, visiting);
            visiting.remove(&index);
            if inherited.is_some() {
                return inherited;
            }
        }
    }
    if parsed[index].role.as_deref() == Some("spec") {
        return Some(format!("spec-{}", issues[index].key));
    }
    None
}

fn document_from_issue(issue: &RemoteIssue, parsed: &ParsedRemote) -> Document {
    Document {
        path: format!("#{}", issue.key),
        title: issue.title.clone(),
        status: parsed.status.clone(),
        labels: parsed.labels.clone(),
        body: parsed.body.clone(),
        progress: parsed.progress,
        open: OpenInfo {
            kind: "url".to_string(),
            path: None,
            url: Some(issue.url.clone()),
        },
        frontmatter: parsed.parsed.frontmatter.clone(),
    }
}

fn summary_from_issue(
    issue: &RemoteIssue,
    parsed: &ParsedRemote,
    effort_slug: &str,
    issues: &[RemoteIssue],
    key_index: &HashMap<String, usize>,
    container_canonical: &HashMap<String, String>,
) -> IssueSummary {
    let mut blocked_by_ids = Vec::new();
    for raw in &parsed.blocked_by {
        let key = normalize_ref(raw).to_ascii_lowercase();
        let Some(target_index) = key_index.get(&key).copied() else {
            continue;
        };
        let target = &issues[target_index];
        let id = format!("#{}", target.key);
        if !blocked_by_ids.contains(&id) {
            blocked_by_ids.push(id);
        }
    }
    let part_of = parsed.part_of.as_ref().and_then(|raw| {
        let key = normalize_ref(raw).to_ascii_lowercase();
        container_canonical.get(&key).cloned().or_else(|| {
            key_index
                .get(&key)
                .map(|index| format!("#{}", issues[*index].key))
                .or_else(|| Some(normalize_ref(raw)))
        })
    });
    IssueSummary {
        id: format!("#{}", issue.key),
        path: format!("#{}", issue.key),
        effort: effort_slug.to_string(),
        number: issue.key.parse::<u32>().ok(),
        slug: issue.key.clone(),
        title: issue.title.clone(),
        status: parsed.status.clone(),
        progress: parsed.progress,
        is_open: parsed.is_open,
        issue_type: parsed.issue_type.clone(),
        labels: parsed.labels.clone(),
        assignees: parsed.assignees.clone(),
        blocked_by: parsed.blocked_by.clone(),
        blocked_by_ids,
        part_of,
        comments_count: issue.comments_count,
        created_at: None,
        updated_at: issue.updated_at,
        open: OpenInfo {
            kind: "url".to_string(),
            path: None,
            url: Some(issue.url.clone()),
        },
    }
}

fn validate_required(value: &str, field: &str, max_chars: usize) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!("{field} 不能为空"));
    }
    if value.chars().count() > max_chars {
        return Err(format!("{field} 超过最大长度 {max_chars}"));
    }
    Ok(value.to_string())
}

fn validate_labels(labels: &[String]) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    for label in labels {
        let label = label.trim();
        if label.is_empty() {
            continue;
        }
        if label.chars().count() > MAX_LABEL_CHARS {
            return Err(format!("标签过长：{label}"));
        }
        if !result.iter().any(|value| value == label) {
            result.push(label.to_string());
        }
    }
    Ok(result)
}

fn validate_refs(refs: &[String]) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    for value in refs {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if value.chars().count() > MAX_REF_CHARS {
            return Err(format!("引用过长：{value}"));
        }
        if !result.iter().any(|item| item == value) {
            result.push(value.to_string());
        }
    }
    Ok(result)
}

fn validate_body(body: &str) -> Result<String, String> {
    if body.len() > MAX_BODY_BYTES {
        return Err(format!("正文超过 {MAX_BODY_BYTES} 字节上限"));
    }
    Ok(body.to_string())
}

impl TrackerBackend for HostedIssuesBackend {
    fn id(&self) -> &'static str {
        self.provider.id()
    }

    fn workspace(&self) -> String {
        self.workspace.display()
    }

    fn snapshot(&self) -> Result<Snapshot, String> {
        Ok(self.load_model()?.snapshot)
    }

    fn snapshot_page(&self, page: usize, refresh: bool) -> Result<Snapshot, String> {
        if page == 0 {
            return Err("page 必须是正整数".to_string());
        }
        let all = self.api.list_issues_page(page, ISSUE_PAGE_SIZE, refresh)?;
        let open = self
            .api
            .list_open_issues_page(page, ISSUE_PAGE_SIZE, refresh)?;
        let maps = self
            .api
            .list_labeled_issues_page(MAP_LABEL, page, ISSUE_PAGE_SIZE, refresh)?;
        let specs =
            self.api
                .list_labeled_issues_page(SPEC_LABEL, page, ISSUE_PAGE_SIZE, refresh)?;
        // 远端默认按更新时间倒序，旧但未关闭的票或地图/规格容器可能排在很多已完成票之后。
        // 每页额外并入同一页序的未关闭票与地图/规格容器，保证「可接」和需求列表不被历史淹没。
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut issues: Vec<RemoteIssue> = Vec::new();
        for issue in open
            .issues
            .into_iter()
            .chain(maps.issues.into_iter())
            .chain(specs.issues.into_iter())
            .chain(all.issues.into_iter())
        {
            let key = issue.key.to_ascii_lowercase();
            if !index.contains_key(&key) {
                index.insert(key, issues.len());
                issues.push(issue);
            }
        }
        // GitHub 原生 sub-issues 是仓库约定的父子关系；把当前页地图/规格的子票一并带入，
        // 需求列表的「子票/已完成」计数与地图详情不再显示 0。
        let container_keys: Vec<String> = issues
            .iter()
            .filter(|issue| ParsedRemote::from_issue(issue).role.is_some())
            .map(|issue| issue.key.clone())
            .collect();
        // 每个地图/规格一次子票请求；按批并发，避免首屏为多张地图串行等待。
        let fetched = std::thread::scope(|scope| -> Result<Vec<_>, String> {
            let api = self.api.as_ref();
            let handles: Vec<_> = container_keys
                .chunks(4)
                .map(|chunk| {
                    let chunk: Vec<String> = chunk.to_vec();
                    scope.spawn(move || {
                        chunk
                            .into_iter()
                            .map(|key| {
                                let result = api.list_sub_issues(&key, refresh);
                                (key, result)
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let mut all = Vec::new();
            for handle in handles {
                let items = handle
                    .join()
                    .map_err(|_| "读取地图子票失败：工作线程异常退出".to_string())?;
                all.extend(items);
            }
            Ok(all)
        })?;
        for (container_key, children) in fetched {
            for mut child in children? {
                if child.native_parent.is_none() {
                    child.native_parent = Some(container_key.clone());
                }
                let lower = child.key.to_ascii_lowercase();
                if let Some(&existing) = index.get(&lower) {
                    if issues[existing].native_parent.is_none() {
                        issues[existing].native_parent = child.native_parent;
                    }
                } else {
                    index.insert(lower, issues.len());
                    issues.push(child);
                }
            }
        }
        let mut snapshot = self.build_model(issues).snapshot;
        snapshot.pagination = Some(SnapshotPagination {
            page,
            page_size: ISSUE_PAGE_SIZE,
            has_more: all.has_more,
        });
        Ok(snapshot)
    }

    fn issue_detail(&self, id: &str) -> Result<IssueDetail, String> {
        self.load_detail(id, false)
    }

    fn issue_detail_page(&self, id: &str, refresh: bool) -> Result<IssueDetail, String> {
        self.load_detail(id, refresh)
    }

    fn prefetch_details(&self, ids: &[String]) {
        let mut pending = Vec::new();
        let mut seen = HashSet::new();
        for id in ids {
            let trimmed = id.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = trimmed.trim_start_matches('#');
            if let Some(cache) = &self.cache {
                if cache
                    .get_detail(self.provider, &self.api_base, &self.repo, key)
                    .is_some()
                {
                    continue;
                }
            }
            if seen.insert(trimmed.to_string()) {
                pending.push(trimmed.to_string());
            }
            if pending.len() >= 50 {
                break;
            }
        }
        if pending.is_empty() {
            return;
        }
        let backend = self.clone();
        let _ = std::thread::Builder::new()
            .name("deck-detail-prefetch".into())
            .spawn(move || {
                for chunk in pending.chunks(4) {
                    std::thread::scope(|scope| {
                        for id in chunk {
                            let backend = &backend;
                            scope.spawn(move || {
                                let _ = backend.load_detail(id, false);
                            });
                        }
                    });
                }
            });
    }

    fn map_tickets(&self, effort_slug: &str) -> Result<MapView, String> {
        let model = self.load_model()?;
        let effort = model
            .snapshot
            .efforts
            .iter()
            .find(|item| item.slug == effort_slug)
            .ok_or_else(|| format!("effort 不存在：{effort_slug}"))?;
        let mut edges = Vec::new();
        for issue in &effort.issues {
            for target_id in &issue.blocked_by_ids {
                let blocker_open = model
                    .snapshot
                    .efforts
                    .iter()
                    .flat_map(|item| item.issues.iter())
                    .find(|other| &other.id == target_id)
                    .map(|other| other.is_open);
                edges.push(BlockEdge {
                    from: issue.id.clone(),
                    to: target_id.clone(),
                    blocker_open,
                });
            }
        }
        Ok(MapView {
            effort: effort.slug.clone(),
            title: effort.title.clone(),
            map: effort.map.clone(),
            spec: effort.spec.clone(),
            tickets: effort.issues.clone(),
            edges,
        })
    }

    fn issue_comments(&self, id: &str) -> Result<CommentList, String> {
        let detail = self.issue_detail(id)?;
        Ok(CommentList {
            issue_id: detail.summary.id,
            comments: detail.comments,
        })
    }

    fn issue_create(&self, request: &IssueCreate) -> Result<IssueSummary, String> {
        Ok(self.create_issue_with_model(request)?.1)
    }

    fn issue_update(&self, request: &IssueUpdate) -> Result<IssueDetail, String> {
        self.ensure_writable()?;
        self.invalidate_cache();
        let model = self.load_model()?;
        let summary = Self::find_summary(&model, &request.id)?;
        let key = summary.id.trim_start_matches('#').to_string();
        let current = self.api.get_issue(&key)?;
        let mut raw_body = current.body.clone();
        let mut body_changed = false;
        let mut updates: Vec<(&'static str, Option<FieldValue>)> = Vec::new();
        let mut closed: Option<bool> = None;
        let mut labels: Option<Vec<String>> = None;
        let title = match &request.title {
            Some(title) => Some(validate_required(title.trim(), "title", MAX_TITLE_CHARS)?),
            None => None,
        };
        if let Some(status) = request.status.as_deref() {
            let status = validate_required(status.trim(), "status", 64)?;
            if is_open_status(Some(&status)) {
                closed = Some(false);
                updates.push((
                    "status",
                    if status.eq_ignore_ascii_case("open") {
                        None
                    } else {
                        Some(FieldValue::Text(status))
                    },
                ));
            } else {
                closed = Some(true);
                updates.push(("status", None));
            }
        }
        if let Some(items) = &request.labels {
            let normalized = validate_labels(items)?;
            labels = Some(normalized);
        }
        if let Some(refs) = &request.blocked_by {
            let keys = self.resolve_blockers(&model, refs)?;
            updates.push((
                "blocked_by",
                if keys.is_empty() {
                    None
                } else {
                    Some(ref_list(&keys))
                },
            ));
        }
        if let Some(issue_type) = request.issue_type.as_deref() {
            let issue_type = issue_type.trim();
            updates.push((
                "type",
                if issue_type.is_empty() {
                    None
                } else {
                    Some(FieldValue::Text(validate_required(issue_type, "type", 64)?))
                },
            ));
        }
        if let Some(part_of) = request.part_of.as_deref() {
            if part_of.trim().is_empty() {
                updates.push(("part_of", None));
            } else if let Some(parent) = self.resolve_parent_ref(&model, part_of)? {
                updates.push(("part_of", Some(FieldValue::Text(format_ref(&parent)))));
            }
        }
        if !updates.is_empty() || body_changed {
            let next = apply_fields(&raw_body, &updates);
            body_changed = next != raw_body;
            raw_body = next;
        }
        let patch = RemotePatch {
            title,
            body: body_changed.then_some(raw_body),
            labels,
            assignees: None,
            closed,
        };
        self.api.update_issue(&key, &patch)?;
        self.load_detail(&format!("#{key}"), false)
    }

    fn comment_add(&self, request: &CommentAdd) -> Result<Comment, String> {
        self.ensure_writable()?;
        self.invalidate_cache();
        let body = validate_body(&request.body)?;
        if body.trim().is_empty() {
            return Err("comment body 不能为空".to_string());
        }
        let key = normalize_ref(&request.id);
        self.api.add_comment(&key, &body)
    }

    fn create_document(&self, request: &DocumentCreate) -> Result<Document, String> {
        self.ensure_writable()?;
        self.invalidate_cache();
        let kind = request.kind.trim().to_ascii_lowercase();
        if kind != "map" && kind != "spec" {
            return Err(format!("文档类型只认 map 或 spec：{}", request.kind));
        }
        let effort = validate_required(request.effort.trim(), "effort", 128)?;
        let title = validate_required(request.title.trim(), "title", MAX_TITLE_CHARS)?;
        let default_body = if kind == "map" {
            "## 目的\n\n## Notes\n\n## Decisions so far\n\n## Not yet specified\n\n## Out of scope"
        } else {
            "## 背景\n\n## 范围\n\n## 验收"
        };
        let body = request
            .body
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(default_body);
        let body = validate_body(body)?;
        let mut labels = validate_labels(&request.labels)?;
        let role_label = if kind == "map" {
            conventions::MAP_LABEL
        } else {
            conventions::SPEC_LABEL
        };
        if !labels.iter().any(|label| label == role_label) {
            labels.insert(0, role_label.to_string());
        }
        if kind == "spec" && !labels.iter().any(|label| label == "ready-for-agent") {
            labels.push("ready-for-agent".to_string());
        }
        let raw_body = apply_fields(
            &body,
            &[
                ("effort", Some(FieldValue::Text(effort))),
                ("kind", Some(FieldValue::Text(kind))),
            ],
        );
        let issue = self.api.create_issue(&RemoteDraft {
            title,
            body: raw_body,
            labels,
            assignees: Vec::new(),
            closed: false,
        })?;
        let parsed = ParsedRemote::from_issue(&issue);
        Ok(document_from_issue(&issue, &parsed))
    }

    fn update_document(&self, request: &DocumentUpdate) -> Result<Document, String> {
        self.ensure_writable()?;
        self.invalidate_cache();
        let kind = request.kind.trim().to_ascii_lowercase();
        if kind != "map" && kind != "spec" {
            return Err(format!("文档类型只认 map 或 spec：{}", request.kind));
        }
        let model = self.load_model()?;
        let key = if kind == "map" {
            model
                .map_keys
                .get(&request.effort)
                .cloned()
                .ok_or_else(|| format!("地图不存在：{}", request.effort))?
        } else {
            model
                .spec_keys
                .get(&request.effort)
                .cloned()
                .ok_or_else(|| format!("规格不存在：{}", request.effort))?
        };
        let current = self.api.get_issue(&key)?;
        let mut raw_body = current.body.clone();
        let mut body_changed = false;
        if let Some(body) = &request.body {
            let next = replace_body(&raw_body, body);
            body_changed = next != raw_body;
            raw_body = next;
        }
        let title = match &request.title {
            Some(title) => Some(validate_required(title.trim(), "title", MAX_TITLE_CHARS)?),
            None => None,
        };
        let updated = self.api.update_issue(
            &key,
            &RemotePatch {
                title,
                body: body_changed.then_some(raw_body),
                labels: None,
                assignees: None,
                closed: request.close.then_some(true),
            },
        )?;
        if let Some(comment) = &request.comment {
            self.api.add_comment(&key, comment)?;
        }
        if let Some(reason) = &request.close_reason {
            if Some(reason.as_str()) != request.comment.as_deref() {
                self.api.add_comment(&key, reason)?;
            }
        }
        let parsed = ParsedRemote::from_issue(&updated);
        Ok(document_from_issue(&updated, &parsed))
    }

    fn issue_patch(&self, request: &IssuePatch) -> Result<IssueDetail, String> {
        self.ensure_writable()?;
        self.invalidate_cache();
        let key = request.id.trim().trim_start_matches('#').to_string();
        if key.is_empty() {
            return Err("缺少 issue id".to_string());
        }
        let current = self.api.get_issue(&key)?;
        let current_parsed = ParsedRemote::from_issue(&current);
        let mut raw_body = current.body.clone();
        let mut body_changed = false;
        let title = match &request.title {
            Some(title) => Some(validate_required(title.trim(), "title", MAX_TITLE_CHARS)?),
            None => None,
        };
        let mut labels = None;
        if !request.add_labels.is_empty() || !request.remove_labels.is_empty() {
            let mut next = current_parsed.labels.clone();
            next.retain(|label| !request.remove_labels.contains(label));
            for label in &request.add_labels {
                if !next.contains(label) {
                    next.push(label.clone());
                }
            }
            labels = Some(validate_labels(&next)?);
        }
        let assignees = match &request.assignees {
            Some(items) => Some(validate_refs(items)?),
            None => None,
        };
        if let Some(body) = &request.body {
            let next = replace_body(&raw_body, body);
            body_changed = next != raw_body;
            raw_body = next;
        }
        if let Some(progress) = &request.progress {
            let next = add_progress(&raw_body, progress.percent, &progress.note);
            body_changed = next != raw_body;
            raw_body = next;
        }
        if let Some(words) = &request.original_words {
            let next = add_original_words(&raw_body, &words.source, &words.text);
            body_changed = next != raw_body;
            raw_body = next;
        }
        let patch = RemotePatch {
            title,
            body: body_changed.then_some(raw_body),
            labels,
            assignees,
            closed: None,
        };
        if patch.title.is_some()
            || patch.body.is_some()
            || patch.labels.is_some()
            || patch.assignees.is_some()
        {
            self.api.update_issue(&key, &patch)?;
        }
        if request.close {
            if let Some(reason) = &request.close_reason {
                self.api.add_comment(&key, reason)?;
            }
        }
        if let Some(comment) = &request.comment {
            self.api.add_comment(&key, comment)?;
        }
        if request.close {
            self.api.update_issue(
                &key,
                &RemotePatch {
                    title: None,
                    body: None,
                    labels: None,
                    assignees: None,
                    closed: Some(true),
                },
            )?;
        }
        self.load_detail(&format!("#{key}"), false)
    }
}

#[cfg(test)]
mod tests;
