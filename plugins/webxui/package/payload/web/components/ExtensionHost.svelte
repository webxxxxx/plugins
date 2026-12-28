<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { panelKeyOf, type PanelDescriptor } from "../service/panel-providers";
  import { setPanelHostContext } from "./extension/context.svelte";
  import { getPanelProvidersService } from "./extension/services";

  let {
    context: contextValue = null,
    children,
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
    context?: unknown;
    children?: Snippet;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const providers = getPanelProvidersService();
  let revision = $state(0);
  let activeKey = $state<string | undefined>(undefined);

  $effect(() => {
    if (providers === undefined) return;
    return providers.subscribe(() => {
      revision += 1;
    });
  });

  const panels = $derived.by((): readonly PanelDescriptor[] => {
    revision;
    if (providers === undefined) return [];
    try {
      return providers.active();
    } catch (error) {
      console.warn("panelProviders 返回了无效的 active panel", error);
      return [];
    }
  });
  const active = $derived(panels.find((panel) => panelKeyOf(panel) === activeKey));

  $effect(() => {
    if (activeKey !== undefined && active === undefined) activeKey = undefined;
  });

  setPanelHostContext({
    get active() {
      return active;
    },
    get panels() {
      return panels;
    },
    get contextValue() {
      return contextValue;
    },
    get providers() {
      return providers;
    },
    open(panel: PanelDescriptor) {
      activeKey = panelKeyOf(panel);
    },
    close() {
      activeKey = undefined;
    },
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
  class="wx-extension-host"
  style={inlineStyle}
>
  {@render children?.()}
</div>

<style>
  .wx-extension-host {
    display: block;
    min-width: 1px;
    min-height: 1px;
  }
</style>
