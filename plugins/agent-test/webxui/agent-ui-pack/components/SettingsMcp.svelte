<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";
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
  <div class="agent-settings-tab-head">
    <div>
      <h3>MCP 管理</h3>
      <p>
        复用系统组件 MCP 出站客户端的 server；这里只配置哪些项目可以使用，具体传输/凭据在系统组件配置中维护。宿主桥接 local server 由配置项 host_tools 控制，不按项目分配。
      </p>
    </div>
    <div class="agent-settings-actions">
      <button
        type="button"
        class="agent-settings-action"
        aria-label="MCP 诊断"
        title="MCP 诊断"
        onclick={() => actions.settingsMcpDiagnostics?.({})}
      ><AgentIcon name="search" size={16} /></button>
      <button
        type="button"
        class="agent-settings-action"
        aria-label="新增 MCP 项目分配"
        title="新增 MCP 项目分配"
        onclick={() => {
          pendingSave = false;
          editing = { isNew: true, server: { name: "" } };
        }}
      ><AgentIcon name="plus" size={16} /></button>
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
        <div class="agent-settings-card-info">
          <div class="agent-settings-card-title">
            {reserved
              ? name === "local"
                ? `local（宿主工具桥接，${hostToolsOn ? "已启用" : "已关闭"}）`
                : `${name}（宿主桥接保留，已禁用）`
              : name}
          </div>
          <div class="agent-settings-card-desc">
            {reserved
              ? name === "local"
                ? hostToolsOn
                  ? "由配置项 host_tools 控制，全部项目可用；按 host_tool_loading（search/upfront/auto:N%）加载宿主工具，通过 host_tools_search / host_tools_describe / host_tools_call 目录调用宿主插件能力、flow 与 svcd 管理工具，排除 agent 自身、*.start、svcd 生命周期与 mcp.call，不能按项目分配。"
                  : "宿主工具已在配置中关闭（host_tools=false）；关闭后不会向模型加载任何宿主 local 工具。"
                : "宿主桥接 server 不会暴露给 agent，也不能分配给项目。"
              : `${String(core.transport ?? "未知传输")}${server?.description ? ` · ${String(server.description)}` : ""}`}
          </div>
          <div class="agent-settings-card-meta">
            {reserved
              ? hostToolsOn
                ? "全部项目可用 · host_tools 已启用"
                : "已关闭 · host_tools=false"
              : `${scopeOf(server)} · ${server?.enabled === false ? "已停用" : "已启用"}${policyOf(server) ? ` · ${policyOf(server)}` : ""}`}
          </div>
        </div>
        <div class="agent-settings-actions">
          {#if !reserved}
            <button
              type="button"
              class="agent-settings-action"
              aria-label={`编辑 MCP 项目分配 ${name}`}
              title="编辑 MCP 项目分配"
              onclick={() => {
                pendingSave = false;
                editing = {
                  isNew: server === undefined,
                  server: server ?? { name, description: String(core.transport ?? "") },
                };
              }}
            ><AgentIcon name="edit" size={16} /></button>
          {/if}
          {#if server !== undefined}
            <button
              type="button"
              class="agent-settings-action"
              aria-label={deletingId === String(server.id)
                ? `确认移除 MCP 项目分配 ${name}`
                : `移除 MCP 项目分配 ${name}`}
              title={deletingId === String(server.id) ? "确认移除" : "移除 MCP 项目分配"}
              onclick={() => {
                if (deletingId === String(server.id)) {
                  deletingId = "";
                  actions.settingsMcpDelete?.({ id: String(server.id) });
                } else {
                  deletingId = String(server.id);
                }
              }}
            ><AgentIcon name={deletingId === String(server.id) ? "check" : "trash"} size={16} /></button>
          {/if}
        </div>
      </article>
    {/each}
    {#each assignments.filter((server) => !coreServers.some((core) => core.name === server.name)) as server (String(server.id ?? server.name ?? ""))}
      {@const name = String(server.name ?? "")}
      <article class="agent-settings-card" data-mcp-server={name}>
        <div class="agent-settings-card-info">
          <div class="agent-settings-card-title">{name}</div>
          <div class="agent-settings-card-desc">项目分配存在，但宿主 MCP 核心当前未报告该 server</div>
          <div class="agent-settings-card-meta">
            {scopeOf(server)} · {server.enabled === false ? "已停用" : "已启用"}
          </div>
        </div>
        <div class="agent-settings-actions">
          <button
            type="button"
            class="agent-settings-action"
            aria-label={`编辑 MCP 项目分配 ${name}`}
            title="编辑 MCP 项目分配"
            onclick={() => {
              pendingSave = false;
              editing = { isNew: false, server };
            }}
          ><AgentIcon name="edit" size={16} /></button>
          <button
            type="button"
            class="agent-settings-action"
            aria-label={deletingId === String(server.id)
              ? `确认移除 MCP 项目分配 ${name}`
              : `移除 MCP 项目分配 ${name}`}
            title={deletingId === String(server.id) ? "确认移除" : "移除 MCP 项目分配"}
            onclick={() => {
              if (deletingId === String(server.id)) {
                deletingId = "";
                actions.settingsMcpDelete?.({ id: String(server.id) });
              } else {
                deletingId = String(server.id);
              }
            }}
          ><AgentIcon name={deletingId === String(server.id) ? "check" : "trash"} size={16} /></button>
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
