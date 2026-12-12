<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    title = "暂无数据",
    description = "",
    icon = "inbox",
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
    title?: string;
    description?: string;
    /** 图标名；默认 inbox，传空串隐藏。 */
    icon?: string;
    /** 可选 CTA 槽位（通常是 Button）。 */
    action?: Snippet;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();
  const titleId = `wx-empty-title-${instanceId}`;
  const descriptionId = `wx-empty-description-${instanceId}`;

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
  class="wx-empty"
  role="group"
  aria-labelledby={title !== "" ? titleId : undefined}
  aria-describedby={description !== "" ? descriptionId : undefined}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#if icon !== ""}
    <span class="wx-empty-icon">
      <Icon name={icon} width={40} height={40} a11y={{ hidden: true }} />
    </span>
  {/if}
  {#if title !== ""}
    <h3 class="wx-empty-title" id={titleId}>{title}</h3>
  {/if}
  {#if description !== ""}
    <p class="wx-empty-description" id={descriptionId}>{description}</p>
  {/if}
  {#if action !== undefined}
    <div class="wx-empty-action">{@render action()}</div>
  {/if}
</section>

<style>
  .wx-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--wx-space-2);
    min-width: 0;
    padding: var(--wx-space-6) var(--wx-space-4);
    color: var(--wx-color-text);
    text-align: center;
  }

  .wx-empty-icon {
    display: inline-flex;
    color: var(--wx-color-muted);
  }

  .wx-empty-title {
    margin: 0;
    font-size: var(--wx-font-size-md);
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-empty-description {
    max-width: 320px;
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-empty-action {
    display: flex;
    justify-content: center;
    margin-top: var(--wx-space-1);
  }
</style>
