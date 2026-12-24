<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";
  import AgentSessionRow from "./AgentSessionRow.svelte";
  import ExtensionPanelBar from "./ExtensionPanelBar.svelte";
  import { setMobileState } from "./mobile-state.ts";
  import { getTheme, toggleTheme } from "./theme.ts";

  type Session = Record<string, unknown>;
  type Project = Record<string, unknown>;

  let {
    sessions = [],
    projects = [],
    sessionId = "",
    selectedProject = "",
    panels = [],
    version = "",
    actions = {},
  }: {
    sessions?: readonly Session[];
    projects?: readonly Project[];
    sessionId?: string;
    selectedProject?: string;
    panels?: readonly Record<string, unknown>[];
    version?: string;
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
  let theme = $state(getTheme());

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


  function toggleGroup(key: string) {
    collapsed = { ...collapsed, [key]: !(collapsed[key] === true) };
  }

  function commitProjectRename(name: string) {
    const next = projectRenameValue.trim();
    if (next !== "" && next !== name) actions.projectRename?.({ name, new_name: next });
    renamingProject = "";
  }

  function closeMobileSidebar(event: MouseEvent): void {
    if (!(event.target instanceof Element)) return;
    if (
      event.target.closest(
        ".agent-session-open, .agent-sidebar-new, .agent-sidebar-settings, .agent-sidebar-label button",
      ) !== null
    ) {
      setMobileState({ sidebarOpen: false });
    }
  }
</script>

<aside class="agent-sidebar" aria-label="会话侧栏" onclick={closeMobileSidebar}>
  <div class="agent-sidebar-head">
    <div class="agent-sidebar-brand">
      <span class="agent-sidebar-brand-icon" aria-hidden="true">★</span>
      <strong>Webx Agent</strong>
      <button
        type="button"
        class="agent-sidebar-theme"
        aria-label={theme === "dark" ? "切换到亮色主题" : "切换到暗色主题"}
        aria-pressed={theme === "dark"}
        onclick={() => (theme = toggleTheme())}
      >{theme === "dark" ? "☀" : "☾"}</button>
    </div>
    <button
      type="button"
      class="agent-sidebar-new"
      onclick={() =>
        actions.sessionNew?.(selectedProject === "" ? {} : { project: selectedProject })}
    >＋ 新建会话</button>
  </div>
  <ExtensionPanelBar
    {panels}
    placement="sidebar"
    actions={actions.panelOpen === undefined ? {} : { panelOpen: actions.panelOpen }}
  />
  <div class="agent-sidebar-label">
    <span>工作区</span>
    <button
      type="button"
      onclick={() => actions.settingsOpen?.({ tab: "projects" })}
    >项目管理</button>
  </div>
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
        ><AgentIcon name={isCollapsed ? "folder" : "folderOpen"} size={15} /></button>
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
        {#if !group.legacy}
          <button
            type="button"
            class="agent-project-action"
            aria-label={`打开项目文件夹 ${group.name}`}
            onclick={() => actions.projectReveal?.({ name: group.name })}
          ><AgentIcon name="folderOpen" size={13} /></button>
          <button
            type="button"
            class="agent-project-action"
            aria-label={`重命名项目 ${group.name}`}
            onclick={() => {
              deletingProject = "";
              renamingProject = group.name;
              projectRenameValue = group.name;
            }}
          ><AgentIcon name="edit" size={13} /></button>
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
          ><AgentIcon name={deletingProject === group.name ? "check" : "trash"} size={13} /></button>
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
  <div class="agent-sidebar-footer">
    <button
      type="button"
      class="agent-sidebar-settings"
      aria-label="设置"
      onclick={() => actions.settingsOpen?.({})}
    >⚙</button>
    {#if version !== ""}<span class="agent-sidebar-version">v{version}</span>{/if}
  </div>
</aside>

<style>
  .agent-sidebar { display: flex; flex-direction: column; width: 280px; min-width: 260px; max-width: 300px; height: 100%; min-height: 0; flex: 0 0 280px; background: #f7f8fa; color: #1b1b1c; }
  .agent-sidebar :where(button) { border: 0; background: transparent; cursor: pointer; font: inherit; color: inherit; border-radius: 8px; }
  .agent-sidebar-head { display: flex; flex-direction: column; align-items: stretch; gap: 10px; padding: 14px 16px 8px; }
  .agent-sidebar-brand { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .agent-sidebar-brand-icon { display: inline-grid; place-items: center; width: 24px; height: 24px; flex: 0 0 auto; border-radius: 7px; background: linear-gradient(135deg, #4f8df7, #2563eb); color: #ffffff; font-size: 13px; line-height: 1; }
  .agent-sidebar-brand strong { flex: 1 1 0; min-width: 0; font-size: 15px; font-weight: 600; white-space: nowrap; }
  .agent-sidebar-theme { width: 28px; height: 28px; padding: 0; color: #64748b; font-size: 16px; }
  .agent-sidebar-theme:hover { background: #e8f0ff; color: #1d4ed8; }
  .agent-sidebar-new { width: 100%; height: 38px; padding: 0 12px; border: 1px solid #4f8df7 !important; border-radius: 12px; background: #4f8df7; color: #ffffff; font-size: 14px; font-weight: 500; line-height: 1; white-space: nowrap; }
  .agent-sidebar-new:hover { background: #3b7bea; border-color: #3b7bea; }
  .agent-sidebar-label { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 6px 16px 2px; color: #6b7280; font-size: 12px; }
  .agent-sidebar-label button { padding: 2px 4px; color: #6b7280; font-size: 12px; }
  .agent-sidebar-label button:hover { background: #e8f0ff; color: #1d4ed8; }
  .agent-sidebar > input { width: calc(100% - 32px); height: 30px; margin: 0 16px 4px; box-sizing: border-box; padding: 0 8px; border: 1px solid #e1e6ee; border-radius: 8px; background: #ffffff; font-size: 12px; }
  nav { display: flex; flex-direction: column; gap: 4px; flex: 1 1 0; min-height: 0; overflow-y: auto; padding: 4px 8px 10px; }
  .agent-project-row { display: flex; flex-wrap: nowrap; align-items: center; gap: 2px; padding: 3px 4px; border-radius: 8px; }
  .agent-project-row:hover, .agent-project-row:focus-within { background: #eef4ff; }
  .agent-project-row.is-active { background: #ffffff; }
  .agent-project-toggle { display: inline-flex; align-items: center; justify-content: center; width: 22px; height: 26px; padding: 0; color: #4f8df7; }
  .agent-project-select { flex: 1 1 0; min-width: 0; padding: 3px 4px; text-align: left; font-size: 13px; font-weight: 500; color: #374151; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-project-select[aria-current="true"] { color: #1d4ed8; }
  .agent-project-title { flex: 1 1 0; min-width: 0; padding: 3px 4px; font-size: 13px; font-weight: 500; color: #64748b; }
  .agent-project-action { display: none; align-items: center; justify-content: center; width: 24px; height: 24px; padding: 0; color: #64748b; }
  .agent-project-row:hover .agent-project-action, .agent-project-row:focus-within .agent-project-action { display: inline-flex; }
  .agent-project-rename { flex: 1; min-width: 0; padding: 4px 6px; border: 1px solid #e1e6ee; border-radius: 6px; }
  .agent-project-sessions { display: flex; flex-direction: column; gap: 2px; padding-left: 8px; }
  .agent-sidebar-empty { margin: 4px 0; color: #64748b; font-size: 12px; }
  .agent-sidebar-footer { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 10px 16px; border-top: 1px solid #e5e7eb; color: #64748b; font-size: 12px; }
  .agent-sidebar-settings { width: 32px; height: 32px; padding: 0; border: 1px solid #d9dfe8 !important; background: #ffffff !important; color: #4b5563 !important; font-size: 15px; }
  .agent-sidebar-settings:hover { background: #e8f0ff !important; color: #1d4ed8 !important; }
  .agent-sidebar-version { white-space: nowrap; }
  @media (max-width: 767px) {
    .agent-sidebar { width: auto; max-width: none; max-height: 42vh; overflow-y: auto; }
  }
</style>
