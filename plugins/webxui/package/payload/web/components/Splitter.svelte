<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    ratio = $bindable(50),
    direction = "horizontal",
    start,
    end,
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
    ratio?: number;
    direction?: "horizontal" | "vertical";
    start?: Snippet;
    end?: Snippet;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let wrapper: HTMLDivElement | undefined = $state();
  let dragging = $state(false);
  const percent = $derived(
    Number.isFinite(ratio) ? Math.min(90, Math.max(10, ratio)) : 50,
  );

  function update(clientX: number, clientY: number): void {
    if (wrapper === undefined) return;
    const rect = wrapper.getBoundingClientRect();
    const raw =
      direction === "horizontal"
        ? ((clientX - rect.left) / Math.max(1, rect.width)) * 100
        : ((clientY - rect.top) / Math.max(1, rect.height)) * 100;
    ratio = Math.min(90, Math.max(10, Math.round(raw)));
  }

  $effect(() => {
    if (!dragging) return;
    const onMove = (event: PointerEvent) => update(event.clientX, event.clientY);
    const onUp = () => {
      dragging = false;
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
  });

  function onKeydown(event: KeyboardEvent): void {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight" && event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const delta = event.key === "ArrowLeft" || event.key === "ArrowUp" ? -5 : 5;
    ratio = Math.min(90, Math.max(10, percent + delta));
  }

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
  bind:this={wrapper}
  class="wx-splitter"
  data-direction={direction}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <div class="wx-splitter-pane" style:flex-basis={`${percent}%`}>
    {@render start?.()}
  </div>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (ARIA separator/window splitter 可聚焦) -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions (window splitter 需要指针/键盘拖拽) -->
  <div
    class="wx-splitter-divider"
    role="separator"
    aria-orientation={direction === "horizontal" ? "vertical" : "horizontal"}
    aria-valuemin="10"
    aria-valuemax="90"
    aria-valuenow={percent}
    tabindex="0"
    data-splitter-divider
    onpointerdown={(event) => {
      event.preventDefault();
      dragging = true;
    }}
    onkeydown={onKeydown}
  ></div>
  <div class="wx-splitter-pane" style:flex-basis={`${100 - percent}%`}>
    {@render end?.()}
  </div>
</div>

<style>
  .wx-splitter {
    display: flex;
    min-width: 0;
    min-height: 120px;
  }

  .wx-splitter[data-direction="vertical"] {
    flex-direction: column;
  }

  .wx-splitter-pane {
    min-width: 0;
    min-height: 0;
    overflow: auto;
  }

  .wx-splitter-divider {
    flex: none;
    width: 6px;
    background: var(--wx-color-surface-2);
    cursor: col-resize;
  }

  .wx-splitter[data-direction="vertical"] .wx-splitter-divider {
    width: auto;
    height: 6px;
    cursor: row-resize;
  }

  .wx-splitter-divider:hover,
  .wx-splitter-divider:focus-visible {
    background: var(--wx-color-primary);
  }

  .wx-splitter-divider:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
  }

  @media (max-width: 767px) {
    .wx-splitter[data-direction="horizontal"] {
      flex-direction: column;
    }

    .wx-splitter[data-direction="horizontal"] .wx-splitter-divider {
      width: auto;
      height: 6px;
      cursor: row-resize;
    }
  }
</style>
