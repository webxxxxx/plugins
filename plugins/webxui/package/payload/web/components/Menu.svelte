<script lang="ts">
  import type { Snippet } from "svelte";
  import { tick } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { resolveFloatingPosition, type FloatingPlacement } from "./floating";

  interface MenuEntry {
    readonly index: number;
    readonly key: string;
    readonly label: string;
    readonly disabled: boolean;
    readonly separator: boolean;
  }

  let {
    items = [],
    open = $bindable(false),
    placement = "bottom",
    trigger,
    actions,
    itemActions,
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
    /** `{ key, label, disabled?, separator? }[]`。 */
    items?: unknown;
    open?: boolean;
    placement?: FloatingPlacement;
    trigger?: Snippet;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    itemActions?: readonly ((() => void) | undefined)[];
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = $props.id();
  const triggerId = `wx-menu-trigger-${instanceId}`;
  const panelId = `wx-menu-panel-${instanceId}`;

  const entries = $derived.by((): MenuEntry[] => {
    if (!Array.isArray(items)) return [];
    return items.flatMap((entry, index) => {
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      const separator = record.separator === true;
      const key =
        typeof record.key === "string" && record.key !== ""
          ? record.key
          : typeof record.value === "string" && record.value !== ""
            ? record.value
            : `item-${index}`;
      const label = typeof record.label === "string" ? record.label : separator ? "" : key;
      return [{ index, key, label, disabled: record.disabled === true, separator }];
    });
  });

  let wrapperElement = $state<HTMLDivElement>();
  let panelElement = $state<HTMLDivElement>();
  let triggerElement = $state<HTMLElement>();
  let wasOpen = false;
  let focusOnOpen = false;
  let restoreFocus = true;
  let actualPlacement = $state<FloatingPlacement>("bottom");
  let top = $state(0);
  let left = $state(0);

  function show(): void {
    if (open) return;
    focusOnOpen = true;
    open = true;
    actions?.open?.({ open: true });
  }

  function hide(focusTrigger = true): void {
    if (!open) return;
    restoreFocus = focusTrigger;
    open = false;
    actions?.close?.({ open: false });
  }

  function toggle(): void {
    if (open) hide();
    else show();
  }

  function select(entry: MenuEntry): void {
    if (entry.disabled) return;
    actions?.select?.({ key: entry.key });
    itemActions?.[entry.index]?.();
    hide();
  }

  function enabledItems(): HTMLButtonElement[] {
    if (panelElement === undefined) return [];
    return [...panelElement.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not([disabled])')];
  }

  function focusItem(index: number): void {
    const buttons = enabledItems();
    if (buttons.length === 0) return;
    const bounded = ((index % buttons.length) + buttons.length) % buttons.length;
    buttons[bounded]?.focus();
  }

  $effect(() => {
    if (open && !wasOpen) {
      wasOpen = true;
      if (focusOnOpen) void tick().then(() => focusItem(0));
      focusOnOpen = false;
    } else if (!open && wasOpen) {
      wasOpen = false;
      if (restoreFocus) triggerElement?.focus();
      restoreFocus = true;
    }
  });

  $effect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!(event.target instanceof Node)) return;
      if (wrapperElement?.contains(event.target) === true) return;
      hide();
    };
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") hide();
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeydown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeydown);
    };
  });

  $effect(() => {
    if (!open || wrapperElement === undefined || panelElement === undefined) return;
    const triggerRect = wrapperElement.getBoundingClientRect();
    const panelRect = panelElement.getBoundingClientRect();
    const position = resolveFloatingPosition(
      { top: triggerRect.top, left: triggerRect.left, width: triggerRect.width, height: triggerRect.height },
      { top: 0, left: 0, width: panelRect.width, height: panelRect.height },
      placement,
      { width: window.innerWidth, height: window.innerHeight },
    );
    actualPlacement = position.placement;
    top = position.top;
    left = position.left;
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} bind:this={wrapperElement} class="wx-menu" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <div
    bind:this={triggerElement}
    id={triggerId}
    class="wx-menu-trigger"
    role="button"
    tabindex="0"
    aria-haspopup="menu"
    aria-expanded={open}
    aria-controls={open ? panelId : undefined}
    data-menu-trigger
    onclick={toggle}
    onkeydown={(event) => {
      if (event.key === "Enter" || event.key === " " || event.key === "ArrowDown") {
        event.preventDefault();
        show();
      }
    }}
  >
    {@render trigger?.()}
  </div>

  {#if open}
    <div
      bind:this={panelElement}
      class="wx-menu-panel"
      role="menu"
      id={panelId}
      aria-labelledby={triggerId}
      tabindex="-1"
      data-menu-panel
      data-placement={actualPlacement}
      style:top={`${top}px`}
      style:left={`${left}px`}
      onkeydown={(event) => {
        const buttons = enabledItems();
        const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
        switch (event.key) {
          case "ArrowDown":
            event.preventDefault();
            focusItem(index + 1);
            break;
          case "ArrowUp":
            event.preventDefault();
            focusItem(index - 1);
            break;
          case "Home":
            event.preventDefault();
            focusItem(0);
            break;
          case "End":
            event.preventDefault();
            focusItem(buttons.length - 1);
            break;
          case "Escape":
            event.preventDefault();
            hide();
            break;
          case "Tab":
            // Tab 是离开菜单，不把焦点拉回 trigger。
            hide(false);
            break;
        }
      }}
    >
      {#each entries as entry (entry.key)}
        {#if entry.separator}
          <div class="wx-menu-separator" role="separator"></div>
        {:else}
          <button
            type="button"
            class="wx-menu-item"
            role="menuitem"
            disabled={entry.disabled}
            aria-disabled={entry.disabled ? "true" : undefined}
            tabindex="-1"
            data-menu-key={entry.key}
            onclick={() => select(entry)}
          >
            {entry.label}
          </button>
        {/if}
      {/each}
    </div>
  {/if}
</div>

<style>
  .wx-menu {
    position: relative;
    display: inline-block;
  }

  .wx-menu-trigger {
    display: inline-block;
    cursor: pointer;
  }

  .wx-menu-trigger:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 2px;
  }

  .wx-menu-panel {
    position: fixed;
    z-index: 62;
    min-width: 160px;
    max-width: min(320px, calc(100vw - 24px));
    padding: var(--wx-space-1);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    box-shadow: var(--wx-shadow-popover);
  }

  .wx-menu-item {
    display: block;
    width: 100%;
    padding: var(--wx-space-2);
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    text-align: left;
    cursor: pointer;
  }

  .wx-menu-item:hover:not(:disabled),
  .wx-menu-item:focus-visible {
    background: var(--wx-color-surface-2);
  }

  .wx-menu-item:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: -2px;
  }

  .wx-menu-item:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-menu-separator {
    height: 1px;
    margin: var(--wx-space-1);
    background: var(--wx-color-border);
  }
</style>
