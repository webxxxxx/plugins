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
    load_workspace_instructions_with_budget(workspace, WORKSPACE_RULE_TOKEN_BUDGET)
}

pub(crate) fn load_workspace_instructions_with_budget(
    workspace: &Path,
    max_tokens: u64,
) -> Option<String> {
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
    let max_tokens = max_tokens.max(1);
    if estimate_text_tokens(&full) > max_tokens {
        let marker = format!(
            "\n\n[工作区规则已按 {max_tokens} token 预算截断；完整文件请用 read_file 读取: {}]",
            names.join(", ")
        );
        let marker_tokens = estimate_text_tokens(&marker);
        let body_budget = max_tokens
            .saturating_sub(marker_tokens)
            .max(1);
        full = format!("{}{}", clip_to_tokens(&full, body_budget), marker);
    }
    Some(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_rules_honor_supplied_token_budget() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            temp.path().join("AGENTS.md"),
            "a".repeat(30_000),
        )
        .expect("write rules");
        let rules =
            load_workspace_instructions_with_budget(temp.path(), 400).expect("rules");
        assert!(estimate_text_tokens(&rules) <= 400);
        assert!(rules.contains("已按 400 token 预算截断"));
        assert!(rules.contains("AGENTS.md"));
    }
}
