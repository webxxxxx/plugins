//! 工具输出预览的结构感知摘录与 never-worse 质量门控。
//!
//! 目标是在把超大输出写成头尾预览时：表格保留可定位的采样行、日志保留
//! 省略区的错误行及上下文、替换前后至少满足收益门控，避免无收益改写。

use crate::context::estimate_text_tokens;

/// 预览中额外保留的最大行数。
const MAX_PRESERVED_LINES: usize = 20;
/// 预览中额外保留的最大字符数。
const MAX_PRESERVED_CHARS: usize = 4_000;
/// 单条保留行的最大字符数，避免超长单行重新撑爆预览。
const MAX_PRESERVED_LINE_CHARS: usize = 240;
/// never-worse 门控：替换后最多占原始字节的比例（百分比）。
const MAX_REPLACED_BYTES_PERCENT: usize = 72;
/// never-worse 门控：至少节省的字节数。
const MIN_BYTES_SAVED: usize = 500;

/// 一次结构化摘录结果：头、保留的省略区行（已带原始行号）、尾与省略字符数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Excerpt {
    pub head: String,
    pub middle: String,
    pub tail: String,
    pub omitted_chars: usize,
}

/// 按字符数切头尾，并从省略区保留表格采样行或错误行上下文。
pub(crate) fn structured_excerpt(content: &str, head_chars: usize, tail_chars: usize) -> Excerpt {
    let total = content.chars().count();
    let head_chars = head_chars.min(total);
    let tail_chars = tail_chars.min(total.saturating_sub(head_chars));
    let head: String = content.chars().take(head_chars).collect();
    let tail: String = content
        .chars()
        .skip(total.saturating_sub(tail_chars))
        .collect();
    let omitted_chars = total.saturating_sub(head_chars + tail_chars);
    let middle = if omitted_chars == 0 {
        String::new()
    } else {
        preserved_middle(content, head_chars, total.saturating_sub(tail_chars))
    };
    Excerpt {
        head,
        middle,
        tail,
        omitted_chars,
    }
}

/// 替换是否值得执行：压缩后 ≤72% 原始字节、至少省 500 字节、估算 token 严格下降。
pub(crate) fn should_replace(original: &str, candidate: &str) -> bool {
    let original_bytes = original.len();
    if original_bytes == 0 || candidate.is_empty() {
        return false;
    }
    let candidate_bytes = candidate.len();
    let saved = original_bytes.saturating_sub(candidate_bytes);
    if saved < MIN_BYTES_SAVED {
        return false;
    }
    if (candidate_bytes as u128) * 100
        > (original_bytes as u128) * (MAX_REPLACED_BYTES_PERCENT as u128)
    {
        return false;
    }
    estimate_text_tokens(candidate) < estimate_text_tokens(original)
}

/// 输出是否像错误/失败现场（显式失败、非零退出码或常见错误关键词）。
pub(crate) fn output_looks_like_error(content: &str, is_error: bool) -> bool {
    if is_error {
        return true;
    }
    if has_nonzero_exit_code(content) {
        return true;
    }
    let lower = content.to_lowercase();
    [
        "error",
        "fatal",
        "traceback",
        "timeout",
        "timed out",
        "exception",
        "panic",
        "assertion failed",
        "access denied",
        "permission denied",
    ]
    .iter()
    .any(|keyword| lower.contains(keyword))
}

/// 错误输出使用更高阈值，降低对排错现场的改写频率；0 仍表示禁用。
pub(crate) fn effective_threshold(base_chars: usize, content: &str, is_error: bool) -> usize {
    if base_chars == 0 {
        return 0;
    }
    if output_looks_like_error(content, is_error) {
        base_chars.saturating_mul(2)
    } else {
        base_chars
    }
}

fn has_nonzero_exit_code(content: &str) -> bool {
    let Some(start) = content.rfind("[exit code: ") else {
        return false;
    };
    let rest = &content[start + "[exit code: ".len()..];
    let Some(end) = rest.find(']') else {
        return false;
    };
    !matches!(rest[..end].trim(), "" | "0" | "none")
}

fn preserved_middle(content: &str, omitted_start: usize, omitted_end: usize) -> String {
    let all_lines: Vec<&str> = content.split_inclusive('\n').collect();
    if all_lines.len() < 2 {
        return String::new();
    }
    // 重新计算省略区完整行的真实行号，而不是省略区内部序号。
    let mut middle: Vec<(usize, &str)> = Vec::new();
    let mut line_no = 0_usize;
    let mut start_char = 0_usize;
    for line in &all_lines {
        line_no += 1;
        let line_chars = line.chars().count();
        let end_char = start_char + line_chars;
        if start_char >= omitted_start && end_char <= omitted_end {
            middle.push((line_no, *line));
        }
        start_char = end_char;
    }
    if middle.is_empty() {
        return String::new();
    }
    let table_like = middle.len() >= 6
        && middle
            .iter()
            .filter(|(_, line)| is_table_line(line))
            .count()
            * 100
            >= middle.len() * 70;
    let selected: Vec<(usize, &str)> = if table_like {
        let stride = middle.len().div_ceil(MAX_PRESERVED_LINES);
        middle
            .iter()
            .enumerate()
            .filter(|(index, _)| index % stride == 0)
            .map(|(_, line)| *line)
            .collect()
    } else {
        error_anchor_lines(&middle)
    };
    if selected.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (line_no, line) in selected {
        if out.chars().count() >= MAX_PRESERVED_CHARS {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let clipped = truncate_line(trimmed, MAX_PRESERVED_LINE_CHARS);
        out.push_str(&format!("L{line_no}: {clipped}\n"));
    }
    out.trim_end().to_string()
}

fn error_anchor_lines<'a>(middle: &'a [(usize, &'a str)]) -> Vec<(usize, &'a str)> {
    let mut selected = Vec::new();
    let mut anchors = 0_usize;
    let mut index = 0_usize;
    while index < middle.len() {
        if is_error_line(middle[index].1) {
            anchors += 1;
            if anchors > 25 {
                break;
            }
            let start = index.saturating_sub(1);
            let end = (index + 1).min(middle.len() - 1);
            for line in &middle[start..=end] {
                if selected.last().map(|(line_no, _)| *line_no) != Some(line.0) {
                    selected.push(*line);
                }
            }
            index = end + 1;
        } else {
            index += 1;
        }
    }
    selected
}

fn is_table_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.matches('|').count() >= 2
        || (trimmed.contains('\t') && trimmed.split('\t').count() >= 3)
}

fn is_error_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    [
        "error",
        "fatal",
        "traceback",
        "timeout",
        "timed out",
        "exception",
        "panic",
        "assertion failed",
        "access denied",
        "permission denied",
    ]
    .iter()
    .any(|keyword| lower.contains(keyword))
}

fn truncate_line(line: &str, max_chars: usize) -> String {
    let total = line.chars().count();
    if total <= max_chars {
        return line.to_string();
    }
    let head: String = line.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_worse_gate_rejects_small_or_insufficient_savings() {
        let original = "A".repeat(10_000);
        let too_small_save = "A".repeat(9_700);
        assert!(!should_replace(&original, &too_small_save));
        let too_large_ratio = "B".repeat(8_000);
        assert!(!should_replace(&original, &too_large_ratio));
        let acceptable = "B".repeat(3_000);
        assert!(should_replace(&original, &acceptable));
        assert!(!should_replace(&original, &original));
    }

    #[test]
    fn error_context_lines_are_preserved_from_omitted_middle() {
        let mut content = String::new();
        for line in 1..=200 {
            if line == 100 {
                content.push_str("ERROR could not connect to upstream\n");
            } else if line == 99 {
                content.push_str("context before failure\n");
            } else if line == 101 {
                content.push_str("context after failure\n");
            } else {
                content.push_str(&format!("line {line} payload payload payload\n"));
            }
        }
        let excerpt = structured_excerpt(&content, 500, 200);
        assert!(excerpt.omitted_chars > 0);
        assert!(excerpt.middle.contains("L99: context before failure"));
        assert!(excerpt.middle.contains("L100: ERROR could not connect"));
        assert!(excerpt.middle.contains("L101: context after failure"));
        assert!(!excerpt.middle.contains("line 50 "));
    }

    #[test]
    fn table_rows_are_sampled_with_original_line_numbers() {
        let mut content = String::new();
        for row in 1..=120 {
            content.push_str(&format!("| row-{row:03} | value-{row} | ok |\n"));
        }
        let excerpt = structured_excerpt(&content, 300, 200);
        assert!(excerpt.omitted_chars > 0);
        assert!(excerpt.middle.contains("L"));
        assert!(excerpt.middle.contains("| row-"));
        assert!(
            excerpt.middle.lines().count() <= MAX_PRESERVED_LINES,
            "表格采样行数应受上限约束"
        );
        assert!(
            !excerpt.middle.contains("row-060"),
            "采样应跳过相邻行而不是全量保留"
        );
    }

    #[test]
    fn error_output_uses_higher_threshold_but_zero_stays_disabled() {
        let error = "[stderr]\nERROR boom\n[exit code: 1]";
        assert_eq!(effective_threshold(8_192, error, false), 16_384);
        assert_eq!(effective_threshold(8_192, "normal output", false), 8_192);
        assert_eq!(effective_threshold(8_192, "normal output", true), 16_384);
        assert_eq!(effective_threshold(0, error, true), 0);
    }
}
