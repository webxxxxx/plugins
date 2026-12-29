//! 保守的字符/token 估算与按 token 预算裁剪工具。

pub(crate) fn estimate_text_tokens(text: &str) -> u64 {
    // 代码、JSON 与压缩后的文本实际约 2.5~3 字符/token；按 3 字符/token 保守估算，
    // 避免 4 字符/token 低估导致请求在压缩触发前就超过模型上限。
    let mut tokens = 0_u64;
    let mut ascii_run = 0_u64;
    for character in text.chars() {
        if character.is_ascii() {
            ascii_run += 1;
            if ascii_run == 3 {
                tokens += 1;
                ascii_run = 0;
            }
        } else {
            tokens += 1;
        }
    }
    if ascii_run > 0 {
        tokens += 1;
    }
    tokens
}

/// 把文本裁剪到 token 估算预算内（仅在字符边界切割）。
pub(crate) fn clip_text_to_token_budget(text: &str, max_tokens: u64) -> (String, bool) {
    if estimate_text_tokens(text) <= max_tokens {
        return (text.to_string(), false);
    }
    let mut boundaries: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    boundaries.push(text.len());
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
    (text[..boundaries[low]].to_string(), true)
}
