<script lang="ts">
  type RecordMap = Record<string, unknown>;

  let {
    modelSelection = {},
    modelCatalog = null,
    activePreset = "",
    agentMode = "workspace_write",
    presetOptions = null,
    running = false,
    disabled = false,
    menu = null,
    actions = {},
  }: {
    modelSelection?: RecordMap;
    modelCatalog?: RecordMap | null;
    activePreset?: string;
    agentMode?: string;
    presetOptions?: readonly RecordMap[] | null;
    running?: boolean;
    disabled?: boolean;
    menu?: RecordMap | null;
    actions?: {
      optionsLoad?: (payload?: Record<string, unknown>) => void;
      sessionSetOptions?: (payload: Record<string, unknown>) => void;
      presetActivate?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  const modeLabels: Record<string, string> = {
    read_only: "仅可查看",
    workspace_write: "工作区内修改",
    full_access: "完全权限",
  };
  let open = $state<"" | "model" | "effort" | "preset" | "mode">("");
  let lastMenuSeq = 0;
  const providers = $derived(
    Array.isArray(modelCatalog?.providers) ? (modelCatalog.providers as RecordMap[]) : [],
  );
  const currentProvider = $derived(
    String(modelSelection.provider ?? modelCatalog?.default_provider ?? ""),
  );
  const currentModel = $derived(String(modelSelection.model ?? ""));
  const currentEffort = $derived(
    modelSelection.reasoning_effort ? String(modelSelection.reasoning_effort) : "",
  );
  const selectedModel = $derived.by(() => {
    for (const provider of providers) {
      const models = Array.isArray(provider.models) ? (provider.models as RecordMap[]) : [];
      for (const model of models) {
        if (
          String(provider.id ?? "") === currentProvider &&
          String(model.id ?? "") === currentModel
        ) {
          return model;
        }
      }
    }
    return null;
  });
  const effortLevels = $derived(
    Array.isArray(selectedModel?.effort_levels)
      ? selectedModel.effort_levels.map((level) => String(level))
      : [],
  );
  const presetList = $derived(Array.isArray(presetOptions) ? presetOptions : []);
  const currentPresetName = $derived.by(() => {
    const found = presetList.find((preset) => String(preset.id ?? "") === activePreset);
    return found === undefined ? activePreset || "预设" : String(found.name ?? found.id ?? "");
  });

  function toggle(next: "model" | "effort" | "preset" | "mode") {
    if (disabled) return;
    if (open === next) {
      open = "";
      return;
    }
    open = next;
    if (next !== "mode") actions.optionsLoad?.({});
  }

  function chooseModel(provider: RecordMap, model: RecordMap) {
    const providerId = String(provider.id ?? "");
    const modelId = String(model.id ?? "");
    const levels = Array.isArray(model.effort_levels)
      ? model.effort_levels.map((level) => String(level))
      : [];
    const effort = currentEffort !== "" && levels.includes(currentEffort) ? currentEffort : null;
    open = "";
    actions.sessionSetOptions?.({
      provider: providerId,
      model: modelId,
      reasoning_effort: effort,
    });
  }

  function chooseEffort(level: string) {
    open = "";
    actions.sessionSetOptions?.({
      provider: currentProvider || null,
      model: currentModel || null,
      reasoning_effort: level === "" ? null : level,
    });
  }

  function chooseMode(value: string) {
    open = "";
    actions.sessionSetOptions?.({ mode: value });
  }

  function choosePreset(id: string) {
    open = "";
    actions.presetActivate?.({ id });
  }

  $effect(() => {
    const seq = Number(menu?.seq ?? 0);
    if (seq === lastMenuSeq) return;
    lastMenuSeq = seq;
    const name = String(menu?.name ?? "");
    if (name !== "model" && name !== "effort" && name !== "preset" && name !== "mode") return;
    if (running || disabled) return;
    open = name;
    if (name !== "mode") actions.optionsLoad?.({});
  });
</script>

<div class="agent-composer-toolbar" role="toolbar" aria-label="输入工具栏">
  <button
    type="button"
    aria-label="本会话模型"
    aria-expanded={open === "model"}
    disabled={running || disabled}
    onclick={() => toggle("model")}
  >{currentModel || "模型"}{currentProvider === "" ? "" : ` · ${currentProvider}`}</button>
  <button
    type="button"
    aria-label="本会话推理等级"
    aria-expanded={open === "effort"}
    disabled={running || disabled}
    onclick={() => toggle("effort")}
  >{currentEffort || "默认"}</button>
  <button
    type="button"
    aria-label="Agent 预设"
    aria-expanded={open === "preset"}
    disabled={running || disabled}
    onclick={() => toggle("preset")}
  >{currentPresetName}</button>
  <button
    type="button"
    aria-label="Agent 模式"
    aria-expanded={open === "mode"}
    disabled={disabled}
    onclick={() => toggle("mode")}
  >{modeLabels[agentMode] ?? agentMode}</button>

  {#if open === "model"}
    <div class="agent-toolbar-menu" role="menu" aria-label="本会话模型选项">
      {#each providers as provider (String(provider.id ?? ""))}
        {@const providerId = String(provider.id ?? "")}
        {#each Array.isArray(provider.models) ? (provider.models as RecordMap[]) : [] as model (String(model.id ?? ""))}
          {@const modelId = String(model.id ?? "")}
          <button
            type="button"
            role="menuitemradio"
            aria-checked={providerId === currentProvider && modelId === currentModel}
            onclick={() => chooseModel(provider, model)}
          >{String(provider.name ?? providerId)} / {String(model.name ?? modelId)}</button>
        {/each}
      {/each}
      {#if providers.length === 0}
        <p>没有可用的模型</p>
      {/if}
    </div>
  {:else if open === "effort"}
    <div class="agent-toolbar-menu" role="menu" aria-label="本会话推理等级选项">
      <button
        type="button"
        role="menuitemradio"
        aria-checked={currentEffort === ""}
        onclick={() => chooseEffort("")}
      >默认</button>
      {#each effortLevels as level (level)}
        <button
          type="button"
          role="menuitemradio"
          aria-checked={currentEffort === level}
          onclick={() => chooseEffort(level)}
        >{level}</button>
      {/each}
    </div>
  {:else if open === "preset"}
    <div class="agent-toolbar-menu" role="menu" aria-label="Agent 预设选项">
      {#each presetList as preset (String(preset.id ?? ""))}
        {@const id = String(preset.id ?? "")}
        <button
          type="button"
          role="menuitemradio"
          aria-checked={id === activePreset}
          onclick={() => choosePreset(id)}
        >{String(preset.name ?? id)}</button>
      {/each}
      {#if presetList.length === 0}
        <p>没有可用的预设</p>
      {/if}
    </div>
  {:else if open === "mode"}
    <div class="agent-toolbar-menu" role="menu" aria-label="Agent 模式选项">
      {#each Object.entries(modeLabels) as [value, label] (value)}
        <button
          type="button"
          role="menuitemradio"
          aria-checked={agentMode === value}
          onclick={() => chooseMode(value)}
        >{label}</button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .agent-composer-toolbar { position: relative; display: flex; flex-wrap: wrap; align-items: center; gap: 6px; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface-2, #f8fafc); }
  .agent-composer-toolbar > button { border: 0; border-radius: 6px; padding: 4px 8px; font-size: var(--wx-font-size-xs, 12px); background: transparent; color: var(--wx-color-text, #111827); cursor: pointer; }
  .agent-composer-toolbar > button[aria-expanded="true"] { background: var(--wx-color-surface, #fff); }
  .agent-composer-toolbar > button:disabled { opacity: 0.45; cursor: not-allowed; }
  .agent-toolbar-menu { display: flex; flex-direction: column; gap: 2px; flex-basis: 100%; margin-top: 4px; padding: 4px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface, #fff); }
  .agent-toolbar-menu button { text-align: left; border: 0; border-radius: 6px; padding: 6px 8px; background: transparent; color: inherit; cursor: pointer; font-size: var(--wx-font-size-sm, 13px); }
  .agent-toolbar-menu button[aria-checked="true"] { background: var(--wx-color-surface-2, #f1f5f9); font-weight: 600; }
  .agent-toolbar-menu p { margin: 4px 8px; color: var(--wx-color-muted, #64748b); font-size: var(--wx-font-size-xs, 12px); }
</style>
