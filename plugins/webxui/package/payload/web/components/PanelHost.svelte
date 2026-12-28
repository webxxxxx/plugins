<script lang="ts">
  import { untrack } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import {
    buildHostPanelMessage,
    panelKeyOf,
    validatePanelMessage,
    validatePanelUrl,
    type PanelDescriptor,
  } from "../service/panel-providers";
  import { getPanelHostContext } from "./extension/context.svelte";
  import { getHostService, getPanelProvidersService } from "./extension/services";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    closeOnBackdrop = true,
    ariaLabel = "扩展面板",
    actions = {},
    style,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    a11y,
    ...rest
  }: {
    closeOnBackdrop?: boolean;
    ariaLabel?: string;
    actions?: Record<string, Handler>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const host = getHostService();
  const context = getPanelHostContext();
  const providers = context?.providers ?? getPanelProvidersService();
  const panel = $derived(context?.active);
  const panelIdentity = $derived(
    panel === undefined ? "" : `${panelKeyOf(panel)}|${panel.pluginId}|${panel.entry}`,
  );
  let frame = $state<HTMLIFrameElement>();
  let dialog = $state<HTMLDivElement>();
  let closeButton = $state<HTMLButtonElement>();
  let url = $state("");
  let error = $state("");
  let loading = $state(false);
  let ready = $state(false);
  let loaded = $state(false);
  let lastContextValue: unknown;
  let lastTheme = "";
  let previousFocus: HTMLElement | undefined;

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  function messageOf(reason: unknown): string {
    return reason instanceof Error ? reason.message : String(reason);
  }

  function reportError(current: PanelDescriptor | undefined, reason: unknown, show = true): void {
    const message = messageOf(reason);
    if (show) {
      error = message;
      loading = false;
    }
    if (current !== undefined) actions.error?.({ panel: current, error: message });
  }

  $effect(() => {
    panelIdentity;
    const current = untrack(() => panel);
    if (current === undefined) {
      url = "";
      error = "";
      loading = false;
      ready = false;
      loaded = false;
      return;
    }
    if (host === undefined) {
      url = "";
      reportError(current, "宿主未提供 panel resolver");
      return;
    }
    const controller = new AbortController();
    url = "";
    error = "";
    loading = true;
    ready = false;
    loaded = false;
    void host
      .resolvePanel(
        { pluginId: current.pluginId, entry: current.entry },
        { signal: controller.signal },
      )
      .then((result) => {
        if (controller.signal.aborted) return;
        try {
          url = validatePanelUrl(result?.url, current.pluginId, window.location.href);
        } catch (reason) {
          reportError(current, reason);
        }
      })
      .catch((reason: unknown) => {
        if (controller.signal.aborted) return;
        reportError(current, reason);
      });
    return () => {
      controller.abort();
    };
  });

  $effect(() => {
    const current = panel;
    if (current !== undefined) {
      if (previousFocus === undefined && typeof document !== "undefined") {
        const active = document.activeElement;
        if (active instanceof HTMLElement) previousFocus = active;
      }
      return;
    }
    if (previousFocus !== undefined) {
      const target = previousFocus;
      previousFocus = undefined;
      if (target.isConnected) target.focus();
    }
  });

  $effect(() => {
    if (panel !== undefined && closeButton !== undefined) closeButton.focus();
  });

  function post(message: unknown): void {
    const target = frame?.contentWindow;
    if (target === null || target === undefined || url === "") return;
    target.postMessage(message, window.location.origin);
  }

  function sendInitial(): void {
    const current = panel;
    if (current === undefined || url === "") return;
    const theme = host?.theme ?? "light";
    const locale = host?.locale ?? "en-US";
    const value = context?.contextValue ?? null;
    lastTheme = theme;
    lastContextValue = value;
    post(
      buildHostPanelMessage("init", {
        panel: current,
        theme,
        locale,
      }),
    );
    post(buildHostPanelMessage("theme", { theme, locale }));
    post(buildHostPanelMessage("context", { context: value }));
  }

  function handleLoad(): void {
    loading = false;
    ready = false;
    loaded = true;
    sendInitial();
  }

  $effect(() => {
    panel;
    const value = context?.contextValue;
    if (!loaded || url === "" || frame === undefined) return;
    const theme = host?.theme ?? "light";
    const locale = host?.locale ?? "en-US";
    if (value === lastContextValue && theme === lastTheme) return;
    lastContextValue = value;
    lastTheme = theme;
    post(buildHostPanelMessage("theme", { theme, locale }));
    post(buildHostPanelMessage("context", { context: value ?? null }));
  });

  function closePanel(reason: string): void {
    const current = panel;
    context?.close();
    if (current !== undefined) actions.close?.({ panel: current, reason });
  }

  function handleKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape") {
      event.preventDefault();
      closePanel("escape");
      return;
    }
    if (event.key !== "Tab" || dialog === undefined) return;
    const focusable = [...dialog.querySelectorAll<HTMLElement>(
      'button, iframe, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])',
    )].filter((element) => !element.hasAttribute("disabled"));
    if (focusable.length === 0) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (first === undefined || last === undefined) return;
    if (event.shiftKey && (document.activeElement === first || document.activeElement === dialog)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  $effect(() => {
    const frameElement = frame;
    const current = panel;
    const currentUrl = url;
    if (frameElement === undefined || current === undefined || currentUrl === "") return;
    const onMessage = (event: MessageEvent): void => {
      if (event.source !== frameElement.contentWindow) return;
      if (event.origin !== window.location.origin) return;
      const parsed = validatePanelMessage(event.data, "webxui-panel");
      if (!parsed.ok) {
        reportError(current, parsed.error, false);
        return;
      }
      const message = parsed.message;
      if (message.type === "ready") {
        ready = true;
        actions.ready?.({ panel: current });
        return;
      }
      if (message.type === "close") {
        const reason = typeof message.reason === "string" ? message.reason : "panel";
        closePanel(reason);
        return;
      }
      if (message.type === "notify") {
        actions.notify?.({
          panel: current,
          message: message.message,
          level: message.level ?? "info",
        });
        return;
      }
      const provider = providers?.resolve(current.providerId);
      if (provider?.onMessage === undefined) return;
      try {
        void Promise.resolve(
          provider.onMessage(message, { panel: current, providerId: current.providerId }),
        ).catch((reason: unknown) => reportError(current, reason, false));
      } catch (reason) {
        reportError(current, reason, false);
      }
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  });
</script>

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-panel-host"
  class:is-open={panel !== undefined}
  style={inlineStyle}
>
  {#if panel !== undefined}
    <div class="wx-panel-overlay">
      {#if closeOnBackdrop}
        <button
          type="button"
          class="wx-panel-backdrop"
          tabindex="-1"
          aria-label="关闭面板"
          onclick={() => closePanel("backdrop")}
        ></button>
      {:else}
        <div class="wx-panel-backdrop" aria-hidden="true"></div>
      {/if}
      <div
        class="wx-panel-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={panel.title || ariaLabel}
        data-placement={panel.placement}
        data-ready={ready}
        tabindex="-1"
        bind:this={dialog}
        onkeydown={handleKeydown}
      >
        <header class="wx-panel-header">
          <span class="wx-panel-title">{panel.title}</span>
          <button
            type="button"
            class="wx-panel-close"
            aria-label="关闭面板"
            bind:this={closeButton}
            onclick={() => closePanel("manual")}
          >×</button>
        </header>
        {#if error !== ""}
          <div class="wx-panel-error" role="alert">{error}</div>
        {:else if url === ""}
          <div class="wx-panel-loading" role="status">正在加载面板…</div>
        {:else}
          <iframe
            class="wx-panel-frame"
            title={panel.title || ariaLabel}
            src={url}
            bind:this={frame}
            onload={handleLoad}
          ></iframe>
        {/if}
        {#if loading && url !== ""}
          <div class="wx-panel-loading" role="status">正在加载面板…</div>
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  .wx-panel-host {
    display: block;
    min-width: 1px;
    min-height: 1px;
  }
  .wx-panel-host.is-open {
    position: fixed;
    inset: 0;
    z-index: 1000;
    min-width: 0;
    min-height: 0;
  }
  .wx-panel-overlay {
    position: absolute;
    inset: 0;
    display: flex;
    justify-content: flex-end;
    background: color-mix(in srgb, var(--wx-color-text) 28%, transparent);
  }
  .wx-panel-backdrop {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: transparent;
    cursor: default;
  }
  .wx-panel-dialog {
    position: relative;
    display: flex;
    flex-direction: column;
    inline-size: min(560px, 96vw);
    block-size: 100%;
    min-inline-size: 0;
    background: var(--wx-color-surface);
    border-inline-start: 1px solid var(--wx-color-border);
    box-shadow: var(--wx-shadow-popover);
    outline: none;
  }
  .wx-panel-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
    padding: var(--wx-space-2) var(--wx-space-3);
    border-bottom: 1px solid var(--wx-color-border);
  }
  .wx-panel-title {
    font-weight: var(--wx-font-weight-semibold);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .wx-panel-close {
    border: 0;
    background: transparent;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-lg);
    line-height: 1;
    cursor: pointer;
    padding: var(--wx-space-1);
  }
  .wx-panel-frame {
    flex: 1;
    inline-size: 100%;
    block-size: 100%;
    border: 0;
    background: var(--wx-color-surface);
  }
  .wx-panel-loading,
  .wx-panel-error {
    padding: var(--wx-space-3);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }
  .wx-panel-error {
    color: var(--wx-color-danger-text);
  }
</style>
