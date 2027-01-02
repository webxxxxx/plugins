/**
 * roving tabindex 的键盘索引计算：Tabs、SegmentedControl 共用。
 *
 * `enabled` 是可用项的下标列表（升序），`current` 是当前聚焦项下标。
 * 返回下一个应聚焦/激活的下标；键不相关或当前项不可用时返回 undefined。
 */
export function nextEnabledIndex(
  enabled: readonly number[],
  current: number,
  key: string,
): number | undefined {
  const position = enabled.indexOf(current);
  if (position < 0) return undefined;
  switch (key) {
    case "ArrowRight":
    case "ArrowDown":
      return enabled[(position + 1) % enabled.length];
    case "ArrowLeft":
    case "ArrowUp":
      return enabled[(position - 1 + enabled.length) % enabled.length];
    case "Home":
      return enabled[0];
    case "End":
      return enabled[enabled.length - 1];
    default:
      return undefined;
  }
}
