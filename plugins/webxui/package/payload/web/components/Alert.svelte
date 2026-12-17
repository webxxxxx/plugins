<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    tone = "info",
    title = "",
    description = "",
    closable = false,
    designMode = false,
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
    /** 语义色调：info / success / warning / danger。 */
    tone?: "info" | "success" | "warning" | "danger";
    title?: string;
    description?: string;
    /** 显示关闭按钮；关闭后派发 close 事件。 */
    closable?: boolean;
    /** 编辑器设计态：空内容时显示占位，预览/发布空内容时不渲染。 */
    designMode?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let closed = $state(false);
  const inlineStyle = $derived(styleDeclarationsOf(style));
</script>

{#if !closed && (designMode || title !== "" || description !== "")}
  <section
    {...rest}
    class="wx-alert"
    role="alert"
    data-tone={tone}
    style={joinDeclarations(
      inlineStyle,
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    )}
    {...accessibilityAttributes(a11y)}
  >
    <div class="wx-alert-body">
      {#if title === "" && description === ""}
        <p class="wx-alert-placeholder">Alert（空）</p>
      {:else}
      {#if title !== ""}
        <p class="wx-alert-title">{title}</p>
      {/if}
      {#if description !== ""}
        <p class="wx-alert-description">{description}</p>
      {/if}
      {/if}
    </div>
    {#if closable}
      <button
        type="button"
        class="wx-alert-close"
        aria-label="关闭提示"
        data-alert-close
        onclick={() => {
          closed = true;
          actions?.close?.({});
        }}
      >×</button>
    {/if}
  </section>
{/if}

<style>
  .wx-alert {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--wx-space-3);
    padding: var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface-2);
    color: var(--wx-color-text);
  }

  .wx-alert[data-tone="info"] {
    border-color: var(--wx-color-info);
    background: var(--wx-color-info-soft);
  }

  .wx-alert[data-tone="success"] {
    border-color: var(--wx-color-success);
    background: var(--wx-color-success-soft);
  }

  .wx-alert[data-tone="warning"] {
    border-color: var(--wx-color-warning);
    background: var(--wx-color-warning-soft);
  }

  .wx-alert[data-tone="danger"] {
    border-color: var(--wx-color-danger);
    background: var(--wx-color-danger-soft);
  }

  .wx-alert-placeholder {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-alert-title {
    margin: 0;
    font-size: var(--wx-font-size-md);
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-alert-description {
    margin: 2px 0 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-alert-close {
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

  .wx-alert-close:hover {
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
  }
</style>
