<script lang="ts">
  import SettingsExtensions from "./SettingsExtensions.svelte";
  import SettingsMcp from "./SettingsMcp.svelte";
  import SettingsPresets from "./SettingsPresets.svelte";
  import SettingsProjects from "./SettingsProjects.svelte";

  let {
    open = false,
    settings = {},
    actions = {},
  }: {
    open?: boolean;
    settings?: Record<string, unknown>;
    actions?: {
      settingsClose?: (payload?: Record<string, unknown>) => void;
      settingsRefresh?: (payload?: Record<string, unknown>) => void;
      settingsTabSelect?: (payload: Record<string, unknown>) => void;
      settingsSetPreference?: (payload: Record<string, unknown>) => void;
      settingsPresetSave?: (payload: Record<string, unknown>) => void;
      settingsPresetActivate?: (payload: Record<string, unknown>) => void;
      settingsPresetDelete?: (payload: Record<string, unknown>) => void;
      settingsMcpSave?: (payload: Record<string, unknown>) => void;
      settingsMcpDelete?: (payload: Record<string, unknown>) => void;
      settingsMcpDiagnostics?: (payload?: Record<string, unknown>) => void;
      settingsMcpToggleTool?: (payload: Record<string, unknown>) => void;
      settingsExtensionsRefresh?: (payload?: Record<string, unknown>) => void;
      settingsExtensionsSetEnabled?: (payload: Record<string, unknown>) => void;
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
  const tab = $derived(typeof settings.tab === "string" ? settings.tab : "general");
  const preferences = $derived(
    settings.preferences !== null && typeof settings.preferences === "object"
      ? (settings.preferences as Record<string, unknown>)
      : {},
  );
  const suggestionsEnabled = $derived(preferences.suggestionsEnabled !== false);
  let dialogElement = $state<HTMLDivElement>();
  let previousFocus: HTMLElement | null = null;
  let wasOpen = false;
  const focusableSelector =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
  function dialogFocusable(): HTMLElement[] {
    return dialogElement === undefined
      ? []
      : [...dialogElement.querySelectorAll<HTMLElement>(focusableSelector)];
  }
  $effect(() => {
    if (open === wasOpen) return;
    wasOpen = open;
    if (open) {
      previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      queueMicrotask(() => {
        const items = dialogFocusable();
        (items[0] ?? dialogElement)?.focus();
      });
    } else {
      previousFocus?.focus?.();
      previousFocus = null;
    }
  });
  $effect(() => {
    if (!open) return;
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        actions.settingsClose?.({});
        return;
      }
      if (event.key !== "Tab") return;
      const items = dialogFocusable();
      if (items.length === 0) {
        event.preventDefault();
        dialogElement?.focus();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      if (event.shiftKey && (document.activeElement === first || document.activeElement === dialogElement)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKeydown);
    return () => window.removeEventListener("keydown", onKeydown);
  });
</script>

{#if open}
  <div class="agent-settings-overlay">
    <div
      class="agent-settings-dialog"
      role="dialog"
      aria-modal="true"
      aria-label="设置"
      tabindex="-1"
      bind:this={dialogElement}
    >
      <header class="agent-settings-header">
        <h2>设置</h2>
        <div class="agent-settings-header-actions">
          <button type="button" onclick={() => actions.settingsRefresh?.({})}>刷新</button>
          <button type="button" aria-label="关闭设置" onclick={() => actions.settingsClose?.({})}>关闭</button>
        </div>
      </header>
      <div class="agent-settings-body">
        <nav aria-label="设置导航">
          <button
            type="button"
            class:is-active={tab === "general"}
            aria-current={tab === "general" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "general" })}
          >通用</button>
          <button
            type="button"
            class:is-active={tab === "presets"}
            aria-current={tab === "presets" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "presets" })}
          >Agent 预设</button>
          <button
            type="button"
            class:is-active={tab === "mcp"}
            aria-current={tab === "mcp" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "mcp" })}
          >MCP 管理</button>
          <button
            type="button"
            class:is-active={tab === "extensions"}
            aria-current={tab === "extensions" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "extensions" })}
          >扩展</button>
          <button
            type="button"
            class:is-active={tab === "projects"}
            aria-current={tab === "projects" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "projects" })}
          >项目</button>
        </nav>
        <div class="agent-settings-content">
          {#if settings.error}
            <p class="agent-settings-error" role="alert">{String(settings.error)}</p>
          {/if}
          {#if settings.loading}
            <p class="agent-settings-loading">正在读取设置…</p>
          {/if}
          {#if tab === "general"}
            <div class="agent-settings-card">
              <h3>下一步建议胶囊</h3>
              <p>在输入框上方显示下一步建议；关闭只隐藏界面，工具仍正常注册与调用。</p>
              <button
                type="button"
                role="switch"
                aria-checked={suggestionsEnabled}
                aria-label="下一步建议胶囊"
                onclick={() =>
                  actions.settingsSetPreference?.({ suggestionsEnabled: !suggestionsEnabled })}
              >{suggestionsEnabled ? "开启" : "关闭"}</button>
            </div>
          {:else if tab === "presets"}
            <SettingsPresets
              data={settings.presets ?? null}
              actionSeq={Number(settings.actionSeq) || 0}
              actionAccepted={settings.actionAccepted === true}
              actions={{
                presetSave: actions.settingsPresetSave,
                presetActivate: actions.settingsPresetActivate,
                presetDelete: actions.settingsPresetDelete,
              }}
            />
          {:else if tab === "mcp"}
            <SettingsMcp
              data={settings.mcp ?? null}
              actionSeq={Number(settings.actionSeq) || 0}
              actionAccepted={settings.actionAccepted === true}
              diagnostics={settings.mcpDiagnostics ?? null}
              actions={{
                settingsMcpSave: actions.settingsMcpSave,
                settingsMcpDelete: actions.settingsMcpDelete,
                settingsMcpDiagnostics: actions.settingsMcpDiagnostics,
                settingsMcpToggleTool: actions.settingsMcpToggleTool,
              }}
            />
          {:else if tab === "extensions"}
            <SettingsExtensions
              data={settings.extensions ?? null}
              loading={settings.extensionsLoading === true}
              actions={{
                settingsExtensionsRefresh: actions.settingsExtensionsRefresh,
                settingsExtensionsSetEnabled: actions.settingsExtensionsSetEnabled,
              }}
            />
          {:else}
            <SettingsProjects
              data={settings.projects ?? null}
              actionSeq={Number(settings.actionSeq) || 0}
              actionAccepted={settings.actionAccepted === true}
              directoryListing={settings.directoryListing ?? null}
              actions={{
                settingsProjectOpen: actions.settingsProjectOpen,
                settingsProjectCreate: actions.settingsProjectCreate,
                settingsProjectRename: actions.settingsProjectRename,
                settingsProjectMigrate: actions.settingsProjectMigrate,
                settingsProjectDelete: actions.settingsProjectDelete,
                settingsProjectReveal: actions.settingsProjectReveal,
                settingsUngroupedMigrate: actions.settingsUngroupedMigrate,
                settingsDirectoryList: actions.settingsDirectoryList,
              }}
            />
          {/if}
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .agent-settings-overlay { position: fixed; inset: 0; z-index: 40; display: flex; align-items: center; justify-content: center; background: rgba(15, 23, 42, 0.35); }
  .agent-settings-dialog { width: min(760px, calc(100vw - 32px)); max-height: calc(100vh - 48px); overflow: auto; border-radius: 10px; background: var(--wx-color-surface, #fff); box-shadow: 0 18px 48px rgba(15, 23, 42, 0.25); }
  .agent-settings-header { display: flex; justify-content: space-between; align-items: center; padding: 12px 16px; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  .agent-settings-header h2 { margin: 0; font-size: 16px; }
  .agent-settings-header-actions { display: flex; gap: 8px; }
  .agent-settings-body { display: flex; gap: 16px; padding: 16px; }
  .agent-settings-body nav { display: flex; flex-direction: column; gap: 4px; min-width: 120px; }
  .agent-settings-body nav button { text-align: left; padding: 6px 8px; border: 0; border-radius: 6px; background: transparent; cursor: pointer; }
  .agent-settings-body nav button.is-active { background: var(--wx-color-surface-2, #f1f5f9); font-weight: 600; }
  .agent-settings-content { flex: 1; min-width: 0; }
  .agent-settings-card { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; padding: 12px; }
  .agent-settings-card h3 { margin: 0 0 6px; font-size: 14px; }
  .agent-settings-card p { margin: 4px 0; font-size: 13px; color: var(--wx-color-muted, #64748b); }
  .agent-settings-error { color: #b91c1c; }
  :global(.agent-settings-head) { display: flex; justify-content: space-between; align-items: flex-start; gap: 12px; }
  :global(.agent-settings-head h3) { margin: 0 0 4px; font-size: 14px; }
  :global(.agent-settings-head p) { margin: 0 0 12px; font-size: 13px; color: var(--wx-color-muted, #64748b); }
  :global(.agent-settings-list) { display: flex; flex-direction: column; gap: 8px; }
  :global(.agent-settings-card.is-active) { border-color: #2563eb; }
  :global(.agent-settings-card h4) { margin: 0 0 4px; font-size: 14px; }
  :global(.agent-settings-card code) { font-size: 12px; color: var(--wx-color-muted, #64748b); }
  :global(.agent-settings-meta) { font-size: 12px; color: var(--wx-color-muted, #64748b); }
  :global(.agent-settings-actions) { display: flex; gap: 6px; margin-top: 8px; flex-wrap: wrap; }
  :global(.agent-settings-form) { display: flex; flex-direction: column; gap: 8px; }
  :global(.agent-settings-form h3) { margin: 0; font-size: 14px; }
  :global(.agent-settings-form label) { display: flex; flex-direction: column; gap: 4px; font-size: 13px; }
  :global(.agent-settings-form input), :global(.agent-settings-form textarea), :global(.agent-settings-form select) { padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; background: var(--wx-color-surface, #fff); }
  :global(.agent-settings-form textarea) { min-height: 72px; }
  :global(.agent-settings-form-actions) { display: flex; gap: 8px; }
  :global(.agent-settings-check) { display: flex; align-items: center; gap: 6px; font-size: 13px; }
  :global(.agent-settings-section) { margin-top: 16px; }
  :global(.agent-settings-section h3) { margin: 0 0 8px; font-size: 14px; }
  :global(.agent-settings-warning) { color: #b45309; font-size: 13px; }
  :global(.agent-settings-empty) { color: var(--wx-color-muted, #64748b); font-size: 13px; }
  :global(fieldset) { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; padding: 8px; margin: 0; }
  :global(.agent-settings-inline-form) { display: flex; gap: 6px; margin-top: 8px; }
  :global(.agent-settings-inline-form input) { flex: 1; min-width: 0; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
  @media (max-width: 767px) {
    .agent-settings-body { flex-direction: column; gap: 8px; padding: 12px; }
    .agent-settings-body nav { flex-direction: row; flex-wrap: wrap; min-width: 0; }
    :global(.agent-settings-inline-form) { flex-wrap: wrap; }
  }
</style>
