use super::*;

/// 会话目录中的项目根；路径在项目注册或变更时规范化一次。

#[derive(Debug, Clone)]
struct CatalogProjectRoot {
    name: String,
    key: PathBuf,
    depth: usize,
}

#[derive(Debug, Clone)]
struct CatalogEntry {
    meta: SessionMeta,
    workspace_key: PathBuf,
    project: Option<String>,
}

#[derive(Debug, Default)]
struct CatalogInner {
    entries: HashMap<SessionId, CatalogEntry>,
    project_roots: Vec<CatalogProjectRoot>,
    project_counts: HashMap<String, usize>,
    project_sessions: HashMap<String, Vec<SessionId>>,
    children_by_root: HashMap<SessionId, Vec<SessionId>>,
    first_prompts: HashMap<SessionId, String>,
    prompt_sessions: HashMap<String, Vec<SessionId>>,
    /// 尚未进入提示词索引的会话；旧孤儿子会话匹配只补查这些会话，避免全量扫描。
    missing_prompts: HashSet<SessionId>,
    /// 列表可见数据变化时递增的目录版本。
    revision: u64,
}

fn project_for_key(roots: &[CatalogProjectRoot], key: &Path) -> Option<String> {
    let mut best: Option<(&str, usize)> = None;
    for root in roots {
        if key == root.key || key.starts_with(&root.key) {
            if best.is_none_or(|(_, depth)| root.depth > depth) {
                best = Some((root.name.as_str(), root.depth));
            }
        }
    }
    best.map(|(name, _)| name.to_string())
}

impl CatalogInner {
    fn project_for_key(&self, key: &Path) -> Option<String> {
        project_for_key(&self.project_roots, key)
    }

    fn remove_entry(&mut self, id: SessionId) -> Option<CatalogEntry> {
        let entry = self.entries.remove(&id)?;
        self.missing_prompts.remove(&id);
        if let Some(project) = &entry.project {
            if let Some(count) = self.project_counts.get_mut(project) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.project_counts.remove(project);
                }
            }
            if let Some(ids) = self.project_sessions.get_mut(project) {
                ids.retain(|session| *session != id);
                if ids.is_empty() {
                    self.project_sessions.remove(project);
                }
            }
        }
        if let Some(root) = entry.meta.root_session_id {
            if let Some(children) = self.children_by_root.get_mut(&root) {
                children.retain(|child| *child != id);
                if children.is_empty() {
                    self.children_by_root.remove(&root);
                }
            }
        }
        self.clear_prompt(id);
        Some(entry)
    }

    fn clear_prompt(&mut self, id: SessionId) {
        if let Some(prompt) = self.first_prompts.remove(&id) {
            if let Some(ids) = self.prompt_sessions.get_mut(&prompt) {
                ids.retain(|session| *session != id);
                if ids.is_empty() {
                    self.prompt_sessions.remove(&prompt);
                }
            }
        }
    }

    fn insert_entry(&mut self, meta: SessionMeta, prompt: Option<String>) {
        let workspace_key = compare_key(&meta.workspace);
        let project = self.project_for_key(&workspace_key);
        if let Some(project) = &project {
            *self.project_counts.entry(project.clone()).or_insert(0) += 1;
            self.project_sessions
                .entry(project.clone())
                .or_default()
                .push(meta.id);
        }
        if let Some(root) = meta.root_session_id {
            self.children_by_root.entry(root).or_default().push(meta.id);
        }
        let id = meta.id;
        self.entries.insert(
            id,
            CatalogEntry {
                meta,
                workspace_key,
                project,
            },
        );
        if let Some(prompt) = prompt.filter(|prompt| !prompt.is_empty()) {
            self.note_prompt(id, prompt);
        } else {
            self.missing_prompts.insert(id);
        }
    }

    fn note_prompt(&mut self, id: SessionId, prompt: String) {
        if !self.entries.contains_key(&id) {
            return;
        }
        if prompt.is_empty() {
            self.missing_prompts.insert(id);
            return;
        }
        self.clear_prompt(id);
        self.first_prompts.insert(id, prompt.clone());
        self.prompt_sessions.entry(prompt).or_default().push(id);
        self.missing_prompts.remove(&id);
    }

    fn rebuild_projects(&mut self, projects: &[Project]) {
        self.project_roots = projects.iter().map(project_root).collect();
        self.project_counts.clear();
        self.project_sessions.clear();
        let ids: Vec<SessionId> = self.entries.keys().copied().collect();
        for id in ids {
            let Some(entry) = self.entries.get(&id) else {
                continue;
            };
            let project = project_for_key(&self.project_roots, &entry.workspace_key);
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.project = project;
            }
        }
        let entries: Vec<(SessionId, Option<String>)> = self
            .entries
            .iter()
            .map(|(id, entry)| (*id, entry.project.clone()))
            .collect();
        for (id, project) in entries {
            if let Some(project) = project {
                *self.project_counts.entry(project.clone()).or_insert(0) += 1;
                self.project_sessions.entry(project).or_default().push(id);
            }
        }
    }
}

fn project_root(project: &Project) -> CatalogProjectRoot {
    let key = compare_key(&project.path);
    let depth = key.components().count();
    CatalogProjectRoot {
        name: project.name.clone(),
        key,
        depth,
    }
}

const SESSION_CATALOG_VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
struct SessionCatalogFile {
    version: u8,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    metas: Vec<SessionMeta>,
}

/// 会话目录：唯一维护会话元数据派生索引的内存投影。
///
/// 索引快照保存在插件 data 目录的 `session-catalog.json`，不写入用户项目目录。
/// 正常启动只读快照；写路径先落 `session-catalog.dirty` 标记，更新完会话元数据后再
/// 原子替换快照并清标记。启动时若标记仍在或快照损坏，才从会话 `meta.json` 重建。
pub(super) struct SessionCatalog {
    inner: StdMutex<CatalogInner>,
    snapshot_path: PathBuf,
    dirty_path: PathBuf,
}

impl SessionCatalog {
    pub(super) fn load(
        data_dir: &Path,
        projects: &[Project],
        session_index: &HashMap<String, SessionIndexEntry>,
        store: &JsonlSessionStore,
    ) -> Self {
        let snapshot_path = data_dir.join("session-catalog.json");
        let dirty_path = data_dir.join("session-catalog.dirty");
        let snapshot = if dirty_path.exists() {
            None
        } else {
            std::fs::read_to_string(&snapshot_path)
                .ok()
                .and_then(|text| serde_json::from_str::<SessionCatalogFile>(&text).ok())
                .filter(|file| file.version == SESSION_CATALOG_VERSION)
        };
        let (metas, revision, rebuilt) = match snapshot {
            Some(file) => (file.metas, file.revision, false),
            None => {
                let metas = match store.list_sessions() {
                    Ok(metas) => metas,
                    Err(error) => {
                        log_warn!("重建会话目录时读取会话列表失败：{error}");
                        Vec::new()
                    }
                };
                (metas, 0, true)
            }
        };
        store.prime_session_metas(metas.clone());
        let catalog = Self::from_metas(
            &metas,
            projects,
            session_index,
            revision,
            snapshot_path,
            dirty_path,
        );
        if rebuilt {
            catalog.persist();
        }
        catalog
    }

    fn from_metas(
        metas: &[SessionMeta],
        projects: &[Project],
        session_index: &HashMap<String, SessionIndexEntry>,
        revision: u64,
        snapshot_path: PathBuf,
        dirty_path: PathBuf,
    ) -> Self {
        let mut inner = CatalogInner {
            project_roots: projects.iter().map(project_root).collect(),
            revision,
            ..CatalogInner::default()
        };
        let mut ordered = metas.to_vec();
        ordered.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        for meta in ordered {
            let prompt = session_index
                .get(&meta.id.to_string())
                .map(|entry| entry.first_user_prompt.clone());
            inner.insert_entry(meta, prompt);
        }
        Self {
            inner: StdMutex::new(inner),
            snapshot_path,
            dirty_path,
        }
    }

    /// 元数据即将变化时先写 dirty 标记，崩溃后下次启动可识别并重建。
    pub(super) fn begin_change(&self) {
        if let Err(error) = write_text_atomic(&self.dirty_path, "dirty\n") {
            log_warn!("写入会话目录变更标记失败：{error}");
        }
    }

    /// 原子写入目录快照并清除 dirty 标记。
    pub(super) fn persist(&self) {
        let (metas, revision) = {
            let inner = self.inner.lock().expect("session catalog lock poisoned");
            let mut metas: Vec<SessionMeta> = inner
                .entries
                .values()
                .map(|entry| entry.meta.clone())
                .collect();
            metas.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
            (metas, inner.revision)
        };
        let file = SessionCatalogFile {
            version: SESSION_CATALOG_VERSION,
            revision,
            metas,
        };
        let text = match serde_json::to_string_pretty(&file) {
            Ok(text) => text,
            Err(error) => {
                log_warn!("序列化会话目录失败：{error}");
                return;
            }
        };
        if let Err(error) = write_text_atomic(&self.snapshot_path, &text) {
            log_warn!("写入会话目录快照失败：{error}");
            return;
        }
        match std::fs::remove_file(&self.dirty_path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => log_warn!("清理会话目录变更标记失败：{error}"),
        }
    }

    pub(super) fn upsert(&self, meta: &SessionMeta) {
        let mut inner = self.inner.lock().expect("session catalog lock poisoned");
        let prompt = inner.first_prompts.get(&meta.id).cloned();
        inner.remove_entry(meta.id);
        inner.insert_entry(meta.clone(), prompt);
        inner.revision = inner.revision.wrapping_add(1);
    }

    pub(super) fn remove(&self, session_id: SessionId) {
        let mut inner = self.inner.lock().expect("session catalog lock poisoned");
        inner.remove_entry(session_id);
        inner.revision = inner.revision.wrapping_add(1);
    }

    pub(super) fn resync_projects(&self, projects: &[Project]) {
        let mut inner = self.inner.lock().expect("session catalog lock poisoned");
        inner.rebuild_projects(projects);
        inner.revision = inner.revision.wrapping_add(1);
    }

    pub(super) fn revision(&self) -> u64 {
        self.inner
            .lock()
            .expect("session catalog lock poisoned")
            .revision
    }

    /// 递增目录版本并广播目录变化事件。
    pub(super) fn notify_change(&self, kind: &str, session_id: Option<SessionId>) {
        let revision;
        {
            let mut inner = self.inner.lock().expect("session catalog lock poisoned");
            inner.revision = inner.revision.wrapping_add(1);
            revision = inner.revision;
        }
        self.emit_event_at(revision, kind, session_id);
    }

    /// 以当前目录版本广播变化事件；用于已递增版本的元数据变更。
    pub(super) fn emit_event(&self, kind: &str, session_id: Option<SessionId>) {
        self.emit_event_at(self.revision(), kind, session_id);
    }

    fn emit_event_at(&self, revision: u64, kind: &str, session_id: Option<SessionId>) {
        emit(
            "notifications/message",
            json!({
                "type": "session_catalog_changed",
                "revision": revision,
                "kind": kind,
                "session_id": session_id.map(|id| id.to_string()),
            }),
        );
    }

    pub(super) fn note_first_prompt(&self, session_id: SessionId, prompt: &str) {
        let mut inner = self.inner.lock().expect("session catalog lock poisoned");
        inner.note_prompt(session_id, prompt.to_string());
    }

    pub(super) fn meta(&self, session_id: SessionId) -> Option<SessionMeta> {
        self.inner
            .lock()
            .expect("session catalog lock poisoned")
            .entries
            .get(&session_id)
            .map(|entry| entry.meta.clone())
    }

    pub(super) fn contains(&self, session_id: SessionId) -> bool {
        self.inner
            .lock()
            .expect("session catalog lock poisoned")
            .entries
            .contains_key(&session_id)
    }

    pub(super) fn metas(&self) -> Vec<SessionMeta> {
        let mut metas: Vec<SessionMeta> = self
            .inner
            .lock()
            .expect("session catalog lock poisoned")
            .entries
            .values()
            .map(|entry| entry.meta.clone())
            .collect();
        metas.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        metas
    }

    pub(super) fn project_for_session(&self, session_id: SessionId) -> Option<String> {
        self.inner
            .lock()
            .expect("session catalog lock poisoned")
            .entries
            .get(&session_id)
            .and_then(|entry| entry.project.clone())
    }

    pub(super) fn sessions_in_project(&self, project: &str) -> Vec<SessionMeta> {
        let inner = self.inner.lock().expect("session catalog lock poisoned");
        let mut metas: Vec<SessionMeta> = inner
            .project_sessions
            .get(project)
            .into_iter()
            .flatten()
            .filter_map(|id| inner.entries.get(id))
            .map(|entry| entry.meta.clone())
            .collect();
        metas.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        metas
    }

    pub(super) fn children_of_root(&self, root_id: SessionId) -> Vec<SessionMeta> {
        let inner = self.inner.lock().expect("session catalog lock poisoned");
        let mut metas: Vec<SessionMeta> = inner
            .children_by_root
            .get(&root_id)
            .into_iter()
            .flatten()
            .filter_map(|id| inner.entries.get(id))
            .map(|entry| entry.meta.clone())
            .collect();
        metas.sort_by_key(|meta| std::cmp::Reverse(meta.id.get()));
        metas
    }

    pub(super) fn first_prompt(&self, session_id: SessionId) -> Option<String> {
        self.inner
            .lock()
            .expect("session catalog lock poisoned")
            .first_prompts
            .get(&session_id)
            .cloned()
    }

    pub(super) fn unlinked_sessions_missing_prompt(&self) -> Vec<SessionMeta> {
        let inner = self.inner.lock().expect("session catalog lock poisoned");
        inner
            .missing_prompts
            .iter()
            .filter_map(|id| inner.entries.get(id))
            .filter(|entry| entry.meta.root_session_id.is_none())
            .map(|entry| entry.meta.clone())
            .collect()
    }

    pub(super) fn unlinked_sessions_with_prompt(&self, prompt: &str) -> Vec<SessionMeta> {
        let inner = self.inner.lock().expect("session catalog lock poisoned");
        inner
            .prompt_sessions
            .get(prompt)
            .into_iter()
            .flatten()
            .filter_map(|id| inner.entries.get(id))
            .filter(|entry| entry.meta.root_session_id.is_none())
            .map(|entry| entry.meta.clone())
            .collect()
    }

    pub(super) fn project_counts(&self) -> HashMap<String, usize> {
        self.inner
            .lock()
            .expect("session catalog lock poisoned")
            .project_counts
            .clone()
    }
}

/// 存储层创建/删除会话后的目录通知。
pub(super) struct CatalogObserver {
    catalog: Arc<SessionCatalog>,
    last_change: StdMutex<Option<(&'static str, SessionId)>>,
}

impl CatalogObserver {
    pub(super) fn new(catalog: Arc<SessionCatalog>) -> Self {
        Self {
            catalog,
            last_change: StdMutex::new(None),
        }
    }
}

impl agent_core::SessionMetaObserver for CatalogObserver {
    fn session_change_started(&self) {
        *self
            .last_change
            .lock()
            .expect("catalog observer lock poisoned") = None;
        self.catalog.begin_change();
    }

    fn session_created(&self, meta: &SessionMeta) {
        self.catalog.upsert(meta);
        *self
            .last_change
            .lock()
            .expect("catalog observer lock poisoned") =
            Some(("session_created", meta.id));
    }

    fn session_deleted(&self, session_id: SessionId) {
        self.catalog.remove(session_id);
        *self
            .last_change
            .lock()
            .expect("catalog observer lock poisoned") =
            Some(("session_deleted", session_id));
    }

    fn session_change_finished(&self) {
        self.catalog.persist();
        let last = self
            .last_change
            .lock()
            .expect("catalog observer lock poisoned")
            .take();
        if let Some((kind, session_id)) = last {
            self.catalog.emit_event(kind, Some(session_id));
        }
    }
}

impl AgentPlugin {
    pub(super) fn notify_catalog_change(&self, kind: &str, session_id: Option<SessionId>) {
        self.catalog.notify_change(kind, session_id);
    }
}
