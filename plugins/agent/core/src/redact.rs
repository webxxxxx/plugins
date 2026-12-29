use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

/// 本地会话日志的脱敏器。
///
/// 调用方可以追加已知 secret；另外尽力匹配常见的 `sk-`/`rk-`/`pk-` 形态密钥。
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    literals: Vec<String>,
}

impl Redactor {
    /// 创建空脱敏器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 追加一个已知 secret。
    pub fn with_secret(mut self, secret: impl Into<String>) -> Self {
        let secret = secret.into();
        if !secret.is_empty() {
            self.literals.push(secret);
            self.literals
                .sort_by_key(|left| std::cmp::Reverse(left.len()));
            self.literals.dedup();
        }
        self
    }

    /// 脱敏一段文本。
    pub fn redact_text(&self, input: &str) -> String {
        let mut output = input.to_string();
        for secret in &self.literals {
            if !secret.is_empty() {
                output = output.replace(secret, "[REDACTED]");
            }
        }
        static KEY_PATTERN: OnceLock<Regex> = OnceLock::new();
        let key_pattern = KEY_PATTERN.get_or_init(|| {
            Regex::new(r"\b(?:sk|rk|pk)-[A-Za-z0-9_-]{16,}\b")
                .expect("redaction pattern must compile")
        });
        key_pattern.replace_all(&output, "[REDACTED]").into_owned()
    }

    /// 已知字面 secret 的最大字节长度；流式写入据此保留安全尾缓冲。
    pub(crate) fn max_literal_bytes(&self) -> usize {
        self.literals.iter().map(String::len).max().unwrap_or(0)
    }

    /// 递归脱敏 JSON 中的字符串值。
    pub fn redact_value(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.redact_text(text),
            Value::Array(items) => {
                for item in items {
                    self.redact_value(item);
                }
            }
            Value::Object(map) => {
                for item in map.values_mut() {
                    self.redact_value(item);
                }
            }
            _ => {}
        }
    }
}
