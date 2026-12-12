<script lang="ts">
  import { untrack } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface DayCell {
    readonly iso: string;
    readonly day: number;
    readonly inMonth: boolean;
    readonly disabled: boolean;
  }

  let {
    value = $bindable(""),
    min,
    max,
    month,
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
    value?: string;
    min?: string;
    max?: string;
    month?: string;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const WEEKDAYS = ["日", "一", "二", "三", "四", "五", "六"];

  function parse(value: string): { year: number; month: number; day: number } | null {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
    if (match === null) return null;
    const year = Number(match[1]);
    const month = Number(match[2]) - 1;
    const day = Number(match[3]);
    if (!Number.isFinite(year) || !Number.isFinite(month) || !Number.isFinite(day)) return null;
    return { year, month, day };
  }

  function iso(year: number, month: number, day: number): string {
    return `${year}-${String(month + 1).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
  }

  const initial = untrack(() => parse(value) ?? parse(`${month ?? ""}-01`));
  const today = new Date();
  let viewYear = $state(initial?.year ?? today.getFullYear());
  let viewMonth = $state(initial?.month ?? today.getMonth());
  let root: HTMLDivElement | undefined = $state();

  $effect(() => {
    const parsed = parse(value);
    if (parsed !== null) {
      viewYear = parsed.year;
      viewMonth = parsed.month;
    }
  });

  const cells = $derived.by((): DayCell[] => {
    const first = new Date(viewYear, viewMonth, 1);
    const start = new Date(viewYear, viewMonth, 1 - first.getDay());
    return Array.from({ length: 42 }, (_, index) => {
      const date = new Date(start.getFullYear(), start.getMonth(), start.getDate() + index);
      const dateIso = iso(date.getFullYear(), date.getMonth(), date.getDate());
      return {
        iso: dateIso,
        day: date.getDate(),
        inMonth: date.getMonth() === viewMonth,
        disabled:
          (typeof min === "string" && min !== "" && dateIso < min) ||
          (typeof max === "string" && max !== "" && dateIso > max),
      };
    });
  });

  function move(delta: number): void {
    const next = new Date(viewYear, viewMonth + delta, 1);
    viewYear = next.getFullYear();
    viewMonth = next.getMonth();
  }

  function select(cell: DayCell): void {
    if (cell.disabled) return;
    value = cell.iso;
    actions?.change?.({ value: cell.iso });
  }

  function onDayKeydown(event: KeyboardEvent, index: number): void {
    const rowStart = Math.floor(index / 7) * 7;
    let next = index;
    if (event.key === "ArrowRight") next = index + 1;
    else if (event.key === "ArrowLeft") next = index - 1;
    else if (event.key === "ArrowDown") next = index + 7;
    else if (event.key === "ArrowUp") next = index - 7;
    else if (event.key === "Home") next = rowStart;
    else if (event.key === "End") next = rowStart + 6;
    else return;
    const target = cells[Math.min(cells.length - 1, Math.max(0, next))];
    if (target === undefined) return;
    event.preventDefault();
    root?.querySelector<HTMLElement>(`[data-date="${target.iso}"]`)?.focus();
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} bind:this={root} class="wx-calendar" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <div class="wx-calendar-head">
    <button type="button" class="wx-calendar-nav" aria-label="上个月" onclick={() => move(-1)}>‹</button>
    <span class="wx-calendar-title">{viewYear} 年 {viewMonth + 1} 月</span>
    <button type="button" class="wx-calendar-nav" aria-label="下个月" onclick={() => move(1)}>›</button>
  </div>
  <div class="wx-calendar-weekdays" aria-hidden="true">
    {#each WEEKDAYS as weekday (weekday)}<span>{weekday}</span>{/each}
  </div>
  <div class="wx-calendar-grid" role="grid">
    {#each [0, 1, 2, 3, 4, 5] as week (week)}
      <div class="wx-calendar-week" role="row">
        {#each cells.slice(week * 7, week * 7 + 7) as cell, column (cell.iso)}
          <button
            type="button"
            class="wx-calendar-day"
            class:is-outside={!cell.inMonth}
            class:is-selected={cell.iso === value}
            role="gridcell"
            aria-selected={cell.iso === value}
            aria-disabled={cell.disabled ? "true" : undefined}
            disabled={cell.disabled}
            data-date={cell.iso}
            onclick={() => select(cell)}
            onkeydown={(event) => onDayKeydown(event, week * 7 + column)}
          >
            {cell.day}
          </button>
        {/each}
      </div>
    {/each}
  </div>
</div>

<style>
  .wx-calendar {
    display: inline-flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    padding: var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-calendar-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
  }

  .wx-calendar-title {
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-calendar-nav {
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-muted);
    font-size: 18px;
    cursor: pointer;
  }

  .wx-calendar-nav:hover {
    background: var(--wx-color-surface-2);
  }

  .wx-calendar-weekdays {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 2px;
  }

  .wx-calendar-grid {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .wx-calendar-week {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 2px;
  }

  .wx-calendar-weekdays {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    text-align: center;
  }

  .wx-calendar-day {
    width: 32px;
    height: 32px;
    padding: 0;
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-xs);
    cursor: pointer;
  }

  .wx-calendar-day:hover:not(:disabled) {
    background: var(--wx-color-surface-2);
  }

  .wx-calendar-day.is-outside {
    color: var(--wx-color-muted);
    opacity: 0.55;
  }

  .wx-calendar-day.is-selected {
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-calendar-day:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-calendar-day:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: -2px;
  }
</style>
