<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    status = "info",
    title = "",
    description = "",
    action,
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
    status?: "success" | "info" | "warning" | "error";
    title?: string;
    description?: string;
    action?: Snippet;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const icon = $derived(
    status === "success" ? "check" : status === "warning" ? "warning" : status === "error" ? "close" : "info",
  );

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<section
  {...rest}
  class="wx-result"
  role="status"
  data-status={status}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <span class="wx-result-icon">
    <Icon name={icon} width={40} height={40} a11y={{ hidden: true }} />
  </span>
  {#if title}<h3 class="wx-result-title">{title}</h3>{/if}
  {#if description}<p class="wx-result-description">{description}</p>{/if}
  {#if action !== undefined}
    <div class="wx-result-action">{@render action()}</div>
  {/if}
</section>

<style>
  .wx-result {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--wx-space-2);
    padding: var(--wx-space-6) var(--wx-space-4);
    color: var(--wx-color-text);
    text-align: center;
  }

  .wx-result-icon {
    display: inline-flex;
    color: var(--wx-color-info);
  }

  .wx-result[data-status="success"] .wx-result-icon {
    color: var(--wx-color-success);
  }

  .wx-result[data-status="warning"] .wx-result-icon {
    color: var(--wx-color-warning);
  }

  .wx-result[data-status="error"] .wx-result-icon {
    color: var(--wx-color-danger);
  }

  .wx-result-title {
    margin: 0;
    font-size: var(--wx-font-size-lg, 18px);
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-result-description {
    max-width: 420px;
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-result-action {
    display: flex;
    gap: var(--wx-space-2);
    margin-top: var(--wx-space-2);
  }
</style>
