<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { panelKeyOf, type PanelDescriptor } from "../service/panel-providers";
  import { getPanelHostContext } from "./extension/context.svelte";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    placement = "topbar",
    ariaLabel = "面板入口",
    actions = {},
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
    placement?: "topbar" | "sidebar" | "drawer" | "composer";
    ariaLabel?: string;
    actions?: Record<string, Handler>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const host = getPanelHostContext();
  const panels = $derived<readonly PanelDescriptor[]>(
    host?.panels.filter((panel) => panel.placement === placement) ?? [],
  );
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  function open(panel: PanelDescriptor): void {
    host?.open(panel);
    actions.open?.({ panelId: panel.id, providerId: panel.providerId, placement: panel.placement });
  }
</script>

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-panel-dock"
  style={inlineStyle}
  role="toolbar"
  aria-label={ariaLabel}
  data-placement={placement}
>
  {#each panels as panel (panelKeyOf(panel))}
    <button
      type="button"
      class="wx-panel-dock-entry"
      aria-label={panel.title}
      title={panel.description ?? panel.title}
      onclick={() => open(panel)}
    >
      <span class="wx-panel-dock-icon" aria-hidden="true">{panel.icon || panel.title.slice(0, 1)}</span>
      <span class="wx-panel-dock-label">{panel.title}</span>
    </button>
  {/each}
</div>

<style>
  .wx-panel-dock {
    display: flex;
    align-items: center;
    gap: var(--wx-space-1);
    min-width: 1px;
    min-height: 1px;
  }
  .wx-panel-dock-entry {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-1);
    min-height: 28px;
    padding: 0 var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    cursor: pointer;
  }
  .wx-panel-dock-icon {
    display: inline-grid;
    place-items: center;
    inline-size: 18px;
    block-size: 18px;
  }
  .wx-panel-dock-label {
    font-size: var(--wx-font-size-sm);
  }
</style>
