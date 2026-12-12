<script lang="ts">
  import { untrack } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface FlatNode {
    readonly key: string;
    readonly label: string;
    readonly depth: number;
    readonly parentKey?: string;
    readonly hasChildren: boolean;
    readonly disabled: boolean;
  }

  let {
    nodes = [],
    selected = $bindable(""),
    expandedKeys = [],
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
    nodes?: unknown;
    selected?: string;
    expandedKeys?: unknown;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const id = $props.id();
  let expanded = $state(
    untrack(() => new Set<string>(Array.isArray(expandedKeys) ? expandedKeys.map(String) : [])),
  );

  interface RawNode {
    readonly key: string;
    readonly label: string;
    readonly disabled: boolean;
    readonly children: RawNode[];
  }

  function normalize(input: unknown): RawNode[] {
    if (!Array.isArray(input)) return [];
    return input.flatMap((entry, index) => {
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      const key = typeof record.key === "string" && record.key !== "" ? record.key : String(index);
      const children = normalize(record.children);
      return [
        {
          key,
          label: typeof record.label === "string" ? record.label : key,
          disabled: record.disabled === true,
          children,
        },
      ];
    });
  }

  const tree = $derived(normalize(nodes));

  const flat = $derived.by((): FlatNode[] => {
    const rows: FlatNode[] = [];
    const visit = (list: RawNode[], depth: number, parentKey?: string): void => {
      for (const node of list) {
        rows.push({
          key: node.key,
          label: node.label,
          depth,
          ...(parentKey === undefined ? {} : { parentKey }),
          hasChildren: node.children.length > 0,
          disabled: node.disabled,
        });
        if (node.children.length > 0 && expanded.has(node.key)) {
          visit(node.children, depth + 1, node.key);
        }
      }
    };
    visit(tree, 0);
    return rows;
  });

  function focusRow(key: string): void {
    document.getElementById(`wx-tree-${id}-${key}`)?.focus();
  }

  function toggle(key: string): void {
    const next = new Set(expanded);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    expanded = next;
  }

  function select(node: FlatNode): void {
    if (node.disabled) return;
    selected = node.key;
    actions?.change?.({ key: node.key });
  }

  function onKeydown(event: KeyboardEvent, node: FlatNode, index: number): void {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      select(node);
      return;
    }
    if (event.key === "ArrowRight" && node.hasChildren) {
      event.preventDefault();
      if (!expanded.has(node.key)) toggle(node.key);
      else {
        const child = flat[index + 1];
        if (child !== undefined) focusRow(child.key);
      }
      return;
    }
    if (event.key === "ArrowLeft") {
      event.preventDefault();
      if (expanded.has(node.key)) toggle(node.key);
      else if (node.parentKey !== undefined) focusRow(node.parentKey);
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = event.key === "ArrowDown" ? flat[index + 1] : flat[index - 1];
      if (next !== undefined) focusRow(next.key);
    }
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} class="wx-tree" role="tree" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#each flat as node, index (node.key)}
    <div
      id={`wx-tree-${id}-${node.key}`}
      class="wx-tree-row"
      class:is-selected={node.key === selected}
      class:is-disabled={node.disabled}
      role="treeitem"
      aria-selected={node.key === selected}
      aria-expanded={node.hasChildren ? expanded.has(node.key) : undefined}
      aria-level={node.depth + 1}
      tabindex={node.key === selected || (selected === "" && index === 0) ? 0 : -1}
      style:padding-left={`${node.depth * 16 + 8}px`}
      data-tree-key={node.key}
      onclick={() => select(node)}
      onkeydown={(event) => onKeydown(event, node, index)}
    >
      {#if node.hasChildren}
        <button
          type="button"
          class="wx-tree-toggle"
          aria-label={expanded.has(node.key) ? "折叠" : "展开"}
          tabindex="-1"
          onclick={(event) => {
            event.stopPropagation();
            toggle(node.key);
          }}
        >
          {expanded.has(node.key) ? "▾" : "▸"}
        </button>
      {:else}
        <span class="wx-tree-spacer" aria-hidden="true"></span>
      {/if}
      <span class="wx-tree-label">{node.label}</span>
    </div>
  {/each}
</div>

<style>
  .wx-tree {
    min-width: 0;
    font-size: var(--wx-font-size-sm);
  }

  .wx-tree-row {
    display: flex;
    align-items: center;
    gap: var(--wx-space-1);
    min-height: 28px;
    border-radius: var(--wx-radius-1);
    color: var(--wx-color-text);
    cursor: pointer;
  }

  .wx-tree-row:hover {
    background: var(--wx-color-surface-2);
  }

  .wx-tree-row.is-selected {
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-tree-row.is-disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-tree-row:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: -2px;
  }

  .wx-tree-toggle {
    width: 16px;
    height: 16px;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font-size: 10px;
    cursor: pointer;
  }

  .wx-tree-spacer {
    width: 16px;
    flex: none;
  }
</style>
