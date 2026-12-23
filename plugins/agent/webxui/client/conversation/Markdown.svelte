<script lang="ts">
  import { MarkdownStreamParser } from "./markdown";
  import { contentRenderers, type ContentRendererRegistry } from "./content-registry";
  import CodeBlock from "./CodeBlock.svelte";

  let {
    content = "",
    messageId = "",
    registry = contentRenderers,
    onCopy = () => {},
    onDownload = () => {},
  }: {
    content?: string;
    messageId?: string;
    registry?: ContentRendererRegistry;
    onCopy?: (text: string) => void;
    onDownload?: (text: string, filename: string) => void;
  } = $props();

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

<div class="wx-markdown">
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
    {:else if block.type === "code"}
      {@const renderer = registry.resolve(block, messageId)}
      {#if renderer !== undefined}
        {@const Renderer = renderer.component}
        <Renderer
          language={block.language}
          code={block.code}
          {messageId}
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

<style>
  .wx-markdown { overflow-wrap: anywhere; line-height: 1.6; }
  .wx-markdown :global(p) { margin: 0 0 8px; }
  .wx-markdown :global(ul), .wx-markdown :global(ol) { margin: 0 0 8px; padding-left: 22px; }
  .wx-markdown :global(blockquote) { margin: 0 0 8px; padding-left: 10px; border-left: 3px solid var(--wx-color-border, #e5e7eb); color: var(--wx-color-muted, #64748b); }
  .wx-markdown :global(code) { font-family: var(--wx-font-mono, monospace); font-size: 0.92em; }
  .wx-markdown :global(a) { color: var(--wx-color-primary, #2563eb); }
  .wx-markdown :global(hr) { border: 0; border-top: 1px solid var(--wx-color-border, #e5e7eb); margin: 10px 0; }
</style>
