<script lang="ts">
  import { fetchWithTimeout } from "../../shared/http";
  import type { JsonValue } from "../../shared/json";
  import AudioPlayer from "../AudioPlayer.svelte";
  import { fileRefOf } from "../flow-output-file";
  import Image from "../Image.svelte";
  import Markdown from "./Markdown.svelte";
  import RecursiveOutput from "./FlowOutputValue.svelte";
  import Video from "../Video.svelte";

  interface Props {
    readonly schema: unknown;
    readonly value: JsonValue;
    readonly name?: string;
    readonly depth?: number;
  }

  let { schema, value, name = "", depth = 0 }: Props = $props();

  const record = $derived(
    typeof schema === "object" && schema !== null && !Array.isArray(schema)
      ? (schema as Record<string, unknown>)
      : null,
  );
  const label = $derived(
    (record !== null && typeof record["title"] === "string" ? record["title"].trim() : "") || name,
  );
  const description = $derived(
    record !== null && typeof record["description"] === "string" ? record["description"].trim() : "",
  );
  const file = $derived(fileRefOf(value, schema));
  const properties = $derived(
    record !== null &&
      typeof record["properties"] === "object" &&
      record["properties"] !== null &&
      !Array.isArray(record["properties"])
      ? (record["properties"] as Record<string, unknown>)
      : null,
  );
  const itemsSchema = $derived(record !== null ? record["items"] ?? null : null);

  let textContent = $state<string | null>(null);
  let textError = $state<string | null>(null);

  $effect(() => {
    const active = file;
    if (active === null || active.kind !== "text" || active.src === null) {
      textContent = null;
      textError = null;
      return;
    }
    let cancelled = false;
    textContent = null;
    textError = null;
    void fetchWithTimeout(active.src, { credentials: "same-origin" })
      .then(async (response) => {
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        return response.text();
      })
      .then((text) => {
        if (!cancelled) textContent = text;
      })
      .catch((error: unknown) => {
        if (!cancelled) textError = error instanceof Error ? error.message : String(error);
      });
    return () => {
      cancelled = true;
    };
  });

</script>

{#if file !== null}
  <div class="wx-output-file" data-output-file={file.kind} data-file-name={file.name}>
    <div class="wx-output-file-head">
      <span class="wx-output-file-name">{file.name}</span>
      {#if file.download !== null}
        <a class="wx-output-download" href={file.download} download={file.name} target="_blank" rel="noopener noreferrer">
          下载
        </a>
      {:else}
        <span class="wx-output-file-meta">只读路径</span>
      {/if}
    </div>
    {#if file.kind === "text"}
      {#if textContent !== null}
        <Markdown source={textContent} />
      {:else if textError !== null}
        <p class="wx-output-file-meta">文本读取失败：{textError}</p>
      {:else if file.src === null}
        <p class="wx-output-file-meta">{String(value)}</p>
      {:else}
        <p class="wx-output-file-meta">正在读取文本…</p>
      {/if}
    {:else if file.kind === "image"}
      {#if file.src !== null}
        <Image src={file.src} alt={file.name} fit="contain" height={220} />
      {:else}
        <p class="wx-output-file-meta">图片路径无法在浏览器预览</p>
      {/if}
    {:else if file.kind === "audio"}
      {#if file.src !== null}
        <AudioPlayer src={file.src} />
      {:else}
        <p class="wx-output-file-meta">音频路径无法在浏览器播放</p>
      {/if}
    {:else if file.kind === "video"}
      {#if file.src !== null}
        <Video src={file.src} />
      {:else}
        <p class="wx-output-file-meta">视频路径无法在浏览器播放</p>
      {/if}
    {:else}
      <p class="wx-output-file-meta">文件（{typeof value === "string" ? value : file.name}）</p>
    {/if}
  </div>
{:else if Array.isArray(value) || (record !== null && record["type"] === "array")}
  <div class="wx-output-field" data-output-field={name} data-depth={depth}>
    {#if label !== ""}
      <div class="wx-output-label">{label}</div>
    {/if}
    {#if description !== ""}<p class="wx-output-desc">{description}</p>{/if}
    {#if Array.isArray(value) && value.length > 0}
      <ol class="wx-output-list">
        {#each value as item, index (index)}
          <li>
            <RecursiveOutput schema={itemsSchema} value={item as JsonValue} name={`${label || name} ${index + 1}`} depth={depth + 1} />
          </li>
        {/each}
      </ol>
    {:else}
      <p class="wx-output-empty">（空列表）</p>
    {/if}
  </div>
{:else if typeof value === "object" && value !== null && !Array.isArray(value)}
  <fieldset class="wx-output-group" data-output-field={name} data-depth={depth}>
    {#if label !== ""}<legend>{label}</legend>{/if}
    {#if description !== ""}<p class="wx-output-desc">{description}</p>{/if}
    {#if properties !== null}
      {#each Object.entries(properties) as [key, propSchema] (key)}
        <RecursiveOutput schema={propSchema} value={(value as Record<string, JsonValue>)[key] ?? null} name={key} depth={depth + 1} />
      {/each}
    {:else}
      {#each Object.entries(value) as [key, item] (key)}
        <RecursiveOutput schema={null} value={item as JsonValue} name={key} depth={depth + 1} />
      {/each}
    {/if}
  </fieldset>
{:else if typeof value === "string"}
  <div class="wx-output-field" data-output-field={name} data-depth={depth}>
    {#if label !== ""}<div class="wx-output-label">{label}</div>{/if}
    {#if description !== ""}<p class="wx-output-desc">{description}</p>{/if}
    <Markdown source={value} />
  </div>
{:else if value === null || value === undefined}
  <div class="wx-output-field" data-output-field={name} data-depth={depth}>
    {#if label !== ""}<div class="wx-output-label">{label}</div>{/if}
    <p class="wx-output-empty">—</p>
  </div>
{:else}
  <div class="wx-output-field" data-output-field={name} data-depth={depth}>
    {#if label !== ""}<div class="wx-output-label">{label}</div>{/if}
    <code class="wx-output-scalar">{String(value)}</code>
  </div>
{/if}

<style>
  .wx-output-field,
  .wx-output-group,
  .wx-output-file {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
  }
  .wx-output-group {
    margin: 0;
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
  }
  .wx-output-group legend {
    padding: 0 var(--wx-space-1);
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-semibold);
  }
  .wx-output-label {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    font-weight: var(--wx-font-weight-medium);
  }
  .wx-output-desc,
  .wx-output-empty,
  .wx-output-file-meta {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }
  .wx-output-list {
    margin: 0;
    padding-left: var(--wx-space-4);
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
  }
  .wx-output-scalar {
    align-self: flex-start;
    padding: 0 var(--wx-space-1);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-sm);
  }
  .wx-output-file {
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }
  .wx-output-file-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
  }
  .wx-output-file-name {
    min-width: 0;
    overflow-wrap: anywhere;
    font-size: var(--wx-font-size-sm);
  }
  .wx-output-download {
    flex: none;
    color: var(--wx-color-primary);
    font-size: var(--wx-font-size-xs);
  }
</style>
