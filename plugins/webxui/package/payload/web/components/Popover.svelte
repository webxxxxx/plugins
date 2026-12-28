<script lang="ts">
  import type { Snippet } from "svelte";
  import { COMPONENT_EVENT, registerOverlay } from "./overlay-stack";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { resolveFloatingPosition, type FloatingPlacement } from "./floating";
  import { focusableWithin, trapTabKey } from "./focus";

  let nextId = 0;

  let {
    placement = "bottom",
    open = $bindable(false),
    modal = false,
    actions,
    trigger,
    content,
    designMode = false,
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
    placement?: FloatingPlacement;
    /** 可绑定开关；外部也能通过 dataModel 控制。 */
    open?: boolean;
    /** modal 时启用 Tab 焦点陷阱。 */
    modal?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    trigger?: Snippet;
    content?: Snippet;
    /** 编辑器设计态：关闭时也把内容就地展开（不做浮层定位）。 */
    designMode?: boolean;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const panelId = `wx-popover-${++nextId}`;
  let wrapperElement = $state<HTMLDivElement>();
  let panelElement = $state<HTMLDivElement>();
  let previousFocus: HTMLElement | null = null;
  let wasOpen = false;
  let actualPlacement = $state<FloatingPlacement>(placement);
  let top = $state(0);
  let left = $state(0);

  function show(): void {
    if (open) return;
    open = true;
    actions?.open?.({ open: true });
  }

  function hide(): void {
    if (!open) return;
    open = false;
    actions?.close?.({ open: false });
  }

  function toggle(): void {
    if (open) hide();
    else show();
  }

  $effect(() => {
    if (open && !wasOpen) {
      wasOpen = true;
      previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      if (modal) {
        const target = panelElement === undefined ? null : focusableWithin(panelElement)[0];
        (target ?? panelElement)?.focus?.();
      }
      if (!designMode) actions?.opened?.({ open: true });
    } else if (!open && wasOpen) {
      wasOpen = false;
      (previousFocus ?? wrapperElement)?.focus?.();
      previousFocus = null;
    }
  });

  // 内置动作 callComponent({ target, event: "open" | "close" }) 也能开关浮层。
  $effect(() => {
    const element = wrapperElement;
    if (element === undefined) return;
    const onCommand = (event: Event) => {
      const detail = (event as CustomEvent<{ event?: string }>).detail;
      if (detail?.event === "open") show();
      else if (detail?.event === "close") hide();
    };
    element.addEventListener(COMPONENT_EVENT, onCommand);
    return () => element.removeEventListener(COMPONENT_EVENT, onCommand);
  });

  // 登记到浮层栈：内置动作 closeOverlay 关掉最近打开的一个。
  $effect(() => {
    if (!open) return;
    return registerOverlay(hide);
  });

  $effect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!(event.target instanceof Node)) return;
      if (wrapperElement?.contains(event.target) === true) return;
      hide();
    };
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") hide();
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeydown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeydown);
    };
  });

  $effect(() => {
    if (!open || wrapperElement === undefined || panelElement === undefined) return;
    const triggerRect = wrapperElement.getBoundingClientRect();
    const panelRect = panelElement.getBoundingClientRect();
    const position = resolveFloatingPosition(
      { top: triggerRect.top, left: triggerRect.left, width: triggerRect.width, height: triggerRect.height },
      { top: 0, left: 0, width: panelRect.width, height: panelRect.height },
      placement,
      { width: window.innerWidth, height: window.innerHeight },
    );
    actualPlacement = position.placement;
    top = position.top;
    left = position.left;
  });

  const inlineStyle = $derived(styleDeclarationsOf(style));
</script>

<div
  {...rest}
  bind:this={wrapperElement}
  class="wx-popover"
  style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  {...accessibilityAttributes(a11y)}
>
  <div
    class="wx-popover-trigger"
    role="button"
    tabindex="0"
    aria-haspopup="dialog"
    aria-expanded={open}
    aria-controls={open ? panelId : undefined}
    data-popover-trigger
    onclick={toggle}
    onkeydown={(event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
      toggle();
    }}
  >
    {@render trigger?.()}
  </div>

  {#if designMode}
    <!-- 编辑态：内容就地展开，否则关闭的浮层在画布上子节点选不中。 -->
    <div class="wx-popover-design" data-design-frame="Popover">
      {#if content}
        <div class="wx-popover-content" data-slot="content">{@render content()}</div>
      {/if}
    </div>
  {:else if open}
    <div
      bind:this={panelElement}
      class="wx-popover-panel"
      role="dialog"
      aria-modal={modal}
      id={panelId}
      tabindex="-1"
      data-popover-panel
      data-placement={actualPlacement}
      style:top={`${top}px`}
      style:left={`${left}px`}
      onkeydown={(event) => {
        if (modal) trapTabKey(event, panelElement!);
      }}
    >
      <div class="wx-popover-content" data-slot="content">
        {@render content?.()}
      </div>
    </div>
  {/if}
</div>

<style>
  .wx-popover {
    position: relative;
    display: inline-block;
  }

  .wx-popover-trigger {
    display: inline-block;
    cursor: pointer;
  }

  .wx-popover-design {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    margin-top: var(--wx-space-2);
    padding: var(--wx-space-3);
    border: 1px dashed var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: color-mix(in srgb, var(--wx-color-muted) 4%, transparent);
    text-align: left;
  }

  /* 内容槽位包一层：编辑态与预览共用同一个 class，子节点布局一致。 */
  .wx-popover-content {
    min-height: 24px;
  }

  .wx-popover-panel {
    position: fixed;
    z-index: 61;
    min-width: 160px;
    max-width: min(360px, calc(100vw - 24px));
    padding: var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-popover);
    color: var(--wx-color-text);
  }
</style>
