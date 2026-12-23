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

<div class="agent-settings-tab-head">
  <div>
    <h3>扩展</h3>
    <p>
      扩展由来源插件声明，启用状态保存在 Agent 这里；模型、MCP、预设与项目仍在各自设置页管理，插件配置归来源插件自己。
    </p>
  </div>
  <div class="agent-settings-actions">
    <button
      type="button"
      class="agent-ext-refresh"
      aria-label="刷新扩展列表"
      title="重新发现插件扩展声明"
      disabled={loading}
      onclick={() => actions.settingsExtensionsRefresh?.({})}
    >{loading ? "刷新中…" : "刷新"}</button>
  </div>
</div>
{#if warnings.length > 0}
  <div class="agent-ext-warning">
    <strong>部分扩展声明被忽略：</strong>
    <ul>
      {#each warnings as warning (warning)}<li>{warning}</li>{/each}
    </ul>
  </div>
{/if}
{#if extensions.length === 0}
  <div class="agent-settings-empty">
    还没有可用的 Agent 扩展。安装声明了扩展的插件后，会出现在这里。
  </div>
{:else}
  <div class="agent-ext-list">
    {#each extensions as extension (String(extension.id ?? ""))}
      {@const id = String(extension.id ?? "")}
      {@const title = String(extension.title ?? id)}
      {@const enabled = extension.enabled === true}
      {@const status = String(extension.status ?? "unknown")}
      <article class="agent-ext-card" data-extension-id={id}>
        <div class="agent-ext-info">
          <div class="agent-ext-title-row">
            <span class="agent-ext-title">{title}</span>
            <code class="agent-ext-id">{id}</code>
            <span
              class={`agent-ext-status is-${status}`}
              title={extension.reason ? String(extension.reason) : undefined}
            >{statusLabels[status] ?? status}</span>
          </div>
          {#if extension.description}
            <div class="agent-ext-desc">{String(extension.description)}</div>
          {/if}
          <div class="agent-ext-meta">
            {sourceText(extension)} · {String(extension.typeLabel ?? extension.type ?? "未知类型")}
            {#if Array.isArray(extension.permissions) && extension.permissions.length > 0}
              · 权限：{extension.permissions.join("、")}
            {:else}
              · 权限：无
            {/if}
          </div>
          {#if extension.reason}
            <div class="agent-ext-reason">{String(extension.reason)}</div>
          {/if}
        </div>
        <div class="agent-ext-actions">
          <button
            type="button"
            class="agent-ext-switch"
            class:on={enabled}
            role="switch"
            aria-checked={enabled}
            aria-label={`${enabled ? "停用" : "启用"}扩展 ${title}`}
            title={enabled ? "点击停用扩展" : "点击启用扩展"}
            disabled={status === "missing" || status === "incompatible" || loading}
            onclick={() =>
              actions.settingsExtensionsSetEnabled?.({ id, enabled: !enabled })}
          ></button>
        </div>
      </article>
    {/each}
  </div>
{/if}
