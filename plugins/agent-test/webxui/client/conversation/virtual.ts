export interface TranscriptRow {
  readonly id: string;
  readonly index: number;
  readonly top: number;
  readonly height: number;
}

export interface TranscriptLayout {
  readonly totalHeight: number;
  readonly rows: readonly TranscriptRow[];
  readonly topSpacer: number;
  readonly bottomSpacer: number;
}

/** 变高虚拟列表布局：只有已测量的行用真实高度，其余用估算值。 */
export function layoutTranscript(
  ids: readonly string[],
  measured: Readonly<Record<string, number>>,
  estimateHeight: number,
  scrollTop: number,
  viewportHeight: number,
  overscan: number,
): TranscriptLayout {
  const heights = ids.map((id) => {
    const height = measured[id];
    return typeof height === "number" && Number.isFinite(height) && height > 0 ? height : estimateHeight;
  });
  const tops: number[] = [];
  let total = 0;
  for (let index = 0; index < ids.length; index += 1) {
    tops.push(total);
    total += heights[index] ?? estimateHeight;
  }
  const visibleTop = Math.max(0, scrollTop - estimateHeight * overscan);
  const visibleBottom = scrollTop + viewportHeight + estimateHeight * overscan;
  let start = 0;
  while (start < ids.length && (tops[start] ?? 0) + (heights[start] ?? 0) < visibleTop) start += 1;
  let end = start;
  while (end < ids.length && (tops[end] ?? 0) < visibleBottom) end += 1;
  const rows: TranscriptRow[] = [];
  for (let index = start; index < end; index += 1) {
    rows.push({
      id: ids[index]!,
      index,
      top: tops[index] ?? 0,
      height: heights[index] ?? estimateHeight,
    });
  }
  const topSpacer = rows.length === 0 ? 0 : rows[0]!.top;
  const last = rows[rows.length - 1];
  const consumed = last === undefined ? 0 : last.top + last.height;
  return {
    totalHeight: total,
    rows,
    topSpacer,
    bottomSpacer: Math.max(0, total - consumed),
  };
}

export function sameKeys(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((key, index) => key === right[index]);
}
