<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { resolveFloatingPosition, type FloatingPlacement } from "./floating";
  import { focusableWithin } from "./focus";

  let nextId = 0;

  let {
    text = "",
    placement = "top",
    delay = 300,
    trigger,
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
    /** 提示文字；空字符串不显示。 */
    text?: string;
    placement?: FloatingPlacement;
    /** hover/focus 后延迟显示，默认 300ms。 */
    delay?: number;
    trigger?: Snippet;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const tooltipId = `wx-tooltip-${++nextId}`;
  let triggerElement = $state<HTMLSpanElement>();
  let tooltipElement = $state<HTMLSpanElement>();
  let visible = $state(false);
  let actualPlacement = $state<FloatingPlacement>(placement);
  let top = $state(0);
  let left = $state(0);
  let timer: ReturnType<typeof setTimeout> | null = null;

  function schedule(): void {
    if (text === "") return;
    clear();
    if (delay <= 0) {
      visible = true;
      return;
    }
    timer = setTimeout(() => {
      timer = null;
      visible = true;
    }, delay);
  }

  function clear(): void {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  }

  function hide(): void {
    clear();
    visible = false;
  }

  $effect(() => {
    if (!visible || triggerElement === undefined || tooltipElement === undefined) return;
    const triggerRect = triggerElement.getBoundingClientRect();
    const tooltipRect = tooltipElement.getBoundingClientRect();
    const position = resolveFloatingPosition(
      { top: triggerRect.top, left: triggerRect.left, width: triggerRect.width, height: triggerRect.height },
      { top: 0, left: 0, width: tooltipRect.width, height: tooltipRect.height },
      placement,
      { width: window.innerWidth, height: window.innerHeight },
    );
    actualPlacement = position.placement;
    top = position.top;
    left = position.left;
  });

  // aria-describedby 要落在真正可聚焦的触发元素上（snippet 内部），而不是外层 span。
  $effect(() => {
    if (triggerElement === undefined) return;
    const targets = focusableWithin(triggerElement);
    if (targets.length === 0) triggerElement.setAttribute("aria-describedby", tooltipId);
    for (const target of targets) target.setAttribute("aria-describedby", tooltipId);
    return () => {
      triggerElement?.removeAttribute("aria-describedby");
      for (const target of targets) target.removeAttribute("aria-describedby");
    };
  });

  $effect(() => {
    if (!visible) return;
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") hide();
    };
    window.addEventListener("keydown", onKeydown);
    return () => window.removeEventListener("keydown", onKeydown);
  });

  $effect(() => () => clear());

  const inlineStyle = $derived(styleDeclarationsOf(style));
</script>

<span
  {...rest}
  bind:this={triggerElement}
  class="wx-tooltip"
  data-placement={actualPlacement}
  onmouseenter={schedule}
  onmouseleave={hide}
  onfocusin={schedule}
  onfocusout={(event) => {
    const next = event.relatedTarget;
    if (next instanceof Node && triggerElement?.contains(next) === true) return;
    hide();
  }}
  style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  {...accessibilityAttributes(a11y)}
>
  {@render trigger?.()}
  {#if text !== ""}
    <span
      bind:this={tooltipElement}
      class="wx-tooltip-content"
      role="tooltip"
      id={tooltipId}
      data-visible={visible}
      data-placement={actualPlacement}
      style:top={`${top}px`}
      style:left={`${left}px`}
    >{text}</span>
  {/if}
</span>

<style>
  .wx-tooltip {
    position: relative;
    display: inline-block;
  }

  .wx-tooltip-content {
    position: fixed;
    z-index: 60;
    opacity: 0;
    max-width: 260px;
    padding: var(--wx-space-2) var(--wx-space-3);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-text);
    color: var(--wx-color-surface);
    font-size: var(--wx-font-size-sm);
    line-height: 1.4;
    pointer-events: none;
    overflow-wrap: anywhere;
  }

  .wx-tooltip-content[data-visible="true"] {
    opacity: 1;
  }
</style>
