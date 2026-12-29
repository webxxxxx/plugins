use std::path::Path;

use crate::context::estimate_text_tokens;

const WORKSPACE_RULE_FILES: [&str; 2] = ["AGENTS.md", "GLAD.md"];
const WORKSPACE_RULE_MAX_BYTES: usize = 64 * 1024;
/// 工作区规则总 token 预算；超出时截断并给出完整文件路径。
const WORKSPACE_RULE_TOKEN_BUDGET: u64 = 4_000;

fn clip_to_tokens(text: &str, max_tokens: u64) -> &str {
    if estimate_text_tokens(text) <= max_tokens {
        return text;
    }
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut low = 0_usize;
    let mut high = boundaries.len().saturating_sub(1);
    while low < high {
        let middle = (low + high + 1) / 2;
        if estimate_text_tokens(&text[..boundaries[middle]]) <= max_tokens {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    &text[..boundaries[low]]
}

pub(crate) fn load_workspace_instructions(workspace: &Path) -> Option<String> {
    let root = std::fs::canonicalize(workspace).ok()?;
    let mut sections = Vec::new();
    let mut names = Vec::new();
    for name in WORKSPACE_RULE_FILES {
        let path = root.join(name);
        let Ok(canonical) = std::fs::canonicalize(&path) else {
            continue;
        };
        if !canonical.starts_with(&root) || !canonical.is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&canonical) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > WORKSPACE_RULE_MAX_BYTES {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        sections.push(format!("### {name}\n{trimmed}"));
        names.push(name);
    }
    if sections.is_empty() {
        return None;
    }
    let mut full = format!(
        "[工作区规则]\n以下规则来自当前项目工作区，需与系统指令一起遵守：\n{}",
        sections.join("\n\n")
    );
    if estimate_text_tokens(&full) > WORKSPACE_RULE_TOKEN_BUDGET {
        let marker = format!(
            "\n\n[工作区规则已按 {WORKSPACE_RULE_TOKEN_BUDGET} token 预算截断；完整文件请用 read_file 读取: {}]",
            names.join(", ")
        );
        let marker_tokens = estimate_text_tokens(&marker);
        let body_budget = WORKSPACE_RULE_TOKEN_BUDGET
            .saturating_sub(marker_tokens)
            .max(1);
        full = format!("{}{}", clip_to_tokens(&full, body_budget), marker);
    }
    Some(full)
}
