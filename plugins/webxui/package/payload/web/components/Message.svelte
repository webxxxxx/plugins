<script lang="ts">
  import type { Snippet } from "svelte";
  import { accessibilityAttributes } from "./accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import Markdown from "./internal/Markdown.svelte";
  import ProcessGroup from "./ProcessGroup.svelte";
  import ToolCall from "./ToolCall.svelte";
  import TurnStats from "./TurnStats.svelte";
  import Reasoning from "./Reasoning.svelte";
  import StreamingElapsed from "./StreamingElapsed.svelte";
  import { copyText } from "./conversation/clipboard";
  import { normalizeTranscriptMessages } from "./conversation/transcript-data";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    message,
    messageIndex,
    header,
    footer,
    actionsSlot,
    hasHeaderSlot = header !== undefined,
    hasFooterSlot = footer !== undefined,
    hasActionsSlot = actionsSlot !== undefined,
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
    message?: unknown;
    messageIndex?: number;
    header?: Snippet;
    footer?: Snippet;
    actionsSlot?: Snippet;
    hasHeaderSlot?: boolean;
    hasFooterSlot?: boolean;
    hasActionsSlot?: boolean;
    actions?: Record<string, Handler>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const view = $derived(normalizeTranscriptMessages([message ?? {}])[0]!);
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  function handleCopy(): void {
    if (view.content === "") return;
    void copyText(view.content);
    actions.copy?.({ text: view.content, messageId: view.id });
  }

  function openFile(name: string, filePath: string, mime: string, kind: string, size: number): void {
    actions.attachmentOpen?.({ name, filePath, mime, kind, size, messageId: view.id });
  }
</script>

<article
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-message"
  data-role={view.role}
  data-status={view.status}
  aria-label={`${view.role === "" ? "assistant" : view.role} 消息 ${view.id}`}
  style={inlineStyle}
>
  {#if hasHeaderSlot && header !== undefined}
    {@render header()}
  {:else}
    <header class="wx-message-header">
      <span class="wx-message-role">{view.role === "" ? "assistant" : view.role}</span>
    </header>
  {/if}
  {#if view.process !== undefined}
    <ProcessGroup processView={view.process} />
  {/if}
  {#if view.process === undefined && view.reasoning !== undefined}
    <Reasoning text={view.reasoning} streaming={view.status === "streaming"} />
  {/if}
  {#if view.process === undefined && view.toolCalls !== undefined}
    <div class="wx-message-tools" aria-label="工具调用">
      {#each view.toolCalls as call, index (`${call.name}-${index}`)}
        <ToolCall name={call.name} arguments={call.arguments} />
      {/each}
    </div>
  {/if}
  <div class="wx-message-content">
    <Markdown
      content={view.content}
      messageId={view.id}
      messageIndex={messageIndex ?? view.sourceIndex}
      streaming={view.status === "streaming"}
      {actions}
    />
    {#if view.status === "streaming"}
      <StreamingElapsed startedAt={view.startedAt} />
    {/if}
  </div>
  {#if view.producedFiles !== undefined}
    <div class="wx-message-files" aria-label="产出文件">
      {#each view.producedFiles as file (file.path)}
        <button
          type="button"
          class="wx-message-file"
          aria-label={`打开产出文件 ${file.name}`}
          title={file.path}
          onclick={() => openFile(file.name, file.path, "", "file", 0)}
        >{file.name}</button>
      {/each}
    </div>
  {/if}
  {#if view.attachments !== undefined}
    <div class="wx-message-files" aria-label="消息附件">
      {#each view.attachments as attachment (attachment.path || attachment.name)}
        <button
          type="button"
          class="wx-message-file"
          aria-label={`查看附件 ${attachment.name}`}
          onclick={() =>
            openFile(
              attachment.name,
              attachment.path,
              attachment.mime,
              attachment.kind,
              attachment.size,
            )}
        >{attachment.name}</button>
      {/each}
    </div>
  {/if}
  {#if view.stats !== undefined}
    <TurnStats stats={view.stats} />
  {/if}
  {#if hasFooterSlot && footer !== undefined}
    {@render footer()}
  {/if}
  {#if hasActionsSlot || (actions.copy !== undefined && view.role === "user" && view.content !== "") || (view.status === "error" && actions.retry !== undefined)}
    <footer class="wx-message-actions">
      {#if hasActionsSlot && actionsSlot !== undefined}
        {@render actionsSlot()}
      {:else}
        {#if actions.copy !== undefined && view.role === "user" && view.content !== ""}
          <button
            type="button"
            data-message-copy
            class="wx-message-copy"
            onclick={handleCopy}
            aria-label={`复制消息 ${view.id}`}
            title="复制"
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M9 9h11v11H9zM5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1" />
            </svg>
          </button>
        {/if}
        {#if view.status === "error" && actions.retry !== undefined}
          <button type="button" data-message-retry onclick={() => actions.retry?.({ messageId: view.id })} aria-label={`重试消息 ${view.id}`}>重试</button>
        {/if}
      {/if}
    </footer>
  {/if}
</article>

<style>
  .wx-message {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
    padding: var(--wx-space-2) var(--wx-space-3);
    border-bottom: 1px solid var(--wx-color-border);
  }

  .wx-message[data-status="error"] {
    border-left: 3px solid var(--wx-color-danger);
  }

  .wx-message-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
    color: var(--wx-color-muted);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
  }

  .wx-message-role {
    text-transform: lowercase;
  }

  .wx-message-tools,
  .wx-message-files {
    display: flex;
    flex-wrap: wrap;
    gap: var(--wx-space-2);
  }

  .wx-message-content {
    min-width: 0;
  }

  .wx-message-file,
  .wx-message-actions button {
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-primary);
    cursor: pointer;
    font: inherit;
    font-size: var(--wx-font-size-xs);
    padding: var(--wx-space-1) var(--wx-space-2);
  }

  .wx-message-actions {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
  }

  .wx-message-actions button {
    border: 0;
    background: transparent;
  }

  .wx-message-actions .wx-message-copy {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border-radius: var(--wx-radius-1);
    color: var(--wx-color-muted);
  }

  .wx-message-actions .wx-message-copy:hover {
    background: var(--wx-color-surface-2);
    color: var(--wx-color-primary);
  }

  .wx-message-copy svg {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
