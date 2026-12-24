<script lang="ts">
  import { MarkdownStreamParser } from "./markdown";
  import {
    contentRenderers,
    markdownEnhancers,
    mathRenderers,
    type ContentRendererRegistry,
    type MathRendererRegistry,
  } from "./content-registry";
  import CodeBlock from "./CodeBlock.svelte";

  let {
    content = "",
    messageId = "",
    messageIndex = undefined,
    streaming = false,
    registry = contentRenderers,
    mathRegistry = mathRenderers,
    onCopy = () => {},
    onDownload = () => {},
  }: {
    content?: string;
    messageId?: string;
    messageIndex?: number;
    streaming?: boolean;
    registry?: ContentRendererRegistry;
    mathRegistry?: MathRendererRegistry;
    onCopy?: (text: string) => void;
    onDownload?: (text: string, filename: string) => void;
  } = $props();
  const mathRenderer = $derived(mathRegistry.resolve());
  let rootElement = $state<HTMLDivElement>();
  let enhancerRevision = $state(markdownEnhancers.version);

  $effect(() => {
    const unsubscribe = markdownEnhancers.subscribe(() => {
      enhancerRevision = markdownEnhancers.version;
    });
    return unsubscribe;
  });

  $effect(() => {
    const root = rootElement;
    const currentContent = content;
    const currentMessageId = messageId;
    const currentMessageIndex = messageIndex;
    const currentStreaming = streaming;
    enhancerRevision;
    if (root === undefined || currentStreaming) return;
    const cleanups = markdownEnhancers.list().map((enhancer) => {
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

  let parser = new MarkdownStreamParser();
  parser.push(content);
  let lastContent = content;
  let blocks = $state(parser.current());

  $effect.pre(() => {
    const next = content;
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
</script>

{#snippet spans(items)}
  {#each items as span}
    {#if span.kind === "break"}
      <br />
    {:else if span.kind === "code"}
      <code>{span.text}</code>
    {:else if span.kind === "math"}
      {#if mathRenderer !== undefined}
        {@const MathRenderer = mathRenderer.component}
        <MathRenderer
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

{#key streaming ? enhancerRevision : `${enhancerRevision}:${content}`}
<div class="wx-markdown" bind:this={rootElement}>
  {#each blocks as block}
    {#if block.type === "paragraph"}
      <p>{@render spans(block.spans)}</p>
    {:else if block.type === "heading"}
      <svelte:element this={`h${Math.min(6, Math.max(1, block.level))}`}>{@render spans(block.spans)}</svelte:element>
    {:else if block.type === "quote"}
      <blockquote>{@render spans(block.spans)}</blockquote>
    {:else if block.type === "list"}
      <svelte:element this={block.ordered ? "ol" : "ul"}>
        {#each block.items as item}
          <li>{@render spans(item)}</li>
        {/each}
      </svelte:element>
    {:else if block.type === "hr"}
      <hr />
    {:else if block.type === "math"}
      {#if mathRenderer !== undefined}
        {@const MathRenderer = mathRenderer.component}
        <div class="wx-math-block">
          <MathRenderer
            code={block.code}
            display={block.display}
            {messageId}
            {messageIndex}
            {streaming}
          />
        </div>
      {:else}
        <pre class="wx-math-raw">{block.code}</pre>
      {/if}
    {:else if block.type === "code"}
      {@const renderer = registry.resolve(block, messageId)}
      {#if renderer !== undefined}
        {@const Renderer = renderer.component}
        <Renderer
          language={block.language}
          code={block.code}
          {messageId}
          {messageIndex}
          {streaming}
          closed={block.closed}
          onCopy={(text) => onCopy(text)}
          onDownload={(text, filename) => onDownload(text, filename)}
        />
      {:else}
        <CodeBlock
          language={block.language}
          code={block.code}
          {messageId}
          onCopy={(text) => onCopy(text)}
          onDownload={(text, filename) => onDownload(text, filename)}
        />
      {/if}
    {/if}
  {/each}
</div>
{/key}

<style>
  .wx-markdown { overflow-wrap: anywhere; line-height: 1.6; }
  .wx-markdown :global(p) { margin: 0 0 8px; }
  .wx-markdown :global(ul), .wx-markdown :global(ol) { margin: 0 0 8px; padding-left: 22px; }
  .wx-markdown :global(blockquote) { margin: 0 0 8px; padding-left: 10px; border-left: 3px solid var(--wx-color-border, #e5e7eb); color: var(--wx-color-muted, #64748b); }
  .wx-markdown :global(code) { font-family: var(--wx-font-mono, monospace); font-size: 0.92em; }
  .wx-markdown :global(a) { color: var(--wx-color-primary, #2563eb); }
  .wx-markdown :global(hr) { border: 0; border-top: 1px solid var(--wx-color-border, #e5e7eb); margin: 10px 0; }
</style>
