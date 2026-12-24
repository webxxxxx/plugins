<script lang="ts">
  import { CodeBlock } from "@webxxxxx/webxui/conversation";
  import { getExtensionBridge } from "./extensions/bridge.mjs";

  let {
    language = "",
    code = "",
    messageId = "",
    messageIndex = undefined,
    streaming = false,
    closed = true,
    onCopy = (_text: string) => {},
    onDownload = (_text: string, _filename: string) => {},
  }: {
    language?: string;
    code?: string;
    messageId?: string;
    messageIndex?: number;
    streaming?: boolean;
    closed?: boolean;
    onCopy?: (text: string) => void;
    onDownload?: (text: string, filename: string) => void;
  } = $props();
  let container = $state<HTMLDivElement>();
  let node = $state<Node | null>(null);
  let revision = $state(0);
  let renderToken = 0;

  $effect(() => {
    const bridge = getExtensionBridge();
    if (bridge === null) return;
    return bridge.subscribe(() => {
      revision = bridge.revision;
    });
  });

  $effect(() => {
    language;
    code;
    messageId;
    messageIndex;
    streaming;
    closed;
    revision;
    const token = ++renderToken;
    node = null;
    if (closed === false) return;
    const bridge = getExtensionBridge();
    if (bridge === null) return;
    const abort = new AbortController();
    void bridge
      .renderFence(
        { lang: language, code },
        {
          signal: abort.signal,
          messageId,
          sourceMessageIndex: Number.isInteger(messageIndex) ? messageIndex : -1,
          ...(streaming ? { readOnly: true } : {}),
          root: container,
        },
      )
      .then((result) => {
        if (token !== renderToken || abort.signal.aborted) return;
        node = result instanceof Node ? result : null;
      })
      .catch((error: unknown) => {
        if (token === renderToken) {
          node = null;
          console.warn("扩展围栏渲染失败", error);
        }
      });
    return () => {
      abort.abort();
    };
  });

  $effect(() => {
    if (container === undefined) return;
    container.replaceChildren();
    if (node !== null) container.append(node);
  });
</script>

<div class="wx-extension-fence" data-language={language}>
  <div class="wx-extension-node" bind:this={container} hidden={node === null}></div>
  {#if node === null}
    <CodeBlock {language} {code} {messageId} {onCopy} {onDownload} />
  {/if}
</div>
