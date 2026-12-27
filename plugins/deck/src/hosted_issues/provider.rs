//! GitHub / GitLab / Gitee 的 REST 适配：统一解析为 `RemoteIssue` 与 `Comment`。
//!
//! 平台差异收敛在这里：编号类型（Gitee 是字母数字串）、标签/认领字段名、
//! 评论作者字段、API 路径与分页。

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::domain::Comment;

use super::api::{
    IssuesApi, Provider, RemoteDraft, RemoteIssue, RemoteIssuePage, RemotePatch, ISSUE_PAGE_SIZE,
};
use super::cache::IssueCache;
use super::conventions::comment_from_api;
use super::transport::{HttpRequest, HttpTransport};

const MAX_PAGES: usize = 50;
const MAX_ERROR_CHARS: usize = 500;

pub struct HttpIssuesApi {
    provider: Provider,
    repo: String,
    token: String,
    api_base: String,
    web_base: String,
    transport: Box<dyn HttpTransport>,
    cache: Option<Arc<IssueCache>>,
}

impl HttpIssuesApi {
    pub fn new(
        provider: Provider,
        repo: String,
        token: String,
        api_base: String,
        web_base: String,
        transport: Box<dyn HttpTransport>,
    ) -> Self {
        Self {
            provider,
            repo,
            token,
            api_base,
            web_base,
            transport,
            cache: None,
        }
    }

    pub fn with_cache(mut self, cache: Arc<IssueCache>) -> Self {
        self.cache = Some(cache);
        self
    }

    fn invalidate_cache(&self) {
        if let Some(cache) = &self.cache {
            cache.invalidate_repo(self.provider, &self.api_base, &self.repo);
        }
    }

    fn repo_base(&self) -> String {
        match self.provider {
            Provider::GitHub | Provider::Gitee => {
                let segments: Vec<String> = self
                    .repo
                    .split('/')
                    .map(|segment| encode_component(segment))
                    .collect();
                format!("/repos/{}", segments.join("/"))
            }
            Provider::GitLab => format!("/projects/{}", encode_component(&self.repo)),
        }
    }

    fn auth_headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![
            ("Accept".to_string(), "application/json".to_string()),
            ("User-Agent".to_string(), "deck".to_string()),
        ];
        match self.provider {
            Provider::GitHub => {
                headers.push(("Authorization".into(), format!("Bearer {}", self.token)));
                headers.push(("X-GitHub-Api-Version".into(), "2022-11-28".to_string()));
            }
            Provider::GitLab => {
                headers.push(("PRIVATE-TOKEN".into(), self.token.clone()));
            }
            Provider::Gitee => {
                headers.push(("Authorization".into(), format!("Bearer {}", self.token)));
            }
        }
        headers
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Value, String> {
        let params: Vec<(&str, String)> = query.to_vec();
        let url = build_url(&format!("{}{}", self.api_base, path), &params);
        let response = self.transport.send(&HttpRequest {
            method: method.to_string(),
            url,
            headers: self.auth_headers(),
            body,
        })?;
        if !(200..300).contains(&response.status) {
            return Err(format!(
                "{} API 返回 HTTP {}：{}",
                self.provider.label(),
                response.status,
                extract_error(&response.body)
            ));
        }
        if response.body.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&response.body)
            .map_err(|error| format!("{} API 响应不是合法 JSON：{error}", self.provider.label()))
    }

    fn get_page(&self, path: &str, base_query: &[(&str, String)]) -> Result<Value, String> {
        self.request("GET", path, base_query, None)
    }

    fn list_issue_page(
        &self,
        page: usize,
        per_page: usize,
        open_only: bool,
        label: Option<&str>,
        refresh: bool,
    ) -> Result<RemoteIssuePage, String> {
        if page == 0 {
            return Err("page 必须是正整数".to_string());
        }
        if per_page == 0 || per_page > 100 {
            return Err("per_page 必须在 1..=100 之间".to_string());
        }
        let state = match (self.provider, open_only) {
            (Provider::GitLab, true) => "opened",
            (_, true) => "open",
            (_, false) => "all",
        };
        if !refresh {
            if let Some(cache) = &self.cache {
                if let Some(cached) = cache.get(
                    self.provider,
                    &self.api_base,
                    &self.repo,
                    state,
                    label,
                    page,
                    per_page,
                ) {
                    return Ok(cached);
                }
            }
        }
        let path = self.list_issue_path();
        let mut query: Vec<(&str, String)> = match self.provider {
            Provider::GitHub => vec![
                ("state", state.into()),
                ("sort", "updated".into()),
                ("direction", "desc".into()),
            ],
            Provider::GitLab => vec![("state", state.into()), ("scope", "all".into())],
            Provider::Gitee => vec![("state", state.into())],
        };
        if let Some(label) = label {
            query.push(("labels", label.to_string()));
        }
        if self.provider == Provider::GitLab {
            // GitLab 的 issue 列表按更新时间排序；保持稳定即可。
            query.push(("order_by", "updated_at".into()));
            query.push(("sort", "desc".into()));
        }
        query.push(("per_page", per_page.to_string()));
        query.push(("page", page.to_string()));
        let value = self.get_page(&path, &query)?;
        let Some(array) = value.as_array() else {
            return Err(format!("{} API 列表响应不是数组", self.provider.label()));
        };
        let raw_count = array.len();
        let issues = array
            .iter()
            .filter(|item| {
                // GitHub /issues 同时返回 PR，Deck 只处理 issue。
                item.get("pull_request").is_none()
            })
            .map(|item| self.parse_issue(item))
            .filter(|issue| !issue.key.is_empty())
            .collect();
        let result = RemoteIssuePage {
            issues,
            has_more: raw_count >= per_page,
        };
        if let Some(cache) = &self.cache {
            cache.put(
                self.provider,
                &self.api_base,
                &self.repo,
                state,
                label,
                page,
                per_page,
                RemoteIssuePage {
                    issues: result.issues.clone(),
                    has_more: result.has_more,
                },
            );
        }
        Ok(result)
    }

    fn list_pages(&self, path: &str, base_query: &[(&str, String)]) -> Result<Vec<Value>, String> {
        let mut items = Vec::new();
        for page in 1..=MAX_PAGES {
            let mut query = base_query.to_vec();
            query.push(("per_page", ISSUE_PAGE_SIZE.to_string()));
            query.push(("page", page.to_string()));
            let value = self.get_page(path, &query)?;
            let Some(array) = value.as_array() else {
                return Err(format!("{} API 列表响应不是数组", self.provider.label()));
            };
            let count = array.len();
            items.extend(array.iter().cloned());
            if count < ISSUE_PAGE_SIZE {
                break;
            }
            if page == MAX_PAGES {
                return Err(format!(
                    "{} Issues 超过 {} 条，已停止分页读取",
                    self.provider.label(),
                    ISSUE_PAGE_SIZE * MAX_PAGES
                ));
            }
        }
        Ok(items)
    }

    fn parse_issue(&self, value: &Value) -> RemoteIssue {
        match self.provider {
            Provider::GitHub => self.parse_github_issue(value),
            Provider::GitLab => self.parse_gitlab_issue(value),
            Provider::Gitee => self.parse_gitee_issue(value),
        }
    }

    /// GitHub Issue Dependencies 的原生阻塞关系。列表/详情响应带
    /// `issue_dependencies_summary` 时按摘要决定是否补拉阻塞项；没有该摘要
    /// （旧版 GHES 或响应缺字段）返回 `None`，由正文约定兜底。
    fn github_native_blocked_by(&self, value: &Value, key: &str) -> Option<Vec<String>> {
        let summary = value.get("issue_dependencies_summary")?;
        let blocked_by = summary.get("blocked_by").and_then(Value::as_u64)?;
        let total_blocked_by = summary.get("total_blocked_by").and_then(Value::as_u64)?;
        if blocked_by == 0 && total_blocked_by == 0 {
            return Some(Vec::new());
        }
        self.fetch_github_blocked_by(key).ok()
    }

    fn fetch_github_blocked_by(&self, key: &str) -> Result<Vec<String>, String> {
        let path = format!("{}/dependencies/blocked_by", self.issue_path(key));
        let mut keys: Vec<String> = Vec::new();
        for page in 1..=MAX_PAGES {
            let query = vec![("per_page", "100".to_string()), ("page", page.to_string())];
            let value = self.request("GET", &path, &query, None)?;
            let Some(array) = value.as_array() else {
                return Err("GitHub API 阻塞项响应不是数组".to_string());
            };
            for item in array {
                if let Some(number) = item.get("number").and_then(value_key) {
                    if !number.is_empty()
                        && !keys
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(&number))
                    {
                        keys.push(number);
                    }
                }
            }
            if array.len() < 100 {
                break;
            }
        }
        Ok(keys)
    }

    fn parse_github_issue(&self, value: &Value) -> RemoteIssue {
        let key = value.get("number").and_then(value_key).unwrap_or_default();
        let native_blocked_by = self.github_native_blocked_by(value, &key);
        let state = value.get("state").and_then(Value::as_str).unwrap_or("open");
        let url = value
            .get("html_url")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}/issues/{}", self.web_base, key));
        RemoteIssue {
            key,
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            body: value
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            labels: labels_from(value.get("labels")),
            assignees: assignees_from(value.get("assignees")),
            is_open: !state.eq_ignore_ascii_case("closed"),
            url,
            updated_at: value
                .get("updated_at")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339),
            comments_count: value.get("comments").and_then(Value::as_u64).unwrap_or(0) as usize,
            native_parent: None,
            native_blocked_by,
        }
    }

    fn parse_gitlab_issue(&self, value: &Value) -> RemoteIssue {
        let key = value
            .get("iid")
            .and_then(value_key)
            .or_else(|| value.get("number").and_then(value_key))
            .unwrap_or_default();
        let state = value
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("opened");
        let url = value
            .get("web_url")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}/issues/{}", self.web_base, key));
        RemoteIssue {
            key,
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            body: value
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            labels: labels_from(value.get("labels")),
            assignees: assignees_from(value.get("assignees"))
                .into_iter()
                .chain(value.get("assignee").and_then(user_login).into_iter())
                .collect(),
            is_open: !state.eq_ignore_ascii_case("closed"),
            url,
            updated_at: value
                .get("updated_at")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339),
            comments_count: value
                .get("user_notes_count")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
            native_parent: None,
            native_blocked_by: None,
        }
    }

    fn parse_gitee_issue(&self, value: &Value) -> RemoteIssue {
        let key = value
            .get("number")
            .and_then(value_key)
            .or_else(|| value.get("id").and_then(value_key))
            .unwrap_or_default();
        let raw_state = value
            .get("state")
            .and_then(Value::as_str)
            .or_else(|| value.get("issue_state").and_then(Value::as_str))
            .unwrap_or("open");
        let is_open = !matches!(
            raw_state.to_ascii_lowercase().as_str(),
            "closed" | "rejected"
        );
        let url = value
            .get("html_url")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}/issues/{}", self.web_base, key));
        let mut assignees = Vec::new();
        if let Some(name) = value.get("assignee").and_then(user_login) {
            if !name.is_empty() {
                assignees.push(name);
            }
        }
        for name in assignees_from(value.get("collaborators")) {
            if !assignees.contains(&name) {
                assignees.push(name);
            }
        }
        for name in assignees_from(value.get("assignees")) {
            if !assignees.contains(&name) {
                assignees.push(name);
            }
        }
        RemoteIssue {
            key,
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            body: value
                .get("body")
                .and_then(Value::as_str)
                .or_else(|| value.get("description").and_then(Value::as_str))
                .unwrap_or("")
                .to_string(),
            labels: labels_from(value.get("labels")),
            assignees,
            is_open,
            url,
            updated_at: value
                .get("updated_at")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339),
            comments_count: value
                .get("comments_count")
                .and_then(Value::as_u64)
                .or_else(|| value.get("comments").and_then(Value::as_u64))
                .unwrap_or(0) as usize,
            native_parent: None,
            native_blocked_by: None,
        }
    }

    fn parse_comment(&self, value: &Value) -> Comment {
        let id = value.get("id").and_then(value_key).unwrap_or_default();
        let body = match self.provider {
            Provider::GitLab => value
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            Provider::GitHub | Provider::Gitee => value
                .get("body")
                .and_then(Value::as_str)
                .or_else(|| value.get("note").and_then(Value::as_str))
                .unwrap_or("")
                .to_string(),
        };
        let author = match self.provider {
            Provider::GitHub => value.get("user").and_then(user_login),
            Provider::GitLab => value.get("author").and_then(user_login),
            Provider::Gitee => value
                .get("user")
                .and_then(user_login)
                .or_else(|| value.get("author").and_then(user_login)),
        };
        let at_ms = value
            .get("created_at")
            .or_else(|| value.get("createdAt"))
            .or_else(|| value.get("created"))
            .and_then(Value::as_str)
            .and_then(parse_rfc3339);
        comment_from_api(id, author, body, at_ms)
    }

    fn list_issue_path(&self) -> String {
        match self.provider {
            Provider::GitHub | Provider::GitLab | Provider::Gitee => {
                format!("{}/issues", self.repo_base())
            }
        }
    }

    fn issue_path(&self, key: &str) -> String {
        format!(
            "{}/issues/{}",
            self.repo_base(),
            encode_component(key.trim().trim_start_matches('#'))
        )
    }

    fn comments_path(&self, key: &str) -> String {
        format!("{}/comments", self.issue_path(key))
    }

    fn gitee_owner_repo(&self) -> Result<(String, String), String> {
        let (owner, repo) = self
            .repo
            .split_once('/')
            .ok_or_else(|| "Gitee 仓库必须是 owner/repo".to_string())?;
        if repo.is_empty() || repo.contains('/') {
            return Err(format!("Gitee 仓库必须是 owner/repo：{}", self.repo));
        }
        Ok((owner.to_string(), repo.to_string()))
    }

    fn create_issue_path(&self) -> Result<String, String> {
        match self.provider {
            Provider::Gitee => {
                let (owner, _) = self.gitee_owner_repo()?;
                Ok(format!("/repos/{}/issues", encode_component(&owner)))
            }
            Provider::GitHub | Provider::GitLab => Ok(self.list_issue_path()),
        }
    }

    fn write_issue_path(&self, key: &str) -> Result<String, String> {
        match self.provider {
            Provider::Gitee => {
                let (owner, _) = self.gitee_owner_repo()?;
                Ok(format!(
                    "/repos/{}/issues/{}",
                    encode_component(&owner),
                    encode_component(key.trim().trim_start_matches('#'))
                ))
            }
            Provider::GitHub | Provider::GitLab => Ok(self.issue_path(key)),
        }
    }

    fn gitlab_assignee_ids(&self, assignees: &[String]) -> Result<Vec<u64>, String> {
        let mut ids = Vec::new();
        for assignee in assignees {
            let trimmed = assignee.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(id) = trimmed.parse::<u64>() {
                if id > 0 {
                    ids.push(id);
                }
                continue;
            }
            let value =
                self.request("GET", "/users", &[("username", trimmed.to_string())], None)?;
            let array = value
                .as_array()
                .ok_or_else(|| "GitLab 用户查询响应不是数组".to_string())?;
            let found = array
                .iter()
                .find(|user| {
                    user.get("username")
                        .and_then(Value::as_str)
                        .is_some_and(|name| name.eq_ignore_ascii_case(trimmed))
                })
                .and_then(|user| user.get("id").and_then(Value::as_u64))
                .ok_or_else(|| format!("GitLab 找不到用户：{trimmed}"))?;
            ids.push(found);
        }
        Ok(ids)
    }

    fn create_body(&self, draft: &RemoteDraft) -> Result<Value, String> {
        let mut body = Map::new();
        body.insert("title".into(), json!(draft.title));
        match self.provider {
            Provider::GitHub => {
                body.insert("body".into(), json!(draft.body));
                if !draft.labels.is_empty() {
                    body.insert("labels".into(), json!(draft.labels));
                }
                if !draft.assignees.is_empty() {
                    body.insert("assignees".into(), json!(draft.assignees));
                }
            }
            Provider::GitLab => {
                body.insert("description".into(), json!(draft.body));
                if !draft.labels.is_empty() {
                    body.insert("labels".into(), json!(draft.labels.join(",")));
                }
                if !draft.assignees.is_empty() {
                    let ids = self.gitlab_assignee_ids(&draft.assignees)?;
                    if !ids.is_empty() {
                        body.insert("assignee_ids".into(), json!(ids));
                    }
                }
            }
            Provider::Gitee => {
                let (_, repo) = self.gitee_owner_repo()?;
                body.insert("repo".into(), json!(repo));
                body.insert("body".into(), json!(draft.body));
                if !draft.labels.is_empty() {
                    body.insert("labels".into(), json!(draft.labels.join(",")));
                }
                insert_gitee_assignees(&mut body, Some(&draft.assignees));
            }
        }
        Ok(Value::Object(body))
    }

    fn update_body(&self, patch: &RemotePatch) -> Result<Option<Value>, String> {
        let mut body = Map::new();
        if self.provider == Provider::Gitee {
            let (_, repo) = self.gitee_owner_repo()?;
            body.insert("repo".into(), json!(repo));
        }
        if let Some(title) = &patch.title {
            body.insert("title".into(), json!(title));
        }
        if let Some(content) = &patch.body {
            match self.provider {
                Provider::GitLab => {
                    body.insert("description".into(), json!(content));
                }
                Provider::GitHub | Provider::Gitee => {
                    body.insert("body".into(), json!(content));
                }
            }
        }
        if let Some(labels) = &patch.labels {
            match self.provider {
                Provider::GitHub => {
                    body.insert("labels".into(), json!(labels));
                }
                Provider::GitLab | Provider::Gitee => {
                    body.insert("labels".into(), json!(labels.join(",")));
                }
            }
        }
        if let Some(assignees) = &patch.assignees {
            match self.provider {
                Provider::GitHub => {
                    body.insert("assignees".into(), json!(assignees));
                }
                Provider::GitLab => {
                    let ids = self.gitlab_assignee_ids(assignees)?;
                    body.insert(
                        "assignee_ids".into(),
                        json!(if ids.is_empty() { vec![0] } else { ids }),
                    );
                }
                Provider::Gitee => {
                    insert_gitee_assignees(&mut body, Some(assignees));
                }
            }
        }
        if let Some(closed) = patch.closed {
            match self.provider {
                Provider::GitHub | Provider::Gitee => {
                    body.insert(
                        "state".into(),
                        json!(if closed { "closed" } else { "open" }),
                    );
                }
                Provider::GitLab => {
                    body.insert(
                        "state_event".into(),
                        json!(if closed { "close" } else { "reopen" }),
                    );
                }
            }
        }
        if body.is_empty() {
            Ok(None)
        } else {
            Ok(Some(Value::Object(body)))
        }
    }
}

impl IssuesApi for HttpIssuesApi {
    fn list_issues_page(
        &self,
        page: usize,
        per_page: usize,
        refresh: bool,
    ) -> Result<RemoteIssuePage, String> {
        self.list_issue_page(page, per_page, false, None, refresh)
    }

    fn list_open_issues_page(
        &self,
        page: usize,
        per_page: usize,
        refresh: bool,
    ) -> Result<RemoteIssuePage, String> {
        self.list_issue_page(page, per_page, true, None, refresh)
    }

    fn list_labeled_issues_page(
        &self,
        label: &str,
        page: usize,
        per_page: usize,
        refresh: bool,
    ) -> Result<RemoteIssuePage, String> {
        self.list_issue_page(page, per_page, false, Some(label), refresh)
    }

    fn list_sub_issues(&self, key: &str, refresh: bool) -> Result<Vec<RemoteIssue>, String> {
        if self.provider != Provider::GitHub {
            return Ok(Vec::new());
        }
        let key = key.trim().trim_start_matches('#');
        if key.is_empty() {
            return Err("缺少父 issue key".to_string());
        }
        // 子票按整体列表缓存（per_page=0 只是缓存键的一部分，不参与请求）。
        if !refresh {
            if let Some(cache) = &self.cache {
                if let Some(cached) = cache.get(
                    self.provider,
                    &self.api_base,
                    &self.repo,
                    "sub_issues",
                    Some(key),
                    1,
                    0,
                ) {
                    return Ok(cached.issues);
                }
            }
        }
        let path = format!("{}/sub_issues", self.issue_path(key));
        let items = self.list_pages(&path, &[])?;
        let children: Vec<RemoteIssue> = items
            .iter()
            .filter(|item| item.get("pull_request").is_none())
            .map(|item| {
                let mut issue = self.parse_github_issue(item);
                issue.native_parent = Some(key.to_string());
                issue
            })
            .filter(|issue| !issue.key.is_empty())
            .collect();
        if let Some(cache) = &self.cache {
            cache.put(
                self.provider,
                &self.api_base,
                &self.repo,
                "sub_issues",
                Some(key),
                1,
                0,
                RemoteIssuePage {
                    issues: children.clone(),
                    has_more: false,
                },
            );
        }
        Ok(children)
    }

    fn get_issue(&self, key: &str) -> Result<RemoteIssue, String> {
        let value = self.request("GET", &self.issue_path(key), &[], None)?;
        Ok(self.parse_issue(&value))
    }

    fn create_issue(&self, draft: &RemoteDraft) -> Result<RemoteIssue, String> {
        let body = self.create_body(draft)?;
        let value = self.request("POST", &self.create_issue_path()?, &[], Some(body))?;
        self.invalidate_cache();
        let mut issue = self.parse_issue(&value);
        if draft.closed && issue.is_open {
            issue = self.update_issue(
                &issue.key,
                &RemotePatch {
                    closed: Some(true),
                    ..RemotePatch::default()
                },
            )?;
        }
        Ok(issue)
    }

    fn update_issue(&self, key: &str, patch: &RemotePatch) -> Result<RemoteIssue, String> {
        // Gitee 的 issue 写接口要求回传 title，否则可能把标题清空；缺省时先读现状补齐。
        let effective = if self.provider == Provider::Gitee && patch.title.is_none() {
            let current = self.get_issue(key)?;
            RemotePatch {
                title: Some(current.title),
                ..patch.clone()
            }
        } else {
            patch.clone()
        };
        let Some(body) = self.update_body(&effective)? else {
            return self.get_issue(key);
        };
        let method = if self.provider == Provider::GitLab {
            "PUT"
        } else {
            "PATCH"
        };
        let value = self.request(method, &self.write_issue_path(key)?, &[], Some(body))?;
        self.invalidate_cache();
        Ok(self.parse_issue(&value))
    }

    fn list_comments(&self, key: &str) -> Result<Vec<Comment>, String> {
        let path = self.comments_path(key);
        let query: Vec<(&str, String)> = match self.provider {
            Provider::GitLab => vec![("sort", "asc".into()), ("order_by", "created_at".into())],
            Provider::GitHub | Provider::Gitee => vec![],
        };
        let items = self.list_pages(&path, &query)?;
        Ok(items
            .iter()
            .filter(|item| {
                // GitLab 的系统备注不是用户评论。
                item.get("system").and_then(Value::as_bool) != Some(true)
            })
            .map(|item| self.parse_comment(item))
            .collect())
    }

    fn add_comment(&self, key: &str, body: &str) -> Result<Comment, String> {
        let value = self.request(
            "POST",
            &self.comments_path(key),
            &[],
            Some(json!({ "body": body })),
        )?;
        self.invalidate_cache();
        Ok(self.parse_comment(&value))
    }
}

fn insert_gitee_assignees(body: &mut Map<String, Value>, assignees: Option<&[String]>) {
    let Some(assignees) = assignees else {
        return;
    };
    let cleaned: Vec<&str> = assignees
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .collect();
    if let Some((first, rest)) = cleaned.split_first() {
        body.insert("assignee".into(), json!(first));
        if rest.is_empty() {
            body.insert("collaborators".into(), json!(""));
        } else {
            body.insert("collaborators".into(), json!(rest.join(",")));
        }
    } else {
        body.insert("assignee".into(), json!(""));
        body.insert("collaborators".into(), json!(""));
    }
}

fn build_url(base: &str, query: &[(&str, String)]) -> String {
    if query.is_empty() {
        return base.to_string();
    }
    let mut parts = Vec::new();
    for (key, value) in query {
        if value.is_empty() {
            continue;
        }
        parts.push(format!(
            "{}={}",
            encode_component(key),
            encode_component(value)
        ));
    }
    if parts.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", parts.join("&"))
    }
}

pub(crate) fn encode_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn value_key(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn labels_from(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut labels = Vec::new();
    for item in items {
        let name = match item {
            Value::String(name) => Some(name.as_str()),
            Value::Object(_) => item
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| item.get("title").and_then(Value::as_str)),
            _ => None,
        };
        if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
            if !labels.iter().any(|label| label == name) {
                labels.push(name.to_string());
            }
        }
    }
    labels
}

fn user_login(value: &Value) -> Option<String> {
    match value {
        Value::String(name) => {
            let name = name.trim();
            (!name.is_empty()).then(|| name.to_string())
        }
        Value::Object(_) => value
            .get("login")
            .and_then(Value::as_str)
            .or_else(|| value.get("username").and_then(Value::as_str))
            .or_else(|| value.get("name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

fn assignees_from(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for item in items {
        if let Some(name) = user_login(item) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn extract_error(body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    if let Some(value) = parsed {
        for key in ["message", "error_description", "error", "errors"] {
            if let Some(found) = value.get(key) {
                let text = match found {
                    Value::String(text) => text.clone(),
                    Value::Array(items) => items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                        .join("; "),
                    other => other.to_string(),
                };
                if !text.trim().is_empty() {
                    return truncate_chars(text.trim(), MAX_ERROR_CHARS);
                }
            }
        }
    }
    let compact = body.trim().replace(['\r', '\n'], " ");
    if compact.is_empty() {
        "(空响应)".to_string()
    } else {
        truncate_chars(&compact, MAX_ERROR_CHARS)
    }
}

fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

/// 解析 ISO-8601/RFC3339 时间到 Unix 秒；解析失败只影响排序，不影响读取。
pub(crate) fn parse_rfc3339(text: &str) -> Option<u64> {
    let text = text.trim();
    let (date, rest) = text.split_once('T').or_else(|| text.split_once(' '))?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: i64 = date_parts.next()?.parse().ok()?;
    let day: i64 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut time_part = rest;
    let mut offset_seconds: i64 = 0;
    if let Some(stripped) = time_part
        .strip_suffix('Z')
        .or_else(|| time_part.strip_suffix('z'))
    {
        time_part = stripped;
    } else {
        let sign_index = time_part
            .char_indices()
            .skip(8)
            .find(|(_, ch)| *ch == '+' || *ch == '-')
            .map(|(index, _)| index);
        if let Some(index) = sign_index {
            let sign = if time_part.as_bytes()[index] == b'+' {
                1
            } else {
                -1
            };
            let offset = &time_part[index + 1..];
            let (hours, minutes) = offset.split_once(':').unwrap_or((offset, "0"));
            let hours: i64 = hours.parse().ok()?;
            let minutes: i64 = minutes.parse().ok()?;
            offset_seconds = sign * (hours * 3600 + minutes * 60);
            time_part = &time_part[..index];
        }
    }
    let time_part = time_part.split('.').next().unwrap_or(time_part);
    let mut time_parts = time_part.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let second: i64 = time_parts.next().unwrap_or("0").parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_seconds;
    if seconds < 0 {
        None
    } else {
        Some(seconds as u64)
    }
}

/// Howard Hinnant 的 civil-from-days 逆算法，避免额外引入时间库。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosted_issues::transport::HttpResponse;
    use std::sync::{Arc, Mutex};

    struct FakeTransport {
        responses: Mutex<Vec<HttpResponse>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl FakeTransport {
        fn new(responses: Vec<HttpResponse>) -> Self {
            Self {
                responses: Mutex::new(responses),
                requests: Mutex::new(Vec::new()),
            }
        }
        fn requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().expect("lock").clone()
        }
    }

    impl HttpTransport for FakeTransport {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            self.requests.lock().expect("lock").push(request.clone());
            let mut responses = self.responses.lock().expect("lock");
            if responses.is_empty() {
                return Err("没有更多预设响应".into());
            }
            Ok(responses.remove(0))
        }
    }

    impl HttpTransport for Arc<FakeTransport> {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            self.as_ref().send(request)
        }
    }

    fn json_response(value: Value) -> HttpResponse {
        HttpResponse {
            status: 200,
            body: value.to_string(),
        }
    }

    #[test]
    fn parses_rfc3339_with_offsets() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339("2026-12-24T01:02:03+08:00"),
            Some(1_798_045_323)
        );
        assert_eq!(parse_rfc3339("bad"), None);
    }

    #[test]
    fn github_requests_use_bearer_and_skip_pull_requests() {
        let shared = Arc::new(FakeTransport::new(vec![
            json_response(json!([
                {"number": 2, "title": "奇", "body": "Effort: alpha", "state": "open", "labels": [{"name": "bug"}], "comments": 1, "updated_at": "2026-01-01T00:00:00Z", "html_url": "https://github.com/o/r/issues/2"},
                {"number": 3, "title": "PR", "pull_request": {}},
            ])),
            json_response(json!([
                {"id": 1, "body": "评论", "user": {"login": "alice"}}
            ])),
        ]));
        let api = HttpIssuesApi::new(
            Provider::GitHub,
            "o/r".into(),
            "secret".into(),
            "https://api.github.com".into(),
            "https://github.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let issues = api.list_issues().expect("list");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].key, "2");
        assert_eq!(issues[0].labels, vec!["bug"]);
        let comments = api.list_comments("2").expect("comments");
        assert_eq!(comments[0].author.as_deref(), Some("alice"));
        let requests = shared.requests();
        assert_eq!(
            requests[0].url,
            "https://api.github.com/repos/o/r/issues?state=all&sort=updated&direction=desc&per_page=50&page=1"
        );
        assert_eq!(
            requests[1].url,
            "https://api.github.com/repos/o/r/issues/2/comments?per_page=50&page=1"
        );
        assert!(!requests[0].url.contains("secret"));
        assert!(requests[0]
            .headers
            .iter()
            .any(|(name, value)| name == "Authorization" && value == "Bearer secret"));
    }

    #[test]
    fn github_issue_dependencies_fill_native_blocked_by() {
        let shared = Arc::new(FakeTransport::new(vec![
            json_response(json!([
                {
                    "number": 1174,
                    "title": "任务",
                    "body": "",
                    "state": "open",
                    "labels": [],
                    "issue_dependencies_summary": {
                        "blocked_by": 1,
                        "blocking": 0,
                        "total_blocked_by": 1,
                        "total_blocking": 0
                    }
                },
                {
                    "number": 1175,
                    "title": "无阻塞任务",
                    "body": "",
                    "state": "open",
                    "labels": [],
                    "issue_dependencies_summary": {
                        "blocked_by": 0,
                        "blocking": 0,
                        "total_blocked_by": 0,
                        "total_blocking": 0
                    }
                }
            ])),
            json_response(json!([
                {"number": 1172, "title": "阻塞方", "state": "open"}
            ])),
        ]));
        let api = HttpIssuesApi::new(
            Provider::GitHub,
            "o/r".into(),
            "secret".into(),
            "https://api.github.com".into(),
            "https://github.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let page = api
            .list_issues_page(1, ISSUE_PAGE_SIZE, false)
            .expect("page 1");
        assert_eq!(page.issues[0].native_blocked_by, Some(vec!["1172".into()]));
        assert_eq!(page.issues[1].native_blocked_by, Some(Vec::new()));
        let requests = shared.requests();
        assert_eq!(requests.len(), 2, "只有带阻塞摘要的 issue 补拉依赖");
        assert_eq!(
            requests[1].url,
            "https://api.github.com/repos/o/r/issues/1174/dependencies/blocked_by?per_page=100&page=1"
        );
    }

    #[test]
    fn github_dependency_failure_keeps_issue_readable() {
        let shared = Arc::new(FakeTransport::new(vec![
            json_response(json!([
                {
                    "number": 1174,
                    "title": "任务",
                    "body": "",
                    "state": "open",
                    "labels": [],
                    "issue_dependencies_summary": {
                        "blocked_by": 1,
                        "blocking": 0,
                        "total_blocked_by": 1,
                        "total_blocking": 0
                    }
                }
            ])),
            HttpResponse {
                status: 404,
                body: "{\"message\":\"Not Found\"}".into(),
            },
        ]));
        let api = HttpIssuesApi::new(
            Provider::GitHub,
            "o/r".into(),
            "secret".into(),
            "https://api.github.com".into(),
            "https://github.com/o/r".into(),
            Box::new(shared),
        );
        let page = api
            .list_issues_page(1, ISSUE_PAGE_SIZE, false)
            .expect("page 1");
        assert_eq!(page.issues[0].native_blocked_by, None);
    }

    #[test]
    fn github_issue_pages_use_page_size_50_and_report_more() {
        let first_page: Vec<Value> = (1..=ISSUE_PAGE_SIZE)
            .map(|number| {
                json!({
                    "number": number,
                    "title": format!("t{number}"),
                    "body": "",
                    "state": "open",
                    "labels": [],
                })
            })
            .collect();
        let shared = Arc::new(FakeTransport::new(vec![
            json_response(Value::Array(first_page)),
            json_response(json!([
                {"number": 51, "title": "t51", "body": "", "state": "open", "labels": []}
            ])),
        ]));
        let api = HttpIssuesApi::new(
            Provider::GitHub,
            "o/r".into(),
            "secret".into(),
            "https://api.github.com".into(),
            "https://github.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let first = api
            .list_issues_page(1, ISSUE_PAGE_SIZE, false)
            .expect("page 1");
        assert_eq!(first.issues.len(), ISSUE_PAGE_SIZE);
        assert!(first.has_more);
        let second = api
            .list_issues_page(2, ISSUE_PAGE_SIZE, false)
            .expect("page 2");
        assert_eq!(second.issues.len(), 1);
        assert!(!second.has_more);
        let requests = shared.requests();
        assert!(requests[0].url.ends_with("per_page=50&page=1"));
        assert!(requests[1].url.ends_with("per_page=50&page=2"));
    }

    #[test]
    fn open_issue_pages_use_provider_specific_state() {
        for (provider, api_base, web_base, expected_state) in [
            (
                Provider::GitHub,
                "https://api.github.com",
                "https://github.com/o/r",
                "open",
            ),
            (
                Provider::GitLab,
                "https://gitlab.com/api/v4",
                "https://gitlab.com/o/r",
                "opened",
            ),
            (
                Provider::Gitee,
                "https://gitee.com/api/v5",
                "https://gitee.com/o/r",
                "open",
            ),
        ] {
            let shared = Arc::new(FakeTransport::new(vec![json_response(json!([]))]));
            let api = HttpIssuesApi::new(
                provider,
                "o/r".into(),
                "secret".into(),
                api_base.into(),
                web_base.into(),
                Box::new(shared.clone()),
            );
            let page = api
                .list_open_issues_page(1, ISSUE_PAGE_SIZE, false)
                .expect("open page");
            assert!(!page.has_more);
            let requests = shared.requests();
            assert!(
                requests[0].url.contains(&format!("state={expected_state}")),
                "{}",
                requests[0].url
            );
            assert!(requests[0].url.ends_with("per_page=50&page=1"));
        }
    }

    #[test]
    fn labeled_issue_pages_send_encoded_label_query() {
        let shared = Arc::new(FakeTransport::new(vec![json_response(json!([]))]));
        let api = HttpIssuesApi::new(
            Provider::GitHub,
            "o/r".into(),
            "secret".into(),
            "https://api.github.com".into(),
            "https://github.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let page = api
            .list_labeled_issues_page("wayfinder:map", 1, ISSUE_PAGE_SIZE, false)
            .expect("labeled page");
        assert!(!page.has_more);
        let requests = shared.requests();
        assert!(
            requests[0].url.contains("labels=wayfinder%3Amap"),
            "{}",
            requests[0].url
        );
        assert!(requests[0].url.ends_with("per_page=50&page=1"));
    }

    #[test]
    fn pages_are_cached_until_refresh_and_invalidated_on_write() {
        let cache = Arc::new(IssueCache::new(8));
        let shared = Arc::new(FakeTransport::new(vec![
            json_response(json!([
                {"number": 1, "title": "旧", "body": "", "state": "open", "labels": []}
            ])),
            json_response(json!([
                {"number": 1, "title": "新", "body": "", "state": "open", "labels": []}
            ])),
            json_response(json!(
                {"number": 1, "title": "写", "body": "", "state": "open", "labels": []}
            )),
            json_response(json!([
                {"number": 1, "title": "更新后", "body": "", "state": "open", "labels": []}
            ])),
        ]));
        let api = HttpIssuesApi::new(
            Provider::GitHub,
            "o/r".into(),
            "secret".into(),
            "https://api.github.com".into(),
            "https://github.com/o/r".into(),
            Box::new(shared.clone()),
        )
        .with_cache(cache);
        let first = api
            .list_issues_page(1, ISSUE_PAGE_SIZE, false)
            .expect("first");
        assert_eq!(first.issues[0].title, "旧");
        let cached = api
            .list_issues_page(1, ISSUE_PAGE_SIZE, false)
            .expect("cached");
        assert_eq!(cached.issues[0].title, "旧");
        assert_eq!(shared.requests().len(), 1);

        let refreshed = api
            .list_issues_page(1, ISSUE_PAGE_SIZE, true)
            .expect("refresh");
        assert_eq!(refreshed.issues[0].title, "新");
        assert_eq!(shared.requests().len(), 2);

        api.update_issue(
            "1",
            &RemotePatch {
                title: Some("写".into()),
                ..RemotePatch::default()
            },
        )
        .expect("update");
        assert_eq!(shared.requests().len(), 3);
        let after = api
            .list_issues_page(1, ISSUE_PAGE_SIZE, false)
            .expect("after write");
        assert_eq!(after.issues[0].title, "更新后");
        assert_eq!(shared.requests().len(), 4);
    }

    #[test]
    fn github_sub_issues_are_parsed_as_children() {
        let shared = Arc::new(FakeTransport::new(vec![json_response(json!([
            {"number": 2, "title": "子票", "body": "## Parent\n\n- #1", "state": "closed", "labels": []}
        ]))]));
        let api = HttpIssuesApi::new(
            Provider::GitHub,
            "o/r".into(),
            "secret".into(),
            "https://api.github.com".into(),
            "https://github.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let children = api.list_sub_issues("1", false).expect("sub issues");
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].key, "2");
        assert_eq!(children[0].native_parent.as_deref(), Some("1"));
        let requests = shared.requests();
        assert_eq!(
            requests[0].url,
            "https://api.github.com/repos/o/r/issues/1/sub_issues?per_page=50&page=1"
        );
    }

    #[test]
    fn gitlab_update_resolves_assignees_and_closes() {
        let shared = Arc::new(FakeTransport::new(vec![
            json_response(json!([{ "id": 9, "username": "alice" }])),
            json_response(
                json!({"iid": 4, "title": "T", "description": "B", "state": "closed", "labels": [], "assignees": [], "web_url": "https://gitlab.com/o/r/-/issues/4", "user_notes_count": 0}),
            ),
        ]));
        let api = HttpIssuesApi::new(
            Provider::GitLab,
            "o/r".into(),
            "secret".into(),
            "https://gitlab.com/api/v4".into(),
            "https://gitlab.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let issue = api
            .update_issue(
                "4",
                &RemotePatch {
                    title: Some("T".into()),
                    body: Some("B".into()),
                    labels: Some(vec![]),
                    assignees: Some(vec!["alice".into()]),
                    closed: Some(true),
                },
            )
            .expect("update");
        assert_eq!(issue.key, "4");
        assert!(!issue.is_open);
        let requests = shared.requests();
        assert_eq!(
            requests[0].url,
            "https://gitlab.com/api/v4/users?username=alice"
        );
        assert_eq!(requests[1].method, "PUT");
        assert_eq!(
            requests[1].url,
            "https://gitlab.com/api/v4/projects/o%2Fr/issues/4"
        );
    }

    #[test]
    fn gitee_keeps_string_number_and_uses_bearer() {
        let shared = Arc::new(FakeTransport::new(vec![json_response(json!([
            {"number": "I8K2L1", "title": "奇", "body": "b", "state": "open", "labels": [{"name": "bug"}], "html_url": "https://gitee.com/o/r/issues/I8K2L1"}
        ]))]));
        let api = HttpIssuesApi::new(
            Provider::Gitee,
            "o/r".into(),
            "secret".into(),
            "https://gitee.com/api/v5".into(),
            "https://gitee.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let issues = api.list_issues().expect("list");
        assert_eq!(issues[0].key, "I8K2L1");
        assert_eq!(issues[0].labels, vec!["bug"]);
        let requests = shared.requests();
        assert_eq!(
            requests[0].url,
            "https://gitee.com/api/v5/repos/o/r/issues?state=all&per_page=50&page=1"
        );
        assert!(!requests[0].url.contains("secret"));
        assert!(requests[0]
            .headers
            .iter()
            .any(|(name, value)| name == "Authorization" && value == "Bearer secret"));
    }

    #[test]
    fn gitee_writes_use_owner_level_path_with_repo_and_title() {
        let shared = Arc::new(FakeTransport::new(vec![
            json_response(
                json!({"number": "I8K2L1", "title": "旧标题", "body": "正文", "state": "open", "labels": [], "html_url": "https://gitee.com/o/r/issues/I8K2L1"}),
            ),
            json_response(
                json!({"number": "I8K2L1", "title": "旧标题", "body": "正文", "state": "closed", "labels": [], "html_url": "https://gitee.com/o/r/issues/I8K2L1"}),
            ),
            json_response(
                json!({"number": "I8K2NEW", "title": "新单", "body": "内容", "state": "open", "labels": [], "html_url": "https://gitee.com/o/r/issues/I8K2NEW"}),
            ),
        ]));
        let api = HttpIssuesApi::new(
            Provider::Gitee,
            "o/r".into(),
            "secret".into(),
            "https://gitee.com/api/v5".into(),
            "https://gitee.com/o/r".into(),
            Box::new(shared.clone()),
        );
        let issue = api
            .update_issue(
                "I8K2L1",
                &RemotePatch {
                    closed: Some(true),
                    ..RemotePatch::default()
                },
            )
            .expect("close");
        assert!(!issue.is_open);
        let created = api
            .create_issue(&RemoteDraft {
                title: "新单".into(),
                body: "内容".into(),
                ..RemoteDraft::default()
            })
            .expect("create");
        assert_eq!(created.key, "I8K2NEW");
        let requests = shared.requests();
        assert_eq!(
            requests[0].url,
            "https://gitee.com/api/v5/repos/o/r/issues/I8K2L1"
        );
        assert_eq!(requests[1].method, "PATCH");
        assert_eq!(
            requests[1].url,
            "https://gitee.com/api/v5/repos/o/issues/I8K2L1"
        );
        let patch_body: Value =
            serde_json::from_str(&requests[1].body.clone().unwrap().to_string()).unwrap();
        assert_eq!(patch_body["repo"], "r");
        assert_eq!(patch_body["title"], "旧标题");
        assert_eq!(patch_body["state"], "closed");
        assert_eq!(requests[2].method, "POST");
        assert_eq!(requests[2].url, "https://gitee.com/api/v5/repos/o/issues");
        assert_eq!(requests[2].body.as_ref().unwrap()["repo"], "r");
    }

    #[test]
    fn error_body_is_compacted() {
        assert_eq!(
            extract_error("{\"message\":\"bad request\"}"),
            "bad request"
        );
        assert_eq!(extract_error("line1\nline2"), "line1 line2");
    }
}
