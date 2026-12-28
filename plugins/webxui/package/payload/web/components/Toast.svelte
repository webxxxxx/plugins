<script lang="ts">
  import { onDestroy } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface ToastEntry {
    readonly id: string;
    readonly message: string;
    readonly tone: "info" | "success" | "warning" | "danger";
    readonly duration: number;
    readonly action?: string;
  }

  let {
    items = [],
    placement = "top-end",
    max = 3,
    closable = true,
    actions,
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
    /** 通知列表：字符串或 { id?, message, tone?, duration?, action? }。 */
    items?: unknown;
    /** 出现位置：top/bottom + start/center/end。 */
    placement?: "top-start" | "top-center" | "top-end" | "bottom-start" | "bottom-center" | "bottom-end";
    /** 最多同时显示几条。 */
    max?: number;
    closable?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const normalized = $derived.by((): ToastEntry[] => {
    if (!Array.isArray(items)) return [];
    const limit = Number.isFinite(max) ? Math.max(0, Math.trunc(max)) : 3;
    const seen = new Set<string>();
    return items.flatMap((entry, index) => {
      let id: string;
      let message: string;
      let tone: ToastEntry["tone"] = "info";
      let duration = 4000;
      let action: string | undefined;

      if (typeof entry === "string" && entry !== "") {
        message = entry;
        // 字符串项没有稳定 id：带 index，避免删除首项后后续项继承旧 id。
        id = `text-${index}-${message}`;
      } else if (typeof entry === "object" && entry !== null) {
        const record = entry as Record<string, unknown>;
        const rawMessage = record["message"];
        if (typeof rawMessage !== "string" || rawMessage === "") return [];
        message = rawMessage;
        const rawId = record["id"];
        id =
          typeof rawId === "string" && rawId !== ""
            ? rawId
            : `toast-${index}-${message}`;
        const rawTone = record["tone"];
        if (rawTone === "success" || rawTone === "warning" || rawTone === "danger") {
          tone = rawTone;
        }
        const rawDuration = record["duration"];
        if (typeof rawDuration === "number" && Number.isFinite(rawDuration)) {
          duration = Math.max(0, rawDuration);
        }
        const rawAction = record["action"];
        if (typeof rawAction === "string" && rawAction !== "") action = rawAction;
      } else {
        return [];
      }

      // 调用方重复 id 不能进 keyed each：给后来者加后缀。
      if (seen.has(id)) id = `${id}#${index}`;
      seen.add(id);
      return [
        {
          id,
          message,
          tone,
          duration,
          ...(action !== undefined ? { action } : {}),
        },
      ];
    });
  });

  const limit = $derived(
    Number.isFinite(max) ? Math.max(0, Math.trunc(max)) : 3,
  );

  let dismissed = $state<Record<string, boolean>>({});
  const timers = new Map<string, ReturnType<typeof setTimeout>>();

  function dismiss(entry: ToastEntry): void {
    dismissed[entry.id] = true;
    const timer = timers.get(entry.id);
    if (timer !== undefined) {
      clearTimeout(timer);
      timers.delete(entry.id);
    }
    actions?.close?.({ id: entry.id });
  }

  // items 里删掉/重新出现的 id：清掉旧的 dismissed，允许再次入队。
  $effect(() => {
    const ids = new Set(normalized.map((entry) => entry.id));
    for (const id of Object.keys(dismissed)) {
      if (!ids.has(id)) delete dismissed[id];
    }
  });

  $effect(() => {
    const active = new Set(visible.map((entry) => entry.id));
    for (const [id, timer] of timers) {
      if (active.has(id)) continue;
      clearTimeout(timer);
      timers.delete(id);
    }
    // 只给真正渲染出来的（队列前 max 条）起 timer；后面的等前一条消失再计时。
    for (const entry of visible) {
      if (entry.duration === 0 || dismissed[entry.id] === true) continue;
      if (timers.has(entry.id)) continue;
      timers.set(
        entry.id,
        setTimeout(() => {
          timers.delete(entry.id);
          dismiss(entry);
        }, entry.duration),
      );
    }
  });

  // SSR 没有组件销毁阶段；直接调用 onDestroy 会在 svelte/server 里读到空 context。
  if (typeof window !== "undefined") {
    onDestroy(() => {
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
    });
  }

  const inlineStyle = $derived(styleDeclarationsOf(style));
  const visible = $derived(
    normalized
      .filter((entry) => dismissed[entry.id] !== true)
      .slice(0, limit),
  );
</script>

<section
  {...rest}
  class="wx-toast-stack"
  data-placement={placement}
  role="status"
  aria-live="polite"
  style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  {...accessibilityAttributes(a11y)}
>
    {#each visible as entry (entry.id)}
      <div class="wx-toast" data-tone={entry.tone} data-toast-id={entry.id}>
        <span class="wx-toast-message">{entry.message}</span>
        {#if entry.action !== undefined}
          <button
            type="button"
            class="wx-toast-action"
            onclick={() => actions?.action?.({ id: entry.id })}
          >{entry.action}</button>
        {/if}
        {#if closable}
          <button
            type="button"
            class="wx-toast-close"
            aria-label="关闭通知"
            data-toast-close
            onclick={() => dismiss(entry)}
          >×</button>
        {/if}
      </div>
  {/each}
</section>

<style>
  .wx-toast-stack[hidden] {
    display: none;
  }

  .wx-toast-stack {
    position: fixed;
    z-index: 1000;
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    max-width: min(420px, calc(100vw - 32px));
    pointer-events: none;
  }

  .wx-toast-stack[data-placement^="top"] {
    top: var(--wx-space-4);
  }

  .wx-toast-stack[data-placement^="bottom"] {
    bottom: var(--wx-space-4);
  }

  .wx-toast-stack[data-placement$="start"] {
    left: var(--wx-space-4);
  }

  .wx-toast-stack[data-placement$="center"] {
    left: 50%;
    transform: translateX(-50%);
  }

  .wx-toast-stack[data-placement$="end"] {
    right: var(--wx-space-4);
  }

  .wx-toast {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    padding: var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-popover);
    color: var(--wx-color-text);
    pointer-events: auto;
  }

  .wx-toast[data-tone="success"] {
    border-color: var(--wx-color-success);
  }

  .wx-toast[data-tone="warning"] {
    border-color: var(--wx-color-warning);
  }

  .wx-toast[data-tone="danger"] {
    border-color: var(--wx-color-danger);
  }

  .wx-toast-message {
    flex: 1 1 auto;
    min-width: 0;
    font-size: var(--wx-font-size-md);
    overflow-wrap: anywhere;
  }

  .wx-toast-action {
    flex: none;
    border: 0;
    background: transparent;
    color: var(--wx-color-primary);
    font-size: var(--wx-font-size-sm);
    cursor: pointer;
  }

  .wx-toast-close {
    flex: none;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-muted);
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
  }

  .wx-toast-close:hover {
    background: var(--wx-color-surface-2);
    color: var(--wx-color-text);
  }
</style>
