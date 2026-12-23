<script lang="ts">
  let {
    usage = null,
    contextTokens = 0,
    contextWindow = 0,
    compactionThreshold = 0,
    contextPolicy = null,
    compactions = [],
    contextMaintenance = [],
    contextSavings = null,
  }: {
    usage?: Record<string, unknown> | null;
    contextTokens?: number;
    contextWindow?: number;
    compactionThreshold?: number;
    contextPolicy?: Record<string, unknown> | null;
    compactions?: readonly Record<string, unknown>[];
    contextMaintenance?: readonly Record<string, unknown>[];
    contextSavings?: Record<string, unknown> | null;
  } = $props();
  let open = $state(false);
  const labels: Record<string, string> = {
    tool_result_pruned: "工具结果裁剪",
    tool_result_spilled: "工具结果外溢",
    tool_result_deduped: "工具结果去重",
    active_state_reattached: "活跃状态已重挂",
    summary_degraded: "摘要降级",
    compactions: "历史压缩",
  };

  function formatTokens(value: unknown): string {
    const count = Math.max(0, Number(value) || 0);
    if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
    if (count >= 10_000) return `${Math.round(count / 1000)}K`;
    if (count >= 1000) return `${(count / 1000).toFixed(1).replace(/\.0$/, "")}K`;
    return String(Math.round(count));
  }

  function cachePercent(): string {
    if (usage === null) return "—";
    const hit = Math.max(0, Number(usage.cache_hit_tokens) || 0);
    const miss = Math.max(0, Number(usage.cache_miss_tokens) || 0);
    const total = hit + miss || Math.max(0, Number(usage.input_tokens) || 0);
    if (total <= 0) return "—";
    return `${Math.round((hit / total) * 100)}%`;
  }

  const percent = $derived(
    contextWindow > 0 ? Math.max(0, Math.round((contextTokens / contextWindow) * 100)) : 0,
  );
  const thresholdPercent = $derived(
    contextWindow > 0 && compactionThreshold > 0
      ? Math.round((compactionThreshold / contextWindow) * 100)
      : 0,
  );
  const lastMaintenance = $derived(
    contextMaintenance.length > 0
      ? contextMaintenance[contextMaintenance.length - 1]
      : null,
  );
  const consumed = $derived(
    usage === null
      ? 0
      : Math.max(
          0,
          (Number(usage.total_tokens) || 0) - (Number(usage.cache_hit_tokens) || 0),
        ),
  );
  const uncachedInput = $derived(
    usage === null
      ? 0
      : Math.max(0, (Number(usage.input_tokens) || 0) - (Number(usage.cache_hit_tokens) || 0)),
  );
  const outputTokens = $derived(
    usage === null ? 0 : Math.max(0, Number(usage.output_tokens) || 0),
  );
</script>

<div class="agent-context-usage">
  {#if usage !== null}
    <span class="agent-session-token-stats">本会话 tokens {formatTokens(consumed)} · 未命中入
      {formatTokens(uncachedInput)} / 出 {formatTokens(outputTokens)}</span>
  {/if}
  <button
    type="button"
    aria-label="查看上下文用量"
    aria-expanded={open}
    onclick={() => (open = !open)}
  >{contextWindow > 0
      ? `上下文 ${percent}% · ${formatTokens(contextTokens)}/${formatTokens(contextWindow)}`
      : "上下文 —"}</button>
  {#if open}
    <div
      class="agent-context-dialog"
      role="dialog"
      aria-modal="false"
      aria-label="上下文用量"
      tabindex="-1"
      onkeydown={(event) => {
        if (event.key === "Escape") open = false;
      }}
    >
      <header>
        <h3>上下文用量</h3>
        <button type="button" aria-label="关闭上下文用量" onclick={() => (open = false)}>关闭</button>
      </header>
      {#if contextWindow <= 0}
        <p class="agent-context-empty">上下文占用数据加载中…</p>
      {:else}
        <div class="agent-context-hero">
          <strong>{percent}%</strong>
          <span>{formatTokens(contextTokens)} / {formatTokens(contextWindow)} tokens</span>
          <progress value={Math.min(100, percent)} max="100" aria-label="上下文占用"></progress>
        </div>
        <dl>
          <dt>自动压缩阈值</dt>
          <dd>
            {compactionThreshold > 0
              ? `${thresholdPercent}% · ${formatTokens(compactionThreshold)} tokens`
              : "未配置"}
          </dd>
          <dt>累计用量</dt>
          <dd>
            {formatTokens(consumed)} tokens（未命中入 {formatTokens(uncachedInput)} · 出
            {formatTokens(usage?.output_tokens ?? 0)}）
          </dd>
          <dt>缓存命中</dt>
          <dd>{cachePercent()}</dd>
          <dt>最近维护</dt>
          <dd>
            {lastMaintenance === null
              ? "暂无"
              : `${labels[String(lastMaintenance.kind ?? "")] ?? String(lastMaintenance.kind ?? "上下文维护")}${lastMaintenance.detail ? `：${String(lastMaintenance.detail)}` : ""}`}
          </dd>
          {#if contextSavings !== null && Number(contextSavings.events) > 0}
            <dt>累计节省</dt>
            <dd>
              {contextSavings.events} 次维护 · {formatTokens(contextSavings.saved_tokens)} tokens
            </dd>
          {/if}
        </dl>
        {#if compactions.length > 0}
          <section aria-label="历史压缩">
            <h4>历史压缩</h4>
            {#each compactions.slice(-5) as item, index (String(item.turn_id ?? index))}
              <article class="agent-context-card">
                <strong>回合 {String(item.turn_id ?? "")}</strong>
                <p>{String(item.content ?? item.summary ?? "已压缩历史")}</p>
              </article>
            {/each}
          </section>
        {/if}
        {#if contextMaintenance.length > 0}
          <section aria-label="上下文维护记录">
            <h4>上下文维护记录</h4>
            {#each contextMaintenance.slice(-8) as item, index (String(item.at_ms ?? index))}
              <article class="agent-context-card">
                <strong>
                  {labels[String(item.kind ?? "")] ?? String(item.kind ?? "上下文维护")}
                </strong>
                {#if item.detail}<p>{String(item.detail)}</p>{/if}
                {#if item.tokens_before != null && item.tokens_after != null}
                  <p class="agent-context-meta">
                    tokens {String(item.tokens_before)} → {String(item.tokens_after)}
                  </p>
                {/if}
              </article>
            {/each}
          </section>
        {/if}
      {/if}
      {#if contextPolicy !== null}
        <p class="agent-context-meta">
          压缩策略：保留最近 {String(contextPolicy.keep_recent_messages ?? "—")} 条 /
          {formatTokens(contextPolicy.keep_recent_tokens)} tokens · 溢出重试
          {String(contextPolicy.overflow_retries ?? "—")} 次
        </p>
      {/if}
    </div>
  {/if}
</div>

<style>
  .agent-context-usage { position: relative; padding: 0 8px; font-size: var(--wx-font-size-xs, 12px); }
  .agent-context-usage > button { border: 0; border-radius: 6px; padding: 4px 8px; background: transparent; color: var(--wx-color-muted, #64748b); cursor: pointer; font: inherit; }
  .agent-context-dialog { position: absolute; left: 8px; top: calc(100% + 4px); z-index: 20; width: min(460px, calc(100vw - 32px)); max-height: 60vh; overflow: auto; padding: 12px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 10px; background: var(--wx-color-surface, #fff); box-shadow: 0 12px 32px rgba(15, 23, 42, 0.2); }
  .agent-context-dialog header { display: flex; justify-content: space-between; align-items: center; margin-bottom: 8px; }
  .agent-context-dialog h3, .agent-context-dialog h4 { margin: 0; font-size: 13px; }
  .agent-context-dialog header button { border: 0; background: transparent; color: var(--wx-color-primary, #2563eb); cursor: pointer; }
  .agent-context-hero { display: grid; gap: 4px; margin-bottom: 8px; }
  .agent-context-hero strong { font-size: 20px; }
  .agent-context-hero progress { width: 100%; }
  .agent-context-dialog dl { display: grid; grid-template-columns: max-content 1fr; gap: 4px 10px; margin: 0 0 8px; font-size: 12px; }
  .agent-context-dialog dt { color: var(--wx-color-muted, #64748b); }
  .agent-context-dialog dd { margin: 0; }
  .agent-context-dialog section { margin-top: 8px; }
  .agent-context-card { margin-top: 4px; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
  .agent-context-card p { margin: 2px 0 0; font-size: 12px; }
  .agent-context-meta { color: var(--wx-color-muted, #64748b); font-size: 12px; }
</style>
