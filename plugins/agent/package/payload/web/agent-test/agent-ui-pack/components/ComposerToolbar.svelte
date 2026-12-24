<script lang="ts">
  import { floatingMenu } from "./floating-menu.ts";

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
      mention?: (payload?: Record<string, unknown>) => void;
    };
  } = $props();
  const modeLabels: Record<string, string> = {
    read_only: "仅可查看",
    workspace_write: "工作区内修改",
    full_access: "完全权限",
  };
  let open = $state<"" | "model" | "effort" | "preset" | "mode">("");
  let toolbar = $state<HTMLElement>();
  let trigger = $state<HTMLElement | null>(null);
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
    const raw = found === undefined ? activePreset || "Standard" : String(found.name ?? found.id ?? "");
    return raw === "" ? "Standard" : raw.charAt(0).toUpperCase() + raw.slice(1);
  });
  const providerNames: Record<string, string> = {
    deepseek: "DeepSeek",
    openai: "OpenAI",
    anthropic: "Anthropic",
    google: "Google",
    openrouter: "OpenRouter",
  };
  const currentProviderLabel = $derived.by(() => {
    const found = providers.find((provider) => String(provider.id ?? "") === currentProvider);
    const raw = found === undefined ? currentProvider : String(found.name ?? found.id ?? currentProvider);
    return providerNames[raw.toLowerCase()] ?? raw;
  });
  const modeIcon = $derived(
    agentMode === "read_only" ? "eye" : agentMode === "full_access" ? "unlock" : "shield",
  );
  const ICON_PATHS: Record<string, string> = {
    sparkles:
      "M12 3l1.8 4.2L18 9l-4.2 1.8L12 15l-1.8-4.2L6 9l4.2-1.8L12 3ZM19 14l.9 2.1L22 17l-2.1.9L19 20l-.9-2.1L16 17l2.1-.9L19 14Z",
    shield:
      "M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10Z",
    unlock:
      "M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2ZM7 11V7a5 5 0 0 1 9.9-1",
    eye:
      "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12ZM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
    chevronDown: "M6 9l6 6 6-6",
  };
  function iconPath(name: string): string {
    return ICON_PATHS[name] ?? ICON_PATHS.sparkles;
  }

  function toggle(next: "model" | "effort" | "preset" | "mode") {
    if (disabled) return;
    if (open === next) {
      open = "";
      return;
    }
    trigger = toolbar?.querySelector<HTMLElement>(`[data-menu="${next}"]`) ?? null;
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
    trigger = toolbar?.querySelector<HTMLElement>(`[data-menu="${name}"]`) ?? null;
    open = name;
    if (name !== "mode") actions.optionsLoad?.({});
  });
</script>

{#snippet glyph(name: string)}
  <svg class="agent-toolbar-icon" viewBox="0 0 24 24" aria-hidden="true">
    <path d={iconPath(name)} />
  </svg>
{/snippet}

<div class="agent-composer-toolbar" role="toolbar" aria-label="输入工具栏" bind:this={toolbar}>
  <button
    type="button"
    class="agent-toolbar-at"
    aria-label="引用工作区文件 (@)"
    title="引用工作区文件 (@)"
    disabled={running || disabled}
    onclick={() => actions.mention?.({})}
  >@</button>
  <button
    type="button"
    aria-label="Agent 预设"
    aria-expanded={open === "preset"}
    data-menu="preset"
    disabled={running || disabled}
    onclick={() => toggle("preset")}
  >{@render glyph("sparkles")}<span>{currentPresetName}</span>{@render glyph("chevronDown")}</button>
  <button
    type="button"
    aria-label="Agent 模式"
    aria-expanded={open === "mode"}
    data-menu="mode"
    disabled={disabled}
    onclick={() => toggle("mode")}
  >{@render glyph(modeIcon)}<span>{modeLabels[agentMode] ?? agentMode}</span>{@render glyph("chevronDown")}</button>
  <button
    type="button"
    aria-label="本会话模型"
    aria-expanded={open === "model"}
    data-menu="model"
    disabled={running || disabled}
    onclick={() => toggle("model")}
  ><span>{currentModel || "模型"}{currentProviderLabel === "" ? "" : ` · ${currentProviderLabel}`}</span>{@render glyph("chevronDown")}</button>
  {#if effortLevels.length > 0}
    <button
      type="button"
      aria-label="本会话推理等级"
      aria-expanded={open === "effort"}
      data-menu="effort"
      disabled={running || disabled}
      onclick={() => toggle("effort")}
    ><span>{currentEffort || "默认"}</span>{@render glyph("chevronDown")}</button>
  {/if}

  {#if open === "model"}
    <div class="agent-toolbar-menu" role="menu" aria-label="本会话模型选项" use:floatingMenu={{ anchor: trigger, side: "above", align: "start", onDismiss: () => (open = "") }}>
      {#each providers as provider (String(provider.id ?? ""))}
        {@const providerId = String(provider.id ?? "")}
        <p class="agent-toolbar-group">{String(provider.name ?? providerId)}</p>
        {#each Array.isArray(provider.models) ? (provider.models as RecordMap[]) : [] as model (String(model.id ?? ""))}
          {@const modelId = String(model.id ?? "")}
          {@const selected = providerId === currentProvider && modelId === currentModel}
          <button
            type="button"
            role="menuitemradio"
            aria-checked={selected}
            onclick={() => chooseModel(provider, model)}
          ><span>{String(model.name ?? modelId)}</span>{#if selected}<span class="agent-toolbar-check" aria-hidden="true">✓</span>{/if}</button>
        {/each}
      {/each}
      {#if providers.length === 0}
        <p>没有可用的模型</p>
      {/if}
    </div>
  {:else if open === "effort" && effortLevels.length > 0}
    <div class="agent-toolbar-menu" role="menu" aria-label="本会话推理等级选项" use:floatingMenu={{ anchor: trigger, side: "above", align: "start", onDismiss: () => (open = "") }}>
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
    <div class="agent-toolbar-menu" role="menu" aria-label="Agent 预设选项" use:floatingMenu={{ anchor: trigger, side: "above", align: "start", onDismiss: () => (open = "") }}>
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
    <div class="agent-toolbar-menu" role="menu" aria-label="Agent 模式选项" use:floatingMenu={{ anchor: trigger, side: "above", align: "start", onDismiss: () => (open = "") }}>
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
  .agent-composer-toolbar { position: relative; display: flex; flex-wrap: nowrap; align-items: center; gap: 2px; min-width: 0; padding: 0; border: 0; background: transparent; color: #4b5563; }
  .agent-composer-toolbar > button { display: inline-flex; align-items: center; gap: 4px; flex: 0 0 auto; border: 0; border-radius: 7px; padding: 4px 6px; background: transparent; color: #4b5563; cursor: pointer; font-size: 12px; white-space: nowrap; }
  .agent-composer-toolbar > button:hover:not(:disabled) { background: #f1f5f9; color: #1d4ed8; }
  .agent-composer-toolbar > button[aria-expanded="true"] { background: #e8f0ff; color: #1d4ed8; }
  .agent-composer-toolbar > button:disabled { opacity: 0.45; cursor: not-allowed; }
  .agent-toolbar-at { padding: 2px 7px !important; font-size: 15px !important; }
  .agent-toolbar-icon { width: 14px; height: 14px; flex: 0 0 auto; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
  .agent-toolbar-menu { position: fixed; z-index: 115; display: flex; flex-direction: column; gap: 2px; width: max-content; min-width: 190px; max-width: min(320px, calc(100vw - 64px)); max-height: 280px; overflow: auto; padding: 4px; border: 1px solid #dbe1ea; border-radius: 10px; background: #ffffff; color: #1f2937; box-shadow: 0 10px 28px rgba(15, 23, 42, .14), 0 2px 6px rgba(15, 23, 42, .08); }
  .agent-toolbar-menu button { display: flex; align-items: center; justify-content: space-between; gap: 8px; text-align: left; border: 0; border-radius: 6px; padding: 6px 8px; background: transparent; color: inherit; cursor: pointer; font-size: 13px; }
  .agent-toolbar-menu button:hover { background: #f1f5f9; }
  .agent-toolbar-menu button[aria-checked="true"] { background: #eef4ff; color: #1d4ed8; font-weight: 600; }
  .agent-toolbar-menu p { margin: 4px 8px; color: #64748b; font-size: 12px; }
  .agent-toolbar-menu .agent-toolbar-group { margin: 4px 8px 2px; font-size: 11px; font-weight: 600; color: #6b7280; }
  .agent-toolbar-menu .agent-toolbar-check { color: #2563eb; font-size: 12px; }
  @media (max-width: 767px) {
    .agent-composer-toolbar { flex-wrap: wrap; }
  }
</style>
