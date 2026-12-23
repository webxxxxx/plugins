<script lang="ts">
  import { tick } from "svelte";
  import Markdown from "./Markdown.svelte";
  import { copyText, downloadText } from "./clipboard";
  import { layoutTranscript } from "./virtual";
  import {
    normalizeTranscriptMessages,
    type LocalStreamState,
  } from "./transcript-data";

  interface TranscriptActions {
    copy?: (payload: Record<string, unknown>) => void;
    download?: (payload: Record<string, unknown>) => void;
    retry?: (payload: Record<string, unknown>) => void;
    atBottom?: (payload: Record<string, unknown>) => void;
  }

  let {
    messages = [],
    loading = false,
    error = "",
    emptyText = "暂无消息",
    height = 480,
    estimateHeight = 72,
    overscan = 4,
    follow = true,
    ariaLabel = "会话记录",
    actions = {},
  }: {
    messages?: unknown;
    loading?: boolean;
    error?: string;
    emptyText?: string;
    height?: number;
    estimateHeight?: number;
    overscan?: number;
    follow?: boolean;
    ariaLabel?: string;
    actions?: TranscriptActions;
  } = $props();

  let scroller: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  let viewportHeight = $state(height);
  let measured = $state<Record<string, number>>({});
  let atBottom = $state(true);
  let unread = $state(0);
  let localStreams = $state<Record<string, LocalStreamState>>({});
  let previousIds: string[] = [];
  let previousTotal = 0;
  let scrolledOnce = false;

  const normalized = $derived(normalizeTranscriptMessages(messages, localStreams));
  const ids = $derived(normalized.map((message) => message.id));
  const layout = $derived(
    layoutTranscript(ids, measured, estimateHeight, scrollTop, viewportHeight, overscan),
  );

  /** 局部流式尾部：与 messages prop 分离，不写回文档 dataModel。 */
  export function appendStreamingDelta(messageId: string, delta: string, done = false): void {
    const previous = localStreams[messageId]?.content ?? "";
    localStreams = {
      ...localStreams,
      [messageId]: { content: `${previous}${delta}`, done },
    };
  }

  $effect(() => {
    const current = ids;
    const appended =
      current.length > previousIds.length &&
      previousIds.every((id, index) => id === current[index]);
    if (appended) {
      const added = current.length - previousIds.length;
      if (follow && atBottom) {
        void scrollToBottom();
      } else if (!atBottom) {
        unread += added;
      }
    }
    previousIds = [...current];
  });

  $effect(() => {
    const total = layout.totalHeight;
    if (total === previousTotal) return;
    previousTotal = total;
    if (scrolledOnce && follow && atBottom) void scrollToBottom();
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

  async function scrollToBottom(): Promise<void> {
    await tick();
    if (scroller === undefined) return;
    scroller.scrollTop = scroller.scrollHeight;
    scrollTop = scroller.scrollTop;
    atBottom = true;
    unread = 0;
    actions.atBottom?.({ atBottom: true });
  }

  function handleScroll(): void {
    if (scroller === undefined) return;
    scrollTop = scroller.scrollTop;
    viewportHeight = scroller.clientHeight || height;
    const nearBottom = scrollTop + viewportHeight >= scroller.scrollHeight - 8;
    const changed = nearBottom !== atBottom;
    atBottom = nearBottom;
    if (nearBottom) {
      unread = 0;
      if (changed) actions.atBottom?.({ atBottom: true });
    } else if (changed) {
      actions.atBottom?.({ atBottom: false });
    }
  }

  function handleCopy(text: string, messageId: string): void {
    void copyText(text);
    actions.copy?.({ text, messageId });
  }

  function handleDownload(text: string, filename: string, messageId: string): void {
    downloadText(text, filename);
    actions.download?.({ text, filename, messageId });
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
      if (
        !atBottom &&
        scroller !== undefined &&
        beforeTop < viewportTop
      ) {
        const delta = next - previous;
        scroller.scrollTop += delta;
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
  class="wx-transcript"
  role="log"
  aria-label={ariaLabel}
  aria-live="polite"
  aria-busy={loading ? "true" : "false"}
  data-transcript-count={normalized.length}
>
  {#if error !== ""}
    <div class="wx-transcript-error" role="alert">
      <span>加载失败：{error}</span>
      <button type="button" onclick={() => actions.retry?.({ error })}>重试</button>
    </div>
  {/if}
  <div
    class="wx-transcript-viewport"
    bind:this={scroller}
    style={`height: ${height}px`}
    tabindex="0"
    onscroll={handleScroll}
    data-virtual-rows={layout.rows.length}
  >
    {#if loading && normalized.length === 0}
      <div class="wx-transcript-state" aria-live="polite">加载中…</div>
    {:else if normalized.length === 0}
      <div class="wx-transcript-state">{emptyText}</div>
    {:else}
      {#if layout.topSpacer > 0}
        <div aria-hidden="true" style={`height: ${layout.topSpacer}px`}></div>
      {/if}
      {#each layout.rows as row (row.id)}
        {@const message = normalized[row.index]}
        {#if message !== undefined}
          <article
            class="wx-transcript-message"
            class:is-streaming={message.status === "streaming"}
            class:is-error={message.status === "error"}
            data-transcript-id={row.id}
            aria-label={`${message.role === "" ? "消息" : message.role} ${row.id}`}
            use:measureRow={row.id}
          >
            <div class="wx-transcript-meta">
              <span>{message.role === "" ? "assistant" : message.role}</span>
              <button
                type="button"
                onclick={() => handleCopy(message.content, message.id)}
                aria-label={`复制消息 ${row.id}`}
              >复制</button>
            </div>
            <Markdown
              content={message.content}
              messageId={message.id}
              onCopy={(text) => handleCopy(text, message.id)}
              onDownload={(text, filename) => handleDownload(text, filename, message.id)}
            />
            {#if message.status === "streaming"}
              <span class="wx-transcript-cursor" aria-hidden="true">▍</span>
            {/if}
          </article>
        {/if}
      {/each}
      {#if layout.bottomSpacer > 0}
        <div aria-hidden="true" style={`height: ${layout.bottomSpacer}px`}></div>
      {/if}
    {/if}
  </div>
  {#if unread > 0}
    <button type="button" class="wx-transcript-unread" onclick={() => void scrollToBottom()}>
      有新消息（{unread}）
    </button>
  {/if}
</div>

<style>
  .wx-transcript { position: relative; display: flex; flex-direction: column; min-width: 0; }
  .wx-transcript-viewport { overflow-y: auto; overscroll-behavior: contain; }
  .wx-transcript-state { padding: 24px; text-align: center; color: var(--wx-color-muted, #64748b); }
  .wx-transcript-error { display: flex; gap: 8px; align-items: center; padding: 8px 12px; color: var(--wx-color-danger, #b91c1c); }
  .wx-transcript-error button, .wx-transcript-unread, .wx-transcript-meta button {
    border: 0; background: transparent; color: var(--wx-color-primary, #2563eb); cursor: pointer;
  }
  .wx-transcript-message { padding: 10px 12px; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  .wx-transcript-message.is-error { border-left: 3px solid var(--wx-color-danger, #b91c1c); }
  .wx-transcript-meta { display: flex; justify-content: space-between; font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); }
  .wx-transcript-cursor { color: var(--wx-color-primary, #2563eb); }
  .wx-transcript-unread {
    position: sticky; bottom: 8px; align-self: center; padding: 4px 10px; border-radius: 999px;
    border: 1px solid var(--wx-color-border, #e5e7eb); background: var(--wx-color-surface, #ffffff);
  }
</style>
