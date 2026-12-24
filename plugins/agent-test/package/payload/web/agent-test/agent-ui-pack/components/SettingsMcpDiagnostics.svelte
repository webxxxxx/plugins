<script lang="ts">
  let {
    diagnostics = null,
    actions = {},
  }: {
    diagnostics?: Record<string, unknown> | null;
    actions?: { toggleTool?: (payload: Record<string, unknown>) => void };
  } = $props();
  const servers = $derived(
    Array.isArray(diagnostics?.servers)
      ? (diagnostics.servers as Record<string, unknown>[])
      : [],
  );
</script>

<div class="agent-settings-section" aria-label="MCP 诊断">
  <h3>MCP 诊断</h3>
  {#each servers as server (String(server.name ?? ""))}
    {@const serverName = String(server.name ?? "")}
    {@const tools = Array.isArray(server.tools) ? (server.tools as Record<string, unknown>[]) : []}
    <article class="agent-settings-card agent-settings-diagnostic-card" data-mcp-diagnostic={serverName}>
      <h4>{serverName}{server.reserved === true ? "（保留）" : ""}</h4>
      <p class="agent-settings-meta">
        {server.error
          ? `错误：${String(server.error)}`
          : `${tools.length} 个工具${server.assigned === true ? "" : " · 未分配"}`}
      </p>
      {#each tools as tool (String(tool.name ?? ""))}
        {@const toolName = String(tool.name ?? "")}
        <label class="agent-settings-check">
          <input
            type="checkbox"
            aria-label={`工具 ${serverName} ${toolName}`}
            checked={tool.allowed === true}
            disabled={server.assigned !== true}
            onchange={(event) =>
              actions.toggleTool?.({
                server: serverName,
                tool: toolName,
                allowed: event.currentTarget.checked,
              })}
          />
          {serverName} / {toolName}{tool.read_only === true ? "（只读）" : ""}{tool.allowed === true
            ? ""
            : "（禁用）"}
        </label>
      {/each}
    </article>
  {/each}
</div>
