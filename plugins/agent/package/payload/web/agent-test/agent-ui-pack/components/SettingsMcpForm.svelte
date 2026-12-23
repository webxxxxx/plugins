<script lang="ts">
  let {
    isNew = true,
    server = {},
    coreServers = [],
    projects = [],
    onSave = () => {},
    onCancel = () => {},
  }: {
    isNew?: boolean;
    server?: Record<string, unknown>;
    coreServers?: readonly Record<string, unknown>[];
    projects?: readonly string[];
    onSave?: (payload: Record<string, unknown>) => void;
    onCancel?: () => void;
  } = $props();
  const initialName = String(
    server.name ?? (isNew && coreServers.length > 0 ? coreServers[0]?.name ?? "" : ""),
  );
  let name = $state(initialName);
  let description = $state(String(server.description ?? ""));
  let enabled = $state(server.enabled !== false);
  let allProjects = $state(server.all_projects === true);
  let allowTools = $state(Array.isArray(server.allow_tools) ? server.allow_tools.join(", ") : "");
  let denyTools = $state(Array.isArray(server.deny_tools) ? server.deny_tools.join(", ") : "");
  let selectedProjects = $state<string[]>(
    Array.isArray(server.projects) ? server.projects.map((item) => String(item)) : [],
  );
  const nameChoices = $derived(
    coreServers.filter((item) => item.reserved !== true && item.name !== "local"),
  );

  function parseRules(value: string): string[] {
    return value
      .split(/[,，]/)
      .map((item) => item.trim())
      .filter(Boolean);
  }

  function toggleProject(value: string, checked: boolean) {
    selectedProjects = checked
      ? [...new Set([...selectedProjects, value])]
      : selectedProjects.filter((item) => item !== value);
  }

  function save() {
    const payload: Record<string, unknown> = {
      name: name.trim(),
      description: description.trim(),
      enabled,
      all_projects: allProjects,
      projects: allProjects ? [] : selectedProjects,
      allow_tools: parseRules(allowTools),
      deny_tools: parseRules(denyTools),
    };
    if (!isNew && server.id) payload.id = server.id;
    onSave(payload);
  }
</script>

<form
  class="agent-settings-form"
  aria-label={isNew ? "新增 MCP 项目分配" : "编辑 MCP 项目分配"}
  onsubmit={(event) => {
    event.preventDefault();
    save();
  }}
>
  <h3>{isNew ? "新增 MCP 项目分配" : "编辑 MCP 项目分配"}</h3>
  <label>
    核心 server
    {#if isNew && nameChoices.length > 0}
      <select aria-label="核心 server" bind:value={name}>
        {#each nameChoices as item (String(item.name ?? ""))}
          <option value={String(item.name ?? "")}>
            {String(item.name ?? "")}（{String(item.transport ?? "未知传输")}）
          </option>
        {/each}
      </select>
    {:else}
      <input aria-label="核心 server" bind:value={name} readonly={!isNew} />
    {/if}
  </label>
  <label>描述<input aria-label="MCP 描述" bind:value={description} /></label>
  <label class="agent-settings-check">
    <input type="checkbox" aria-label="启用 MCP" bind:checked={enabled} />启用
  </label>
  <label>
    允许工具
    <input
      aria-label="允许工具"
      placeholder="留空=全部；逗号分隔；支持 prefix*"
      bind:value={allowTools}
    />
  </label>
  <label>
    禁止工具
    <input aria-label="禁止工具" placeholder="逗号分隔；支持 prefix*" bind:value={denyTools} />
  </label>
  <label class="agent-settings-check">
    <input type="checkbox" aria-label="所有项目使用" bind:checked={allProjects} />所有项目使用
  </label>
  <fieldset>
    <legend>指定项目使用</legend>
    {#each projects as project (project)}
      <label class="agent-settings-check">
        <input
          type="checkbox"
          aria-label={`项目 ${project}`}
          checked={selectedProjects.includes(project)}
          disabled={allProjects}
          onchange={(event) => toggleProject(project, event.currentTarget.checked)}
        />{project}
      </label>
    {/each}
  </fieldset>
  <div class="agent-settings-form-actions">
    <button type="submit" aria-label="保存 MCP 项目分配">保存分配</button>
    <button type="button" onclick={onCancel}>取消</button>
  </div>
</form>
