<script lang="ts">
  import type { Snippet } from "svelte";
  import { COMPONENT_EVENT, registerOverlay } from "./overlay-stack";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { trapTabKey } from "./focus";
  import { bindExternalTrigger } from "./external-trigger";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    title = "",
    triggerTarget = "",
    side = "right",
    size = 320,
    open = $bindable(false),
    closable = true,
    mask = true,
    actions,
    trigger,
    content,
    designMode = false,
    editorOpen = false,
    onCloseEditor,
    canMoveToMain = false,
    onMoveToMain,
    hasTrigger = false,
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
    title?: string;
    /** 外部触发器组件 id；设置后由该组件点击触发，内联 trigger 槽保留展示但不响应点击。 */
    triggerTarget?: string;
    /** 抽屉贴边方向。 */
    side?: "left" | "right" | "top" | "bottom";
    /** 宽度（left/right）或高度（top/bottom），DIP。 */
    size?: number;
    /** 受控/可绑定开关。 */
    open?: boolean;
    closable?: boolean;
    /** 是否渲染遮罩；点击遮罩关闭。 */
    mask?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    trigger?: Snippet;
    content?: Snippet;
    /** 编辑器设计态：关闭时也把内容就地展开（不渲染遮罩/抽屉面板）。 */
    designMode?: boolean;
    /** 编辑器：聚焦编辑画布中的 Drawer。 */
    editorOpen?: boolean;
    onCloseEditor?: () => void;
    /** 编辑器：聚焦编辑页的当前选区（含子组件）可以移到主画布。 */
    canMoveToMain?: boolean;
    onMoveToMain?: () => void;
    /** trigger 槽是否绑定了组件；有触发器时 Drawer 本身不在画布内联显示。 */
    hasTrigger?: boolean;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let closeButton = $state<HTMLButtonElement>();
  let rootElement = $state<HTMLDivElement>();
  let triggerElement = $state<HTMLDivElement>();
  let panelElement = $state<HTMLDivElement>();
  let previousFocus: HTMLElement | null = null;
  let wasOpen = false;
  const externalTriggerId = $derived(
    typeof triggerTarget === "string" ? triggerTarget.trim() : "",
  );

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

  // 外部触发器：目标组件保持原位，点击它打开抽屉；设计态不响应。
  $effect(() => {
    if (externalTriggerId === "" || designMode || typeof document === "undefined") return;
    return bindExternalTrigger(externalTriggerId, show);
  });

  // 焦点只在 effect 里保存/还原一次，show/hide 不重复处理。
  $effect(() => {
    if (open && !wasOpen) {
      wasOpen = true;
      previousFocus =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      (closeButton ?? panelElement)?.focus?.();
      if (!designMode) actions?.opened?.({ open: true });
    } else if (!open && wasOpen) {
      wasOpen = false;
      const target = previousFocus ?? triggerElement;
      target?.focus?.();
      previousFocus = null;
    }
  });

  // 内置动作 callComponent({ target, event: "open" | "close" }) 也能开关抽屉。
  $effect(() => {
    const element = rootElement;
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
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !closable) return;
      event.preventDefault();
      hide();
    };
    window.addEventListener("keydown", onKeydown);
    return () => window.removeEventListener("keydown", onKeydown);
  });

  const DEFAULT_DRAWER_SIZE = 320;
  const panelDimension = $derived(
    Number.isFinite(size)
      ? `${Math.max(0, Math.trunc(size))}px`
      : `${DEFAULT_DRAWER_SIZE}px`,
  );
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
  const panelDimensionStyle = $derived(
    side === "left" || side === "right"
      ? width !== undefined
        ? ""
        : `width:${panelDimension}`
      : height !== undefined
        ? ""
        : `height:${panelDimension}`,
  );
</script>

<div {...rest} bind:this={rootElement} class="wx-drawer" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#if trigger && !(designMode && (editorOpen || (externalTriggerId !== "" && !hasTrigger)))}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div
      class="wx-drawer-trigger"
      class:is-unbound={externalTriggerId !== ""}
      bind:this={triggerElement}
      role={externalTriggerId === "" ? "button" : undefined}
      tabindex={externalTriggerId === "" ? "0" : undefined}
      data-drawer-trigger
      data-overlay-trigger-unbound={externalTriggerId !== "" ? "" : undefined}
      onclick={externalTriggerId === "" ? show : undefined}
      onkeydown={externalTriggerId === ""
        ? (event) => {
            if (event.key !== "Enter" && event.key !== " ") return;
            event.preventDefault();
            show();
          }
        : undefined}
    >
      {@render trigger()}
    </div>
  {/if}

  {#if designMode && (editorOpen || (!hasTrigger && externalTriggerId === ""))}
    <!-- 编辑态：没有内联/外部触发器时内联展开；外部触发器已绑定时完全收起，改从触发器的关联入口进入。 -->
    <div
      class="wx-drawer-design"
      class:is-editor={editorOpen}
      data-design-frame="Drawer"
      data-overlay-editor={editorOpen ? "" : undefined}
      data-drawer-editor={editorOpen ? "" : undefined}
    >
      {#if editorOpen}
        <header class="wx-drawer-editor-head">
          <strong class="wx-drawer-editor-title">编辑 {title === "" ? "Drawer" : `Drawer · ${title}`}</strong>
          <button
            type="button"
            class="wx-drawer-editor-move"
            data-canvas-overlay
            data-overlay-editor-move
            data-drawer-editor-move
            disabled={!canMoveToMain}
            title="把选中的组件（包括子组件）移到主画布"
            aria-label="移到主画布"
            onclick={(event) => {
              event.stopPropagation();
              onMoveToMain?.();
            }}
          >移到主画布</button>
          <button
            type="button"
            class="wx-drawer-editor-close"
            data-canvas-overlay
            data-overlay-editor-close
            data-drawer-editor-close
            aria-label="关闭编辑页"
            onclick={(event) => {
              event.stopPropagation();
              onCloseEditor?.();
            }}
          >关闭</button>
        </header>
      {:else if title !== ""}
        <header class="wx-drawer-head">
          <h2 class="wx-drawer-title">{title}</h2>
        </header>
      {/if}
      {#if content}
        <div class="wx-drawer-content" data-slot="content">{@render content()}</div>
      {/if}
    </div>
  {:else if open}
    {#if mask}
      <button
        type="button"
        class="wx-drawer-backdrop"
        aria-label="关闭抽屉"
        data-drawer-backdrop
        onclick={hide}
      ></button>
    {/if}
    <div
      class="wx-drawer-panel"
      role="dialog"
      aria-modal="true"
      aria-label={title === "" ? "抽屉" : title}
      tabindex="-1"
      bind:this={panelElement}
      data-drawer-panel
      data-side={side}
      style={panelDimensionStyle}
      onkeydown={(event) => trapTabKey(event, panelElement!)}
    >
      <header class="wx-drawer-head">
        <h2 class="wx-drawer-title">{title}</h2>
        {#if closable}
          <button
            type="button"
            class="wx-drawer-close"
            bind:this={closeButton}
            aria-label="关闭"
            data-drawer-close
            onclick={hide}
          >×</button>
        {/if}
      </header>
      <div class="wx-drawer-content" data-slot="content">
        {@render content?.()}
      </div>
    </div>
  {/if}
</div>

<style>
  .wx-drawer {
    position: relative;
    display: inline-block;
    max-width: 100%;
  }

  .wx-drawer-trigger {
    display: inline-block;
    cursor: pointer;
  }

  .wx-drawer-design {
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

  /* content 复用真实抽屉面板的 class：编辑态与预览的布局必须一致。 */
  .wx-drawer-design .wx-drawer-head {
    justify-content: flex-start;
  }

  .wx-drawer-design.is-editor {
    width: 100%;
    box-sizing: border-box;
    margin-top: 0;
  }

  .wx-drawer-editor-head {
    position: relative;
    z-index: 3;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-start;
    gap: var(--wx-space-2);
    box-sizing: border-box;
    padding-right: 170px;
    /* 标题栏横跨整个抽屉宽度；空白区域不能挡住画布选择操作条。 */
    pointer-events: none;
  }

  .wx-drawer-editor-title {
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-md);
  }

  .wx-drawer-editor-close,
  .wx-drawer-editor-move {
    pointer-events: auto;
    padding: 4px 10px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    cursor: pointer;
  }

  .wx-drawer-editor-close {
    order: -1;
  }

  .wx-drawer-editor-move:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-drawer-backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    padding: 0;
    border: 0;
    background: rgb(15 23 42 / 45%);
    cursor: pointer;
  }

  .wx-drawer-panel {
    position: fixed;
    z-index: 41;
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-3);
    box-sizing: border-box;
    padding: var(--wx-space-4);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-popover);
    overflow: auto;
  }

  .wx-drawer-panel[data-side="right"] {
    top: 0;
    right: 0;
    bottom: 0;
    max-width: 100vw;
    --drawer-shift: translateX(8px);
  }

  .wx-drawer-panel[data-side="left"] {
    top: 0;
    left: 0;
    bottom: 0;
    max-width: 100vw;
    --drawer-shift: translateX(-8px);
  }

  .wx-drawer-panel[data-side="top"] {
    top: 0;
    right: 0;
    left: 0;
    max-height: 100vh;
    --drawer-shift: translateY(-8px);
  }

  .wx-drawer-panel[data-side="bottom"] {
    right: 0;
    bottom: 0;
    left: 0;
    max-height: 100vh;
    --drawer-shift: translateY(8px);
  }

  .wx-drawer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-3);
  }

  .wx-drawer-title {
    margin: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-lg);
    font-weight: 600;
  }

  .wx-drawer-close {
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--wx-radius-2);
    background: transparent;
    color: var(--wx-color-muted);
    font-size: 18px;
    line-height: 1;
    cursor: pointer;
  }

  .wx-drawer-close:hover {
    background: var(--wx-color-surface-2);
    color: var(--wx-color-text);
  }

  @media (prefers-reduced-motion: no-preference) {
    .wx-drawer-panel {
      animation: wx-drawer-in 160ms ease-out;
    }

    @keyframes wx-drawer-in {
      from {
        opacity: 0.4;
        transform: var(--drawer-shift, translateX(8px));
      }
      to {
        opacity: 1;
        transform: translateX(0);
      }
    }
  }
</style>
