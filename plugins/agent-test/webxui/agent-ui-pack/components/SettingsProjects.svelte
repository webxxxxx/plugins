<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";
  import DirectoryPicker from "./DirectoryPicker.svelte";

  type Project = Record<string, unknown>;

  let {
    data = null,
    actionSeq = 0,
    actionAccepted = false,
    directoryListing = null,
    actions = {},
  }: {
    data?: Record<string, unknown> | null;
    actionSeq?: number;
    actionAccepted?: boolean;
    directoryListing?: Record<string, unknown> | null;
    actions?: {
      settingsProjectOpen?: (payload: Record<string, unknown>) => void;
      settingsProjectCreate?: (payload: Record<string, unknown>) => void;
      settingsProjectRename?: (payload: Record<string, unknown>) => void;
      settingsProjectMigrate?: (payload: Record<string, unknown>) => void;
      settingsProjectDelete?: (payload: Record<string, unknown>) => void;
      settingsProjectReveal?: (payload: Record<string, unknown>) => void;
      settingsUngroupedMigrate?: (payload: Record<string, unknown>) => void;
      settingsDirectoryList?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let mode = $state<"" | "open" | "create">("");
  let openPath = $state("");
  let newName = $state("");
  let newLocation = $state("");
  let renamingName = $state("");
  let renameValue = $state("");
  let migratingName = $state("");
  let migrateLocation = $state("");
  let deletingName = $state("");
  let ungroupedLocation = $state("");
  let pickerTarget = $state<"" | "open" | "create" | "migrate" | "ungrouped">("");
  let pickerName = $state("");
  let pendingAction = $state<"" | "open" | "create" | "rename" | "migrate" | "ungrouped">("");
  let startSeq = 0;
  const projects = $derived(Array.isArray(data?.projects) ? (data.projects as Project[]) : []);
  const root = $derived(String(data?.root ?? ""));
  const selected = $derived(String(data?.selected_project ?? ""));

  function resetForms() {
    mode = "";
    renamingName = "";
    migratingName = "";
    deletingName = "";
  }

  $effect(() => {
    if (pendingAction === "") return;
    if (actionSeq === startSeq) return;
    const action = pendingAction;
    const accepted = actionAccepted;
    pendingAction = "";
    if (!accepted) return;
    if (action === "open") {
      mode = "";
      openPath = "";
    } else if (action === "create") {
      mode = "";
      newName = "";
      newLocation = "";
    } else if (action === "rename") {
      renamingName = "";
    } else if (action === "migrate") {
      migratingName = "";
    } else if (action === "ungrouped") {
      ungroupedLocation = "";
    }
  });

  function openPicker(target: "open" | "create" | "migrate" | "ungrouped", name = "") {
    pickerTarget = target;
    pickerName = name;
    actions.settingsDirectoryList?.({});
  }

  function chooseDirectory(path: string) {
    if (pickerTarget === "open") openPath = path;
    else if (pickerTarget === "create") newLocation = path;
    else if (pickerTarget === "migrate") migrateLocation = path;
    else if (pickerTarget === "ungrouped") ungroupedLocation = path;
    pickerTarget = "";
  }
</script>

<div class="agent-settings-tab-head">
  <div>
    <h3>项目管理</h3>
    <p>
      项目是包含 .scratch 目录的文件夹，名称唯一，可位于任意位置。{root !== ""
        ? `默认项目位置：${root}`
        : ""}
    </p>
  </div>
  <div class="agent-settings-actions">
    <button
      type="button"
      class="agent-settings-action"
      aria-label="打开项目"
      title="打开项目"
      onclick={() => (mode = mode === "open" ? "" : "open")}
    ><AgentIcon name="folderOpen" size={16} /></button>
    <button
      type="button"
      class="agent-settings-action"
      aria-label="新建项目"
      title="新建项目"
      onclick={() => (mode = mode === "create" ? "" : "create")}
    ><AgentIcon name="folderPlus" size={16} /></button>
  </div>
</div>

{#if mode === "open"}
  <form
    class="agent-settings-form"
    aria-label="打开项目"
    onsubmit={(event) => {
      event.preventDefault();
      const path = openPath.trim();
      if (path === "") return;
      pendingAction = "open";
      startSeq = actionSeq;
      actions.settingsProjectOpen?.({ directory: path });
    }}
  >
    <h3>打开项目</h3>
    <label>
      项目目录
      <span class="agent-path-row">
        <input
          aria-label="项目目录"
          placeholder="输入项目文件夹的绝对路径；缺少 .scratch 时自动创建"
          bind:value={openPath}
        />
        <button type="button" aria-label="浏览项目目录" onclick={() => openPicker("open")}>浏览</button>
      </span>
    </label>
    <div class="agent-settings-form-actions">
      <button type="submit">打开此项目</button>
      <button type="button" onclick={() => { pendingAction = ""; mode = ""; }}>取消</button>
    </div>
  </form>
{:else if mode === "create"}
  <form
    class="agent-settings-form"
    aria-label="新建项目"
    onsubmit={(event) => {
      event.preventDefault();
      const name = newName.trim();
      if (name === "") return;
      const payload: Record<string, unknown> = { name };
      if (newLocation.trim() !== "") payload.location = newLocation.trim();
      pendingAction = "create";
      startSeq = actionSeq;
      actions.settingsProjectCreate?.(payload);
    }}
  >
    <h3>新建项目</h3>
    <label>
      项目名称
      <input aria-label="项目名称" placeholder="例如：my-project" bind:value={newName} />
    </label>
    <label>
      工作空间位置
      <span class="agent-path-row">
        <input
          aria-label="工作空间位置"
          placeholder={root === "" ? "留空使用默认项目位置" : `留空使用默认位置：${root}`}
          bind:value={newLocation}
        />
        <button type="button" aria-label="浏览工作空间位置" onclick={() => openPicker("create")}>浏览</button>
      </span>
    </label>
    <p class="agent-settings-meta">项目目录是所选位置下的同名文件夹，创建时自动初始化 .scratch 目录。</p>
    <div class="agent-settings-form-actions">
      <button type="submit">创建项目</button>
      <button type="button" onclick={() => { pendingAction = ""; mode = ""; }}>取消</button>
    </div>
  </form>
{:else}
  <div class="agent-settings-list">
    {#each projects as project (String(project.name ?? ""))}
      {@const name = String(project.name ?? "")}
      <article class="agent-settings-card agent-settings-project-card" data-project={name}>
        <div class="agent-settings-card-info">
          <div class="agent-settings-card-title">{name}</div>
          <div class="agent-settings-card-desc">{String(project.path ?? "")}</div>
          <div class="agent-settings-card-meta">
            {String(project.session_count ?? 0)} 个会话
          </div>
        </div>
        <div class="agent-settings-actions">
          <button
            type="button"
            class="agent-settings-action"
            aria-label={`打开项目文件夹 ${name}`}
            title="打开文件夹"
            onclick={() => actions.settingsProjectReveal?.({ name })}
          ><AgentIcon name="folderOpen" size={16} /></button>
          <button
            type="button"
            class="agent-settings-action"
            aria-label={`重命名项目 ${name}`}
            title="重命名"
            onclick={() => {
              migratingName = "";
              deletingName = "";
              renamingName = name;
              renameValue = name;
            }}
          ><AgentIcon name="edit" size={16} /></button>
          <button
            type="button"
            class="agent-settings-action"
            aria-label={`迁移工作空间 ${name}`}
            title="迁移工作空间"
            onclick={() => {
              renamingName = "";
              deletingName = "";
              migratingName = name;
              migrateLocation = "";
            }}
          ><AgentIcon name="handoff" size={16} /></button>
          <button
            type="button"
            class="agent-settings-action"
            aria-label={deletingName === name ? `确认删除项目 ${name}` : `删除项目 ${name}`}
            title={deletingName === name ? "确认删除" : "删除项目"}
            onclick={() => {
              if (deletingName === name) {
                actions.settingsProjectDelete?.({ name });
                resetForms();
              } else {
                renamingName = "";
                migratingName = "";
                deletingName = name;
              }
            }}
          ><AgentIcon name={deletingName === name ? "check" : "trash"} size={16} /></button>
        </div>
        {#if renamingName === name}
          <form
            class="agent-settings-inline-form"
            aria-label={`重命名项目 ${name}`}
            onsubmit={(event) => {
              event.preventDefault();
              const next = renameValue.trim();
              if (next === "" || next === name) return;
              pendingAction = "rename";
              startSeq = actionSeq;
              actions.settingsProjectRename?.({ name, new_name: next });
            }}
          >
            <input aria-label={`项目新名称 ${name}`} bind:value={renameValue} />
            <button type="submit" aria-label={`保存项目名称 ${name}`}>保存</button>
            <button type="button" onclick={() => { pendingAction = ""; renamingName = ""; }}>取消</button>
          </form>
        {/if}
        {#if migratingName === name}
          <form
            class="agent-settings-inline-form"
            aria-label={`迁移项目 ${name}`}
            onsubmit={(event) => {
              event.preventDefault();
              const location = migrateLocation.trim();
              if (location === "") return;
              pendingAction = "migrate";
              startSeq = actionSeq;
              actions.settingsProjectMigrate?.({ name, location });
            }}
          >
            <input
              aria-label={`迁移位置 ${name}`}
              placeholder="新的父位置绝对路径"
              bind:value={migrateLocation}
            />
            <button type="button" aria-label={`浏览迁移位置 ${name}`} onclick={() => openPicker("migrate", name)}>浏览</button>
            <button type="submit" aria-label={`确认迁移项目 ${name}`}>迁移</button>
            <button type="button" onclick={() => { pendingAction = ""; migratingName = ""; }}>取消</button>
          </form>
        {/if}
      </article>
    {/each}
    {#if projects.length === 0}
      <p class="agent-settings-empty">暂无项目，点击右上角新建或打开项目</p>
    {/if}
  </div>
  <section class="agent-settings-section" aria-label="未分组工作空间">
    <h3>未分组会话的工作空间</h3>
    <p class="agent-settings-meta">将未分组会话所在的工作空间目录迁移到新的父位置，并自动登记为项目。</p>
    <form
      class="agent-settings-inline-form"
      aria-label="迁移未分组工作空间"
      onsubmit={(event) => {
        event.preventDefault();
        const location = ungroupedLocation.trim();
        if (location === "") return;
        pendingAction = "ungrouped";
        startSeq = actionSeq;
        actions.settingsUngroupedMigrate?.({ location });
      }}
    >
      <input
        aria-label="未分组迁移位置"
        placeholder="新的父位置绝对路径"
        bind:value={ungroupedLocation}
      />
      <button type="button" aria-label="浏览未分组迁移位置" onclick={() => openPicker("ungrouped")}>浏览</button>
      <button type="submit">迁移未分组工作空间</button>
    </form>
  </section>
{/if}

<DirectoryPicker
  open={pickerTarget !== ""}
  listing={directoryListing}
  actions={actions}
  onChoose={chooseDirectory}
  onCancel={() => (pickerTarget = "")}
/>

<style>
  .agent-path-row { display: flex; gap: 6px; align-items: center; }
  .agent-path-row input { flex: 1; min-width: 0; }
  .agent-path-row button, .agent-settings-inline-form button { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; padding: 4px 8px; background: var(--wx-color-surface, #fff); cursor: pointer; }
</style>
