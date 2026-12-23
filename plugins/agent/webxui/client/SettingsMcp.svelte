<script lang="ts">
  import SettingsMcpDiagnostics from "./SettingsMcpDiagnostics.svelte";
  import SettingsMcpForm from "./SettingsMcpForm.svelte";

  type Server = Record<string, unknown>;

  let {
    data = null,
    actionSeq = 0,
    actionAccepted = false,
    diagnostics = null,
    actions = {},
  }: {
    data?: Record<string, unknown> | null;
    actionSeq?: number;
    actionAccepted?: boolean;
    diagnostics?: Record<string, unknown> | null;
    actions?: {
      settingsMcpSave?: (payload: Record<string, unknown>) => void;
      settingsMcpDelete?: (payload: Record<string, unknown>) => void;
      settingsMcpDiagnostics?: (payload?: Record<string, unknown>) => void;
      settingsMcpToggleTool?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let editing = $state<{ isNew: boolean; server: Server } | null>(null);
  let deletingId = $state("");
  let pendingSave = $state(false);
  let startSeq = 0;

  $effect(() => {
    if (!pendingSave) return;
    if (actionSeq === startSeq) return;
    pendingSave = false;
    if (actionAccepted) editing = null;
  });
  const coreServers = $derived(
    Array.isArray(data?.core_servers) ? (data.core_servers as Server[]) : [],
  );
  const assignments = $derived(
    Array.isArray(data?.servers) ? (data.servers as Server[]) : [],
  );
  const projects = $derived(
    Array.isArray(data?.projects) ? data.projects.map((item) => String(item)) : [],
  );
  const assignmentByName = $derived(
    new Map(assignments.map((server) => [String(server.name ?? ""), server])),
  );

  function scopeOf(server: Server | undefined): string {
    if (server === undefined) return "未分配给项目";
    if (server.all_projects === true) return "所有项目";
    const list = Array.isArray(server.projects) ? server.projects.map(String) : [];
    return list.length > 0 ? list.join("、") : "未指定项目";
  }

  function policyOf(server: Server | undefined): string {
    if (server === undefined) return "";
    const rules: string[] = [];
    if (Array.isArray(server.allow_tools) && server.allow_tools.length > 0) {
      rules.push(`允许 ${server.allow_tools.join("、")}`);
    }
    if (Array.isArray(server.deny_tools) && server.deny_tools.length > 0) {
      rules.push(`禁止 ${server.deny_tools.join("、")}`);
    }
    return rules.join(" · ");
  }
</script>

{#if editing !== null}
  {#key editing.isNew ? "new" : String(editing.server.id ?? editing.server.name ?? "")}
    <SettingsMcpForm
      isNew={editing.isNew}
      server={editing.server}
      coreServers={coreServers}
      projects={projects}
      onSave={(payload) => {
        pendingSave = true;
        startSeq = actionSeq;
        actions.settingsMcpSave?.(payload);
      }}
      onCancel={() => {
        pendingSave = false;
        editing = null;
      }}
    />
  {/key}
{:else}
  <div class="agent-settings-head">
    <div>
      <h3>MCP 管理</h3>
      <p>复用系统组件 MCP 出站客户端；这里只配置哪些项目可以使用，传输与凭据在系统组件配置中维护。</p>
    </div>
    <div class="agent-settings-actions">
      <button
        type="button"
        onclick={() => actions.settingsMcpDiagnostics?.({})}
      >MCP 诊断</button>
      <button
        type="button"
        aria-label="新增 MCP 项目分配"
        onclick={() => {
          pendingSave = false;
          editing = { isNew: true, server: { name: "" } };
        }}
      >新增分配</button>
    </div>
  </div>
  {#if data?.core_error}
    <p class="agent-settings-warning">读取宿主 MCP 核心失败：{String(data.core_error)}</p>
  {/if}
  <div class="agent-settings-list">
    {#each coreServers as core (String(core.name ?? ""))}
      {@const name = String(core.name ?? "")}
      {@const server = assignmentByName.get(name)}
      {@const reserved = core.reserved === true || name === "local"}
      {@const hostToolsOn = reserved && name === "local" && data?.host_tools !== false}
      <article class="agent-settings-card" data-mcp-server={name}>
        <h4>
          {reserved
            ? name === "local"
              ? `local（宿主工具桥接，${hostToolsOn ? "已启用" : "已关闭"}）`
              : `${name}（宿主桥接保留，已禁用）`
            : name}
        </h4>
        <p>
          {reserved
            ? name === "local"
              ? hostToolsOn
                ? "由配置项 host_tools 控制，全部项目可用；不能按项目分配。"
                : "宿主工具已在配置中关闭（host_tools=false）。"
              : "宿主桥接 server 不会暴露给 agent，也不能分配给项目。"
            : `${String(core.transport ?? "未知传输")}${server?.description ? ` · ${String(server.description)}` : ""}`}
        </p>
        <p class="agent-settings-meta">
          {reserved
            ? hostToolsOn
              ? "全部项目可用 · host_tools 已启用"
              : "已关闭 · 不可分配"
            : `${scopeOf(server)} · ${server?.enabled === false ? "已停用" : "已启用"}${policyOf(server) ? ` · ${policyOf(server)}` : ""}`}
        </p>
        <div class="agent-settings-actions">
          {#if !reserved}
            <button
              type="button"
              aria-label={`编辑 MCP 项目分配 ${name}`}
              onclick={() => {
                pendingSave = false;
                editing = {
                  isNew: server === undefined,
                  server: server ?? { name, description: String(core.transport ?? "") },
                };
              }}
            >编辑</button>
          {/if}
          {#if server !== undefined}
            <button
              type="button"
              aria-label={deletingId === String(server.id)
                ? `确认移除 MCP 项目分配 ${name}`
                : `移除 MCP 项目分配 ${name}`}
              onclick={() => {
                if (deletingId === String(server.id)) {
                  deletingId = "";
                  actions.settingsMcpDelete?.({ id: String(server.id) });
                } else {
                  deletingId = String(server.id);
                }
              }}
            >{deletingId === String(server.id) ? "确认移除" : "移除"}</button>
          {/if}
        </div>
      </article>
    {/each}
    {#each assignments.filter((server) => !coreServers.some((core) => core.name === server.name)) as server (String(server.id ?? server.name ?? ""))}
      {@const name = String(server.name ?? "")}
      <article class="agent-settings-card" data-mcp-server={name}>
        <h4>{name}</h4>
        <p>项目分配存在，但宿主 MCP 核心当前未报告该 server</p>
        <p class="agent-settings-meta">
          {scopeOf(server)} · {server.enabled === false ? "已停用" : "已启用"}
        </p>
        <div class="agent-settings-actions">
          <button
            type="button"
            aria-label={`编辑 MCP 项目分配 ${name}`}
            onclick={() => {
              pendingSave = false;
              editing = { isNew: false, server };
            }}
          >编辑</button>
          <button
            type="button"
            aria-label={deletingId === String(server.id)
              ? `确认移除 MCP 项目分配 ${name}`
              : `移除 MCP 项目分配 ${name}`}
            onclick={() => {
              if (deletingId === String(server.id)) {
                deletingId = "";
                actions.settingsMcpDelete?.({ id: String(server.id) });
              } else {
                deletingId = String(server.id);
              }
            }}
          >{deletingId === String(server.id) ? "确认移除" : "移除"}</button>
        </div>
      </article>
    {/each}
    {#if coreServers.length === 0 && assignments.length === 0}
      <p class="agent-settings-empty">
        宿主 MCP 核心暂无已配置 server；请先在系统组件 MCP 出站客户端中添加 servers，或手动新增项目分配。
      </p>
    {/if}
  </div>
  {#if diagnostics !== null}
    <SettingsMcpDiagnostics diagnostics={diagnostics} actions={{ toggleTool: actions.settingsMcpToggleTool }} />
  {/if}
{/if}
