<script lang="ts">
  import { untrack } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import CodeBlock from "./CodeBlock.svelte";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import {
    MarkdownStreamParser,
    type MarkdownBlock,
    type MarkdownCodeBlock,
    type MarkdownSpan,
  } from "./markdown";
  import { copyText, downloadText } from "./conversation/clipboard";
  import { getContentRenderersService } from "./conversation/services";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    content,
    source = "",
    messageId = "",
    messageIndex,
    streaming = false,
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
    actions = {},
    ...rest
  }: {
    content?: string;
    source?: string;
    messageId?: string;
    messageIndex?: number;
    streaming?: boolean;
    style?: unknown;
    a11y?: unknown;
    actions?: Record<string, Handler>;
  } & BoxProps & FlexItemProps = $props();

  const contentText = $derived(content ?? source);
  const contentRenderers = getContentRenderersService();
  let revision = $state(0);
  let rootElement = $state<HTMLDivElement>();

  $effect(() => {
    if (contentRenderers === undefined) return;
    return contentRenderers.subscribe(() => {
      revision += 1;
    });
  });

  const initialContent = untrack(() => contentText);
  let parser = new MarkdownStreamParser();
  parser.push(initialContent);
  let lastContent = initialContent;
  let blocks = $state<MarkdownBlock[]>(parser.current());

  $effect.pre(() => {
    const next = contentText;
    if (next === lastContent) return;
    if (next.startsWith(lastContent)) {
      parser.push(next.slice(lastContent.length));
    } else {
      parser = new MarkdownStreamParser();
      parser.push(next);
    }
    lastContent = next;
    blocks = [...parser.current()];
  });

  const mathRenderer = $derived.by(() => {
    revision;
    return contentRenderers?.resolveMathRenderer();
  });

  $effect(() => {
    const root = rootElement;
    const currentContent = contentText;
    const currentMessageId = messageId;
    const currentMessageIndex = messageIndex;
    const currentStreaming = streaming;
    revision;
    if (root === undefined || currentStreaming) return;
    const cleanups = (contentRenderers?.listMarkdownEnhancers() ?? []).map((enhancer) => {
      try {
        return enhancer.enhance(root, {
          root,
          content: currentContent,
          messageId: currentMessageId,
          ...(currentMessageIndex === undefined ? {} : { messageIndex: currentMessageIndex }),
          streaming: currentStreaming,
        });
      } catch (error) {
        console.warn(`Markdown 增强 ${enhancer.id} 失败`, error);
        return undefined;
      }
    });
    return () => {
      for (const cleanup of cleanups) {
        if (typeof cleanup === "function") cleanup();
      }
    };
  });

  function handleCopy(text: string, filename?: string): void {
    if (filename === undefined) void copyText(text);
    else downloadText(text, filename);
    actions.copy?.({ text, messageId });
  }

  function handleDownload(text: string, filename: string): void {
    downloadText(text, filename);
    actions.download?.({ text, filename, messageId });
  }

  function filenameFor(language: string): string {
    const extension = language === "" ? "txt" : language.replace(/[^a-z0-9]/gi, "") || "txt";
    return `snippet.${extension}`;
  }

  function resolveRenderer(block: MarkdownCodeBlock): ReturnType<NonNullable<typeof contentRenderers>["resolveRenderer"]> {
    revision;
    return contentRenderers?.resolveRenderer(block, messageId);
  }

</script>

{#snippet spans(items: readonly MarkdownSpan[])}
  {#each items as span, spanIndex (spanIndex)}
    {#if span.kind === "break"}
      <br />
    {:else if span.kind === "code"}
      <code>{span.text}</code>
    {:else if span.kind === "math"}
      {#if mathRenderer !== undefined}
        {@const Math = mathRenderer.component}
        <Math
          code={span.text}
          display={span.display === true}
          {messageId}
          {messageIndex}
          {streaming}
        />
      {:else}
        <span class="wx-math-raw">{span.text}</span>
      {/if}
    {:else if span.kind === "link" && span.href !== undefined}
      <a href={span.href} target="_blank" rel="noopener noreferrer">{span.text}</a>
    {:else if span.bold}
      <strong>{span.text}</strong>
    {:else if span.italic}
      <em>{span.text}</em>
    {:else}
      {span.text}
    {/if}
  {/each}
{/snippet}

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-markdown"
  style={joinDeclarations(
    styleDeclarationsOf(style),
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
>
  <div class="wx-markdown-body" bind:this={rootElement}>
    {#each blocks as block, blockIndex (blockIndex)}
      {#if block.type === "paragraph"}
        <p>{@render spans(block.spans)}</p>
      {:else if block.type === "heading"}
        <svelte:element this={`h${Math.min(6, Math.max(1, block.level))}`}>{@render spans(block.spans)}</svelte:element>
      {:else if block.type === "quote"}
        <blockquote>{@render spans(block.spans)}</blockquote>
      {:else if block.type === "list"}
        <svelte:element this={block.ordered ? "ol" : "ul"}>
          {#each block.items as item, itemIndex (itemIndex)}
            <li>{@render spans(item)}</li>
          {/each}
        </svelte:element>
      {:else if block.type === "table"}
        <table>
          <thead>
            <tr>
              {#each block.header as cell, headerIndex (headerIndex)}
                <th>{@render spans(cell)}</th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each block.rows as row, rowIndex (rowIndex)}
              <tr>
                {#each row as cell, cellIndex (cellIndex)}
                  <td>{@render spans(cell)}</td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      {:else if block.type === "hr"}
        <hr />
      {:else if block.type === "math"}
        {#if mathRenderer !== undefined}
          {@const Math = mathRenderer.component}
          <div class="wx-math-block">
            <Math code={block.code} display={block.display} {messageId} {messageIndex} {streaming} />
          </div>
        {:else}
          <pre class="wx-math-raw">{block.code}</pre>
        {/if}
      {:else if block.type === "code"}
        {@const renderer = resolveRenderer(block)}
        {#if renderer !== undefined}
          {@const Renderer = renderer.component}
          <Renderer
            language={block.language}
            code={block.code}
            {messageId}
            {messageIndex}
            {streaming}
            closed={block.closed}
            onCopy={(text: string) => handleCopy(text)}
            onDownload={(text: string, filename: string) => handleDownload(text, filename)}
          />
        {:else}
          <CodeBlock
            language={block.language}
            code={block.code}
            {messageId}
            actions={{
              copy: (payload) => handleCopy(String(payload?.["text"] ?? block.code)),
              download: (payload) =>
                handleDownload(
                  String(payload?.["text"] ?? block.code),
                  String(payload?.["filename"] ?? filenameFor(block.language)),
                ),
            }}
          />
        {/if}
      {/if}
    {/each}
  </div>
</div>

<style>
  .wx-markdown {
    min-width: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    line-height: 1.65;
    overflow-wrap: anywhere;
  }

  .wx-markdown-body :global(h1),
  .wx-markdown-body :global(h2),
  .wx-markdown-body :global(h3),
  .wx-markdown-body :global(h4),
  .wx-markdown-body :global(h5),
  .wx-markdown-body :global(h6) {
    margin: 1em 0 0.4em;
    line-height: 1.3;
  }

  .wx-markdown-body :global(h1) { font-size: 1.6em; }
  .wx-markdown-body :global(h2) { font-size: 1.35em; }
  .wx-markdown-body :global(p) { margin: 0.6em 0; }
  .wx-markdown-body :global(ul),
  .wx-markdown-body :global(ol) { margin: 0.6em 0; padding-left: 1.4em; }
  .wx-markdown-body :global(blockquote) {
    margin: 0.6em 0;
    padding-left: var(--wx-space-2);
    border-left: 3px solid var(--wx-color-border);
    color: var(--wx-color-muted);
  }
  .wx-markdown-body :global(a) { color: var(--wx-color-primary); }
  .wx-markdown-body :global(hr) { border: 0; border-top: 1px solid var(--wx-color-border); margin: 0.8em 0; }
  .wx-markdown-body :global(code) {
    padding: 0.1em 0.3em;
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
    font-family: var(--wx-font-mono);
    font-size: 0.92em;
  }
  .wx-markdown-body :global(pre code) { padding: 0; background: transparent; }
  .wx-markdown-body :global(table) {
    width: 100%;
    margin: 0.8em 0;
    border-collapse: collapse;
    font-size: var(--wx-font-size-xs);
  }
  .wx-markdown-body :global(th),
  .wx-markdown-body :global(td) {
    padding: var(--wx-space-1) var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    text-align: left;
  }
  .wx-markdown-body :global(th) { background: var(--wx-color-surface-2); }
  .wx-math-raw { margin: 0.5em 0; font-family: var(--wx-font-mono); white-space: pre-wrap; }
</style>
