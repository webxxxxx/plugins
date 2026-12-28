<script lang="ts">
  import { tick, untrack, type Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import Message from "./Message.svelte";
  import TranscriptScrollButton from "./TranscriptScrollButton.svelte";
  import TranscriptTurns from "./TranscriptTurns.svelte";
  import { layoutTranscript } from "./conversation/virtual";
  import { normalizeTranscriptMessages } from "./conversation/transcript-data";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    messages = [],
    loading = false,
    errorText = "",
    error = "",
    emptyText = "暂无消息",
    height = 480,
    estimateHeight = 72,
    overscan = 4,
    follow = true,
    ariaLabel = "会话记录",
    turns = [],
    hasMore = false,
    loadingMore = false,
    showLoadMore = true,
    header,
    footer,
    empty,
    errorSlot,
    hasEmptySlot = empty !== undefined,
    hasErrorSlot = errorSlot !== undefined,
    actions = {},
    style,
    width,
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
    messages?: unknown;
    loading?: boolean;
    /** A2UI 公开错误文案 prop；error 为直接组件使用时的兼容别名。 */
    errorText?: string;
    error?: string;
    emptyText?: string;
    height?: number;
    estimateHeight?: number;
    overscan?: number;
    follow?: boolean;
    ariaLabel?: string;
    turns?: unknown;
    hasMore?: boolean;
    loadingMore?: boolean;
    showLoadMore?: boolean;
    header?: Snippet;
    footer?: Snippet;
    empty?: Snippet;
    errorSlot?: Snippet;
    hasEmptySlot?: boolean;
    hasErrorSlot?: boolean;
    actions?: Record<string, Handler>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let scroller: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  let viewportHeight = $state(untrack(() => height));
  let measured = $state<Record<string, number>>({});
  let atBottom = $state(true);
  let unread = $state(0);
  let previousIds: string[] = [];
  let previousTotal = 0;
  let scrolledOnce = false;
  let activeTurn = $state<number | null>(null);
  let previousTurnKey = "";
  let loadRequested = false;

  const errorMessage = $derived(errorText !== "" ? errorText : error);
  const normalized = $derived(normalizeTranscriptMessages(messages));
  const ids = $derived(normalized.map((message) => message.id));
  const layout = $derived(
    layoutTranscript(ids, measured, estimateHeight, scrollTop, viewportHeight, overscan),
  );
  const turnList = $derived.by(() => {
    const present = new Set(
      normalized.flatMap((message) => (message.turn === undefined ? [] : [message.turn])),
    );
    const source = Array.isArray(turns) ? turns : [];
    return source
      .flatMap((item) => {
        const entry = item !== null && typeof item === "object" ? (item as Record<string, unknown>) : {};
        const turnNumber = Number(entry["turn"]);
        if (!Number.isFinite(turnNumber) || turnNumber < 1 || !present.has(Math.floor(turnNumber))) {
          return [];
        }
        return [
          {
            turn: Math.floor(turnNumber),
            prompt: String(entry["prompt"] ?? ""),
            response: String(entry["response"] ?? ""),
          },
        ];
      })
      .sort((left, right) => left.turn - right.turn);
  });
  const heights = $derived(normalized.map((message) => measured[message.id] ?? estimateHeight));
  const tops = $derived.by(() => {
    let total = 0;
    return heights.map((value) => {
      const top = total;
      total += value;
      return top;
    });
  });
  const rootStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  $effect(() => {
    const current = ids;
    const appended =
      current.length > previousIds.length &&
      previousIds.every((id, index) => id === current[index]);
    const prepended =
      !appended &&
      current.length > previousIds.length &&
      previousIds.every((id, index) => id === current[index + current.length - previousIds.length]);
    if (appended) {
      const added = current.length - previousIds.length;
      if (follow && atBottom) void scrollToBottom();
      else if (!atBottom) unread += added;
    } else if (prepended) {
      const added = current.length - previousIds.length;
      if (scroller !== undefined) {
        scroller.scrollTop += added * estimateHeight;
        scrollTop = scroller.scrollTop;
      }
      loadRequested = false;
    }
    if (current.length !== previousIds.length) loadRequested = false;
    previousIds = [...current];
  });

  $effect(() => {
    const total = layout.totalHeight;
    if (total === previousTotal) return;
    previousTotal = total;
    if (scrolledOnce && follow && atBottom) void scrollToBottom();
  });

  $effect(() => {
    const key = turnList.map((item) => item.turn).join(",");
    if (key === previousTurnKey) return;
    previousTurnKey = key;
    syncActiveTurn();
  });

  $effect(() => {
    const element = scroller;
    if (element === undefined) return;
    viewportHeight = element.clientHeight || height;
    if (!scrolledOnce && normalized.length > 0) {
      scrolledOnce = true;
      void scrollToBottom();
    }
  });

  function syncActiveTurn(): void {
    if (turnList.length === 0) {
      activeTurn = null;
      return;
    }
    if (atBottom) {
      activeTurn = turnList[turnList.length - 1]?.turn ?? null;
      return;
    }
    const threshold = scrollTop + Math.min(96, viewportHeight * 0.3);
    let active = turnList[0]?.turn ?? null;
    for (let index = 0; index < normalized.length; index += 1) {
      const turn = normalized[index]?.turn;
      if (turn === undefined) continue;
      if ((tops[index] ?? 0) <= threshold) active = turn;
      else break;
    }
    if (active !== null && !turnList.some((item) => item.turn === active)) {
      active = turnList[0]?.turn ?? null;
    }
    activeTurn = active;
  }

  function jumpToTurn(turnNumber: number): void {
    const index = normalized.findIndex((message) => message.turn === turnNumber);
    if (index < 0 || scroller === undefined) return;
    scroller.scrollTop = Math.max(0, (tops[index] ?? 0) - 8);
    scrollTop = scroller.scrollTop;
    atBottom = scrollTop + viewportHeight >= scroller.scrollHeight - 8;
    unread = 0;
    activeTurn = turnNumber;
  }

  async function scrollToBottom(): Promise<void> {
    await tick();
    if (scroller === undefined) return;
    scroller.scrollTop = scroller.scrollHeight;
    scrollTop = scroller.scrollTop;
    atBottom = true;
    unread = 0;
    activeTurn = turnList[turnList.length - 1]?.turn ?? null;
    actions.atBottom?.({ atBottom: true });
  }

  function handleScroll(): void {
    if (scroller === undefined) return;
    scrollTop = scroller.scrollTop;
    viewportHeight = scroller.clientHeight || height;
    const nearBottom = scrollTop + viewportHeight >= scroller.scrollHeight - 8;
    const changed = nearBottom !== atBottom;
    atBottom = nearBottom;
    syncActiveTurn();
    if (scrollTop <= 12 && hasMore && !loadingMore && !loadRequested) {
      loadRequested = true;
      actions.loadMore?.({});
    }
    if (nearBottom) {
      unread = 0;
      if (changed) actions.atBottom?.({ atBottom: true });
    } else if (changed) {
      actions.atBottom?.({ atBottom: false });
    }
  }

  function measureRow(node: HTMLElement, initialId: string) {
    let id = initialId;
    const apply = (): void => {
      const next = node.getBoundingClientRect().height || node.offsetHeight;
      const previous = measured[id] ?? estimateHeight;
      if (next <= 0 || next === previous) return;
      const beforeTop = node.getBoundingClientRect().top;
      const viewportTop = scroller?.getBoundingClientRect().top ?? 0;
      measured = { ...measured, [id]: next };
      if (!atBottom && scroller !== undefined && beforeTop < viewportTop) {
        scroller.scrollTop += next - previous;
        scrollTop = scroller.scrollTop;
      }
    };
    apply();
    let observer: ResizeObserver | undefined;
    if (typeof ResizeObserver !== "undefined") {
      observer = new ResizeObserver(apply);
      observer.observe(node);
    }
    return {
      update(nextId: string) {
        id = nextId;
        apply();
      },
      destroy() {
        observer?.disconnect();
      },
    };
  }
</script>

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-transcript"
  role="log"
  aria-label={ariaLabel}
  aria-live="polite"
  aria-busy={loading ? "true" : "false"}
  data-transcript-count={normalized.length}
  style={rootStyle}
>
  {#if header !== undefined}
    {@render header()}
  {/if}
  {#if errorMessage !== ""}
    {#if hasErrorSlot && errorSlot !== undefined}
      {@render errorSlot()}
    {:else}
      <div class="wx-transcript-error" role="alert">
        <span>加载失败：{errorMessage}</span>
        <button type="button" onclick={() => actions.retry?.({ error: errorMessage })}>重试</button>
      </div>
    {/if}
  {/if}
  {#if hasMore && showLoadMore}
    <button
      type="button"
      class="wx-transcript-more"
      aria-label="加载更早消息"
      disabled={loadingMore}
      onclick={() => {
        if (loadingMore) return;
        loadRequested = true;
        actions.loadMore?.({});
      }}
    >{loadingMore ? "加载中…" : "加载更早消息"}</button>
  {/if}
  <TranscriptTurns turns={turnList} {activeTurn} onSelect={jumpToTurn} />
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -- 可滚动区域需要键盘焦点，支持 PageUp/PageDown/方向键。 -->
  <div
    class="wx-transcript-viewport"
    bind:this={scroller}
    style={`height: ${height}px`}
    tabindex="0"
    onscroll={handleScroll}
    data-virtual-rows={layout.rows.length}
  >
    {#if loading && normalized.length === 0 && !hasEmptySlot}
      <div class="wx-transcript-state" aria-live="polite">加载中…</div>
    {:else if normalized.length === 0}
      {#if hasEmptySlot && empty !== undefined}
        {@render empty()}
      {:else}
        <div class="wx-transcript-state">{emptyText}</div>
      {/if}
    {:else}
      {#if layout.topSpacer > 0}
        <div aria-hidden="true" style={`height: ${layout.topSpacer}px`}></div>
      {/if}
      {#each layout.rows as row (row.id)}
        {@const message = normalized[row.index]}
        {#if message !== undefined}
          <div class="wx-transcript-row" data-transcript-id={row.id} use:measureRow={row.id}>
            <Message message={message} messageIndex={message.sourceIndex} {actions} />
          </div>
        {/if}
      {/each}
      {#if layout.bottomSpacer > 0}
        <div aria-hidden="true" style={`height: ${layout.bottomSpacer}px`}></div>
      {/if}
    {/if}
  </div>
  {#if !atBottom}
    <TranscriptScrollButton {unread} onclick={() => void scrollToBottom()} />
  {/if}
  {#if footer !== undefined}
    {@render footer()}
  {/if}
</div>

<style>
  .wx-transcript { position: relative; display: flex; flex-direction: column; min-width: 0; }
  .wx-transcript-more { align-self: center; margin: var(--wx-space-1) 0; padding: var(--wx-space-1) var(--wx-space-2); border: 1px solid var(--wx-color-border); border-radius: var(--wx-radius-full); background: var(--wx-color-surface); color: var(--wx-color-primary); cursor: pointer; font-size: var(--wx-font-size-xs); }
  .wx-transcript-more:disabled { opacity: var(--wx-disabled-opacity); cursor: default; }
  .wx-transcript-viewport { overflow-y: auto; overscroll-behavior: contain; }
  .wx-transcript-state { padding: var(--wx-space-4); text-align: center; color: var(--wx-color-muted); }
  .wx-transcript-error { display: flex; gap: var(--wx-space-2); align-items: center; padding: var(--wx-space-2) var(--wx-space-3); color: var(--wx-color-danger-text); }
  .wx-transcript-error button { border: 0; background: transparent; color: var(--wx-color-primary); cursor: pointer; }
  .wx-transcript-row { min-width: 0; }
</style>
