<script lang="ts">
  type Project = Record<string, unknown>;

  let {
    data = null,
    actions = {},
  }: {
    data?: Record<string, unknown> | null;
    actions?: {
      settingsProjectOpen?: (payload: Record<string, unknown>) => void;
      settingsProjectCreate?: (payload: Record<string, unknown>) => void;
      settingsProjectRename?: (payload: Record<string, unknown>) => void;
      settingsProjectMigrate?: (payload: Record<string, unknown>) => void;
      settingsProjectDelete?: (payload: Record<string, unknown>) => void;
      settingsProjectReveal?: (payload: Record<string, unknown>) => void;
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
  const projects = $derived(Array.isArray(data?.projects) ? (data.projects as Project[]) : []);
  const root = $derived(String(data?.root ?? ""));
  const selected = $derived(String(data?.selected_project ?? ""));

  function resetForms() {
    mode = "";
    renamingName = "";
    migratingName = "";
    deletingName = "";
  }
</script>

<div class="agent-settings-head">
  <div>
    <h3>项目管理</h3>
    <p>
      项目是包含 .scratch 目录的文件夹，名称唯一，可位于任意位置。{root !== ""
        ? `默认项目位置：${root}`
        : ""}
    </p>
  </div>
  <div class="agent-settings-actions">
    <button type="button" onclick={() => (mode = mode === "open" ? "" : "open")}>打开项目</button>
    <button type="button" onclick={() => (mode = mode === "create" ? "" : "create")}>新建项目</button>
  </div>
</div>

{#if mode === "open"}
  <form
    class="agent-settings-form"
    aria-label="打开项目"
    onsubmit={(event) => {
      event.preventDefault();
      // A2UI 会把事件 context 中的 { path } 当作数据引用解析，这里用 directory 字段传目录。
      const path = openPath.trim();
      if (path === "") return;
      actions.settingsProjectOpen?.({ directory: path });
      resetForms();
      openPath = "";
    }}
  >
    <h3>打开项目</h3>
    <label>
      项目目录
      <input
        aria-label="项目目录"
        placeholder="输入项目文件夹的绝对路径；缺少 .scratch 时自动创建"
        bind:value={openPath}
      />
    </label>
    <div class="agent-settings-form-actions">
      <button type="submit">打开此项目</button>
      <button type="button" onclick={() => (mode = "")}>取消</button>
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
      actions.settingsProjectCreate?.(payload);
      resetForms();
      newName = "";
      newLocation = "";
    }}
  >
    <h3>新建项目</h3>
    <label>
      项目名称
      <input aria-label="项目名称" placeholder="例如：my-project" bind:value={newName} />
    </label>
    <label>
      工作空间位置
      <input
        aria-label="工作空间位置"
        placeholder={root === "" ? "留空使用默认项目位置" : `留空使用默认位置：${root}`}
        bind:value={newLocation}
      />
    </label>
    <p class="agent-settings-meta">项目目录是所选位置下的同名文件夹，创建时自动初始化 .scratch 目录。</p>
    <div class="agent-settings-form-actions">
      <button type="submit">创建项目</button>
      <button type="button" onclick={() => (mode = "")}>取消</button>
    </div>
  </form>
{:else}
  <div class="agent-settings-list">
    {#each projects as project (String(project.name ?? ""))}
      {@const name = String(project.name ?? "")}
      <article class="agent-settings-card" class:is-active={name === selected} data-project={name}>
        <h4>{name}{name === selected ? "（当前项目）" : ""}</h4>
        <p>{String(project.path ?? "")}</p>
        <p class="agent-settings-meta">{String(project.session_count ?? 0)} 个会话</p>
        <div class="agent-settings-actions">
          <button
            type="button"
            aria-label={`打开项目文件夹 ${name}`}
            onclick={() => actions.settingsProjectReveal?.({ name })}
          >打开文件夹</button>
          <button
            type="button"
            aria-label={`重命名项目 ${name}`}
            onclick={() => {
              migratingName = "";
              deletingName = "";
              renamingName = name;
              renameValue = name;
            }}
          >重命名</button>
          <button
            type="button"
            aria-label={`迁移工作空间 ${name}`}
            onclick={() => {
              renamingName = "";
              deletingName = "";
              migratingName = name;
              migrateLocation = "";
            }}
          >迁移</button>
          <button
            type="button"
            aria-label={deletingName === name ? `确认删除项目 ${name}` : `删除项目 ${name}`}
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
          >{deletingName === name ? "确认删除" : "删除"}</button>
        </div>
        {#if renamingName === name}
          <form
            class="agent-settings-inline-form"
            aria-label={`重命名项目 ${name}`}
            onsubmit={(event) => {
              event.preventDefault();
              const next = renameValue.trim();
              if (next === "" || next === name) return;
              actions.settingsProjectRename?.({ name, new_name: next });
              renamingName = "";
            }}
          >
            <input aria-label={`项目新名称 ${name}`} bind:value={renameValue} />
            <button type="submit" aria-label={`保存项目名称 ${name}`}>保存</button>
            <button type="button" onclick={() => (renamingName = "")}>取消</button>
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
              actions.settingsProjectMigrate?.({ name, location });
              migratingName = "";
            }}
          >
            <input
              aria-label={`迁移位置 ${name}`}
              placeholder="新的父位置绝对路径"
              bind:value={migrateLocation}
            />
            <button type="submit" aria-label={`确认迁移项目 ${name}`}>迁移</button>
            <button type="button" onclick={() => (migratingName = "")}>取消</button>
          </form>
        {/if}
      </article>
    {/each}
    {#if projects.length === 0}
      <p class="agent-settings-empty">暂无项目，点击右上角新建或打开项目</p>
    {/if}
  </div>
{/if}
