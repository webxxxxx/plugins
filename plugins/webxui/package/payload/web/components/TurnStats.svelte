<script lang="ts">
  import type { TranscriptTurnStatsView } from "./conversation/transcript-data";
  import { formatElapsedDuration } from "./conversation/elapsed";

  let { stats }: { stats: TranscriptTurnStatsView } = $props();

  function formatTokenCount(value: number): string {
    const count = Math.max(0, value || 0);
    if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
    if (count >= 10_000) return `${Math.round(count / 1000)}K`;
    if (count >= 1000) return `${(count / 1000).toFixed(1).replace(/\.0$/, "")}K`;
    return String(Math.round(count));
  }

  const text = $derived.by(() => {
    const parts: string[] = [];
    if (stats.durationMs > 0) parts.push(`用时 ${formatElapsedDuration(stats.durationMs)}`);
    if (stats.total > 0) parts.push(`消耗 ${formatTokenCount(stats.total)} tokens`);
    if (stats.subagent > 0) parts.push(`含子会话 ${formatTokenCount(stats.subagent)} tokens`);
    return parts.join(" · ");
  });
  const title = $derived.by(() => {
    const parts: string[] = [];
    if (stats.durationMs > 0) parts.push(`耗时 ${stats.durationMs} ms`);
    if (stats.total > 0) {
      parts.push(
        `实际消耗 tokens ${stats.total}（未命中入 ${stats.input} / 出 ${stats.output}，已扣缓存命中 ${stats.hit}）${stats.subagent > 0 ? `，其中子会话 ${stats.subagent}` : ""}`,
      );
    }
    return parts.join(" · ");
  });
</script>

{#if text !== ""}
  <div class="wx-turn-stats" title={title}>{text}</div>
{/if}

<style>
  .wx-turn-stats { margin: 10px 0 2px; padding: 0 2px; color: #6b7280; font-size: 12.5px; line-height: 1.6; white-space: normal; overflow-wrap: anywhere; }
</style>
