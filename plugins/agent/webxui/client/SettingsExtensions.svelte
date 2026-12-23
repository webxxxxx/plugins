<script lang="ts">
  let {
    data = null,
    loading = false,
    actions = {},
  }: {
    data?: Record<string, unknown> | null;
    loading?: boolean;
    actions?: {
      settingsExtensionsRefresh?: (payload?: Record<string, unknown>) => void;
      settingsExtensionsSetEnabled?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  const statusLabels: Record<string, string> = {
    active: "已启用",
    disabled: "已停用",
    "plugin-disabled": "来源插件已停用",
    missing: "来源缺失",
    incompatible: "不兼容",
  };
  const extensions = $derived(
    Array.isArray(data?.extensions) ? (data.extensions as Record<string, unknown>[]) : [],
  );
  const warnings = $derived(
    Array.isArray(data?.warnings) ? data.warnings.map((item) => String(item)) : [],
  );

  function sourceText(extension: Record<string, unknown>): string {
    const source =
      extension.source !== null && typeof extension.source === "object"
        ? (extension.source as Record<string, unknown>)
        : {};
    const version = source.version ? ` v${String(source.version)}` : "";
    if (source.kind === "builtin") return `内置${version}`;
    return `插件 ${String(source.pluginId ?? extension.pluginId ?? "")}${version}`;
  }
</script>

<div class="agent-settings-head">
  <div>
    <h3>扩展</h3>
    <p>扩展由来源插件声明，启用状态保存在 Agent 这里；插件配置归来源插件自己。</p>
  </div>
  <button
    type="button"
    aria-label="刷新扩展列表"
    disabled={loading}
    onclick={() => actions.settingsExtensionsRefresh?.({})}
  >{loading ? "刷新中…" : "刷新"}</button>
</div>
{#if warnings.length > 0}
  <div class="agent-settings-warning">
    <strong>部分扩展声明被忽略：</strong>
    <ul>
      {#each warnings as warning (warning)}<li>{warning}</li>{/each}
    </ul>
  </div>
{/if}
{#if extensions.length === 0}
  <p class="agent-settings-empty">还没有可用的 Agent 扩展。安装声明了扩展的插件后，会出现在这里。</p>
{:else}
  <div class="agent-settings-list">
    {#each extensions as extension (String(extension.id ?? ""))}
      {@const id = String(extension.id ?? "")}
      {@const title = String(extension.title ?? id)}
      {@const enabled = extension.enabled === true}
      {@const status = String(extension.status ?? "unknown")}
      <article class="agent-settings-card" data-extension-id={id}>
        <h4>
          {title} <code>{id}</code>
          <span class="agent-settings-meta">{statusLabels[status] ?? status}</span>
        </h4>
        {#if extension.description}
          <p>{String(extension.description)}</p>
        {/if}
        <p class="agent-settings-meta">
          {sourceText(extension)} · {String(extension.typeLabel ?? extension.type ?? "未知类型")}
          {#if Array.isArray(extension.permissions) && extension.permissions.length > 0}
            · 权限：{extension.permissions.join("、")}
          {:else}
            · 权限：无
          {/if}
        </p>
        {#if extension.reason}
          <p class="agent-settings-meta">{String(extension.reason)}</p>
        {/if}
        <div class="agent-settings-actions">
          <button
            type="button"
            role="switch"
            aria-checked={enabled}
            aria-label={`${enabled ? "停用" : "启用"}扩展 ${title}`}
            disabled={status === "missing" || status === "incompatible" || loading}
            onclick={() =>
              actions.settingsExtensionsSetEnabled?.({ id, enabled: !enabled })}
          >{enabled ? "停用" : "启用"}</button>
        </div>
      </article>
    {/each}
  </div>
{/if}
