<script lang="ts">
  import { onDestroy } from "svelte";
  import AgentIcon from "./AgentIcon.svelte";
  import { loadPanelProtocol } from "./panel-protocol.ts";
  import { getTheme } from "./theme.ts";

  let {
    panel = null,
    sessionId = "",
    workspace = "",
    actions = {},
  }: {
    panel?: Record<string, unknown> | null;
    sessionId?: string;
    workspace?: string;
    actions?: {
      panelClose?: (payload?: Record<string, unknown>) => void;
      panelInsertPrompt?: (payload: Record<string, unknown>) => void;
      panelNewSession?: (payload: Record<string, unknown>) => void;
      panelOpenFile?: (payload: Record<string, unknown>) => void;
      panelRevealPath?: (payload: Record<string, unknown>) => void;
      panelNotify?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
  let iframe = $state<HTMLIFrameElement>();
  let dialogElement = $state<HTMLElement>();
  let previousFocus: HTMLElement | null = null;
  let wasOpen = false;
  let initializedSeq = 0;
  let lastTheme = getTheme();
  let lastContext = "";
  const focusableSelector =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), iframe, [tabindex]:not([tabindex="-1"])';

  function dialogFocusable(): HTMLElement[] {
    return dialogElement === undefined
      ? []
      : [...dialogElement.querySelectorAll<HTMLElement>(focusableSelector)];
  }

  onDestroy(() => {
    if (wasOpen) previousFocus?.focus?.();
  });

  function title(): string {
    return String(panel?.title ?? panel?.id ?? "扩展面板");
  }

  async function post(type: "init" | "theme" | "context"): Promise<void> {
    const { buildPanelMessage } = await loadPanelProtocol();
    const current = panel;
    const target = iframe?.contentWindow;
    if (current === null || current === undefined || target === null || target === undefined) return;
    const message = buildPanelMessage(
      type,
      {
        sessionId,
        workspace,
        theme: getTheme(),
        locale: document.documentElement.lang || navigator.language || "zh-CN",
        pinned: false,
        ...(typeof current.view === "string" && current.view !== "" ? { view: current.view } : {}),
        ...(current.filter !== null && typeof current.filter === "object"
          ? { filter: current.filter }
          : {}),
      },
      Array.isArray(current.permissions) ? (current.permissions as string[]) : [],
    );
    target.postMessage(message, window.location.origin);
  }

  function sendInit(): void {
    const current = panel;
    if (current === null || current === undefined) return;
    const seq = Number(current.seq ?? 0);
    if (initializedSeq === seq) return;
    initializedSeq = seq;
    lastContext = `${sessionId}\u0000${workspace}`;
    lastTheme = getTheme();
    post("init");
  }

  async function onMessage(event: MessageEvent): Promise<void> {
    if (event.origin !== window.location.origin) return;
    const source = event.source;
    const { validatePanelMessage } = await loadPanelProtocol();
    if (source !== iframe?.contentWindow) return;
    const current = panel;
    if (current === null || current === undefined) return;
    const permissions = Array.isArray(current.permissions) ? (current.permissions as string[]) : [];
    const validated = validatePanelMessage(event.data, permissions);
    if (!validated.ok) return;
    const message = validated.message as Record<string, unknown>;
    if (message.type === "ready") {
      sendInit();
      return;
    }
    if (message.type === "close") {
      actions.panelClose?.({});
      return;
    }
    if (message.type === "insertPrompt") {
      actions.panelInsertPrompt?.({
        text: String(message.text ?? ""),
        send: message.send === true,
      });
      return;
    }
    if (message.type === "newSession") {
      actions.panelNewSession?.({
        text: String(message.text ?? ""),
        ...(typeof message.title === "string" ? { title: message.title } : {}),
      });
      return;
    }
    if (message.type === "openFile") {
      actions.panelOpenFile?.({
        filePath: String(message.path ?? ""),
        ...(typeof message.workspace === "string" && message.workspace !== ""
          ? { workspace: message.workspace }
          : {}),
      });
      return;
    }
    if (message.type === "revealPath") {
      actions.panelRevealPath?.({
        filePath: String(message.path ?? ""),
        ...(typeof message.workspace === "string" && message.workspace !== ""
          ? { workspace: message.workspace }
          : {}),
      });
      return;
    }
    if (message.type === "notify") {
      actions.panelNotify?.({
        message: String(message.message ?? ""),
        level: String(message.level ?? "info"),
      });
    }
  }

  $effect(() => {
    const open = panel !== null && panel !== undefined;
    if (open === wasOpen) return;
    wasOpen = open;
    if (open) {
      previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      queueMicrotask(() => dialogElement?.querySelector<HTMLElement>("button")?.focus());
    } else {
      previousFocus?.focus?.();
      previousFocus = null;
      initializedSeq = 0;
    }
  });

  $effect(() => {
    if (panel === null || panel === undefined) return;
    window.addEventListener("message", onMessage);
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        const active = document.activeElement;
        if (dialogElement !== undefined && active instanceof Node && dialogElement.contains(active)) {
          event.preventDefault();
          actions.panelClose?.({});
        }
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
      const activeInside =
        dialogElement !== undefined && document.activeElement instanceof Node
          ? dialogElement.contains(document.activeElement)
          : false;
      if (event.shiftKey && (!activeInside || document.activeElement === first)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (!activeInside || document.activeElement === last)) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKeydown);
    const expiresAt = Number(panel.expiresAt ?? 0);
    const timer =
      expiresAt > 0 ? setTimeout(() => actions.panelClose?.({}), Math.max(0, expiresAt - Date.now())) : null;
    return () => {
      window.removeEventListener("message", onMessage);
      window.removeEventListener("keydown", onKeydown);
      if (timer !== null) clearTimeout(timer);
    };
  });

  $effect(() => {
    if (panel === null || panel === undefined) return;
    const contextKey = `${sessionId}\u0000${workspace}`;
    if (initializedSeq === Number(panel.seq ?? 0) && contextKey !== lastContext) {
      lastContext = contextKey;
      post("context");
    }
  });

  $effect(() => {
    if (panel === null || panel === undefined) return;
    const onTheme = () => {
      const next = getTheme();
      if (next === lastTheme) return;
      lastTheme = next;
      post("theme");
    };
    window.addEventListener("agent-theme-change", onTheme);
    return () => window.removeEventListener("agent-theme-change", onTheme);
  });
</script>

{#if panel !== null && panel !== undefined}
  <div
    class="agent-panel-overlay"
    onclick={(event) => {
      if (event.target === event.currentTarget) actions.panelClose?.({});
    }}
  >
    <aside
      class="agent-panel-drawer"
      role="dialog"
      aria-modal="true"
      aria-label={`扩展面板 ${title()}`}
      tabindex="-1"
      bind:this={dialogElement}
    >
      <!-- 面板需要与宿主同源才能带 cookie/UI token 调来源插件 RPC；sandbox
           不是同源插件的安全边界，入口与令牌由 panel-bridge 校验。 -->
      <iframe
        bind:this={iframe}
        src={String(panel.entryUrl ?? "")}
        title={title()}
        sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
        onload={sendInit}
      ></iframe>
      <button
        type="button"
        class="agent-panel-close"
        aria-label="关闭面板"
        title="关闭面板"
        onclick={() => actions.panelClose?.({})}
      ><AgentIcon name="close" size={16} /></button>
    </aside>
  </div>
{/if}

<style>
  .agent-panel-overlay { position: fixed; inset: 0; z-index: 50; display: flex; justify-content: flex-end; background: rgba(15, 23, 42, 0.18); }
  .agent-panel-drawer { position: relative; display: flex; flex-direction: column; width: min(640px, 42vw); height: 100%; background: var(--wx-color-surface, #fff); border-left: 1px solid var(--wx-color-border, #e5e7eb); }
  iframe { flex: 1; width: 100%; border: 0; }
  .agent-panel-close { position: absolute; top: 10px; right: 10px; z-index: 2; display: inline-flex; align-items: center; justify-content: center; width: 30px; height: 30px; padding: 0; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface, #fff); color: var(--wx-color-muted, #64748b); cursor: pointer; }
  .agent-panel-close:hover { background: var(--wx-color-info-soft, #eef4ff); color: var(--wx-color-primary, #2563eb); }
  @media (max-width: 767px) { .agent-panel-drawer { width: 100vw; } }
</style>
