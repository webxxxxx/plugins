<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    name = "",
    arguments: args,
    status,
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
    name?: string;
    arguments?: unknown;
    status?: string;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const argsText = $derived.by(() => {
    if (typeof args === "string") return args;
    if (args === undefined || args === null) return "";
    try {
      return JSON.stringify(args, null, 2);
    } catch {
      return String(args);
    }
  });
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-tool-call"
  data-status={status}
  style={inlineStyle}
>
  <div class="wx-tool-call-head">
    <span class="wx-tool-call-name">{name || "工具调用"}</span>
    {#if status !== undefined && status !== ""}
      <span class="wx-tool-call-status">{status}</span>
    {/if}
  </div>
  {#if argsText !== ""}
    <pre class="wx-tool-call-args">{argsText}</pre>
  {/if}
</div>

<style>
  .wx-tool-call {
    min-width: 0;
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
    font-size: var(--wx-font-size-xs);
  }

  .wx-tool-call-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
  }

  .wx-tool-call-name {
    font-family: var(--wx-font-mono);
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-tool-call-status {
    color: var(--wx-color-muted);
  }

  .wx-tool-call-args {
    margin: var(--wx-space-1) 0 0;
    overflow: auto;
    color: var(--wx-color-muted);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
