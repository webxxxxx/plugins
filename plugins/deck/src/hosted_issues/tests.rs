use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::api::{RemoteIssuePage, ISSUE_PAGE_SIZE};
use super::cache::IssueCache;
use super::*;
use crate::backend::{OriginalWords, ProgressUpdate};
use crate::config::Config;
use crate::domain::Comment;
use serde_json::{json, Value};

struct FakeApi {
    provider: Provider,
    issues: Mutex<Vec<RemoteIssue>>,
    comments: Mutex<HashMap<String, Vec<Comment>>>,
    next: AtomicU32,
    list_calls: Arc<AtomicU32>,
    get_calls: Arc<AtomicU32>,
}

impl FakeApi {
    fn new(provider: Provider, issues: Vec<RemoteIssue>) -> Self {
        let next = issues
            .iter()
            .filter_map(|issue| issue.key.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        Self {
            provider,
            issues: Mutex::new(issues),
            comments: Mutex::new(HashMap::new()),
            next: AtomicU32::new(next),
            list_calls: Arc::new(AtomicU32::new(0)),
            get_calls: Arc::new(AtomicU32::new(0)),
        }
    }

    fn issue(provider: Provider, mut issue: RemoteIssue) -> RemoteIssue {
        if issue.url.is_empty() {
            issue.url = format!(
                "https://example.test/{}/issues/{}",
                provider.id(),
                issue.key
            );
        }
        issue
    }
}

impl IssuesApi for FakeApi {
    fn list_issues_page(
        &self,
        page: usize,
        per_page: usize,
        _refresh: bool,
    ) -> Result<RemoteIssuePage, String> {
        self.list_calls.fetch_add(1, Ordering::Relaxed);
        fake_page(self.issues.lock().expect("lock").clone(), page, per_page)
    }

    fn list_open_issues_page(
        &self,
        page: usize,
        per_page: usize,
        _refresh: bool,
    ) -> Result<RemoteIssuePage, String> {
        self.list_calls.fetch_add(1, Ordering::Relaxed);
        let open: Vec<RemoteIssue> = self
            .issues
            .lock()
            .expect("lock")
            .iter()
            .filter(|issue| issue.is_open)
            .cloned()
            .collect();
        fake_page(open, page, per_page)
    }

    fn list_labeled_issues_page(
        &self,
        label: &str,
        page: usize,
        per_page: usize,
        _refresh: bool,
    ) -> Result<RemoteIssuePage, String> {
        self.list_calls.fetch_add(1, Ordering::Relaxed);
        let matched: Vec<RemoteIssue> = self
            .issues
            .lock()
            .expect("lock")
            .iter()
            .filter(|issue| {
                issue
                    .labels
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(label))
            })
            .cloned()
            .collect();
        fake_page(matched, page, per_page)
    }

    fn list_sub_issues(&self, key: &str, _refresh: bool) -> Result<Vec<RemoteIssue>, String> {
        self.list_calls.fetch_add(1, Ordering::Relaxed);
        let key = key.trim().trim_start_matches('#');
        Ok(self
            .issues
            .lock()
            .expect("lock")
            .iter()
            .filter(|issue| issue.native_parent.as_deref() == Some(key))
            .cloned()
            .collect())
    }

    fn get_issue(&self, key: &str) -> Result<RemoteIssue, String> {
        self.get_calls.fetch_add(1, Ordering::Relaxed);
        self.issues
            .lock()
            .expect("lock")
            .iter()
            .find(|issue| issue.key == key)
            .cloned()
            .ok_or_else(|| format!("找不到 issue：{key}"))
    }

    fn create_issue(&self, draft: &RemoteDraft) -> Result<RemoteIssue, String> {
        let key = self.next.fetch_add(1, Ordering::Relaxed).to_string();
        let issue = FakeApi::issue(
            self.provider,
            RemoteIssue {
                key: key.clone(),
                title: draft.title.clone(),
                body: draft.body.clone(),
                labels: draft.labels.clone(),
                assignees: draft.assignees.clone(),
                is_open: !draft.closed,
                url: String::new(),
                updated_at: Some(1),
                comments_count: 0,
                native_parent: None,
                native_blocked_by: None,
            },
        );
        self.issues.lock().expect("lock").push(issue.clone());
        Ok(issue)
    }

    fn update_issue(&self, key: &str, patch: &RemotePatch) -> Result<RemoteIssue, String> {
        let mut issues = self.issues.lock().expect("lock");
        let issue = issues
            .iter_mut()
            .find(|issue| issue.key == key)
            .ok_or_else(|| format!("找不到 issue：{key}"))?;
        if let Some(title) = &patch.title {
            issue.title = title.clone();
        }
        if let Some(body) = &patch.body {
            issue.body = body.clone();
        }
        if let Some(labels) = &patch.labels {
            issue.labels = labels.clone();
        }
        if let Some(assignees) = &patch.assignees {
            issue.assignees = assignees.clone();
        }
        if let Some(closed) = patch.closed {
            issue.is_open = !closed;
        }
        issue.updated_at = Some(issue.updated_at.unwrap_or(0) + 1);
        Ok(issue.clone())
    }

    fn list_comments(&self, key: &str) -> Result<Vec<Comment>, String> {
        Ok(self
            .comments
            .lock()
            .expect("lock")
            .get(key)
            .cloned()
            .unwrap_or_default())
    }

    fn add_comment(&self, key: &str, body: &str) -> Result<Comment, String> {
        let mut map = self.comments.lock().expect("lock");
        let list = map.entry(key.to_string()).or_default();
        let comment = Comment {
            id: format!("c{}", list.len() + 1),
            author: Some("tester".into()),
            at_ms: Some(123),
            body: body.to_string(),
        };
        list.push(comment.clone());
        if let Some(issue) = self
            .issues
            .lock()
            .expect("lock")
            .iter_mut()
            .find(|issue| issue.key == key)
        {
            issue.comments_count = list.len();
        }
        Ok(comment)
    }
}

fn remote(key: &str, title: &str, body: &str, labels: &[&str], is_open: bool) -> RemoteIssue {
    RemoteIssue {
        key: key.to_string(),
        title: title.to_string(),
        body: body.to_string(),
        labels: labels.iter().map(|label| label.to_string()).collect(),
        assignees: Vec::new(),
        is_open,
        url: String::new(),
        updated_at: Some(1),
        comments_count: 0,
        native_parent: None,
        native_blocked_by: None,
    }
}

fn fake_page(
    issues: Vec<RemoteIssue>,
    page: usize,
    per_page: usize,
) -> Result<RemoteIssuePage, String> {
    if page == 0 || per_page == 0 {
        return Err("分页参数必须为正整数".into());
    }
    let start = (page - 1).saturating_mul(per_page);
    let end = start.saturating_add(per_page).min(issues.len());
    let slice = if start >= issues.len() {
        Vec::new()
    } else {
        issues[start..end].to_vec()
    };
    Ok(RemoteIssuePage {
        has_more: end < issues.len(),
        issues: slice,
    })
}

fn backend(provider: Provider, issues: Vec<RemoteIssue>) -> HostedIssuesBackend {
    backend_with_counter(provider, issues).0
}

fn backend_with_counter(
    provider: Provider,
    issues: Vec<RemoteIssue>,
) -> (HostedIssuesBackend, Arc<AtomicU32>, Arc<AtomicU32>) {
    let mut api = FakeApi::new(
        provider,
        issues
            .into_iter()
            .map(|issue| FakeApi::issue(provider, issue))
            .collect(),
    );
    let list_calls = Arc::new(AtomicU32::new(0));
    let get_calls = Arc::new(AtomicU32::new(0));
    api.list_calls = list_calls.clone();
    api.get_calls = get_calls.clone();
    (
        HostedIssuesBackend {
            workspace: Workspace::open(env!("CARGO_MANIFEST_DIR")).expect("workspace"),
            read_only: false,
            api: Box::new(api),
            provider,
            repo: "owner/repo".into(),
            web_base: "https://example.test/owner/repo".into(),
            api_base: "https://example.test/api".into(),
            cache: Some(Arc::new(IssueCache::new(64))),
        },
        list_calls,
        get_calls,
    )
}

#[test]
fn snapshot_groups_efforts_and_resolves_unified_conventions() {
    let backend = backend(
        Provider::GitHub,
        vec![
            remote(
                "1",
                "探索地图",
                "Effort: alpha\nKind: map\n\n## 目的\n\n地图正文\n",
                &["wayfinder:map"],
                true,
            ),
            remote(
                "2",
                "实施规格",
                "Effort: alpha\nKind: spec\n\n## 范围\n\n规格正文\n",
                &["wayfinder:spec", "ready-for-agent"],
                true,
            ),
            remote(
                "3",
                "任务一",
                "Effort: alpha\nType: bug\nPart of: #1\nBlocked by: #4\n\n正文\n\n## 进度\n\n- 40% 做到一半\n",
                &["bug", "ready-for-agent"],
                true,
            ),
            remote("4", "前置任务", "Effort: alpha\n\n前置正文\n", &["wayfinder:task"], true),
            remote("5", "未分组任务", "没有顶部约定\n", &[], true),
        ],
    );
    let snapshot = backend.snapshot().expect("snapshot");
    assert_eq!(snapshot.backend, "github-issues");
    assert_eq!(snapshot.tracker_root, "github-issues:owner/repo");
    let alpha = snapshot
        .efforts
        .iter()
        .find(|effort| effort.slug == "alpha")
        .expect("alpha effort");
    assert_eq!(alpha.title, "探索地图");
    assert!(alpha.map.is_some());
    assert!(alpha.spec.is_some());
    assert_eq!(alpha.issues.len(), 2);
    let task = alpha
        .issues
        .iter()
        .find(|issue| issue.id == "#3")
        .expect("task");
    assert_eq!(task.part_of.as_deref(), Some("alpha"));
    assert_eq!(task.blocked_by, vec!["4"]);
    assert_eq!(task.blocked_by_ids, vec!["#4"]);
    assert_eq!(task.progress, Some(40));
    assert_eq!(task.issue_type.as_deref(), Some("bug"));
    assert_eq!(
        task.open.url.as_deref(),
        Some("https://example.test/github-issues/issues/3")
    );
    let inbox = snapshot
        .efforts
        .iter()
        .find(|effort| effort.slug == "inbox")
        .expect("inbox");
    assert_eq!(inbox.title, "未分组");
    assert_eq!(inbox.issues.len(), 1);
}

#[test]
fn native_github_blocked_by_marks_ticket_blocked() {
    let blocker = remote("2", "前置任务", "Effort: alpha\n\n正文\n", &[], true);
    let mut task = remote(
        "3",
        "任务",
        "Effort: alpha\n\n## 依赖\n\nBlocked by: #2（说明）\n",
        &[],
        true,
    );
    // GitHub 原生 issue dependencies 给出的阻塞项；正文约定只在顶部元数据解析。
    task.native_blocked_by = Some(vec!["2".into()]);
    let backend = backend(Provider::GitHub, vec![blocker, task]);
    let snapshot = backend.snapshot_page(1, false).expect("snapshot");
    let alpha = snapshot
        .efforts
        .iter()
        .find(|effort| effort.slug == "alpha")
        .expect("alpha effort");
    let task = alpha
        .issues
        .iter()
        .find(|issue| issue.id == "#3")
        .expect("task");
    assert_eq!(task.blocked_by, vec!["2"]);
    assert_eq!(task.blocked_by_ids, vec!["#2"]);
    let detail = backend.issue_detail("#3").expect("detail");
    assert_eq!(detail.summary.blocked_by_ids, vec!["#2"]);
    let view = backend.map_tickets("alpha").expect("map tickets");
    let edge = view
        .edges
        .iter()
        .find(|edge| edge.from == "#3" && edge.to == "#2")
        .expect("blocked-by edge");
    assert_eq!(edge.blocker_open, Some(true));
}

#[test]
fn snapshot_page_fetches_50_at_a_time_and_marks_more() {
    let issues: Vec<RemoteIssue> = (1..=120)
        .map(|number| {
            remote(
                &number.to_string(),
                &format!("任务 {number}"),
                "没有顶部约定\n",
                &[],
                true,
            )
        })
        .collect();
    let backend = backend(Provider::GitHub, issues);

    let first = backend.snapshot_page(1, false).expect("page 1");
    let first_page = first.pagination.as_ref().expect("pagination");
    assert_eq!(first_page.page, 1);
    assert_eq!(first_page.page_size, ISSUE_PAGE_SIZE);
    assert!(first_page.has_more);
    let first_count: usize = first.efforts.iter().map(|effort| effort.issues.len()).sum();
    assert_eq!(first_count, 50);

    let third = backend.snapshot_page(3, false).expect("page 3");
    let third_page = third.pagination.as_ref().expect("pagination");
    assert_eq!(third_page.page, 3);
    assert!(!third_page.has_more);
    let third_count: usize = third.efforts.iter().map(|effort| effort.issues.len()).sum();
    assert_eq!(third_count, 20);
    assert!(backend.snapshot_page(0, false).is_err());
}

#[test]
fn snapshot_page_prioritizes_open_issues_even_when_all_page_is_closed() {
    let mut issues: Vec<RemoteIssue> = (1..=120)
        .map(|number| {
            remote(
                &number.to_string(),
                &format!("已完成 {number}"),
                "Effort: alpha\n\n正文\n",
                &[],
                false,
            )
        })
        .collect();
    issues.extend((121..=123).map(|number| {
        remote(
            &number.to_string(),
            &format!("可接 {number}"),
            "Effort: alpha\n\n正文\n",
            &[],
            true,
        )
    }));
    let backend = backend(Provider::GitHub, issues);
    let page = backend.snapshot_page(1, false).expect("page 1");
    let summaries: Vec<_> = page
        .efforts
        .iter()
        .flat_map(|effort| effort.issues.iter())
        .collect();
    assert_eq!(summaries.len(), 53);
    assert_eq!(summaries.iter().filter(|issue| issue.is_open).count(), 3);
    assert!(page.pagination.as_ref().expect("pagination").has_more);
}

#[test]
fn snapshot_page_includes_map_containers_behind_long_closed_history() {
    let mut issues: Vec<RemoteIssue> = (1..=120)
        .map(|number| {
            remote(
                &number.to_string(),
                &format!("已完成 {number}"),
                "Effort: alpha\n\n正文\n",
                &[],
                false,
            )
        })
        .collect();
    issues.extend([
        remote(
            "201",
            "旧地图一",
            "Effort: map-one\nKind: map\n\n## 目的\n\n地图\n",
            &["wayfinder:map"],
            false,
        ),
        remote(
            "202",
            "旧地图二",
            "Effort: map-two\nKind: map\n\n## 目的\n\n地图\n",
            &["wayfinder:map"],
            false,
        ),
    ]);
    let backend = backend(Provider::GitHub, issues);
    let page = backend.snapshot_page(1, false).expect("page 1");
    let maps: Vec<_> = page
        .efforts
        .iter()
        .filter(|effort| effort.map.is_some())
        .map(|effort| effort.slug.as_str())
        .collect();
    assert_eq!(maps, vec!["map-one", "map-two"]);
    let total_issues: usize = page
        .efforts
        .iter()
        .filter(|effort| effort.slug == "alpha")
        .map(|effort| effort.issues.len())
        .sum();
    assert_eq!(total_issues, 50);
}

#[test]
fn snapshot_page_includes_native_sub_issues_for_maps() {
    let mut issues: Vec<RemoteIssue> = (1..=60)
        .map(|number| {
            remote(
                &number.to_string(),
                &format!("已完成 {number}"),
                "Effort: alpha\n\n正文\n",
                &[],
                false,
            )
        })
        .collect();
    issues.push(remote(
        "100",
        "旧地图",
        "Effort: req\nKind: map\n\n## 目的\n\n地图\n",
        &["wayfinder:map"],
        false,
    ));
    for (key, title) in [("201", "子票甲"), ("202", "子票乙")] {
        let mut child = remote(
            key,
            title,
            &format!("<!-- DSH-ISSUE-KIND: ticket -->\n## Parent\n\n- #100 旧地图\n"),
            &["ready-for-agent"],
            false,
        );
        child.native_parent = Some("100".into());
        issues.push(child);
    }
    let backend = backend(Provider::GitHub, issues);
    let page = backend.snapshot_page(1, false).expect("page 1");
    let effort = page
        .efforts
        .iter()
        .find(|effort| effort.slug == "req")
        .expect("map effort");
    assert!(effort.map.is_some());
    assert_eq!(effort.issues.len(), 2);
    assert!(effort.issues.iter().all(|issue| !issue.is_open));
    assert!(effort
        .issues
        .iter()
        .all(|issue| issue.part_of.as_deref() == Some("req")));
    assert_eq!(
        effort
            .issues
            .iter()
            .map(|issue| issue.id.as_str())
            .collect::<Vec<_>>(),
        vec!["#201", "#202"]
    );
}

#[test]
fn issue_detail_does_not_fetch_every_issue_page() {
    let issues: Vec<RemoteIssue> = (1..=120)
        .map(|number| {
            remote(
                &number.to_string(),
                &format!("任务 {number}"),
                "Effort: alpha\n\n正文\n",
                &[],
                true,
            )
        })
        .collect();
    let (backend, list_calls, _get_calls) = backend_with_counter(Provider::GitHub, issues);
    let detail = backend.issue_detail("#60").expect("detail");
    assert_eq!(detail.summary.id, "#60");
    assert_eq!(detail.summary.effort, "alpha");
    assert_eq!(list_calls.load(Ordering::Relaxed), 0);
}

#[test]
fn map_and_spec_containers_have_detail_and_refresh() {
    let backend = backend(
        Provider::GitHub,
        vec![
            remote(
                "1",
                "地图",
                "Effort: alpha\nKind: map\n\n## 目的\n\n地图正文\n",
                &["wayfinder:map"],
                true,
            ),
            remote(
                "2",
                "规格",
                "Effort: alpha\nKind: spec\n\n## 范围\n\n规格正文\n",
                &["wayfinder:spec"],
                true,
            ),
        ],
    );
    let map = backend.issue_detail("#1").expect("map detail");
    assert_eq!(map.summary.issue_type.as_deref(), Some("map"));
    assert_eq!(map.summary.effort, "alpha");
    assert!(map.body.contains("地图正文"));
    let spec = backend
        .issue_detail_page("#2", true)
        .expect("spec detail refresh");
    assert_eq!(spec.summary.issue_type.as_deref(), Some("spec"));
    assert!(spec.body.contains("规格正文"));
}

#[test]
fn issue_detail_is_cached_until_refresh() {
    let issues = vec![remote("1", "任务", "Effort: alpha\n\n正文\n", &[], true)];
    let (backend, _list_calls, get_calls) = backend_with_counter(Provider::GitHub, issues);
    let first = backend.issue_detail("#1").expect("first detail");
    assert_eq!(first.summary.title, "任务");
    let second = backend.issue_detail("#1").expect("cached detail");
    assert_eq!(second.summary.title, "任务");
    assert_eq!(get_calls.load(Ordering::Relaxed), 1);
    let fresh = backend
        .issue_detail_page("#1", true)
        .expect("refresh detail");
    assert_eq!(fresh.summary.title, "任务");
    assert_eq!(get_calls.load(Ordering::Relaxed), 2);
}

#[test]
fn writes_use_labels_body_conventions_and_native_state() {
    let backend = backend(Provider::GitHub, Vec::new());
    let map = backend
        .create_document(&DocumentCreate {
            kind: "map".into(),
            effort: "alpha".into(),
            title: "探索地图".into(),
            body: Some("## 目的\n\n地图目标".into()),
            labels: Vec::new(),
        })
        .expect("map");
    assert_eq!(map.title, "探索地图");
    assert!(map.labels.contains(&"wayfinder:map".to_string()));
    assert!(map.open.url.is_some());

    let spec = backend
        .create_document(&DocumentCreate {
            kind: "spec".into(),
            effort: "alpha".into(),
            title: "实施规格".into(),
            body: None,
            labels: Vec::new(),
        })
        .expect("spec");
    assert!(spec.labels.contains(&"wayfinder:spec".to_string()));
    assert!(spec.labels.contains(&"ready-for-agent".to_string()));

    let blocker = backend
        .issue_create(&IssueCreate {
            effort: "alpha".into(),
            title: "前置任务".into(),
            body: Some("前置正文".into()),
            ..IssueCreate::default()
        })
        .expect("blocker");
    assert_eq!(blocker.id, "#3");
    let child = backend
        .issue_create(&IssueCreate {
            effort: "alpha".into(),
            title: "任务一".into(),
            body: Some("任务正文".into()),
            labels: vec!["bug".into(), "ready-for-agent".into()],
            issue_type: Some("bug".into()),
            blocked_by: vec![blocker.slug.clone()],
            part_of: Some("alpha".into()),
            ..IssueCreate::default()
        })
        .expect("child");
    assert_eq!(child.id, "#4");
    assert_eq!(child.part_of.as_deref(), Some("alpha"));
    assert_eq!(child.blocked_by_ids, vec!["#3"]);

    let raw = backend.api.get_issue("4").expect("raw child");
    assert!(raw.body.contains("Effort: alpha"), "{}", raw.body);
    assert!(raw.body.contains("Type: bug"), "{}", raw.body);
    assert!(raw.body.contains("Part of: #1"), "{}", raw.body);
    assert!(raw.body.contains("Blocked by: #3"), "{}", raw.body);

    let patched = backend
        .issue_patch(&IssuePatch {
            id: "#4".into(),
            title: Some("任务一（改）".into()),
            add_labels: vec!["backend".into()],
            remove_labels: vec!["bug".into()],
            assignees: Some(vec!["alice".into()]),
            close: true,
            close_reason: Some("验证通过".into()),
            body: Some("新正文".into()),
            progress: Some(ProgressUpdate {
                percent: 80,
                note: "收尾".into(),
            }),
            original_words: Some(OriginalWords {
                text: "原话".into(),
                source: "本会话".into(),
            }),
            comment: Some("进展评论".into()),
        })
        .expect("patch");
    assert_eq!(patched.summary.title, "任务一（改）");
    assert!(!patched.summary.is_open);
    assert!(!patched.summary.labels.contains(&"bug".to_string()));
    assert!(patched.summary.labels.contains(&"backend".to_string()));
    assert_eq!(patched.summary.assignees, vec!["alice"]);
    assert_eq!(patched.summary.progress, Some(80));
    assert!(patched.body.contains("新正文"));
    assert!(patched.body.contains("80% 收尾"));
    assert!(patched.body.contains("原话"));
    let comments: Vec<&str> = patched
        .comments
        .iter()
        .map(|comment| comment.body.as_str())
        .collect();
    assert_eq!(comments, vec!["验证通过", "进展评论"]);

    let linked = backend
        .issue_update(&IssueUpdate {
            id: "#4".into(),
            part_of: Some("alpha/spec".into()),
            blocked_by: Some(vec!["3".into()]),
            ..IssueUpdate::default()
        })
        .expect("update");
    assert_eq!(linked.summary.part_of.as_deref(), Some("alpha/spec"));
    let raw = backend.api.get_issue("4").expect("raw child");
    assert!(raw.body.contains("Part of: #2"), "{}", raw.body);
}

fn tool(backend: &HostedIssuesBackend, name: &str, args: Value) -> Value {
    let object = args.as_object().expect("args object");
    crate::agent_tools::dispatch(name, object, backend, None).expect("tool call")
}

#[test]
fn agent_tools_round_trip_through_hosted_backend_conventions() {
    let backend = backend(Provider::GitHub, Vec::new());
    let map = tool(
        &backend,
        "issue_create",
        json!({"kind": "map", "effort": "alpha", "title": "探索地图"}),
    );
    assert_eq!(map["status"], "ok", "{map}");
    assert_eq!(map["data"]["key"], "alpha");

    let child = tool(
        &backend,
        "issue_create",
        json!({
            "kind": "map-ticket",
            "effort": "alpha",
            "parentKey": "alpha",
            "title": "任务一",
            "label": "wayfinder:task"
        }),
    );
    assert_eq!(child["status"], "ok", "{child}");
    assert_eq!(child["data"]["parentKey"], "alpha");
    let child_key = child["data"]["key"]
        .as_str()
        .expect("child key")
        .to_string();

    let blocker = tool(
        &backend,
        "issue_create",
        json!({"kind": "issue", "effort": "alpha", "title": "前置任务"}),
    );
    assert_eq!(blocker["status"], "ok", "{blocker}");
    let blocker_key = blocker["data"]["key"]
        .as_str()
        .expect("blocker key")
        .to_string();

    let linked = tool(
        &backend,
        "map_link",
        json!({"key": child_key, "blockedBy": [blocker_key]}),
    );
    assert_eq!(linked["status"], "ok", "{linked}");

    let patched = tool(
        &backend,
        "issue_patch",
        json!({
            "key": child_key,
            "progress": {"percent": 50, "note": "一半"},
            "comment": "进度评论",
            "addLabels": ["backend"]
        }),
    );
    assert_eq!(patched["status"], "ok", "{patched}");

    let got = tool(
        &backend,
        "issue_get",
        json!({"key": child_key, "comments": 5}),
    );
    assert_eq!(got["status"], "ok", "{got}");
    assert_eq!(got["data"]["progress"]["percent"], 50);
    assert_eq!(got["data"]["commentCount"], 1);
    assert_eq!(got["data"]["blockedBy"][0]["key"], blocker_key);
}

#[test]
fn gitee_string_keys_are_stable_ids_and_parent_refs() {
    let backend = backend(
        Provider::Gitee,
        vec![
            remote(
                "I8K2MAP",
                "地图",
                "Effort: alpha\nKind: map\n\n正文\n",
                &["wayfinder:map"],
                true,
            ),
            remote(
                "I8K2L1",
                "任务",
                "Effort: alpha\nPart of: #I8K2MAP\n\n任务正文\n",
                &["ready-for-agent"],
                true,
            ),
        ],
    );
    let snapshot = backend.snapshot().expect("snapshot");
    let alpha = &snapshot.efforts[0];
    let task = &alpha.issues[0];
    assert_eq!(task.id, "#I8K2L1");
    assert_eq!(task.slug, "I8K2L1");
    assert_eq!(task.number, None);
    assert_eq!(task.part_of.as_deref(), Some("alpha"));
    let detail = backend.issue_detail("I8K2L1").expect("detail");
    assert_eq!(detail.summary.id, "#I8K2L1");
    let detail = backend.issue_detail("#I8K2L1").expect("detail with hash");
    assert_eq!(detail.summary.id, "#I8K2L1");
}

#[test]
fn repo_inference_handles_ssh_https_and_provider_mismatch() {
    let ssh = parse_remote_url("git@github.com:webxxxxx/plugins.git").expect("ssh");
    assert_eq!(ssh.host, "github.com");
    assert_eq!(ssh.path, "webxxxxx/plugins");
    let https =
        parse_remote_url("https://user:pass@gitlab.example.com/group/sub/repo.git").expect("https");
    assert_eq!(https.host, "gitlab.example.com");
    assert_eq!(https.path, "group/sub/repo");

    let config = Config {
        issues_repo: Some("owner/repo".into()),
        ..Config::default()
    };
    let (repo, host) = resolve_repo(Provider::GitHub, &config, &Some(ssh)).expect("repo");
    assert_eq!(repo, "owner/repo");
    assert_eq!(host.as_deref(), Some("github.com"));

    let gitlab = Config::default();
    let error = resolve_repo(
        Provider::Gitee,
        &gitlab,
        &Some(GitRemote {
            host: "github.com".into(),
            path: "owner/repo".into(),
        }),
    )
    .err()
    .expect("mismatch");
    assert!(error.contains("不匹配"));
}
