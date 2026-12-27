//! 本地 Markdown tracker 后端：兼容 `.scratch/<effort>/`（map/spec/issues/*.md）
//! 与 `docs/agents/issue-tracker.md` 的显式目录声明；所有读写限制在工作区内。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::backend::{
    BackendRequest, CommentAdd, DocumentCreate, DocumentUpdate, IssueCreate, IssuePatch,
    IssueUpdate, TrackerBackend,
};
use crate::domain::{
    BlockEdge, Capabilities, Comment, Document, Effort, IssueDetail, IssueSummary, MapView,
    OpenInfo, Snapshot, TrackerInit, TrackerInitResult,
};
use crate::markdown::{is_open_status, parse_markdown, ParsedMarkdown};
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

use crate::markdown_write::{
    add_original_words, add_progress, append_comment, apply_metadata, new_issue_text, replace_body,
    FieldUpdate, FieldValue,
};
use crate::workspace::{display_path, Workspace};

const MAX_TITLE_CHARS: usize = 200;
const MAX_BODY_BYTES: usize = 512 * 1024;
const MAX_LABEL_CHARS: usize = 64;
const MAX_REF_CHARS: usize = 128;

pub struct LocalMarkdownBackend {
    workspace: Workspace,
    tracker_root: PathBuf,
    writable: bool,
}

pub fn open(request: &BackendRequest) -> Result<Box<dyn TrackerBackend>, String> {
    let workspace = request.workspace.clone();
    let tracker_root = resolve_tracker_root(&workspace, request.tracker_root.as_deref())?;
    let writable = !request.read_only && workspace.probe_writable(&tracker_root);
    Ok(Box::new(LocalMarkdownBackend {
        workspace,
        tracker_root,
        writable,
    }))
}

fn tracker_root_relative(workspace: &Workspace, tracker_root: &Path) -> String {
    let relative = workspace.relative(tracker_root).unwrap_or_default();
    if relative.is_empty() {
        ".".to_string()
    } else {
        relative
    }
}

/// 从 `docs/agents/issue-tracker.md` 反引号/目录词元里找本地 tracker 目录。
fn detect_tracker_from_doc(workspace: &Workspace) -> Option<PathBuf> {
    let doc = workspace.root().join("docs/agents/issue-tracker.md");
    let text = fs::read_to_string(&doc).ok()?;
    let mut candidates = Vec::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('`') else {
            break;
        };
        candidates.push(after[..end].trim().to_string());
        rest = &after[end + 1..];
    }
    for token in candidates {
        let token = token.trim().trim_end_matches('/');
        if token.is_empty()
            || token.starts_with('/')
            || token.contains("..")
            || token.contains('*')
            || token.contains(' ')
            || token.ends_with(".md")
            || token.ends_with(".json")
        {
            continue;
        }
        let path = workspace.root().join(token);
        if path.is_dir() {
            if let Ok(canonical) = path.canonicalize() {
                if canonical.starts_with(workspace.root()) {
                    return Some(canonical);
                }
            }
        }
    }
    // 没写反引号时，接受 “in docs/tracker” 这种显式路径词。
    for word in text.split_whitespace() {
        let token = word
            .trim_matches(|ch: char| {
                !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '_' | '-'))
            })
            .trim_end_matches('/');
        if token.is_empty()
            || token.starts_with('/')
            || token.contains("..")
            || token.ends_with(".md")
            || !token.contains('/')
        {
            continue;
        }
        let path = workspace.root().join(token);
        if path.is_dir() {
            if let Ok(canonical) = path.canonicalize() {
                if canonical.starts_with(workspace.root()) {
                    return Some(canonical);
                }
            }
        }
    }
    None
}

fn resolve_tracker_root(workspace: &Workspace, explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(explicit) = explicit {
        let path = workspace.resolve_relative(explicit)?;
        if path.exists() {
            let canonical = path.canonicalize().map_err(|error| {
                format!("解析 tracker_root 失败：{}（{error}）", display_path(&path))
            })?;
            if !canonical.starts_with(workspace.root()) {
                return Err("tracker_root 超出工作区".to_string());
            }
            if !canonical.is_dir() {
                return Err(format!(
                    "tracker_root 不是目录：{}",
                    display_path(&canonical)
                ));
            }
            return Ok(canonical);
        }
        return Ok(path);
    }
    if let Some(detected) = detect_tracker_from_doc(workspace) {
        return Ok(detected);
    }
    Ok(workspace.root().join(".scratch"))
}

fn read_document(workspace: &Workspace, path: &Path) -> Result<Option<Document>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let relative = workspace.relative(path)?;
    let (_, text) = workspace.read_existing(path)?;
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("document");
    let parsed = parse_markdown(&text, stem);
    Ok(Some(Document {
        path: relative.clone(),
        title: parsed.title.clone(),
        status: parsed.status(),
        labels: parsed.labels(),
        body: parsed.body.clone(),
        progress: parsed.progress(),
        open: OpenInfo::file(relative),
        frontmatter: parsed.frontmatter.clone(),
    }))
}

fn parse_issue_filename(name: &str) -> (Option<u32>, String) {
    let stem = name.strip_suffix(".md").unwrap_or(name);
    let digits: String = stem.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let number = digits.parse::<u32>().ok();
        let rest = stem[digits.len()..].trim_start_matches(['-', '_']);
        let slug = if rest.is_empty() {
            stem.to_string()
        } else {
            rest.to_string()
        };
        (number, slug)
    } else {
        (None, stem.to_string())
    }
}

fn modified_seconds(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

fn created_seconds(path: &Path) -> Option<u64> {
    let metadata = fs::metadata(path).ok()?;
    metadata
        .created()
        .ok()
        .or_else(|| metadata.modified().ok())?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

struct EffortDir {
    slug: String,
    path: PathBuf,
}

fn has_effort_markers(path: &Path) -> bool {
    path.is_dir()
        && (path.join("map.md").is_file()
            || path.join("spec.md").is_file()
            || path.join("issues").is_dir())
}

const MAX_EFFORT_SCAN_DEPTH: usize = 6;

fn collect_child_efforts(
    workspace: &Workspace,
    dir: &Path,
    relative: &Path,
    depth: usize,
    efforts: &mut Vec<EffortDir>,
) -> Result<(), String> {
    if depth > MAX_EFFORT_SCAN_DEPTH {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|error| format!("读取 tracker 目录失败：{error}"))?;
    let mut children: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            continue;
        }
        children.push((name, path));
    }
    children.sort_by(|left, right| left.0.cmp(&right.0));
    for (name, path) in children {
        if name == "issues" {
            continue;
        }
        let canonical = match path.canonicalize() {
            Ok(canonical) if canonical.starts_with(workspace.root()) => canonical,
            _ => continue,
        };
        let child_relative = relative.join(&name);
        if has_effort_markers(&canonical) {
            efforts.push(EffortDir {
                slug: child_relative.to_string_lossy().replace('\\', "/"),
                path: canonical.clone(),
            });
        }
        collect_child_efforts(workspace, &canonical, &child_relative, depth + 1, efforts)?;
    }
    Ok(())
}

fn effort_dirs(workspace: &Workspace, tracker_root: &Path) -> Result<Vec<EffortDir>, String> {
    if !tracker_root.is_dir() {
        return Ok(Vec::new());
    }
    let canonical_root = tracker_root
        .canonicalize()
        .map_err(|error| format!("解析 tracker 目录失败：{error}"))?;
    let mut efforts = Vec::new();
    if has_effort_markers(&canonical_root) {
        // tracker_root 本身就是一个 effort 目录（例如显式指向 .scratch/<effort>）。
        let slug = canonical_root
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("effort")
            .to_string();
        efforts.push(EffortDir {
            slug,
            path: canonical_root.clone(),
        });
    }
    collect_child_efforts(workspace, &canonical_root, Path::new(""), 0, &mut efforts)?;
    efforts.sort_by(|left, right| left.slug.cmp(&right.slug));
    Ok(efforts)
}

struct RawIssue {
    summary: IssueSummary,
    parsed: ParsedMarkdown,
    file_path: PathBuf,
}

fn read_issue(workspace: &Workspace, effort_slug: &str, path: &Path) -> Result<RawIssue, String> {
    let (canonical, text) = workspace.read_existing(path)?;
    let relative = workspace.relative(&canonical)?;
    let filename = canonical
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("issue.md");
    let (number, slug) = parse_issue_filename(filename);
    let parsed = parse_markdown(&text, &slug);
    let status = parsed.status();
    let summary = IssueSummary {
        id: relative.clone(),
        path: relative.clone(),
        effort: effort_slug.to_string(),
        number,
        slug,
        title: parsed.title.clone(),
        is_open: is_open_status(status.as_deref()),
        status,
        progress: parsed.progress(),
        issue_type: parsed.issue_type(),
        labels: parsed.labels(),
        assignees: parsed
            .field(&["assignees", "assignee"])
            .map(crate::markdown::parse_list)
            .unwrap_or_default(),
        blocked_by: parsed.blocked_by(),
        blocked_by_ids: Vec::new(),
        part_of: parsed.part_of(),
        comments_count: parsed.comments.len(),
        created_at: created_seconds(&canonical),
        updated_at: modified_seconds(&canonical),
        open: OpenInfo::file(relative),
    };
    Ok(RawIssue {
        summary,
        parsed,
        file_path: canonical,
    })
}

fn normalize_part_of(
    raw: &str,
    effort_slug: &str,
    map: Option<&Document>,
    spec: Option<&Document>,
) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('#').replace('\\', "/");
    if trimmed.is_empty() {
        return None;
    }
    let base = effort_slug.rsplit('/').next().unwrap_or(effort_slug);
    if let Some(spec) = spec {
        let canonical = format!("{effort_slug}/spec");
        let spec_id = spec
            .frontmatter
            .get("id")
            .map(|value| value.trim())
            .unwrap_or("");
        if trimmed.eq_ignore_ascii_case(&canonical)
            || trimmed.eq_ignore_ascii_case(&format!("{base}/spec"))
            || trimmed.eq_ignore_ascii_case(&spec.path)
            || (!spec_id.is_empty() && trimmed.eq_ignore_ascii_case(spec_id))
            || (map.is_none()
                && (trimmed == "00"
                    || trimmed.eq_ignore_ascii_case(effort_slug)
                    || trimmed.eq_ignore_ascii_case(base)))
        {
            return Some(canonical);
        }
    }
    if let Some(map) = map {
        let map_id = map
            .frontmatter
            .get("id")
            .map(|value| value.trim())
            .unwrap_or("");
        if trimmed.eq_ignore_ascii_case(effort_slug)
            || trimmed.eq_ignore_ascii_case(&map.path)
            || (!map_id.is_empty() && trimmed.eq_ignore_ascii_case(map_id))
            || (spec.is_none() && trimmed == "00")
        {
            return Some(effort_slug.to_string());
        }
    }
    Some(trimmed)
}

fn issues_for_effort(
    workspace: &Workspace,
    effort_slug: &str,
    effort_path: &Path,
    map: Option<&Document>,
    spec: Option<&Document>,
) -> (Vec<RawIssue>, Vec<String>) {
    let mut warnings = Vec::new();
    let issues_dir = effort_path.join("issues");
    let mut paths = Vec::new();
    if issues_dir.is_dir() {
        match fs::read_dir(&issues_dir) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') || !name.ends_with(".md") || !path.is_file() {
                        continue;
                    }
                    paths.push(path);
                }
            }
            Err(error) => {
                warnings.push(format!("读取 {} 失败：{error}", display_path(&issues_dir)))
            }
        }
    }
    paths.sort();
    let mut issues = Vec::new();
    for path in paths {
        match read_issue(workspace, effort_slug, &path) {
            Ok(mut issue) => {
                issue.summary.part_of = issue
                    .summary
                    .part_of
                    .as_deref()
                    .and_then(|raw| normalize_part_of(raw, effort_slug, map, spec));
                issues.push(issue);
            }
            Err(error) => warnings.push(format!("跳过 {}：{error}", display_path(&path))),
        }
    }
    // 解析同一 effort 内的阻塞引用。
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    for (position, issue) in issues.iter().enumerate() {
        if let Some(number) = issue.summary.number {
            index.insert(number.to_string(), position);
            index.insert(format!("{number:02}"), position);
        }
        index.insert(issue.summary.slug.to_ascii_lowercase(), position);
        if let Some(filename) = issue.file_path.file_stem().and_then(|value| value.to_str()) {
            index.insert(filename.to_string(), position);
            index.insert(filename.to_ascii_lowercase(), position);
        }
    }
    for position in 0..issues.len() {
        let refs = issues[position].summary.blocked_by.clone();
        let mut ids = Vec::new();
        for raw in refs {
            let reference = raw.trim().trim_start_matches('#');
            let lower = reference.to_ascii_lowercase();
            let target = if let Some((effort_part, rest)) = reference.rsplit_once('/') {
                if effort_part.eq_ignore_ascii_case(effort_slug) {
                    index
                        .get(rest)
                        .or_else(|| index.get(&rest.to_ascii_lowercase()))
                        .copied()
                } else {
                    None
                }
            } else {
                index
                    .get(reference)
                    .copied()
                    .or_else(|| index.get(&lower).copied())
                    .or_else(|| {
                        reference
                            .parse::<u32>()
                            .ok()
                            .and_then(|number| index.get(&number.to_string()).copied())
                    })
            };
            if let Some(target) = target {
                let id = issues[target].summary.id.clone();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        issues[position].summary.blocked_by_ids = ids;
    }
    issues.sort_by(|left, right| {
        left.summary
            .number
            .cmp(&right.summary.number)
            .then_with(|| left.summary.path.cmp(&right.summary.path))
    });
    (issues, warnings)
}

impl LocalMarkdownBackend {
    fn compute_capabilities(&self) -> Capabilities {
        if self.writable {
            Capabilities {
                read: true,
                write: true,
                comments: true,
                labels: true,
                create: true,
                blocked_by: true,
            }
        } else {
            Capabilities::read_only()
        }
    }

    fn ensure_writable(&self) -> Result<(), String> {
        if !self.writable {
            return Err(
                "deck 本地 Markdown 后端为只读（配置 read_only 或工作区不可写），不能执行写操作"
                    .to_string(),
            );
        }
        Ok(())
    }

    fn resolve_issue_id(&self, id: &str) -> Result<(EffortDir, PathBuf), String> {
        let candidate = self.workspace.resolve_relative(Path::new(id))?;
        let canonical = candidate
            .canonicalize()
            .map_err(|error| format!("读取 issue 失败：{id}（{error}）"))?;
        if !canonical.starts_with(self.workspace.root()) {
            return Err(format!("issue 路径超出工作区：{id}"));
        }
        let root = self
            .tracker_root
            .canonicalize()
            .map_err(|error| format!("本地 tracker 目录不可用：{error}"))?;
        if !canonical.starts_with(&root) {
            return Err(format!("issue 不在本地 tracker 目录内：{id}"));
        }
        if canonical.extension().and_then(|value| value.to_str()) != Some("md") {
            return Err(format!("issue 必须是 .md 文件：{id}"));
        }
        let relative_issue = canonical
            .strip_prefix(&root)
            .map_err(|_| format!("issue 不在本地 tracker 目录内：{id}"))?;
        let components: Vec<String> = relative_issue
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect();
        let (effort_slug, effort_path) =
            if components.len() >= 2 && components[components.len() - 2] == "issues" {
                let effort_parts = &components[..components.len() - 2];
                if effort_parts.is_empty() {
                    let slug = root
                        .file_name()
                        .and_then(|value| value.to_str())
                        .unwrap_or("effort")
                        .to_string();
                    (slug, root.clone())
                } else {
                    let mut effort_path = root.clone();
                    for part in effort_parts {
                        effort_path.push(part);
                    }
                    (effort_parts.join("/"), effort_path)
                }
            } else {
                return Err(format!("issue 必须位于 <effort>/issues/ 下：{id}"));
            };
        let effort = EffortDir {
            slug: effort_slug,
            path: effort_path,
        };
        let issues_dir = effort.path.join("issues");
        if !issues_dir.is_dir() {
            return Err(format!("effort 的 issues 目录不存在：{id}"));
        }
        Ok((effort, canonical))
    }

    fn issue_detail_from_path(
        &self,
        effort: &EffortDir,
        path: &Path,
    ) -> Result<IssueDetail, String> {
        let map = read_document(&self.workspace, &effort.path.join("map.md"))
            .ok()
            .flatten();
        let spec = read_document(&self.workspace, &effort.path.join("spec.md"))
            .ok()
            .flatten();
        let (issues, _) = issues_for_effort(
            &self.workspace,
            &effort.slug,
            &effort.path,
            map.as_ref(),
            spec.as_ref(),
        );
        let raw = issues
            .into_iter()
            .find(|issue| issue.file_path == path)
            .ok_or_else(|| {
                format!(
                    "issue 不在 effort {} 中：{}",
                    effort.slug,
                    display_path(path)
                )
            })?;
        Ok(IssueDetail {
            summary: raw.summary,
            body: raw.parsed.body,
            frontmatter: raw.parsed.frontmatter,
            comments: raw.parsed.comments,
        })
    }

    fn refreshed_issue(&self, id: &str) -> Result<IssueSummary, String> {
        let detail = self.issue_detail(id)?;
        Ok(detail.summary)
    }

    fn find_effort(&self, slug: &str) -> Result<EffortDir, String> {
        if slug.trim().is_empty() {
            return Err("effort 不能为空".to_string());
        }
        effort_dirs(&self.workspace, &self.tracker_root)?
            .into_iter()
            .find(|effort| effort.slug == slug)
            .ok_or_else(|| format!("effort 不存在：{slug}"))
    }
}

fn quote_yaml(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn validate_text(value: &str, field: &str, max_chars: usize) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max_chars {
        return Err(format!("{field} 必须为 1..={max_chars} 个字符"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!("{field} 不能包含控制字符"));
    }
    Ok(trimmed.to_string())
}

fn validate_body(body: &str) -> Result<String, String> {
    if body.len() > MAX_BODY_BYTES {
        return Err(format!("正文过大（上限 {MAX_BODY_BYTES} 字节）"));
    }
    if body.contains('\u{0}') {
        return Err("正文不能包含 NUL".to_string());
    }
    Ok(body.to_string())
}

fn validate_labels(labels: &[String]) -> Result<Vec<String>, String> {
    let mut output = Vec::new();
    let mut seen = BTreeSet::new();
    for label in labels {
        let label = validate_text(label, "label", MAX_LABEL_CHARS)?;
        if label
            .chars()
            .any(|ch| matches!(ch, ',' | ';' | '"' | '\'' | '[' | ']') || ch.is_whitespace())
        {
            return Err(format!("label 含非法分隔或空白：{label}"));
        }
        if seen.insert(label.clone()) {
            output.push(label);
        }
    }
    Ok(output)
}

fn validate_refs(refs: &[String]) -> Result<Vec<String>, String> {
    let mut output = Vec::new();
    for raw in refs {
        let trimmed = raw.trim().trim_start_matches('#');
        let trimmed = trimmed.strip_suffix(".md").unwrap_or(trimmed);
        if trimmed.is_empty() || trimmed.chars().count() > MAX_REF_CHARS {
            return Err(format!("blockedBy 引用不合法：{raw}"));
        }
        if trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
        {
            return Err(format!("blockedBy 引用不能包含空白或控制字符：{raw}"));
        }
        if !output.contains(&trimmed.to_string()) {
            output.push(trimmed.to_string());
        }
    }
    Ok(output)
}

fn validate_effort_slug(slug: &str) -> Result<String, String> {
    let trimmed = slug.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || trimmed.chars().any(char::is_control)
    {
        return Err(format!("effort 名称不合法：{slug}"));
    }
    Ok(trimmed.to_string())
}

fn slugify(title: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in title.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "issue".to_string()
    } else {
        slug.chars()
            .take(60)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string()
    }
}

impl TrackerBackend for LocalMarkdownBackend {
    fn id(&self) -> &'static str {
        "local-markdown"
    }

    fn workspace(&self) -> String {
        self.workspace.display()
    }

    fn snapshot(&self) -> Result<Snapshot, String> {
        let mut warnings = Vec::new();
        let efforts_dirs = effort_dirs(&self.workspace, &self.tracker_root)?;
        if efforts_dirs.is_empty() {
            warnings.push(format!(
                "未找到本地 Markdown tracker 目录：{}",
                tracker_root_relative(&self.workspace, &self.tracker_root)
            ));
        }
        let mut efforts = Vec::new();
        for effort_dir in efforts_dirs {
            let map = match read_document(&self.workspace, &effort_dir.path.join("map.md")) {
                Ok(doc) => doc,
                Err(error) => {
                    warnings.push(format!("读取 {} 失败：{error}", effort_dir.slug));
                    None
                }
            };
            let spec = match read_document(&self.workspace, &effort_dir.path.join("spec.md")) {
                Ok(doc) => doc,
                Err(error) => {
                    warnings.push(format!("读取 {} 失败：{error}", effort_dir.slug));
                    None
                }
            };
            let (issues, issue_warnings) = issues_for_effort(
                &self.workspace,
                &effort_dir.slug,
                &effort_dir.path,
                map.as_ref(),
                spec.as_ref(),
            );
            warnings.extend(issue_warnings);
            let title = map
                .as_ref()
                .map(|doc| doc.title.clone())
                .or_else(|| spec.as_ref().map(|doc| doc.title.clone()))
                .unwrap_or_else(|| effort_dir.slug.clone());
            let path = self
                .workspace
                .relative(&effort_dir.path)
                .unwrap_or_else(|_| effort_dir.slug.clone());
            efforts.push(Effort {
                slug: effort_dir.slug,
                title,
                path: path.clone(),
                open: OpenInfo::folder(path),
                map,
                spec,
                issues: issues.into_iter().map(|issue| issue.summary).collect(),
            });
        }
        Ok(Snapshot {
            backend: self.id().to_string(),
            workspace: self.workspace.display(),
            tracker_root: tracker_root_relative(&self.workspace, &self.tracker_root),
            writable: self.writable,
            capabilities: self.compute_capabilities(),
            efforts,
            pagination: None,
            warnings,
        })
    }

    fn issue_detail(&self, id: &str) -> Result<IssueDetail, String> {
        let (effort, path) = self.resolve_issue_id(id)?;
        self.issue_detail_from_path(&effort, &path)
    }

    fn map_tickets(&self, effort_slug: &str) -> Result<MapView, String> {
        let effort = self.find_effort(effort_slug)?;
        let map = read_document(&self.workspace, &effort.path.join("map.md"))?;
        let spec = read_document(&self.workspace, &effort.path.join("spec.md"))?;
        let (raw_issues, _) = issues_for_effort(
            &self.workspace,
            &effort.slug,
            &effort.path,
            map.as_ref(),
            spec.as_ref(),
        );
        let open_by_id: BTreeMap<String, bool> = raw_issues
            .iter()
            .map(|issue| (issue.summary.id.clone(), issue.summary.is_open))
            .collect();
        let mut edges = Vec::new();
        for issue in &raw_issues {
            for blocker in &issue.summary.blocked_by_ids {
                edges.push(BlockEdge {
                    from: issue.summary.id.clone(),
                    to: blocker.clone(),
                    blocker_open: open_by_id.get(blocker).copied(),
                });
            }
        }
        let title = map
            .as_ref()
            .map(|doc| doc.title.clone())
            .or_else(|| spec.as_ref().map(|doc| doc.title.clone()))
            .unwrap_or_else(|| effort.slug.clone());
        Ok(MapView {
            effort: effort.slug,
            title,
            map,
            spec,
            tickets: raw_issues.into_iter().map(|issue| issue.summary).collect(),
            edges,
        })
    }

    fn issue_create(&self, request: &IssueCreate) -> Result<IssueSummary, String> {
        self.ensure_writable()?;
        let requested_effort = request.effort.trim();
        if requested_effort.is_empty() {
            return Err(format!("effort 名称不合法：{}", request.effort));
        }
        let existing_effort = effort_dirs(&self.workspace, &self.tracker_root)?
            .into_iter()
            .find(|effort| effort.slug == requested_effort);
        let title = validate_text(&request.title, "title", MAX_TITLE_CHARS)?;
        let body = match &request.body {
            Some(body) => validate_body(body)?,
            None => String::new(),
        };
        let labels = validate_labels(&request.labels)?;
        let blocked_by = validate_refs(&request.blocked_by)?;
        let status = match &request.status {
            Some(status) => validate_text(status, "status", 64)?,
            None => "open".to_string(),
        };
        let issue_type = match &request.issue_type {
            Some(value) if !value.trim().is_empty() => Some(validate_text(value, "type", 64)?),
            _ => None,
        };
        let raw_part_of = match &request.part_of {
            Some(value) if !value.trim().is_empty() => Some(validate_text(value, "partOf", 128)?),
            _ => None,
        };
        let effort_slug_resolved = match &existing_effort {
            Some(effort) => effort.slug.clone(),
            None => validate_effort_slug(&request.effort)?,
        };
        let effort_path = if let Some(effort) = existing_effort {
            effort.path
        } else {
            let effort_slug = effort_slug_resolved.clone();
            // 单 effort 布局：tracker_root 自身有 issues 目录且名称匹配时直接写根部。
            let root_is_effort = has_effort_markers(&self.tracker_root);
            let root_slug = self
                .tracker_root
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            if root_is_effort && root_slug == effort_slug {
                self.tracker_root.clone()
            } else {
                self.tracker_root.join(&effort_slug)
            }
        };
        let map_doc = read_document(&self.workspace, &effort_path.join("map.md"))
            .ok()
            .flatten();
        let spec_doc = read_document(&self.workspace, &effort_path.join("spec.md"))
            .ok()
            .flatten();
        let part_of = raw_part_of.and_then(|raw| {
            normalize_part_of(
                &raw,
                &effort_slug_resolved,
                map_doc.as_ref(),
                spec_doc.as_ref(),
            )
        });
        let issues_dir = effort_path.join("issues");
        fs::create_dir_all(&issues_dir)
            .map_err(|error| format!("创建 issues 目录失败：{error}"))?;
        let canonical_issues = issues_dir
            .canonicalize()
            .map_err(|error| format!("解析 issues 目录失败：{error}"))?;
        if !canonical_issues.starts_with(self.workspace.root()) {
            return Err("issues 目录超出工作区".to_string());
        }
        let max_issue_number = |dir: &Path| -> u32 {
            let mut max = 0_u32;
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !name.ends_with(".md") || name.starts_with('.') {
                        continue;
                    }
                    let (number, _) = parse_issue_filename(&name);
                    if let Some(number) = number {
                        max = max.max(number);
                    }
                }
            }
            max
        };
        // 每个 tracker 内全局递增：跨该 tracker 下所有 effort 的 issues 目录取最大编号。
        // 新建 effort 的 issues 目录刚创建时也纳入扫描；旧数据的 per-effort 重号保留不迁移。
        let mut max_number = 0_u32;
        for effort in effort_dirs(&self.workspace, &self.tracker_root)? {
            max_number = max_number.max(max_issue_number(&effort.path.join("issues")));
        }
        max_number = max_number.max(max_issue_number(&canonical_issues));
        let number = max_number.saturating_add(1);
        let slug = slugify(&title);
        let stem = format!("{number:02}-{slug}");
        let target = canonical_issues.join(format!("{stem}.md"));
        if target.exists() {
            return Err(format!("目标 issue 已存在：{}", display_path(&target)));
        }
        let mut text = new_issue_text(
            &stem,
            &title,
            if body.trim().is_empty() {
                None
            } else {
                Some(&body)
            },
            &status,
            issue_type.as_deref(),
            &labels,
            &blocked_by,
            part_of.as_deref(),
            None,
        );
        let assignees = validate_refs(&request.assignees)?;
        if !assignees.is_empty() {
            text = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "assignees",
                    label: "Assignees",
                    value: Some(FieldValue::List(assignees)),
                }],
            );
        }
        self.workspace.write_atomic(&target, &text)?;
        let relative = self.workspace.relative(&target)?;
        self.refreshed_issue(&relative)
    }

    fn issue_update(&self, request: &IssueUpdate) -> Result<IssueDetail, String> {
        self.ensure_writable()?;
        let (effort, path) = self.resolve_issue_id(&request.id)?;
        let (_, existing_text) = self.workspace.read_existing(&path)?;
        let mut updates = Vec::new();
        if let Some(title) = &request.title {
            let title = validate_text(title, "title", MAX_TITLE_CHARS)?;
            updates.push(FieldUpdate {
                key: "title",
                label: "Title",
                value: Some(FieldValue::Text(title)),
            });
        }
        if let Some(status) = &request.status {
            let status = validate_text(status, "status", 64)?;
            updates.push(FieldUpdate {
                key: "status",
                label: "Status",
                value: Some(FieldValue::Text(status)),
            });
        }
        if let Some(labels) = &request.labels {
            let labels = validate_labels(labels)?;
            updates.push(FieldUpdate {
                key: "labels",
                label: "Labels",
                value: Some(FieldValue::List(labels)),
            });
        }
        if let Some(blocked_by) = &request.blocked_by {
            let refs = validate_refs(blocked_by)?;
            updates.push(FieldUpdate {
                key: "blocked_by",
                label: "Blocked by",
                value: Some(FieldValue::List(refs)),
            });
        }
        if let Some(issue_type) = &request.issue_type {
            let issue_type = validate_text(issue_type, "type", 64)?;
            updates.push(FieldUpdate {
                key: "type",
                label: "Type",
                value: Some(FieldValue::Text(issue_type)),
            });
        }
        if let Some(part_of) = &request.part_of {
            let part_of = validate_text(part_of, "partOf", 128)?;
            let map_doc = read_document(&self.workspace, &effort.path.join("map.md"))
                .ok()
                .flatten();
            let spec_doc = read_document(&self.workspace, &effort.path.join("spec.md"))
                .ok()
                .flatten();
            let normalized =
                normalize_part_of(&part_of, &effort.slug, map_doc.as_ref(), spec_doc.as_ref())
                    .unwrap_or(part_of);
            updates.push(FieldUpdate {
                key: "part_of",
                label: "Part of",
                value: Some(FieldValue::Text(normalized)),
            });
        }
        if updates.is_empty() {
            return self.issue_detail_from_path(&effort, &path);
        }
        let updated = apply_metadata(&existing_text, &updates);
        self.workspace.write_atomic(&path, &updated)?;
        self.issue_detail_from_path(&effort, &path)
    }

    fn create_document(&self, request: &DocumentCreate) -> Result<Document, String> {
        self.ensure_writable()?;
        let kind = request.kind.trim().to_ascii_lowercase();
        if kind != "map" && kind != "spec" {
            return Err(format!("文档类型只认 map 或 spec：{}", request.kind));
        }
        let effort = validate_effort_slug(&request.effort)?;
        let title = validate_text(&request.title, "title", MAX_TITLE_CHARS)?;
        let labels = validate_labels(&request.labels)?;
        let file = if kind == "map" { "map.md" } else { "spec.md" };
        let target = self.tracker_root.join(&effort).join(file);
        let workspace_relative = PathBuf::from(self.workspace.relative(&target)?);
        if self.workspace.root().join(&workspace_relative).exists() {
            return Err(format!(
                "{} 已存在：{effort}",
                if kind == "map" { "地图" } else { "规格" }
            ));
        }
        let default_body = if kind == "map" {
            "## 目的\n\n## Notes\n\n## Decisions so far\n\n## Not yet specified\n\n## Out of scope"
        } else {
            "## 背景\n\n## 范围\n\n## 验收"
        };
        let body_text = request
            .body
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(default_body);
        let mut all_labels = Vec::new();
        if kind == "map" {
            all_labels.push("wayfinder:map".to_string());
        } else if !labels.iter().any(|label| label == "ready-for-agent") {
            all_labels.push("ready-for-agent".to_string());
        }
        all_labels.extend(labels);
        all_labels.dedup();
        let status = if kind == "map" { "active" } else { "open" };
        let text = format!(
            "---\ntitle: {}\nstatus: {}\nlabels: [{}]\n---\n\n# {}\n\n{}\n",
            quote_yaml(&title),
            status,
            all_labels
                .iter()
                .map(|label| quote_yaml(label))
                .collect::<Vec<_>>()
                .join(", "),
            title,
            body_text
        );
        self.workspace.create_dir_all(
            &workspace_relative
                .parent()
                .unwrap_or(Path::new("."))
                .join("issues"),
        )?;
        self.workspace.write_atomic(&workspace_relative, &text)?;
        read_document(&self.workspace, &target)?
            .ok_or_else(|| format!("创建 {} 后未能读回", workspace_relative.display()))
    }

    fn update_document(&self, request: &DocumentUpdate) -> Result<Document, String> {
        self.ensure_writable()?;
        let kind = request.kind.trim().to_ascii_lowercase();
        if kind != "map" && kind != "spec" {
            return Err(format!("文档类型只认 map 或 spec：{}", request.kind));
        }
        let effort = validate_effort_slug(&request.effort)?;
        let file = if kind == "map" { "map.md" } else { "spec.md" };
        let target = self.tracker_root.join(&effort).join(file);
        let (path, mut text) = self.workspace.read_existing(&target)?;
        let mut changed = false;
        if let Some(title) = &request.title {
            let title = validate_text(title, "title", MAX_TITLE_CHARS)?;
            text = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "title",
                    label: "Title",
                    value: Some(FieldValue::Text(title)),
                }],
            );
            changed = true;
        }
        if let Some(comment) = &request.comment {
            text = append_comment(&text, comment, None, Some(now_ms()));
            changed = true;
        }
        if let Some(reason) = &request.close_reason {
            if Some(reason.as_str()) != request.comment.as_deref() {
                text = append_comment(&text, reason, None, Some(now_ms()));
                changed = true;
            }
        }
        if request.close {
            text = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "status",
                    label: "Status",
                    value: Some(FieldValue::Text("closed".to_string())),
                }],
            );
            changed = true;
        }
        if let Some(body) = &request.body {
            text = replace_body(&text, body);
            changed = true;
        }
        if changed {
            self.workspace.write_atomic(&path, &text)?;
        }
        let relative = self.workspace.relative(&path)?;
        read_document(&self.workspace, &path)?.ok_or_else(|| format!("更新 {relative} 后未能读回"))
    }

    fn issue_patch(&self, request: &IssuePatch) -> Result<IssueDetail, String> {
        self.ensure_writable()?;
        let (effort, path) = self.resolve_issue_id(&request.id)?;
        let detail = self.issue_detail_from_path(&effort, &path)?;
        let (_, mut text) = self.workspace.read_existing(&path)?;
        let mut changed = false;
        if let Some(title) = &request.title {
            let title = validate_text(title, "title", MAX_TITLE_CHARS)?;
            text = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "title",
                    label: "Title",
                    value: Some(FieldValue::Text(title)),
                }],
            );
            changed = true;
        }
        if !request.add_labels.is_empty() || !request.remove_labels.is_empty() {
            let mut labels = detail.summary.labels.clone();
            labels.retain(|label| !request.remove_labels.contains(label));
            for label in &request.add_labels {
                if !labels.contains(label) {
                    labels.push(label.clone());
                }
            }
            let labels = validate_labels(&labels)?;
            text = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "labels",
                    label: "Labels",
                    value: Some(FieldValue::List(labels)),
                }],
            );
            changed = true;
        }
        if let Some(assignees) = &request.assignees {
            let assignees = validate_refs(assignees)?;
            text = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "assignees",
                    label: "Assignees",
                    value: Some(FieldValue::List(assignees)),
                }],
            );
            changed = true;
        }
        if request.close {
            text = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "status",
                    label: "Status",
                    value: Some(FieldValue::Text("closed".to_string())),
                }],
            );
            changed = true;
            if let Some(reason) = &request.close_reason {
                text = append_comment(&text, reason, None, Some(now_ms()));
                changed = true;
            }
        }
        if let Some(body) = &request.body {
            text = replace_body(&text, body);
            changed = true;
        }
        if let Some(progress) = &request.progress {
            text = add_progress(&text, progress.percent, &progress.note);
            changed = true;
        }
        if let Some(words) = &request.original_words {
            text = add_original_words(&text, &words.source, &words.text);
            changed = true;
        }
        if let Some(comment) = &request.comment {
            text = append_comment(&text, comment, None, Some(now_ms()));
            changed = true;
        }
        if changed {
            self.workspace.write_atomic(&path, &text)?;
        }
        self.issue_detail_from_path(&effort, &path)
    }

    fn initialize_tracker(&self, request: &TrackerInit) -> Result<TrackerInitResult, String> {
        self.ensure_writable()?;
        let effort = validate_effort_slug(&request.effort)?;
        let title = validate_text(&request.title, "title", MAX_TITLE_CHARS)?;
        let existing = effort_dirs(&self.workspace, &self.tracker_root)?;
        if existing.iter().any(|item| item.slug == effort) {
            return Err(format!("effort 已存在：{effort}"));
        }
        let effort_dir = self.tracker_root.join(&effort);
        if effort_dir.join("map.md").exists() || effort_dir.join("spec.md").exists() {
            return Err(format!("目标 effort 目录已有文件：{effort}"));
        }
        let quoted_title = title.replace('\\', "\\\\").replace('"', "\\\"");
        let map_text = format!(
            "---\ntitle: \"{quoted_title}\"\nstatus: active\nlabels: [wayfinder:map]\nprogress: 0\n---\n\n# {title}\n\n## 目的\n\n## Notes\n\n## Decisions so far\n\n## Not yet specified\n\n## Out of scope\n\n## 进度\n"
        );
        let spec_text = format!(
            "---\ntitle: \"{quoted_title} 规格\"\nstatus: open\nlabels: []\n---\n\n# {title} 规格\n\n## 背景\n\n## 范围\n\n## 验收\n"
        );
        self.workspace
            .write_atomic(&effort_dir.join("map.md"), &map_text)?;
        self.workspace
            .write_atomic(&effort_dir.join("spec.md"), &spec_text)?;
        self.workspace.create_dir_all(&effort_dir.join("issues"))?;
        Ok(TrackerInitResult {
            effort: effort.clone(),
            title,
            path: self.workspace.relative(&effort_dir)?,
        })
    }

    fn comment_add(&self, request: &CommentAdd) -> Result<Comment, String> {
        self.ensure_writable()?;
        let (_, path) = self.resolve_issue_id(&request.id)?;
        let (_, existing_text) = self.workspace.read_existing(&path)?;
        let body = validate_body(&request.body)?;
        if body.trim().is_empty() {
            return Err("comment body 不能为空".to_string());
        }
        let author = match &request.author {
            Some(author) => {
                let author = validate_text(author, "author", 64)?;
                if author.contains('\n') || author.contains('\r') {
                    return Err("author 不能包含换行".to_string());
                }
                Some(author)
            }
            None => None,
        };
        let updated = append_comment(&existing_text, &body, author.as_deref(), Some(now_ms()));
        self.workspace.write_atomic(&path, &updated)?;
        let (_, refreshed) = self.workspace.read_existing(&path)?;
        let parsed = parse_markdown(&refreshed, "issue");
        parsed
            .comments
            .last()
            .cloned()
            .ok_or_else(|| "评论写入后未能读回".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendRegistry;
    use crate::config::Config;
    use crate::workspace::Workspace;

    struct TempWorkspace {
        path: PathBuf,
    }

    impl TempWorkspace {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-test-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            fs::create_dir_all(&path)
                .unwrap_or_else(|error| panic!("temp workspace {}: {error}", path.display()));
            Self { path }
        }

        fn write(&self, relative: &str, text: &str) {
            let path = self.path.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent");
            }
            fs::write(path, text).expect("write fixture");
        }

        fn backend(&self, read_only: bool) -> Box<dyn TrackerBackend> {
            let request = BackendRequest {
                workspace: Workspace::open(&self.path.to_string_lossy()).expect("workspace"),
                tracker_root: None,
                read_only,
                config: crate::config::Config::default(),
            };
            open(&request).expect("backend")
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn fixture() -> TempWorkspace {
        let workspace = TempWorkspace::new("fixture");
        workspace.write(
            ".scratch/alpha/map.md",
            "---\ntitle: Alpha 地图\nstatus: active\nlabels: [wayfinder:map]\nprogress: 35\n---\n\n# Alpha 地图\n\n## Decisions so far\n\n- 已决定\n",
        );
        workspace.write(
            ".scratch/alpha/spec.md",
            "# Alpha 规格\n\nStatus: open\n\n一段规格正文。\n",
        );
        workspace.write(
            ".scratch/alpha/issues/01-first.md",
            "---\nid: 01-first\ntitle: 第一张票\nstatus: claimed\ntype: task\nlabels: [backend, api]\nblocked_by: [02]\npart_of: map\n---\n\n# 第一张票\n\n正文一。\n\n## Comments\n\n### alice\n\n先看看。\n",
        );
        workspace.write(
            ".scratch/alpha/issues/02-second.md",
            "<!-- ticket -->\n# 第二张票\n\nStatus: open\nType: research\nLabels: frontend\nBlocked by: #01\nPart of: alpha\n\n## 目的\n\n正文二。\n",
        );
        workspace.write(
            ".scratch/alpha/issues/03-done.md",
            "---\ntitle: 已完成票\nstatus: resolved\nlabels: [done]\n---\n\n正文三。\n",
        );
        workspace.write(".scratch/alpha/notes.txt", "not an issue");
        workspace.write(".scratch/beta/spec.md", "# Beta 规格\n");
        workspace
    }

    #[test]
    fn snapshot_reads_maps_specs_issues_and_top_line_metadata() {
        let workspace = fixture();
        let backend = workspace.backend(false);
        assert_eq!(backend.id(), "local-markdown");
        let snapshot = backend.snapshot().expect("snapshot");
        assert_eq!(snapshot.backend, "local-markdown");
        assert_eq!(snapshot.tracker_root, ".scratch");
        assert!(snapshot.writable);
        assert_eq!(snapshot.efforts.len(), 2);
        let alpha = snapshot
            .efforts
            .iter()
            .find(|e| e.slug == "alpha")
            .expect("alpha");
        assert_eq!(alpha.title, "Alpha 地图");
        assert_eq!(alpha.map.as_ref().unwrap().progress, Some(35));
        assert_eq!(alpha.spec.as_ref().unwrap().status.as_deref(), Some("open"));
        assert_eq!(alpha.issues.len(), 3);
        let first = &alpha.issues[0];
        assert_eq!(first.number, Some(1));
        assert_eq!(first.title, "第一张票");
        assert_eq!(first.status.as_deref(), Some("claimed"));
        assert!(first.is_open);
        assert_eq!(first.labels, vec!["backend", "api"]);
        assert_eq!(first.blocked_by, vec!["02"]);
        assert_eq!(
            first.blocked_by_ids,
            vec![".scratch/alpha/issues/02-second.md"]
        );
        assert!(first.created_at.is_some());
        assert!(first.updated_at.is_some());
        assert_eq!(first.comments_count, 1);
        assert_eq!(
            first.open.path.as_deref(),
            Some(".scratch/alpha/issues/01-first.md")
        );
        let second = &alpha.issues[1];
        assert_eq!(second.title, "第二张票");
        assert_eq!(second.issue_type.as_deref(), Some("research"));
        assert_eq!(second.labels, vec!["frontend"]);
        assert_eq!(second.part_of.as_deref(), Some("alpha"));
        assert!(!alpha.issues[2].is_open);
    }

    #[test]
    fn snapshot_resolves_dsh_md_v1_blocked_edges() {
        let workspace = TempWorkspace::new("dsh-md-v1");
        workspace.write(
            ".scratch/feature/spec.md",
            "<!-- DSH-FORMAT: md-v1 -->\n<!-- DSH-TITLE: 功能规格 -->\n<!-- DSH-STATUS: ready-for-agent -->\n<!-- DSH-LABELS: ready-for-agent -->\n# 功能规格\n\n## 目的\n\n正文。\n",
        );
        workspace.write(
            ".scratch/feature/issues/01-first.md",
            "<!-- DSH-FORMAT: md-v1 -->\n<!-- DSH-PARENT: 00 -->\n<!-- DSH-LABELS: ready-for-agent -->\n<!-- DSH-BLOCKED-BY: None -->\n# 01: 第一张\n\n**What to build:** 优先级：P0\n\n**Blocked by:** None (can start immediately)\n\n**Status:** resolved\n\n## 目的\n\n正文一。\n",
        );
        workspace.write(
            ".scratch/feature/issues/02-second.md",
            "<!-- DSH-FORMAT: md-v1 -->\n<!-- DSH-PARENT: 00 -->\n<!-- DSH-LABELS: ready-for-agent -->\n<!-- DSH-BLOCKED-BY: 01 -->\n# 02: 第二张\n\n**What to build:** 优先级：P0\n\n**Blocked by:** #01\n\n**Status:** ready-for-agent\n\n## 目的\n\n正文二。\n",
        );
        let backend = workspace.backend(false);
        let snapshot = backend.snapshot().expect("snapshot");
        let feature = snapshot
            .efforts
            .iter()
            .find(|effort| effort.slug == "feature")
            .expect("feature");
        assert_eq!(feature.spec.as_ref().unwrap().title, "功能规格");
        assert_eq!(feature.issues.len(), 2);
        let first = &feature.issues[0];
        assert_eq!(first.status.as_deref(), Some("resolved"));
        assert!(!first.is_open);
        assert_eq!(first.labels, vec!["ready-for-agent"]);
        let second = &feature.issues[1];
        assert_eq!(second.status.as_deref(), Some("ready-for-agent"));
        assert_eq!(second.blocked_by, vec!["01"]);
        assert_eq!(
            second.blocked_by_ids,
            vec![".scratch/feature/issues/01-first.md"]
        );
        assert_eq!(second.part_of.as_deref(), Some("feature/spec"));
    }

    #[test]
    fn snapshot_discovers_spec_in_nested_requirement_directory() {
        let workspace = TempWorkspace::new("nested-requirement");
        workspace.write(
            ".scratch/pdf-edit/spec.md",
            "# PDF 编辑第一版\n\nStatus: closed\n",
        );
        workspace.write(
            ".scratch/pdf-edit/issues/01-first.md",
            "# 第一版实施票\n\nStatus: closed\n",
        );
        workspace.write(
            ".scratch/pdf-edit/zh-font-edit/spec.md",
            "# 中文文字字体路径\n\nStatus: open\n",
        );
        workspace.write(
            ".scratch/pdf-edit/zh-font-edit/sample/notes.txt",
            "不是需求目录",
        );
        let backend = workspace.backend(false);
        let snapshot = backend.snapshot().expect("snapshot");
        let nested = snapshot
            .efforts
            .iter()
            .find(|effort| effort.slug == "pdf-edit/zh-font-edit")
            .expect("嵌套目录应被识别为独立需求");
        assert_eq!(
            nested.spec.as_ref().expect("spec").title,
            "中文文字字体路径"
        );
        assert!(nested.issues.is_empty());
    }

    #[test]
    fn local_markdown_resolves_spec_aliases_and_canonicalizes_part_of() {
        let workspace = TempWorkspace::new("spec-alias-merge");
        workspace.write(
            ".scratch/pdf-edit/zh-font-edit/spec.md",
            "---\nid: zh-font-edit/spec\ntitle: 中文规格\nstatus: open\n---\n\n# 中文规格\n",
        );
        workspace.write(
            ".scratch/pdf-edit/zh-font-edit/issues/01-handwritten.md",
            "---\nid: 01-handwritten\ntitle: 手写票\nstatus: open\npart_of: zh-font-edit/spec\n---\n\n# 手写票\n",
        );
        let backend = workspace.backend(false);
        let snapshot = backend.snapshot().expect("snapshot");
        let nested = snapshot
            .efforts
            .iter()
            .find(|effort| effort.slug == "pdf-edit/zh-font-edit")
            .expect("nested effort");
        assert_eq!(
            nested.issues[0].part_of.as_deref(),
            Some("pdf-edit/zh-font-edit/spec")
        );
        let detail = backend.issue_detail(&nested.issues[0].id).expect("detail");
        assert_eq!(
            detail.summary.part_of.as_deref(),
            Some("pdf-edit/zh-font-edit/spec")
        );
        let created = backend
            .issue_create(&IssueCreate {
                effort: "pdf-edit/zh-font-edit".into(),
                title: "新票".into(),
                part_of: Some("zh-font-edit/spec".into()),
                ..IssueCreate::default()
            })
            .expect("create");
        assert_eq!(
            created.part_of.as_deref(),
            Some("pdf-edit/zh-font-edit/spec")
        );
        let text = fs::read_to_string(workspace.path.join(&created.id)).expect("ticket file");
        assert!(
            text.contains("part_of: pdf-edit/zh-font-edit/spec")
                || text.contains("part_of: \"pdf-edit/zh-font-edit/spec\""),
            "{text}"
        );
    }

    #[test]
    fn nested_requirement_supports_ticket_create_update_and_comments() {
        let workspace = TempWorkspace::new("nested-requirement-write");
        workspace.write(
            ".scratch/pdf-edit/spec.md",
            "# PDF 编辑第一版\n\nStatus: closed\n",
        );
        workspace.write(
            ".scratch/pdf-edit/zh-font-edit/spec.md",
            "# 中文文字字体路径\n\nStatus: open\n",
        );
        let backend = workspace.backend(false);
        let created = backend
            .issue_create(&IssueCreate {
                effort: "pdf-edit/zh-font-edit".into(),
                title: "接入内置 CJK 字体".into(),
                labels: vec!["ready-for-agent".into()],
                ..IssueCreate::default()
            })
            .expect("nested issue_create");
        assert!(created
            .id
            .starts_with(".scratch/pdf-edit/zh-font-edit/issues/01-"));
        assert_eq!(created.effort, "pdf-edit/zh-font-edit");
        assert!(workspace
            .path
            .join(".scratch/pdf-edit/zh-font-edit/issues")
            .join(created.id.rsplit('/').next().unwrap())
            .is_file());

        let view = backend
            .map_tickets("pdf-edit/zh-font-edit")
            .expect("nested map_tickets");
        assert_eq!(view.title, "中文文字字体路径");
        assert_eq!(view.tickets.len(), 1);
        assert_eq!(view.tickets[0].id, created.id);

        let updated = backend
            .issue_update(&IssueUpdate {
                id: created.id.clone(),
                status: Some("done".into()),
                ..IssueUpdate::default()
            })
            .expect("nested issue_update");
        assert!(!updated.summary.is_open);

        backend
            .comment_add(&CommentAdd {
                id: created.id.clone(),
                body: "嵌套需求评论".into(),
                author: Some("alice".into()),
            })
            .expect("nested comment_add");
        assert_eq!(
            backend
                .issue_detail(&created.id)
                .expect("nested detail")
                .comments
                .len(),
            1
        );

        let error = backend
            .issue_create(&IssueCreate {
                effort: "pdf-edit/../escape".into(),
                title: "不能越界".into(),
                ..IssueCreate::default()
            })
            .expect_err("nested traversal must be rejected");
        assert!(error.contains("effort 名称不合法"), "{error}");
    }

    #[test]
    fn detail_comments_and_map_tickets_include_block_edges() {
        let workspace = fixture();
        let backend = workspace.backend(false);
        let detail = backend
            .issue_detail(".scratch/alpha/issues/01-first.md")
            .expect("detail");
        assert_eq!(detail.body, "正文一。");
        assert_eq!(detail.comments.len(), 1);
        assert_eq!(detail.comments[0].author.as_deref(), Some("alice"));
        assert_eq!(detail.comments[0].body, "先看看。");
        let comments = backend
            .issue_comments(".scratch/alpha/issues/01-first.md")
            .expect("comments");
        assert_eq!(comments.comments.len(), 1);
        let view = backend.map_tickets("alpha").expect("map");
        assert_eq!(view.effort, "alpha");
        assert_eq!(view.tickets.len(), 3);
        assert_eq!(view.edges.len(), 2);
        let edge = view
            .edges
            .iter()
            .find(|edge| edge.from.ends_with("01-first.md"))
            .expect("edge 01 -> 02");
        assert_eq!(edge.to, ".scratch/alpha/issues/02-second.md");
        assert_eq!(edge.blocker_open, Some(true));
        assert!(backend.map_tickets("missing").is_err());
    }

    #[test]
    fn issue_numbers_increment_across_efforts_within_one_tracker() {
        let workspace = fixture();
        workspace.write(
            ".scratch/beta/issues/07-beta-existing.md",
            "---\ntitle: Beta 已有票\nstatus: open\n---\n\n正文。\n",
        );
        let backend = workspace.backend(false);
        let created = backend
            .issue_create(&IssueCreate {
                effort: "alpha".into(),
                title: "跨需求新票".into(),
                body: None,
                labels: vec![],
                assignees: vec![],
                issue_type: None,
                blocked_by: vec![],
                status: None,
                part_of: None,
            })
            .expect("create");
        assert_eq!(created.number, Some(8));
        assert!(created.id.ends_with("08-issue.md"), "{}", created.id);
        let other = backend
            .issue_create(&IssueCreate {
                effort: "beta".into(),
                title: "Beta 下一张".into(),
                body: None,
                labels: vec![],
                assignees: vec![],
                issue_type: None,
                blocked_by: vec![],
                status: None,
                part_of: None,
            })
            .expect("create");
        assert_eq!(other.number, Some(9));
    }

    #[test]
    fn markdown_writes_are_atomic_and_read_only_mode_degrades() {
        let workspace = fixture();
        let backend = workspace.backend(false);
        let created = backend
            .issue_create(&IssueCreate {
                effort: "alpha".into(),
                title: "新票：支持写入".into(),
                body: Some("正文内容".into()),
                labels: vec!["ui".into()],
                assignees: vec![],
                issue_type: Some("task".into()),
                blocked_by: vec!["01".into()],
                status: Some("open".into()),
                part_of: Some("map".into()),
            })
            .expect("create");
        assert_eq!(created.number, Some(4));
        assert_eq!(created.title, "新票：支持写入");
        assert!(created.id.ends_with("04-issue.md"), "{}", created.id);
        assert!(created
            .blocked_by_ids
            .iter()
            .any(|id| id.ends_with("01-first.md")));
        assert!(!workspace
            .path
            .join(".scratch/alpha/issues")
            .read_dir()
            .unwrap()
            .any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains(".tmp")
            }));

        let updated = backend
            .issue_update(&IssueUpdate {
                id: created.id.clone(),
                title: None,
                status: Some("done".into()),
                labels: Some(vec!["done".into()]),
                blocked_by: Some(vec![]),
                issue_type: None,
                part_of: None,
            })
            .expect("update");
        assert_eq!(updated.summary.status.as_deref(), Some("done"));
        assert!(!updated.summary.is_open);
        assert_eq!(updated.summary.labels, vec!["done"]);
        assert!(updated.summary.blocked_by.is_empty());

        let comment = backend
            .comment_add(&CommentAdd {
                id: created.id.clone(),
                body: "写一条评论".into(),
                author: Some("bob".into()),
            })
            .expect("comment");
        assert_eq!(comment.author.as_deref(), Some("bob"));
        assert_eq!(
            backend
                .issue_detail(&created.id)
                .expect("detail")
                .comments
                .len(),
            1
        );

        let readonly = workspace.backend(true);
        let snapshot = readonly.snapshot().expect("snapshot");
        assert!(!snapshot.writable);
        assert!(!snapshot.capabilities.write);
        assert!(!snapshot.capabilities.comments);
        assert!(!snapshot.capabilities.create);
        let error = readonly
            .issue_create(&IssueCreate {
                effort: "alpha".into(),
                title: "不能写".into(),
                ..IssueCreate::default()
            })
            .expect_err("readonly");
        assert!(error.contains("只读"), "{error}");
        let error = readonly
            .issue_update(&IssueUpdate {
                id: created.id,
                status: Some("open".into()),
                ..IssueUpdate::default()
            })
            .expect_err("readonly");
        assert!(error.contains("只读"), "{error}");
        let error = readonly
            .comment_add(&CommentAdd {
                id: ".scratch/alpha/issues/01-first.md".into(),
                body: "x".into(),
                author: None,
            })
            .expect_err("readonly");
        assert!(error.contains("只读"), "{error}");
    }

    #[test]
    fn top_line_update_preserves_comments_and_sections() {
        let workspace = fixture();
        let backend = workspace.backend(false);
        let updated = backend
            .issue_update(&IssueUpdate {
                id: ".scratch/alpha/issues/02-second.md".into(),
                status: Some("resolved".into()),
                labels: Some(vec!["frontend".into(), "done".into()]),
                blocked_by: Some(vec!["03".into()]),
                ..IssueUpdate::default()
            })
            .expect("update");
        assert_eq!(updated.summary.status.as_deref(), Some("resolved"));
        assert_eq!(updated.summary.labels, vec!["frontend", "done"]);
        assert!(updated
            .summary
            .blocked_by_ids
            .iter()
            .any(|id| id.ends_with("03-done.md")));
        assert!(updated.body.contains("正文二。"));

        let comment = backend
            .comment_add(&CommentAdd {
                id: ".scratch/alpha/issues/02-second.md".into(),
                body: "补充评论".into(),
                author: None,
            })
            .expect("comment");
        assert_eq!(comment.body, "补充评论");
        let detail = backend
            .issue_detail(".scratch/alpha/issues/02-second.md")
            .expect("detail");
        assert_eq!(detail.comments.len(), 1);
        assert!(detail.body.contains("正文二。"));
    }

    #[test]
    fn initializes_tracker_skeleton_and_respects_readonly() {
        let workspace = TempWorkspace::new("init");
        let backend = workspace.backend(false);
        assert!(backend.snapshot().expect("empty").efforts.is_empty());
        let created = backend
            .initialize_tracker(&TrackerInit {
                effort: "alpha".into(),
                title: "Alpha 地图".into(),
            })
            .expect("init");
        assert_eq!(created.effort, "alpha");
        assert_eq!(created.path, ".scratch/alpha");
        let snapshot = backend.snapshot().expect("snapshot");
        assert_eq!(snapshot.efforts.len(), 1);
        let effort = &snapshot.efforts[0];
        assert_eq!(effort.slug, "alpha");
        assert_eq!(effort.title, "Alpha 地图");
        assert_eq!(
            effort.map.as_ref().unwrap().status.as_deref(),
            Some("active")
        );
        assert_eq!(effort.map.as_ref().unwrap().progress, Some(0));
        assert!(effort.spec.is_some());
        assert!(effort.issues.is_empty());
        assert!(workspace.path.join(".scratch/alpha/issues").is_dir());
        let error = backend
            .initialize_tracker(&TrackerInit {
                effort: "alpha".into(),
                title: "重复".into(),
            })
            .expect_err("existing effort");
        assert!(error.contains("已存在"), "{error}");
        let readonly = workspace.backend(true);
        let error = readonly
            .initialize_tracker(&TrackerInit {
                effort: "beta".into(),
                title: "只读".into(),
            })
            .expect_err("readonly");
        assert!(error.contains("只读"), "{error}");
    }

    #[test]
    fn rejects_unsafe_paths_and_invalid_arguments() {
        let workspace = fixture();
        workspace.write("outside.md", "# outside\n");
        let backend = workspace.backend(false);
        assert!(backend.issue_detail("outside.md").is_err());
        assert!(backend.issue_detail("../outside.md").is_err());
        assert!(backend.issue_detail(".scratch/alpha/map.md").is_err());
        assert!(backend
            .issue_create(&IssueCreate {
                effort: "../escape".into(),
                title: "x".into(),
                ..IssueCreate::default()
            })
            .is_err());
        assert!(backend
            .issue_create(&IssueCreate {
                effort: "alpha".into(),
                title: "x".into(),
                labels: vec!["a,b".into()],
                ..IssueCreate::default()
            })
            .is_err());
        assert!(backend
            .issue_create(&IssueCreate {
                effort: "alpha".into(),
                title: "多行\n标题".into(),
                ..IssueCreate::default()
            })
            .is_err());
    }

    #[test]
    fn tracker_root_can_be_declared_in_docs() {
        let workspace = TempWorkspace::new("docs-declared");
        workspace.write(
            "docs/agents/issue-tracker.md",
            "# Issue tracker: Local Markdown\n\nIssues and specs live as markdown files in `.board/`.\n",
        );
        workspace.write(".board/feature/map.md", "# 声明目录地图\n\n## Notes\n");
        workspace.write(".board/feature/issues/01-one.md", "# 一\n\nStatus: open\n");
        let backend = workspace.backend(false);
        let snapshot = backend.snapshot().expect("snapshot");
        assert_eq!(snapshot.tracker_root, ".board");
        assert_eq!(snapshot.efforts.len(), 1);
        assert_eq!(snapshot.efforts[0].slug, "feature");
        assert_eq!(snapshot.efforts[0].issues.len(), 1);
    }

    #[test]
    fn backend_selection_uses_registry_priority() {
        let workspace = fixture();
        let mut config = Config::default();
        config.workspace = Some(workspace.path.clone());
        let backend = BackendRegistry::builtin()
            .select(&config, None)
            .expect("auto");
        assert_eq!(backend.id(), "local-markdown");
        config.tracker_root = Some(std::path::PathBuf::from(".missing"));
        let backend = BackendRegistry::builtin()
            .select_with_location(&config, None, Some(""))
            .expect("explicit empty override ignores config tracker_root");
        assert_eq!(backend.snapshot().expect("snapshot").efforts.len(), 2);
        let backend = BackendRegistry::builtin()
            .select_with_location(&config, None, Some(".scratch"))
            .expect("explicit tracker root");
        assert_eq!(backend.snapshot().expect("snapshot").efforts.len(), 2);
        let missing =
            BackendRegistry::builtin().select_with_location(&config, None, Some(".missing"));
        let missing = missing.expect("missing override selected");
        assert!(missing
            .snapshot()
            .expect("missing tracker snapshot")
            .efforts
            .is_empty());
        config.tracker_root = None;
        let backend = BackendRegistry::builtin()
            .select_with_options(&config, None, Some(""), Some("local-markdown"))
            .expect("explicit backend override");
        assert_eq!(backend.id(), "local-markdown");
        let error = BackendRegistry::builtin()
            .select_with_options(&config, None, Some(""), Some("missing-adapter"))
            .err()
            .expect("unknown backend override");
        assert!(error.contains("未知 deck 后端"), "{error}");
        config.backend = "missing-adapter".into();
        let error = BackendRegistry::builtin()
            .select(&config, None)
            .err()
            .expect("unknown backend");
        assert!(error.contains("未知 deck 后端"), "{error}");
    }
}
