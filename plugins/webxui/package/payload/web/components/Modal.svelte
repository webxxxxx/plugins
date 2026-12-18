<script lang="ts">
  import type { Snippet } from "svelte";
  import { COMPONENT_EVENT, registerOverlay } from "./overlay-stack";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { trapTabKey } from "./focus";
  import { bindExternalTrigger } from "./external-trigger";

  let {
    title = "",
    triggerTarget = "",
    open = $bindable(false),
    size = "md",
    actions,
    trigger,
    content,
    footer,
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
    /** 受控开关；可绑定到 dataModel。用户关闭会写回 false。 */
    open?: boolean;
    /** 对话框宽度：sm 360 / md 480 / lg 720。 */
    size?: "sm" | "md" | "lg";
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    /** 触发区（点击打开对话框）。 */
    trigger?: Snippet;
    /** 对话框内容。 */
    content?: Snippet;
    /** 对话框底部操作区。 */
    footer?: Snippet;
    /** 编辑器设计态：关闭时也把内容就地展开（不渲染遮罩/对话框）。 */
    designMode?: boolean;
    /** 编辑器：关联组件弹框是否打开（由画布工具栏的“显示关联组件”图标打开）。 */
    editorOpen?: boolean;
    onCloseEditor?: () => void;
    /** 编辑器：聚焦编辑页的当前选区（含子组件）可以移到主画布。 */
    canMoveToMain?: boolean;
    onMoveToMain?: () => void;
    /** 触发器槽是否真的绑定了组件；有触发器时 Modal 本身不在画布内联显示。 */
    hasTrigger?: boolean;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let closeButton = $state<HTMLButtonElement>();
  let rootElement = $state<HTMLDivElement>();
  let dialogElement = $state<HTMLDivElement>();
  let triggerElement = $state<HTMLDivElement>();
  /** 打开前的焦点，关闭后还原。 */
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

  // 外部触发器：目标组件保持原位，点击它打开弹框；设计态不响应。
  $effect(() => {
    if (externalTriggerId === "" || designMode || typeof document === "undefined") return;
    return bindExternalTrigger(externalTriggerId, show);
  });

  // 受控 open：无论由 trigger、外部数据还是 Esc 改变，都统一处理焦点。
  $effect(() => {
    if (open === wasOpen) return;
    wasOpen = open;
    if (open) {
      previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      closeButton?.focus();
      if (!designMode) actions?.opened?.({ open: true });
      return;
    }
    const target =
      externalTriggerId !== "" ? previousFocus : (triggerElement ?? previousFocus);
    target?.focus?.();
    previousFocus = null;
  });

  // 内置动作 callComponent({ target, event: "open" | "close" }) 也能开关这个浮层。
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

  // 打开时 Esc 关闭；焦点陷阱由 dialog 的 keydown 处理。
  $effect(() => {
    if (!open) return;
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      // 统一走 hide()：保证 close action 与焦点还原不会被绕过。
      hide();
    };
    window.addEventListener("keydown", onKeydown);
    return () => window.removeEventListener("keydown", onKeydown);
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} bind:this={rootElement} class="wx-modal" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#if trigger && !(designMode && (editorOpen || (externalTriggerId !== "" && !hasTrigger)))}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div
      class="wx-modal-trigger"
      class:is-unbound={externalTriggerId !== ""}
      bind:this={triggerElement}
      role={externalTriggerId === "" ? "button" : undefined}
      tabindex={externalTriggerId === "" ? "0" : undefined}
      data-modal-trigger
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
      class="wx-modal-design"
      class:is-editor={editorOpen}
      data-design-frame="Modal"
      data-overlay-editor={editorOpen ? "" : undefined}
      data-modal-editor={editorOpen ? "" : undefined}
    >
      {#if editorOpen}
        <header class="wx-modal-editor-head">
          <strong class="wx-modal-editor-title">编辑 {title === "" ? "Modal" : `Modal · ${title}`}</strong>
          <button
            type="button"
            class="wx-modal-editor-move"
            data-canvas-overlay
            data-overlay-editor-move
            data-modal-editor-move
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
            class="wx-modal-editor-close"
            data-canvas-overlay
            data-overlay-editor-close
            data-modal-editor-close
            aria-label="关闭编辑页"
            onclick={(event) => {
              event.stopPropagation();
              onCloseEditor?.();
            }}
          >关闭</button>
        </header>
      {:else if title !== ""}
        <header class="wx-modal-head">
          <h2 class="wx-modal-title">{title}</h2>
        </header>
      {/if}
      {#if content}
        <div class="wx-modal-content" data-slot="content">{@render content()}</div>
      {/if}
      {#if footer}
        <footer class="wx-modal-foot" data-slot="footer">{@render footer()}</footer>
      {/if}
    </div>
  {:else if open}
    <button
      type="button"
      class="wx-modal-backdrop"
      aria-label="关闭对话框"
      data-modal-backdrop
      onclick={hide}
    ></button>
    <div
      class="wx-modal-dialog"
      role="dialog"
      aria-modal="true"
      aria-label={title === "" ? "对话框" : title}
      tabindex="-1"
      data-size={size}
      bind:this={dialogElement}
      data-modal-dialog
      onkeydown={(event) => trapTabKey(event, dialogElement!)}
    >
      <header class="wx-modal-head">
        <h2 class="wx-modal-title">{title}</h2>
        <button
          type="button"
          class="wx-modal-close"
          bind:this={closeButton}
          aria-label="关闭"
          data-modal-close
          onclick={hide}
        >
          ×
        </button>
      </header>
      <div class="wx-modal-content" data-slot="content">
        {@render content?.()}
      </div>
      {#if footer}
        <footer class="wx-modal-foot" data-slot="footer">
          {@render footer()}
        </footer>
      {/if}
    </div>
  {/if}
</div>

<style>
  .wx-modal {
    position: relative;
    display: inline-block;
    max-width: 100%;
  }

  .wx-modal-trigger {
    display: inline-block;
    cursor: pointer;
  }

  /* 编辑器设计态容器：虚线框 + 组件名，提示这块是「关闭时不可见」的内容。 */
  .wx-modal-design {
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

  /* 设计态只加虚线外框；content/footer 复用真实面板的 class，布局必须一致，
     否则编辑态看到的对齐（如 Row 在 footer 里被拉伸）和预览对不上。 */
  .wx-modal-design .wx-modal-head {
    justify-content: flex-start;
  }

  .wx-modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    padding: 0;
    border: 0;
    background: rgb(15 23 42 / 45%);
    cursor: pointer;
  }

  .wx-modal-dialog {
    position: fixed;
    top: 50%;
    left: 50%;
    z-index: 41;
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-3);
    width: min(480px, calc(100vw - 48px));
    max-height: calc(100vh - 96px);
    padding: var(--wx-space-4);
    border-radius: var(--wx-radius-3);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-popover);
    transform: translate(-50%, -50%);
  }

  .wx-modal-dialog[data-size="sm"] {
    width: min(360px, calc(100vw - 48px));
  }

  .wx-modal-dialog[data-size="lg"] {
    width: min(720px, calc(100vw - 48px));
  }

  .wx-modal-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-3);
  }

  .wx-modal-title {
    margin: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-lg);
    font-weight: 600;
  }

  .wx-modal-close {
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

  .wx-modal-close:hover {
    background: rgb(15 23 42 / 6%);
    color: var(--wx-color-text);
  }

  .wx-modal-close:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
  }

  .wx-modal-content {
    overflow: auto;
  }

  .wx-modal-foot {
    display: flex;
    justify-content: flex-end;
    gap: var(--wx-space-2);
    padding-top: var(--wx-space-3);
    border-top: 1px solid var(--wx-color-border);
  }

  /* 关联组件编辑页：画布只显示 Modal 自身，内容/页脚就地展开。 */
  .wx-modal-design.is-editor {
    width: 100%;
    box-sizing: border-box;
    margin: 0;
    min-height: 160px;
    border-style: dashed;
    background: var(--wx-color-surface);
  }

  .wx-modal-editor-head {
    position: relative;
    z-index: 3;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-start;
    gap: var(--wx-space-2);
    box-sizing: border-box;
    padding-right: 170px;
    /* 标题栏横跨整个弹框宽度；空白区域不能挡住画布选择操作条。 */
    pointer-events: none;
  }

  .wx-modal-editor-title {
    font-size: var(--wx-font-size-sm);
  }

  .wx-modal-editor-close,
  .wx-modal-editor-move {
    pointer-events: auto;
    padding: 2px 8px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-xs);
    cursor: pointer;
  }

  .wx-modal-editor-close {
    order: -1;
  }

  .wx-modal-editor-move:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }
</style>
