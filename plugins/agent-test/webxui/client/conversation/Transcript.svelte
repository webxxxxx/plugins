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
    attachmentOpen?: (payload: Record<string, unknown>) => void;
    loadMore?: (payload: Record<string, unknown>) => void;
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
    turns = [],
    hasMore = false,
    loadingMore = false,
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
    turns?: unknown;
    hasMore?: boolean;
    loadingMore?: boolean;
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
  let activeTurn = $state<number | null>(null);
  let previousTurnKey = "";
  let loadRequested = false;

  const normalized = $derived(normalizeTranscriptMessages(messages, localStreams));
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
        const turnNumber = Number(entry.turn);
        if (!Number.isFinite(turnNumber) || turnNumber < 1 || !present.has(Math.floor(turnNumber))) {
          return [];
        }
        return [
          {
            turn: Math.floor(turnNumber),
            prompt: String(entry.prompt ?? ""),
            response: String(entry.response ?? ""),
          },
        ];
      })
      .sort((left, right) => left.turn - right.turn);
  });
  const heights = $derived(normalized.map((message) => measured[message.id] ?? estimateHeight));
  const tops = $derived.by(() => {
    let total = 0;
    return heights.map((height) => {
      const top = total;
      total += height;
      return top;
    });
  });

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
    const prepended =
      !appended &&
      current.length > previousIds.length &&
      previousIds.every((id, index) => id === current[index + current.length - previousIds.length]);
    if (appended) {
      const added = current.length - previousIds.length;
      if (follow && atBottom) {
        void scrollToBottom();
      } else if (!atBottom) {
        unread += added;
      }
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
    const target = Math.max(0, (tops[index] ?? 0) - 8);
    scroller.scrollTop = target;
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
  {#if hasMore}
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
  {#if turnList.length >= 2}
    <nav class="wx-transcript-turns" aria-label="对话历史导航">
      {#each turnList as turn (turn.turn)}
        <button
          type="button"
          class="wx-transcript-turn"
          class:is-active={activeTurn === turn.turn}
          aria-current={activeTurn === turn.turn ? "true" : undefined}
          aria-label={`跳到第 ${turn.turn} 轮`}
          title={turn.prompt || turn.response || `第 ${turn.turn} 轮`}
          onclick={() => jumpToTurn(turn.turn)}
        ></button>
      {/each}
    </nav>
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
            data-transcript-turn={message.turn}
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
            {#if message.reasoning !== undefined && message.reasoning.trim() !== ""}
              <details class="wx-transcript-process">
                <summary>思考过程</summary>
                <Markdown
                  content={message.reasoning}
                  messageId={message.id}
                  onCopy={(text) => handleCopy(text, message.id)}
                  onDownload={(text, filename) => handleDownload(text, filename, message.id)}
                />
              </details>
            {/if}
            {#if message.toolCalls !== undefined && message.toolCalls.length > 0}
              <details class="wx-transcript-process">
                <summary>工具调用（{message.toolCalls.length}）</summary>
                {#each message.toolCalls as call, index (`${call.name}-${index}`)}
                  <div class="wx-transcript-tool">
                    <strong>{call.name}</strong>
                    {#if call.arguments !== ""}<pre>{call.arguments}</pre>{/if}
                  </div>
                {/each}
              </details>
            {/if}
            <Markdown
              content={message.content}
              messageId={message.id}
              messageIndex={message.sourceIndex}
              streaming={message.status === "streaming"}
              onCopy={(text) => handleCopy(text, message.id)}
              onDownload={(text, filename) => handleDownload(text, filename, message.id)}
            />
            {#if message.producedFiles !== undefined && message.producedFiles.length > 0}
              <div class="wx-transcript-files" aria-label="产出文件">
                <span>改动文件 {message.producedFiles.length} 个</span>
                {#each message.producedFiles as file (file.path)}
                  <button
                    type="button"
                    class="wx-transcript-file"
                    aria-label={`打开产出文件 ${file.name}`}
                    title={file.path}
                    onclick={() =>
                      actions.attachmentOpen?.({
                        name: file.name,
                        filePath: file.path,
                        mime: "",
                        kind: "file",
                        size: 0,
                      })}
                  >{file.name}</button>
                {/each}
              </div>
            {/if}
            {#if message.attachments !== undefined && message.attachments.length > 0}
              <div class="wx-transcript-attachments" aria-label="消息附件">
                {#each message.attachments as attachment (attachment.path || attachment.name)}
                  <button
                    type="button"
                    class="wx-transcript-attachment"
                    aria-label={`查看附件 ${attachment.name}`}
                    onclick={() =>
                      actions.attachmentOpen?.({
                        name: attachment.name,
                        filePath: attachment.path,
                        mime: attachment.mime,
                        kind: attachment.kind,
                        size: attachment.size,
                      })}
                  >
                    {attachment.kind === "image" || attachment.mime.startsWith("image/")
                      ? "图片"
                      : "文件"} · {attachment.name}
                  </button>
                {/each}
              </div>
            {/if}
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
  .wx-transcript-more { align-self: center; margin: 4px 0; padding: 4px 10px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 999px; background: var(--wx-color-surface, #fff); color: var(--wx-color-primary, #2563eb); cursor: pointer; font-size: var(--wx-font-size-xs, 12px); }
  .wx-transcript-more:disabled { opacity: 0.6; cursor: default; }
  .wx-transcript-turns { position: absolute; top: 12px; right: 4px; bottom: 12px; z-index: 1; display: flex; flex-direction: column; align-items: center; gap: 4px; overflow-y: auto; padding: 4px; border-radius: 999px; background: color-mix(in srgb, var(--wx-color-surface, #ffffff) 80%, transparent); }
  .wx-transcript-turn { width: 10px; height: 16px; flex: 0 0 auto; padding: 0; border: 0; border-radius: 999px; background: var(--wx-color-border, #e5e7eb); cursor: pointer; }
  .wx-transcript-turn.is-active { background: var(--wx-color-primary, #2563eb); }
  .wx-transcript-viewport { overflow-y: auto; overscroll-behavior: contain; }
  .wx-transcript-state { padding: 24px; text-align: center; color: var(--wx-color-muted, #64748b); }
  .wx-transcript-error { display: flex; gap: 8px; align-items: center; padding: 8px 12px; color: var(--wx-color-danger, #b91c1c); }
  .wx-transcript-error button, .wx-transcript-unread, .wx-transcript-meta button {
    border: 0; background: transparent; color: var(--wx-color-primary, #2563eb); cursor: pointer;
  }
  .wx-transcript-message { padding: 10px 12px; border-bottom: 1px solid var(--wx-color-border, #e5e7eb); }
  .wx-transcript-process { margin: 4px 0; padding-left: 8px; border-left: 2px solid var(--wx-color-border, #e5e7eb); }
  .wx-transcript-process summary { cursor: pointer; color: var(--wx-color-muted, #64748b); font-size: var(--wx-font-size-xs, 12px); }
  .wx-transcript-tool { margin-top: 4px; font-size: var(--wx-font-size-xs, 12px); }
  .wx-transcript-tool pre { margin: 2px 0; white-space: pre-wrap; word-break: break-word; }
  .wx-transcript-files { display: flex; flex-wrap: wrap; align-items: center; gap: 4px; margin-top: 6px; font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); }
  .wx-transcript-file { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; padding: 2px 6px; background: var(--wx-color-surface, #fff); color: var(--wx-color-primary, #2563eb); cursor: pointer; font-size: var(--wx-font-size-xs, 12px); }
  .wx-transcript-attachments { display: flex; flex-wrap: wrap; gap: 4px; margin-top: 6px; }
  .wx-transcript-attachment { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; padding: 2px 6px; background: var(--wx-color-surface, #fff); color: var(--wx-color-primary, #2563eb); cursor: pointer; font-size: var(--wx-font-size-xs, 12px); }
  .wx-transcript-message.is-error { border-left: 3px solid var(--wx-color-danger, #b91c1c); }
  .wx-transcript-meta { display: flex; justify-content: space-between; font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); }
  .wx-transcript-cursor { color: var(--wx-color-primary, #2563eb); }
  .wx-transcript-unread {
    position: sticky; bottom: 8px; align-self: center; padding: 4px 10px; border-radius: 999px;
    border: 1px solid var(--wx-color-border, #e5e7eb); background: var(--wx-color-surface, #ffffff);
  }
</style>
