/// `glob` 单页输出的字节预算；与 `grep` 的 64KiB 总输出预算保持一致。
pub(super) const MAX_GLOB_OUTPUT_BYTES: usize = 64 * 1024;

/// 在条数分页之外限制单页路径输出的字节数，并返回继续分页所需的游标。
pub(super) fn page_results<'a>(
    results: &'a [String],
    offset: usize,
    limit: usize,
) -> (Vec<&'a str>, bool, Option<usize>) {
    let total = results.len();
    let start = offset.min(total);
    let mut end = start;
    let mut bytes = 0usize;
    while end < total && end - start < limit {
        let line = results[end].as_str();
        let separator = usize::from(end > start);
        if end > start
            && bytes
                .saturating_add(separator)
                .saturating_add(line.len())
                > MAX_GLOB_OUTPUT_BYTES
        {
            break;
        }
        bytes = bytes.saturating_add(separator).saturating_add(line.len());
        end += 1;
    }
    let has_more = end < total;
    let page = results[start..end]
        .iter()
        .map(String::as_str)
        .collect();
    (page, has_more, has_more.then_some(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_by_count_and_reports_next_offset() {
        let results = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let (page, has_more, next) = page_results(&results, 1, 1);
        assert_eq!(page, vec!["b"]);
        assert!(has_more);
        assert_eq!(next, Some(2));
    }

    #[test]
    fn stops_at_byte_budget_before_count_limit() {
        let results = vec!["a".repeat(40 * 1024), "b".repeat(40 * 1024)];
        let (page, has_more, next) = page_results(&results, 0, 10);
        assert_eq!(page.len(), 1);
        assert!(has_more);
        assert_eq!(next, Some(1));
        let (second, has_more, next) = page_results(&results, next.expect("next"), 10);
        assert_eq!(second.len(), 1);
        assert!(!has_more);
        assert_eq!(next, None);
    }

    #[test]
    fn oversized_single_entry_still_advances() {
        let results = vec!["x".repeat(MAX_GLOB_OUTPUT_BYTES + 1), "y".to_string()];
        let (page, has_more, next) = page_results(&results, 0, 10);
        assert_eq!(page.len(), 1);
        assert!(has_more);
        assert_eq!(next, Some(1));
    }
}
