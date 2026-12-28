<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    items = [],
    value = $bindable<string[]>([]),
    titles = ["可选", "已选"],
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
    items?: unknown;
    value?: string[];
    titles?: unknown;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  interface TransferChoice {
    readonly key: string;
    readonly label: string;
    readonly disabled: boolean;
  }

  const choices = $derived.by((): TransferChoice[] => {
    if (!Array.isArray(items)) return [];
    return items.flatMap((entry, index) => {
      if (typeof entry === "string") return [{ key: entry, label: entry, disabled: false }];
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      const key = record.key ?? record.value;
      if (typeof key !== "string") return [];
      return [{
        key,
        label: typeof record.label === "string" ? record.label : key,
        disabled: record.disabled === true,
      }];
    });
  });
  const knownKeys = $derived(new Set(choices.map((choice) => choice.key)));
  const selectedKeys = $derived(
    (Array.isArray(value) ? value.map(String) : []).filter((key) => knownKeys.has(key)),
  );
  const labels = $derived(
    Array.isArray(titles) && titles.length >= 2 ? [String(titles[0]), String(titles[1])] : ["可选", "已选"],
  );

  let leftPicked = $state<string[]>([]);
  let rightPicked = $state<string[]>([]);

  const left = $derived(choices.filter((choice) => !selectedKeys.includes(choice.key)));
  const right = $derived(choices.filter((choice) => selectedKeys.includes(choice.key)));

  function emit(next: string[]): void {
    const clean = next.filter((key) => knownKeys.has(key));
    value = clean;
    leftPicked = [];
    rightPicked = [];
    actions?.change?.({ value: clean });
  }

  function moveRight(): void {
    const add = leftPicked.filter((key) => !selectedKeys.includes(key));
    if (add.length === 0) return;
    emit([...selectedKeys, ...add]);
  }

  function moveLeft(): void {
    if (rightPicked.length === 0) return;
    emit(selectedKeys.filter((key) => !rightPicked.includes(key)));
  }

  function toggle(list: string[], key: string): string[] {
    return list.includes(key) ? list.filter((item) => item !== key) : [...list, key];
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} class="wx-transfer" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <section class="wx-transfer-panel">
    <header><span>{labels[0]}</span><span class="wx-transfer-count">{left.length}</span></header>
    <ul>
      {#each left as choice (choice.key)}
        <li>
          <label class="wx-transfer-item" class:is-disabled={choice.disabled}>
            <input
              type="checkbox"
              checked={leftPicked.includes(choice.key)}
              disabled={choice.disabled}
              onchange={() => (leftPicked = toggle(leftPicked, choice.key))}
            />
            <span>{choice.label}</span>
          </label>
        </li>
      {:else}
        <li class="wx-transfer-empty">暂无</li>
      {/each}
    </ul>
  </section>
  <div class="wx-transfer-actions">
    <button type="button" aria-label="移到右侧" disabled={leftPicked.length === 0} onclick={moveRight}>›</button>
    <button type="button" aria-label="移到左侧" disabled={rightPicked.length === 0} onclick={moveLeft}>‹</button>
  </div>
  <section class="wx-transfer-panel">
    <header><span>{labels[1]}</span><span class="wx-transfer-count">{right.length}</span></header>
    <ul>
      {#each right as choice (choice.key)}
        <li>
          <label class="wx-transfer-item" class:is-disabled={choice.disabled}>
            <input
              type="checkbox"
              checked={rightPicked.includes(choice.key)}
              disabled={choice.disabled}
              onchange={() => (rightPicked = toggle(rightPicked, choice.key))}
            />
            <span>{choice.label}</span>
          </label>
        </li>
      {:else}
        <li class="wx-transfer-empty">暂无</li>
      {/each}
    </ul>
  </section>
</div>

<style>
  .wx-transfer {
    display: flex;
    align-items: stretch;
    gap: var(--wx-space-2);
    min-width: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-transfer-panel {
    flex: 1;
    min-width: 0;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }

  .wx-transfer-panel header {
    display: flex;
    justify-content: space-between;
    padding: var(--wx-space-2);
    border-bottom: 1px solid var(--wx-color-border);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-transfer-panel ul {
    max-height: 220px;
    margin: 0;
    padding: var(--wx-space-1);
    overflow: auto;
    list-style: none;
  }

  .wx-transfer-item {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    padding: var(--wx-space-1);
    border-radius: var(--wx-radius-1);
    cursor: pointer;
  }

  .wx-transfer-item:hover {
    background: var(--wx-color-surface-2);
  }

  .wx-transfer-item.is-disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-transfer-item input {
    margin: 0;
    accent-color: var(--wx-color-primary);
  }

  .wx-transfer-actions {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: var(--wx-space-1);
  }

  .wx-transfer-actions button {
    width: 28px;
    height: 28px;
    padding: 0;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    cursor: pointer;
  }

  .wx-transfer-actions button:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-transfer-empty {
    padding: var(--wx-space-2);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }
</style>
