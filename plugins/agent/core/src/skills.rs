use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use thiserror::Error;
use walkdir::WalkDir;

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolSpec};

/// 技能加载或调用错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SkillError {
    #[error("技能 IO 错误：{0}")]
    Io(String),
    #[error("技能 frontmatter 无效：{0}")]
    Frontmatter(String),
    #[error("未知技能：{0}")]
    UnknownSkill(String),
    #[error("技能元数据缺失：{0}")]
    MissingMetadata(String),
    #[error("重复技能：{0}")]
    DuplicateSkill(String),
    #[error("技能资源路径无效：{0}")]
    InvalidResource(String),
    #[error("无效的技能显式调用：{0}")]
    InvalidInvocation(String),
    #[error("未知命令：{0}")]
    UnknownCommand(String),
    #[error("未配置技能源")]
    SourceUnavailable,
}

/// 可替换的技能来源。
pub trait SkillSource: Send + Sync {
    /// 加载完整技能目录。
    fn load(&self) -> Result<SkillCatalog, SkillError>;
}

/// 从本地目录发现 SKILL.md 的技能源。
#[derive(Debug, Clone)]
pub struct DirectorySkillSource {
    root: PathBuf,
}

impl DirectorySkillSource {
    /// 以技能根目录创建本地技能源。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 技能根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl SkillSource for DirectorySkillSource {
    fn load(&self) -> Result<SkillCatalog, SkillError> {
        SkillCatalog::load_from_dir(&self.root)
    }
}

/// 技能目录中的一项技能。
#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub disable_model_invocation: bool,
    pub argument_hint: Option<String>,
    /// SKILL.md 的正文（frontmatter 之后）。
    pub body: String,
    /// SKILL.md 原始文本。
    pub content: String,
    /// 技能所在目录，资源相对此目录解析。
    pub directory: PathBuf,
}

/// 技能概要元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    pub disable_model_invocation: bool,
    pub argument_hint: Option<String>,
}

/// 一次显式技能调用的解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplicitInvocation {
    pub skill_name: String,
    pub arguments: String,
}

/// 已加载的技能目录。
#[derive(Debug, Clone, Default)]
pub struct SkillCatalog {
    skills: BTreeMap<String, Skill>,
}

impl SkillSource for SkillCatalog {
    fn load(&self) -> Result<SkillCatalog, SkillError> {
        Ok(self.clone())
    }
}

#[derive(Debug, Deserialize)]
struct Frontmatter {
    name: String,
    description: String,
    #[serde(default, rename = "disable-model-invocation")]
    disable_model_invocation: bool,
    #[serde(default, rename = "argument-hint")]
    argument_hint: Option<String>,
}

impl SkillCatalog {
    /// 递归发现目录下的所有 `SKILL.md` 并加载。
    pub fn load_from_dir(root: impl AsRef<Path>) -> Result<Self, SkillError> {
        let root = root.as_ref();
        let mut paths = Vec::new();
        for entry in WalkDir::new(root).follow_links(false) {
            let entry = entry.map_err(|error| SkillError::Io(error.to_string()))?;
            if entry.file_type().is_file() && entry.file_name() == "SKILL.md" {
                paths.push(entry.into_path());
            }
        }
        paths.sort();
        let mut skills = Vec::with_capacity(paths.len());
        for path in paths {
            skills.push(load_skill_file(&path)?);
        }
        Self::from_skills(skills)
    }

    /// 从已有技能列表构建目录。
    pub fn from_skills(skills: Vec<Skill>) -> Result<Self, SkillError> {
        let mut catalog = Self::default();
        for skill in skills {
            if catalog.skills.contains_key(&skill.name) {
                return Err(SkillError::DuplicateSkill(skill.name));
            }
            catalog.skills.insert(skill.name.clone(), skill);
        }
        Ok(catalog)
    }

    /// 技能总数（包含 `disable-model-invocation` 技能）。
    pub fn len(&self) -> usize {
        self.skills.len()
    }

    /// 是否没有任何技能。
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }

    /// 全部技能概要（包含隐藏技能）。
    pub fn list(&self) -> Vec<SkillSummary> {
        self.skills.values().map(summary_of).collect()
    }

    /// 模型可自动发现的技能概要。
    pub fn model_visible(&self) -> Vec<SkillSummary> {
        self.skills
            .values()
            .filter(|skill| !skill.disable_model_invocation)
            .map(summary_of)
            .collect()
    }

    /// 按名称取得技能（包含隐藏技能）。
    pub fn get(&self, name: &str) -> Option<&Skill> {
        self.skills.get(name)
    }

    /// 按名称取得技能或返回未知技能错误。
    pub fn skill(&self, name: &str) -> Result<&Skill, SkillError> {
        self.skills
            .get(name)
            .ok_or_else(|| SkillError::UnknownSkill(name.to_string()))
    }

    /// 解析 `/name` 与 `/skill:name` 形式的显式技能调用。
    pub fn resolve_explicit(&self, input: &str) -> Result<ExplicitInvocation, SkillError> {
        let trimmed = input.trim_start();
        let Some(rest) = trimmed.strip_prefix('/') else {
            return Err(SkillError::InvalidInvocation(
                "显式调用必须以 / 开头".to_string(),
            ));
        };
        let mut parts = rest.splitn(2, |character: char| character.is_whitespace());
        let token = parts.next().unwrap_or("");
        let arguments = parts.next().unwrap_or("").trim().to_string();
        let name = token.strip_prefix("skill:").unwrap_or(token);
        if name.is_empty() {
            return Err(SkillError::InvalidInvocation("技能名不能为空".to_string()));
        }
        if !self.skills.contains_key(name) {
            return Err(SkillError::UnknownSkill(name.to_string()));
        }
        Ok(ExplicitInvocation {
            skill_name: name.to_string(),
            arguments,
        })
    }

    /// 在技能目录内读取一个资源文件。
    pub fn read_resource(&self, skill_name: &str, relative: &str) -> Result<Vec<u8>, SkillError> {
        let skill = self.skill(skill_name)?;
        let relative_path = Path::new(relative);
        if relative_path.is_absolute() {
            return Err(SkillError::InvalidResource(relative.to_string()));
        }
        let mut safe = PathBuf::new();
        for component in relative_path.components() {
            match component {
                Component::Normal(part) => safe.push(part),
                Component::CurDir => {}
                _ => return Err(SkillError::InvalidResource(relative.to_string())),
            }
        }
        if safe.as_os_str().is_empty() {
            return Err(SkillError::InvalidResource(relative.to_string()));
        }
        let root = std::fs::canonicalize(&skill.directory)
            .map_err(|error| SkillError::Io(error.to_string()))?;
        let candidate = root.join(&safe);
        let canonical =
            std::fs::canonicalize(&candidate).map_err(|error| SkillError::Io(error.to_string()))?;
        if !canonical.starts_with(&root) {
            return Err(SkillError::InvalidResource(relative.to_string()));
        }
        std::fs::read(canonical).map_err(|error| SkillError::Io(error.to_string()))
    }

    /// 读取 UTF-8 技能资源文本。
    pub fn read_resource_text(
        &self,
        skill_name: &str,
        relative: &str,
    ) -> Result<String, SkillError> {
        let bytes = self.read_resource(skill_name, relative)?;
        String::from_utf8(bytes).map_err(|error| SkillError::Io(error.to_string()))
    }
}

fn summary_of(skill: &Skill) -> SkillSummary {
    SkillSummary {
        name: skill.name.clone(),
        description: skill.description.clone(),
        disable_model_invocation: skill.disable_model_invocation,
        argument_hint: skill.argument_hint.clone(),
    }
}

fn load_skill_file(path: &Path) -> Result<Skill, SkillError> {
    let content =
        std::fs::read_to_string(path).map_err(|error| SkillError::Io(error.to_string()))?;
    let (frontmatter_text, body) = split_frontmatter(&content)?;
    let frontmatter: Frontmatter = serde_yaml::from_str(&frontmatter_text)
        .map_err(|error| SkillError::Frontmatter(error.to_string()))?;
    if frontmatter.name.trim().is_empty() {
        return Err(SkillError::MissingMetadata("name".to_string()));
    }
    let directory = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(Skill {
        name: frontmatter.name.trim().to_string(),
        description: frontmatter.description,
        disable_model_invocation: frontmatter.disable_model_invocation,
        argument_hint: frontmatter.argument_hint,
        body,
        content,
        directory,
    })
}

fn split_frontmatter(content: &str) -> Result<(String, String), SkillError> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut offset = 0_usize;
    let mut opening_end = None;
    for line in content.split_inclusive('\n') {
        let line_without_eol = line.trim_end_matches(['\r', '\n']);
        let line_end = offset + line.len();
        match opening_end {
            None => {
                if line_without_eol != "---" {
                    return Err(SkillError::Frontmatter(
                        "SKILL.md 必须以 frontmatter 分隔符 --- 开始".to_string(),
                    ));
                }
                opening_end = Some(line_end);
            }
            Some(start) => {
                if line_without_eol == "---" {
                    return Ok((
                        content[start..offset].to_string(),
                        content[line_end..].to_string(),
                    ));
                }
            }
        }
        offset = line_end;
    }
    Err(SkillError::Frontmatter(
        "frontmatter 缺少结束分隔符 ---".to_string(),
    ))
}

pub(crate) struct SkillCatalogSource {
    source: Arc<dyn SkillSource>,
    cache: Mutex<Option<Arc<SkillCatalog>>>,
}

impl SkillCatalogSource {
    pub(crate) fn new(source: Arc<dyn SkillSource>) -> Self {
        Self {
            source,
            cache: Mutex::new(None),
        }
    }

    pub(crate) fn catalog(&self) -> Result<Arc<SkillCatalog>, SkillError> {
        let mut cache = self.cache.lock().expect("skill cache lock poisoned");
        if let Some(catalog) = cache.as_ref() {
            return Ok(Arc::clone(catalog));
        }
        let catalog = Arc::new(self.source.load()?);
        *cache = Some(Arc::clone(&catalog));
        Ok(catalog)
    }
}

pub(crate) struct SkillTool {
    skills: Arc<SkillCatalogSource>,
    max_chars: usize,
}

impl SkillTool {
    pub(crate) fn new(skills: Arc<SkillCatalogSource>, max_chars: usize) -> Self {
        Self { skills, max_chars }
    }
}

/// 按字符预算截断技能正文；截断时保留资源目录提示，便于按需读取技能资源。
pub(crate) fn truncate_skill_body(skill: &Skill, max_chars: usize) -> String {
    let total = skill.body.chars().count();
    if total <= max_chars {
        return skill.body.clone();
    }
    let mut clipped: String = skill.body.chars().take(max_chars).collect();
    clipped.push_str(&format!(
        "\n\n[技能正文已截断：原文 {total} 字符，超过上限 {max_chars} 字符。完整技能目录与资源：{}；请按需读取其中的资源文件，或调整 skill_max_chars。]",
        skill.directory.display()
    ));
    clipped
}

#[derive(Deserialize)]
struct SkillToolArguments {
    name: String,
}

/// Skill 工具目录中单个技能描述的最大字符数；完整正文由 Skill 工具按需加载。
const SKILL_DESCRIPTION_MAX_CHARS: usize = 100;

fn clip_skill_description(description: &str) -> String {
    let mut chars = description.chars();
    let clipped: String = chars.by_ref().take(SKILL_DESCRIPTION_MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{clipped}…")
    } else {
        clipped
    }
}

#[async_trait]
impl Tool for SkillTool {
    fn spec(&self) -> ToolSpec {
        let mut description =
            String::from("按名称加载一个模型可调用技能的完整正文。可加载的技能：\n");
        match self.skills.catalog() {
            Ok(catalog) => {
                for skill in catalog.model_visible() {
                    description.push_str(&format!(
                        "- {}: {}",
                        skill.name,
                        clip_skill_description(&skill.description)
                    ));
                    if let Some(hint) = skill.argument_hint {
                        description.push_str(&format!("（参数提示：{hint}）"));
                    }
                    description.push('\n');
                }
            }
            Err(error) => description.push_str(&format!("（技能加载失败：{error}）\n")),
        }
        ToolSpec::new(
            "Skill",
            description,
            json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "技能名"}
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let arguments: SkillToolArguments = serde_json::from_value(arguments)
            .map_err(|error| ToolError::InvalidArguments(error.to_string()))?;
        let catalog = self
            .skills
            .catalog()
            .map_err(|error| ToolError::Failed(error.to_string()))?;
        let skill = catalog
            .get(&arguments.name)
            .ok_or_else(|| ToolError::Failed(format!("未知技能：{}", arguments.name)))?;
        if skill.disable_model_invocation {
            return Err(ToolError::Failed(format!(
                "技能不可由模型调用：{}",
                arguments.name
            )));
        }
        Ok(ToolOutput::success(truncate_skill_body(skill, self.max_chars)))
    }
}
