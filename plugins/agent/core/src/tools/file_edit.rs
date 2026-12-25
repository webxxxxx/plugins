//! `edit_file` 的精确文本替换：把 CRLF 与 LF 视为等价换行，
//! 写回时沿用文件现有换行风格，未命中的字节保持原样。

/// 替换结果与命中次数。
pub(crate) struct TextReplacement {
    pub(crate) text: String,
    pub(crate) count: usize,
}

/// 在 `content` 中把 `old` 替换为 `new`；`old` 为空或未命中时返回 `None`。
/// `old` / `new` 中的 CRLF 会归一化为 LF 后参与匹配，`new` 写回时再按文件换行风格展开。
pub(crate) fn replace_text(
    content: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> Option<TextReplacement> {
    let normalized_old = normalize_crlf(old);
    if normalized_old.is_empty() {
        return None;
    }
    let normalized_new = normalize_crlf(new);
    let (normalized_content, offsets) = normalize_with_offsets(content);
    let matches: Vec<(usize, usize)> = normalized_content
        .match_indices(&normalized_old)
        .map(|(start, matched)| (start, start + matched.len()))
        .collect();
    if matches.is_empty() {
        return None;
    }
    let count = if replace_all { matches.len() } else { 1 };
    let replacement = match preferred_eol(content) {
        "\r\n" => normalized_new.replace('\n', "\r\n"),
        _ => normalized_new,
    };
    let mut text = content.to_string();
    for &(start, end) in matches[..count].iter().rev() {
        text.replace_range(offsets[start]..offsets[end], &replacement);
    }
    Some(TextReplacement { text, count })
}

fn normalize_crlf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// 归一化 CRLF，同时记录每个归一化字节边界对应的原始字节偏移，
/// 以便只替换命中的原文区间，保留其它行原有的换行。
fn normalize_with_offsets(text: &str) -> (String, Vec<usize>) {
    let mut normalized = String::with_capacity(text.len());
    let mut offsets = Vec::with_capacity(text.len() + 1);
    offsets.push(0);
    let mut original_offset = 0;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
            normalized.push('\n');
            original_offset += 2;
            offsets.push(original_offset);
        } else {
            let len = ch.len_utf8();
            normalized.push(ch);
            for step in 1..=len {
                offsets.push(original_offset + step);
            }
            original_offset += len;
        }
    }
    (normalized, offsets)
}

/// 文件换行风格按多数决定；混合文件中只有替换文本展开为选定风格。
fn preferred_eol(content: &str) -> &'static str {
    let crlf = content.matches("\r\n").count();
    let lone_lf = content.matches('\n').count() - crlf;
    if crlf > lone_lf {
        "\r\n"
    } else {
        "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(content: &str, old: &str, new: &str, replace_all: bool) -> TextReplacement {
        replace_text(content, old, new, replace_all).expect("应找到匹配")
    }

    #[test]
    fn crlf_file_matches_lf_anchor_and_keeps_crlf() {
        let result = apply("a\r\nb\r\nc\r\n", "b\nc", "B\nC", false);
        assert_eq!(result.text, "a\r\nB\r\nC\r\n");
        assert_eq!(result.count, 1);
    }

    #[test]
    fn lf_file_matches_crlf_anchor_and_keeps_lf() {
        let result = apply("a\nb\nc\n", "b\r\nc", "B\r\nC", false);
        assert_eq!(result.text, "a\nB\nC\n");
        assert_eq!(result.count, 1);
    }

    #[test]
    fn mixed_eol_keeps_untouched_bytes() {
        let result = apply("a\r\nb\nc\r\n", "b", "B\nB2", false);
        assert_eq!(result.text, "a\r\nB\r\nB2\nc\r\n");
        assert_eq!(result.count, 1);
    }

    #[test]
    fn replace_all_counts_matches_in_crlf_file() {
        let result = apply("a\r\na\r\n", "a", "b", true);
        assert_eq!(result.text, "b\r\nb\r\n");
        assert_eq!(result.count, 2);
    }

    #[test]
    fn unmatched_or_empty_anchor_returns_none() {
        assert!(replace_text("a\nb\n", "x", "y", false).is_none());
        assert!(replace_text("a\nb\n", "", "y", false).is_none());
    }
}
