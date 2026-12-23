<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";

  type Preset = Record<string, unknown>;

  let {
    data = null,
    actionSeq = 0,
    actionAccepted = false,
    actions = {},
  }: {
    data?: Record<string, unknown> | null;
    actionSeq?: number;
    actionAccepted?: boolean;
    actions?: {
      presetSave?: (payload: Record<string, unknown>) => void;
      presetActivate?: (payload: Record<string, unknown>) => void;
      presetDelete?: (payload: Record<string, unknown>) => void;
    };
  } = $props();

  let editingId = $state<string | null>(null);
  let deletingId = $state("");
  let pendingSave = $state(false);
  let startSeq = 0;
  let form = $state({
    name: "",
    description: "",
    system_prompt: "",
    skills_root: "",
    auto_approve: "",
    approval_timeout_secs: "",
    tool_groups: "",
    host_tools: "",
    resident_host_tools: "",
  });
  const presets = $derived(Array.isArray(data?.presets) ? (data.presets as Preset[]) : []);
  const defaults = $derived(
    data?.defaults !== null && typeof data?.defaults === "object"
      ? (data.defaults as Record<string, unknown>)
      : {},
  );

  function listDisplay(value: unknown): string {
    if (!Array.isArray(value)) return "";
    return value.length === 0 ? "（空）" : value.join(", ");
  }

  function listArg(value: string): string[] | null {
    const text = value.trim();
    if (text === "") return null;
    if (text === "（空）") return [];
    return text
      .split(/[,，]/)
      .map((item) => item.trim())
      .filter(Boolean);
  }

  function beginNew() {
    pendingSave = false;
    editingId = "";
    form = {
      name: "",
      description: "",
      system_prompt: "",
      skills_root: "",
      auto_approve: "",
      approval_timeout_secs: "",
      tool_groups: "",
      host_tools: "",
      resident_host_tools: "",
    };
  }

  function beginEdit(preset: Preset) {
    pendingSave = false;
    editingId = String(preset.id ?? "");
    form = {
      name: String(preset.name ?? ""),
      description: String(preset.description ?? ""),
      system_prompt: String(preset.system_prompt ?? ""),
      skills_root: String(preset.skills_root ?? ""),
      auto_approve:
        preset.auto_approve === true ? "true" : preset.auto_approve === false ? "false" : "",
      approval_timeout_secs: String(preset.approval_timeout_secs ?? ""),
      tool_groups: listDisplay(preset.tool_groups),
      host_tools: listDisplay(preset.host_tools),
      resident_host_tools: listDisplay(preset.resident_host_tools),
    };
  }

  function save() {
    const payload: Record<string, unknown> = {
      name: form.name.trim(),
      description: form.description.trim(),
      system_prompt: form.system_prompt.trim() || null,
      skills_root: form.skills_root.trim() || null,
      auto_approve: form.auto_approve === "" ? null : form.auto_approve === "true",
      approval_timeout_secs: String(form.approval_timeout_secs ?? "").trim()
        ? Number(String(form.approval_timeout_secs).trim())
        : null,
      tool_groups: listArg(form.tool_groups),
      host_tools: listArg(form.host_tools),
      resident_host_tools: listArg(form.resident_host_tools),
    };
    if (editingId !== "") payload.id = editingId;
    pendingSave = true;
    startSeq = actionSeq;
    actions.presetSave?.(payload);
  }

  $effect(() => {
    if (!pendingSave) return;
    if (actionSeq === startSeq) return;
    pendingSave = false;
    if (actionAccepted) editingId = null;
  });
</script>

{#if editingId !== null}
  <form
    class="agent-settings-form"
    aria-label={editingId === "" ? "新建 Agent 预设" : "编辑 Agent 预设"}
    onsubmit={(event) => {
      event.preventDefault();
      save();
    }}
  >
    <h3>{editingId === "" ? "新建 Agent 预设" : "编辑 Agent 预设"}</h3>
    <label>名称<input aria-label="预设名称" bind:value={form.name} /></label>
    <label>描述<input aria-label="预设描述" bind:value={form.description} /></label>
    <label>
      附加系统提示词
      <textarea aria-label="附加系统提示词" bind:value={form.system_prompt}></textarea>
    </label>
    <label>
      技能目录
      <input
        aria-label="技能目录"
        placeholder={String(defaults.skills_root ?? "继承插件配置（留空）")}
        bind:value={form.skills_root}
      />
    </label>
    <label>
      审批策略
      <select aria-label="审批策略" bind:value={form.auto_approve}>
        <option value="">继承插件配置</option>
        <option value="true">自动审批</option>
        <option value="false">需要人工审批</option>
      </select>
    </label>
    <label>
      审批超时（秒）
      <input
        aria-label="审批超时（秒）"
        type="number"
        placeholder={`继承：${String(defaults.approval_timeout_secs ?? "")} 秒`}
        bind:value={form.approval_timeout_secs}
      />
    </label>
    <label>
      宿主工具组
      <input
        aria-label="宿主工具组"
        placeholder="留空继承；逗号分隔；输入（空）表示全部"
        bind:value={form.tool_groups}
      />
    </label>
    <label>
      宿主工具白名单
      <input
        aria-label="宿主工具白名单"
        placeholder="留空不限制；输入（空）表示禁用全部"
        bind:value={form.host_tools}
      />
    </label>
    <label>
      常驻宿主工具
      <input
        aria-label="常驻宿主工具"
        placeholder="留空继承；逗号分隔；输入（空）表示不注册"
        bind:value={form.resident_host_tools}
      />
    </label>
    <div class="agent-settings-form-actions">
      <button type="submit" class="agent-settings-primary">保存预设</button>
      <button
        type="button"
        onclick={() => {
          pendingSave = false;
          editingId = null;
        }}
      >取消</button>
    </div>
  </form>
{:else}
  <div class="agent-settings-tab-head">
    <div>
      <h3>Agent 预设</h3>
      <p>预设定义 Agent 的组合（技能目录、附加系统提示词、审批行为与宿主工具）；切换预设只改变 Agent 能力，不改变会话模型选择。</p>
    </div>
    <div class="agent-settings-actions">
      <button
        type="button"
        class="agent-settings-action"
        aria-label="新建预设"
        title="新建预设"
        onclick={beginNew}
      ><AgentIcon name="plus" size={16} /></button>
    </div>
  </div>
  <div class="agent-settings-list">
    {#each presets as preset (String(preset.id ?? ""))}
      {@const id = String(preset.id ?? "")}
      {@const name = String(preset.name ?? id)}
      {@const active = preset.active === true}
      {@const builtin = preset.builtin === true}
      <article class="agent-settings-card" class:active={active}>
        <div class="agent-settings-card-info">
          <div class="agent-settings-card-title">{name} <code>{id}</code></div>
          <div class="agent-settings-card-desc">
            {String(preset.description ?? "") || "（无描述）"}
          </div>
          <div class="agent-settings-card-meta">
            {builtin ? "内置" : "自定义"}{active ? " · 使用中" : ""}
            {preset.system_prompt ? " · 附加提示词" : ""}
            {preset.skills_root ? " · 自定义技能" : ""}
            {preset.auto_approve === true ? " · 自动审批" : ""}
            {preset.auto_approve === false ? " · 人工审批" : ""}
            {Array.isArray(preset.tool_groups)
              ? ` · 工具组 ${preset.tool_groups.length ? preset.tool_groups.join("、") : "（空）"}`
              : ""}
            {Array.isArray(preset.host_tools) ? " · 宿主工具白名单" : ""}
            {Array.isArray(preset.resident_host_tools)
              ? ` · 常驻宿主工具 ${preset.resident_host_tools.length} 个`
              : ""}
          </div>
        </div>
        <div class="agent-settings-actions">
          {#if !active}
            <button
              type="button"
              class="agent-settings-action"
              aria-label={`设为默认预设 ${name}`}
              title="设为默认预设"
              onclick={() => actions.presetActivate?.({ id })}
            ><AgentIcon name="check" size={16} /></button>
          {/if}
          {#if !builtin}
            <button
              type="button"
              class="agent-settings-action"
              aria-label={`编辑预设 ${name}`}
              title="编辑预设"
              onclick={() => beginEdit(preset)}
            ><AgentIcon name="edit" size={16} /></button>
            {#if active}
              <button
                type="button"
                class="agent-settings-action"
                disabled
                aria-label={`删除预设 ${name}`}
                title="当前预设不能删除"
              ><AgentIcon name="trash" size={16} /></button>
            {:else}
              <button
                type="button"
                class="agent-settings-action"
                aria-label={deletingId === id ? `确认删除预设 ${name}` : `删除预设 ${name}`}
                title={deletingId === id ? "确认删除预设" : "删除预设"}
                onclick={() => {
                  if (deletingId === id) {
                    deletingId = "";
                    actions.presetDelete?.({ id });
                  } else {
                    deletingId = id;
                  }
                }}
              ><AgentIcon name={deletingId === id ? "check" : "trash"} size={16} /></button>
            {/if}
          {/if}
        </div>
      </article>
    {/each}
  </div>
{/if}
