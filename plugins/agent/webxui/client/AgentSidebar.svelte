<script lang="ts">
  import AgentSessionRow from "./AgentSessionRow.svelte";

  type Session = Record<string, unknown>;
  type Project = Record<string, unknown>;

  let {
    sessions = [],
    projects = [],
    sessionId = "",
    selectedProject = "",
    panels = [],
    actions = {},
  }: {
    sessions?: readonly Session[];
    projects?: readonly Project[];
    sessionId?: string;
    selectedProject?: string;
    panels?: readonly Record<string, unknown>[];
    actions?: {
      sessionSelect?: (payload: Record<string, unknown>) => void;
      sessionNew?: (payload: Record<string, unknown>) => void;
      sessionPin?: (payload: Record<string, unknown>) => void;
      sessionRename?: (payload: Record<string, unknown>) => void;
      sessionArchive?: (payload: Record<string, unknown>) => void;
      sessionUnarchive?: (payload: Record<string, unknown>) => void;
      sessionFork?: (payload: Record<string, unknown>) => void;
      sessionDelete?: (payload: Record<string, unknown>) => void;
      projectSelect?: (payload: Record<string, unknown>) => void;
      projectReveal?: (payload: Record<string, unknown>) => void;
      projectRename?: (payload: Record<string, unknown>) => void;
      projectDelete?: (payload: Record<string, unknown>) => void;
      settingsOpen?: (payload: Record<string, unknown>) => void;
      panelOpen?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let query = $state("");
  let collapsed = $state<Record<string, boolean>>({});
  let renamingProject = $state("");
  let projectRenameValue = $state("");
  let deletingProject = $state("");

  const matchingSessions = $derived.by(() => {
    const keyword = query.trim().toLowerCase();
    return sessions
      .filter((session) => {
        if (keyword === "") return true;
        return `${String(session.title ?? "")} ${String(session.id ?? "")}`
          .toLowerCase()
          .includes(keyword);
      })
      .slice()
      .sort(
        (left, right) =>
          Number(right.pinned === true) - Number(left.pinned === true) ||
          Number(right.active === true) - Number(left.active === true),
      );
  });
  const groups = $derived.by(() => {
    const keyword = query.trim().toLowerCase();
    const known = new Set(projects.map((project) => String(project.name ?? "")));
    const projectGroups = projects.map((project) => {
      const name = String(project.name ?? "");
      return {
        key: name,
        name,
        legacy: false,
        sessions: matchingSessions.filter((session) => String(session.project ?? "") === name),
      };
    });
    const ungrouped = matchingSessions.filter(
      (session) =>
        String(session.project ?? "") === "" || !known.has(String(session.project ?? "")),
    );
    if (ungrouped.length > 0) {
      projectGroups.push({ key: "__ungrouped", name: "未分组", legacy: true, sessions: ungrouped });
    }
    return keyword === ""
      ? projectGroups
      : projectGroups.filter((group) => group.sessions.length > 0);
  });
  const shownCount = $derived(groups.reduce((sum, group) => sum + group.sessions.length, 0));
  const searching = $derived(query.trim() !== "");
  const sidebarPanels = $derived(
    panels.filter((panel) => String(panel.placement ?? "topbar") === "sidebar"),
  );

  function toggleGroup(key: string) {
    collapsed = { ...collapsed, [key]: !(collapsed[key] === true) };
  }

  function commitProjectRename(name: string) {
    const next = projectRenameValue.trim();
    if (next !== "" && next !== name) actions.projectRename?.({ name, new_name: next });
    renamingProject = "";
  }
</script>

<aside class="agent-sidebar" aria-label="会话侧栏">
  <div class="agent-sidebar-head">
    <strong>Agent</strong>
    <div class="agent-sidebar-head-actions">
      <button
        type="button"
        aria-label="项目管理"
        onclick={() => actions.settingsOpen?.({ tab: "projects" })}
      >项目管理</button>
      <button
        type="button"
        onclick={() =>
          actions.sessionNew?.(selectedProject === "" ? {} : { project: selectedProject })}
      >新建会话</button>
    </div>
  </div>
  {#if sidebarPanels.length > 0}
    <div class="agent-sidebar-panels" role="toolbar" aria-label="侧栏扩展面板">
      {#each sidebarPanels as panel (String(panel.id ?? ""))}
        {@const id = String(panel.id ?? "")}
        {@const title = String(panel.title ?? id)}
        <button
          type="button"
          aria-label={`打开面板 ${title}`}
          onclick={() => actions.panelOpen?.({ id })}
        >{title}</button>
      {/each}
    </div>
  {/if}
  <input
    type="search"
    aria-label="搜索会话"
    placeholder="搜索会话"
    bind:value={query}
  />
  <nav aria-label="会话列表">
    {#each groups as group (group.key)}
      {@const isCollapsed = collapsed[group.key] === true}
      <div
        class="agent-project-row"
        class:is-active={!group.legacy && group.name === selectedProject}
        data-project-group={group.key}
      >
        <button
          type="button"
          class="agent-project-toggle"
          aria-expanded={!isCollapsed}
          aria-label={isCollapsed ? `展开项目 ${group.name}` : `折叠项目 ${group.name}`}
          onclick={() => toggleGroup(group.key)}
        >{isCollapsed ? "▸" : "▾"}</button>
        {#if renamingProject === group.name && !group.legacy}
          <input
            class="agent-project-rename"
            aria-label={`项目新名称 ${group.name}`}
            bind:value={projectRenameValue}
            onkeydown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                commitProjectRename(group.name);
              } else if (event.key === "Escape") {
                renamingProject = "";
              }
            }}
          />
          <button
            type="button"
            aria-label={`保存项目名称 ${group.name}`}
            onclick={() => commitProjectRename(group.name)}
          >保存</button>
        {:else if group.legacy}
          <span class="agent-project-title">{group.name}</span>
        {:else}
          <button
            type="button"
            class="agent-project-select"
            aria-label={`选择项目 ${group.name}`}
            aria-current={group.name === selectedProject ? "true" : undefined}
            onclick={() => actions.projectSelect?.({ name: group.name })}
          >{group.name}</button>
        {/if}
        <span class="agent-project-count">{group.sessions.length}</span>
        {#if !group.legacy}
          <button
            type="button"
            class="agent-project-action"
            aria-label={`打开项目文件夹 ${group.name}`}
            onclick={() => actions.projectReveal?.({ name: group.name })}
          >打开</button>
          <button
            type="button"
            class="agent-project-action"
            aria-label={`重命名项目 ${group.name}`}
            onclick={() => {
              deletingProject = "";
              renamingProject = group.name;
              projectRenameValue = group.name;
            }}
          >重命名</button>
          <button
            type="button"
            class="agent-project-action"
            aria-label={deletingProject === group.name
              ? `确认删除项目 ${group.name}`
              : `删除项目 ${group.name}`}
            onclick={() => {
              if (deletingProject === group.name) {
                deletingProject = "";
                actions.projectDelete?.({ name: group.name });
              } else {
                renamingProject = "";
                deletingProject = group.name;
              }
            }}
          >{deletingProject === group.name ? "确认删除" : "删除"}</button>
        {/if}
      </div>
      {#if !isCollapsed}
        <div class="agent-project-sessions">
          {#each group.sessions as session (String(session.id ?? ""))}
            <AgentSessionRow session={session} activeId={sessionId} {actions} />
          {/each}
        </div>
      {/if}
    {/each}
    {#if shownCount === 0}
      <p class="agent-sidebar-empty">{searching ? "无匹配会话" : "暂无会话"}</p>
    {/if}
  </nav>
</aside>

<style>
  .agent-sidebar { display: flex; flex-direction: column; gap: 8px; width: 240px; padding: 10px; border-right: 1px solid var(--wx-color-border, #e5e7eb); background: var(--wx-color-surface-2, #f8fafc); }
  .agent-sidebar-head { display: flex; justify-content: space-between; align-items: center; gap: 6px; }
  .agent-sidebar-head-actions { display: flex; gap: 4px; }
  .agent-sidebar button { text-align: left; border: 0; background: transparent; cursor: pointer; padding: 4px; border-radius: 6px; }
  .agent-sidebar-head button { padding: 6px; background: var(--wx-color-surface, #fff); }
  nav { display: flex; flex-direction: column; gap: 4px; }
  input { width: 100%; box-sizing: border-box; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; background: var(--wx-color-surface, #fff); }
  .agent-project-row { display: flex; flex-wrap: wrap; align-items: center; gap: 2px; padding: 2px 0; border-radius: 6px; }
  .agent-project-row.is-active { background: var(--wx-color-surface, #fff); }
  .agent-project-toggle { width: 20px; padding: 0; text-align: center; }
  .agent-project-select { flex: 1; min-width: 0; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-project-select[aria-current="true"] { color: #2563eb; }
  .agent-project-title { flex: 1; min-width: 0; font-weight: 600; color: var(--wx-color-muted, #64748b); }
  .agent-project-count { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); }
  .agent-project-action { font-size: var(--wx-font-size-xs, 12px); padding: 2px 4px; color: var(--wx-color-muted, #64748b); }
  .agent-project-rename { flex: 1; min-width: 0; padding: 4px 6px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
  .agent-project-sessions { display: flex; flex-direction: column; gap: 2px; padding-left: 10px; }
  .agent-sidebar-empty { margin: 4px 0; color: var(--wx-color-muted, #64748b); font-size: var(--wx-font-size-xs, 12px); }
  @media (max-width: 767px) {
    .agent-sidebar { width: auto; max-height: 42vh; overflow-y: auto; border-right: 0; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  }
</style>
