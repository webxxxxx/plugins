<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  const PAGE_ELLIPSIS = "ellipsis" as const;
  const DEFAULT_PAGE_SIZES = [10, 20, 50];
  type PageItem = number | typeof PAGE_ELLIPSIS;

  let {
    page = $bindable(1),
    pageSize = $bindable(10),
    total = 0,
    siblingCount = 1,
    showSizeChanger = false,
    pageSizes = DEFAULT_PAGE_SIZES,
    size = "md",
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
    /** 当前页，1-based；可绑定。 */
    page?: number;
    /** 每页条数；可绑定。 */
    pageSize?: number;
    total?: number;
    /** 当前页两侧页码数量。 */
    siblingCount?: number;
    showSizeChanger?: boolean;
    /** 可选每页条数。 */
    pageSizes?: unknown;
    size?: "sm" | "md";
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const totalPages = $derived(
    total <= 0 || pageSize <= 0 ? 1 : Math.max(1, Math.ceil(total / pageSize)),
  );
  function clampPage(value: number): number {
    return Math.min(Math.max(1, Math.trunc(value)), totalPages);
  }

  const current = $derived(clampPage(page));
  const sizes = $derived.by((): number[] => {
    if (!Array.isArray(pageSizes)) return DEFAULT_PAGE_SIZES;
    const values = pageSizes.filter(
      (entry): entry is number => typeof entry === "number" && Number.isFinite(entry) && entry > 0,
    );
    return values.length > 0 ? values : DEFAULT_PAGE_SIZES;
  });

  const items = $derived.by((): PageItem[] => {
    const count = totalPages;
    if (count <= 7) return Array.from({ length: count }, (_, index) => index + 1);
    const sibling = Math.max(0, Math.trunc(siblingCount));
    const start = Math.max(2, current - sibling);
    const end = Math.min(count - 1, current + sibling);
    const result: PageItem[] = [1];
    if (start > 2) result.push(PAGE_ELLIPSIS);
    for (let index = start; index <= end; index += 1) result.push(index);
    if (end < count - 1) result.push(PAGE_ELLIPSIS);
    result.push(count);
    return result;
  });

  function go(nextPage: number): void {
    const target = clampPage(nextPage);
    if (target === current) return;
    page = target;
    actions?.change?.({ page: target, pageSize });
  }

  // 外部传入越界 page 时写回收敛值，保证 dataModel 与显示一致。
  $effect(() => {
    if (page !== current) page = current;
  });

  function changePageSize(nextSize: number): void {
    if (!Number.isFinite(nextSize) || nextSize <= 0 || nextSize === pageSize) return;
    pageSize = nextSize;
    page = 1;
    actions?.change?.({ page: 1, pageSize: nextSize });
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<nav
  {...rest}
  class="wx-pagination"
  aria-label="分页"
  data-size={size}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  <button
    type="button"
    class="wx-pagination-button"
    data-page-action="first"
    aria-label="第一页"
    disabled={current <= 1}
    onclick={() => go(1)}
  >«</button>
  <button
    type="button"
    class="wx-pagination-button"
    data-page-action="prev"
    aria-label="上一页"
    disabled={current <= 1}
    onclick={() => go(current - 1)}
  >‹</button>

  {#each items as item, index (item === "ellipsis" ? `gap-${index}` : item)}
    {#if item === PAGE_ELLIPSIS}
      <span class="wx-pagination-ellipsis" aria-hidden="true">…</span>
    {:else}
      <button
        type="button"
        class="wx-pagination-page"
        class:is-active={item === current}
        aria-label={`第 ${item} 页`}
        aria-current={item === current ? "page" : undefined}
        onclick={() => go(item)}
      >{item}</button>
    {/if}
  {/each}

  <button
    type="button"
    class="wx-pagination-button"
    data-page-action="next"
    aria-label="下一页"
    disabled={current >= totalPages}
    onclick={() => go(current + 1)}
  >›</button>
  <button
    type="button"
    class="wx-pagination-button"
    data-page-action="last"
    aria-label="最后一页"
    disabled={current >= totalPages}
    onclick={() => go(totalPages)}
  >»</button>

  <span class="wx-pagination-jump">
    <span>跳至</span>
    <input
      class="wx-pagination-input"
      type="number"
      min="1"
      max={totalPages}
      aria-label="跳转页码"
      value={current}
      onchange={(event) => {
        const input = event.currentTarget;
        const value = Number(input.value);
        if (!Number.isFinite(value) || value < 1 || value > totalPages) {
          input.value = String(current);
          return;
        }
        go(value);
      }}
    />
  </span>

  {#if showSizeChanger}
    <select
      class="wx-pagination-size"
      aria-label="每页条数"
      value={String(pageSize)}
      onchange={(event) => changePageSize(Number(event.currentTarget.value))}
    >
      {#each sizes as size (size)}
        <option value={String(size)}>{size} 条/页</option>
      {/each}
    </select>
  {/if}
</nav>

<style>
  .wx-pagination[data-size="sm"] {
    --pagination-control: 24px;
  }

  .wx-pagination {
    --pagination-control: 30px;
    display: inline-flex;
    flex-wrap: wrap;
    max-width: 100%;
    align-items: center;
    gap: var(--wx-space-1);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-pagination-button,
  .wx-pagination-page {
    min-width: var(--pagination-control);
    height: var(--pagination-control);
    padding: 0 var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    cursor: pointer;
  }

  .wx-pagination-button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .wx-pagination-page.is-active {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-pagination-ellipsis {
    padding: 0 var(--wx-space-1);
    color: var(--wx-color-muted);
  }

  .wx-pagination-jump {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-1);
    margin-left: var(--wx-space-2);
    color: var(--wx-color-muted);
  }

  .wx-pagination-input,
  .wx-pagination-size {
    width: 56px;
    height: var(--pagination-control);
    padding: 0 var(--wx-space-1);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
  }
</style>
