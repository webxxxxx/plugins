use super::*;

/// 已登记项目。`name` 全局唯一，`path` 为规范化的绝对路径（目录必须包含 `.scratch`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Project {
    pub(super) name: String,
    pub(super) path: PathBuf,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ProjectRegistryFile {
    #[serde(default)]
    projects: Vec<Project>,
}

fn projects_file(data_dir: &Path) -> PathBuf {
    data_dir.join("projects.json")
}

/// 已登记项目只要目录还在就可继续使用；`.scratch` 被外部删除时自动补回。
pub(super) fn ensure_registered_project(project: &Project) -> Result<bool, String> {
    if !project.path.is_dir() {
        return Ok(false);
    }
    ensure_scratch_marker(&project.path)?;
    Ok(true)
}

/// 删除项目 `.scratch` 标记；标记已不存在时视为成功。
pub(super) fn remove_scratch_marker(path: &Path) -> Result<(), String> {
    let marker = path.join(".scratch");
    match std::fs::remove_dir_all(&marker) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "删除项目 .scratch 目录失败 {}：{error}",
            marker.display()
        )),
    }
}

/// 规范化项目路径用于展示与比较：绝对路径 + 存在时 canonicalize，去掉 Windows `\\?\` 前缀。
pub(super) fn normalize_project_path(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path)
        .map_err(|error| format!("解析目录路径失败 {}：{error}", path.display()))?;
    let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    Ok(reveal_display_path(&canonical))
}

/// 路径比较键：尽量解析符号链接、junction 与大小写。
pub(super) fn compare_key(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    reveal_display_path(&canonical)
}

fn same_name(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

pub(super) fn validate_project_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name.is_empty() {
        return Err("项目名不能为空".to_string());
    }
    if name.chars().count() > 64 {
        return Err("项目名不能超过 64 个字符".to_string());
    }
    if name == "." || name == ".." {
        return Err("项目名不能是 . 或 ..".to_string());
    }
    if name.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
    }) {
        return Err("项目名包含非法字符".to_string());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("项目名不能以点或空格结尾".to_string());
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    if WINDOWS_RESERVED_NAMES.contains(&stem.as_str()) {
        return Err(format!("项目名是系统保留名：{name}"));
    }
    Ok(name.to_string())
}

pub(super) fn find_project<'a>(projects: &'a [Project], name: &str) -> Option<&'a Project> {
    projects
        .iter()
        .find(|project| same_name(&project.name, name))
}

pub(super) fn find_project_by_path<'a>(
    projects: &'a [Project],
    path: &Path,
) -> Option<&'a Project> {
    let target = compare_key(path);
    projects
        .iter()
        .find(|project| compare_key(&project.path) == target)
}

/// 为 `project_open` 的同名不同路径目录生成确定性唯一别名。
pub(super) fn unique_project_name(projects: &[Project], base: &str, path: &Path) -> String {
    let digest = agent_core::sha256_hex(path.to_string_lossy().as_bytes());
    let short = &digest[..8];
    for attempt in 0..u32::MAX {
        let suffix = if attempt == 0 {
            format!("-{short}")
        } else {
            format!("-{short}-{}", attempt + 1)
        };
        let max_stem = 64usize.saturating_sub(suffix.chars().count());
        let mut stem: String = base.chars().take(max_stem).collect();
        while stem.ends_with('.') || stem.ends_with(' ') {
            stem.pop();
        }
        if stem.is_empty() {
            stem = "project".chars().take(max_stem).collect();
        }
        let candidate = format!("{stem}{suffix}");
        if find_project(projects, &candidate).is_none() {
            return candidate;
        }
    }
    unreachable!("project name suffix space exhausted")
}

/// 预计算项目根路径的比较键；批量匹配会话时避免为每个会话重复规范化全部项目路径。
pub(super) struct ProjectMatcher<'a> {
    projects: Vec<(&'a Project, PathBuf, usize)>,
}

impl<'a> ProjectMatcher<'a> {
    pub(super) fn new(projects: &'a [Project]) -> Self {
        let projects = projects
            .iter()
            .map(|project| {
                let root = compare_key(&project.path);
                let depth = root.components().count();
                (project, root, depth)
            })
            .collect();
        Self { projects }
    }

    pub(super) fn project_for_workspace(&self, workspace: &Path) -> Option<String> {
        let target = compare_key(workspace);
        let mut best: Option<(&Project, usize)> = None;
        for (project, root, depth) in &self.projects {
            if target == *root || target.starts_with(root) {
                if best.is_none_or(|(_, best_depth)| *depth > best_depth) {
                    best = Some((project, *depth));
                }
            }
        }
        best.map(|(project, _)| project.name.clone())
    }
}

/// 根据会话 workspace 查找所属项目；嵌套项目时取最长匹配根目录。
pub(super) fn project_for_workspace(projects: &[Project], workspace: &Path) -> Option<String> {
    ProjectMatcher::new(projects).project_for_workspace(workspace)
}

pub(super) fn project_names(projects: &[Project]) -> Vec<String> {
    let mut names: Vec<String> = projects
        .iter()
        .map(|project| project.name.clone())
        .collect();
    names.sort();
    names
}

pub(super) fn find_project_names(projects: &[Project], names: &[String]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for name in names {
        let Some(project) = find_project(projects, name) else {
            continue;
        };
        if let Ok(canonical) = std::fs::canonicalize(&project.path) {
            if canonical.is_dir() && !paths.contains(&canonical) {
                paths.push(canonical);
            }
        }
    }
    paths
}

/// 只扫描默认位置下已有的直接子项目，用于首次建立项目注册表。
fn discover_project_dirs(root: &Path) -> Vec<Project> {
    let mut projects = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return projects;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if !file_type.is_dir() || !path.join(".scratch").is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let Ok(name) = validate_project_name(name) else {
            continue;
        };
        let Ok(path) = normalize_project_path(&path) else {
            continue;
        };
        projects.push(Project { name, path });
    }
    projects.sort_by(|left, right| left.name.cmp(&right.name));
    projects
}

pub(super) fn load_projects(
    data_dir: &Path,
    default_workspace: &Path,
) -> Result<Vec<Project>, String> {
    let path = projects_file(data_dir);
    if path.exists() {
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("读取项目注册表失败 {}：{error}", path.display()))?;
        let registry: ProjectRegistryFile = serde_json::from_str(&text)
            .map_err(|error| format!("解析项目注册表失败 {}：{error}", path.display()))?;
        return Ok(registry.projects);
    }
    let _ = std::fs::create_dir_all(default_workspace);
    let projects = discover_project_dirs(default_workspace);
    save_projects(data_dir, &projects)?;
    Ok(projects)
}

pub(super) fn save_projects(data_dir: &Path, projects: &[Project]) -> Result<(), String> {
    let file = ProjectRegistryFile {
        projects: projects.to_vec(),
    };
    let text = serde_json::to_string_pretty(&file)
        .map_err(|error| format!("序列化项目注册表失败：{error}"))?;
    write_text_atomic(&projects_file(data_dir), &text)
        .map_err(|error| format!("保存项目注册表失败：{error}"))
}

impl AgentPlugin {
    pub(super) fn project_snapshot(&self) -> Vec<Project> {
        self.projects
            .lock()
            .expect("project registry lock poisoned")
            .clone()
    }

    pub(super) fn project_named(&self, name: &str) -> Option<Project> {
        let projects = self.project_snapshot();
        find_project(&projects, name).cloned()
    }

    pub(super) fn project_path_named(&self, name: &str) -> Option<PathBuf> {
        self.project_named(name).map(|project| project.path)
    }

    pub(super) fn project_display_path(&self, name: &str) -> Result<String, String> {
        let project = self
            .project_named(name)
            .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{name}"))?;
        if !ensure_registered_project(&project)? {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        Ok(project.path.display().to_string())
    }

    pub(super) fn project_for_workspace_name(&self, workspace: &Path) -> Option<String> {
        let projects = self.project_snapshot();
        project_for_workspace(&projects, workspace)
    }

    pub(super) fn project_name_list(&self) -> Vec<String> {
        project_names(&self.project_snapshot())
    }

    pub(super) fn registered_project_roots(&self) -> Vec<PathBuf> {
        let projects = self.project_snapshot();
        let mut roots = Vec::new();
        for project in projects {
            if let Ok(canonical) = std::fs::canonicalize(&project.path) {
                if canonical.is_dir() && !roots.contains(&canonical) {
                    roots.push(canonical);
                }
            }
        }
        roots
    }

    pub(super) fn commit_projects(&self, projects: Vec<Project>) -> Result<(), String> {
        save_projects(&self.data_dir, &projects)?;
        *self
            .projects
            .lock()
            .expect("project registry lock poisoned") = projects.clone();
        self.catalog.resync_projects(&projects);
        self.catalog.persist();
        self.catalog.emit_event("projects_changed", None);
        Ok(())
    }
}
