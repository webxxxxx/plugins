<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";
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
  let contentElement = $state<HTMLDivElement>();
  let previousFocus: HTMLElement | null = null;
  let wasOpen = false;
  const focusableSelector =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
  function dialogFocusable(): HTMLElement[] {
    return dialogElement === undefined
      ? []
      : [...dialogElement.querySelectorAll<HTMLElement>(focusableSelector)];
  }
  let lastTab = tab;
  $effect(() => {
    if (tab === lastTab) return;
    lastTab = tab;
    queueMicrotask(() => {
      if (contentElement !== undefined) contentElement.scrollTop = 0;
    });
  });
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
        <div class="agent-settings-title">
          <AgentIcon name="settings" size={16} />
          <span>设置</span>
        </div>
        <button
          type="button"
          class="agent-settings-close"
          aria-label="关闭设置"
          title="关闭设置"
          onclick={() => actions.settingsClose?.({})}
        ><AgentIcon name="close" size={16} /></button>
      </header>
      <div class="agent-settings-body">
        <nav class="agent-settings-nav" aria-label="设置导航">
          <button
            type="button"
            class="agent-settings-nav-item"
            class:active={tab === "general"}
            aria-current={tab === "general" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "general" })}
          ><AgentIcon name="settings" /><span>通用</span></button>
          <button
            type="button"
            class="agent-settings-nav-item"
            class:active={tab === "presets"}
            aria-current={tab === "presets" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "presets" })}
          ><AgentIcon name="settings" /><span>Agent 预设</span></button>
          <button
            type="button"
            class="agent-settings-nav-item"
            class:active={tab === "mcp"}
            aria-current={tab === "mcp" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "mcp" })}
          ><AgentIcon name="layers" /><span>MCP 管理</span></button>
          <button
            type="button"
            class="agent-settings-nav-item"
            class:active={tab === "extensions"}
            aria-current={tab === "extensions" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "extensions" })}
          ><AgentIcon name="layers" /><span>扩展</span></button>
          <button
            type="button"
            class="agent-settings-nav-item"
            class:active={tab === "projects"}
            aria-current={tab === "projects" ? "page" : undefined}
            onclick={() => actions.settingsTabSelect?.({ tab: "projects" })}
          ><AgentIcon name="folder" /><span>项目管理</span></button>
        </nav>
        <div class="agent-settings-content" bind:this={contentElement}>
          {#if settings.error}
            <p class="agent-settings-error" role="alert">{String(settings.error)}</p>
          {/if}
          {#if settings.loading}
            <p class="agent-settings-loading">正在读取设置…</p>
          {/if}
          {#if tab === "general"}
            <div class="agent-settings-tab-head">
              <div>
                <h3>通用</h3>
                <p>只影响 Agent 界面显示，不会改变模型工具注册。</p>
              </div>
            </div>
            <div class="agent-settings-list">
              <article class="agent-settings-card agent-settings-general-card">
                <div class="agent-settings-card-info">
                  <div class="agent-settings-card-title">下一步建议胶囊</div>
                  <div class="agent-settings-card-desc">
                    在输入框上方显示 suggest_next_steps 返回的下一步建议；关闭只隐藏界面，工具仍正常注册与调用。
                  </div>
                  <div class="agent-settings-card-meta">界面显示 · 不影响工具注册</div>
                </div>
                <div class="agent-settings-actions">
                  <button
                    type="button"
                    class="agent-settings-switch"
                    class:on={suggestionsEnabled}
                    role="switch"
                    aria-checked={suggestionsEnabled}
                    aria-label="下一步建议胶囊"
                    title={suggestionsEnabled ? "点击隐藏下一步建议胶囊" : "点击显示下一步建议胶囊"}
                    onclick={() =>
                      actions.settingsSetPreference?.({ suggestionsEnabled: !suggestionsEnabled })}
                  ></button>
                </div>
              </article>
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

