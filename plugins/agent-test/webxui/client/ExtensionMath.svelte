<script lang="ts">
  import { getExtensionBridge } from "./extensions/bridge.mjs";

  let {
    code = "",
    display = false,
    messageId = "",
    messageIndex = undefined,
    streaming = false,
  }: {
    code?: string;
    display?: boolean;
    messageId?: string;
    messageIndex?: number;
    streaming?: boolean;
  } = $props();
  let container = $state<HTMLSpanElement>();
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
    code;
    display;
    messageId;
    messageIndex;
    streaming;
    revision;
    const token = ++renderToken;
    node = null;
    const bridge = getExtensionBridge();
    if (bridge === null) return;
    const abort = new AbortController();
    void bridge
      .renderMath(
        { code, display },
        {
          signal: abort.signal,
          messageId,
          sourceMessageIndex: Number.isInteger(messageIndex) ? messageIndex : -1,
          readOnly: streaming,
        },
      )
      .then((result) => {
        if (token !== renderToken || abort.signal.aborted) return;
        node = result instanceof Node ? result : null;
      })
      .catch((error: unknown) => {
        if (token === renderToken) {
          node = null;
          console.warn("扩展公式渲染失败", error);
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

<span class="wx-math-extension" data-display={display ? "true" : "false"}>
  <span class="wx-math-node" bind:this={container} hidden={node === null}></span>
  {#if node === null}<span class="wx-math-raw">{code}</span>{/if}
</span>
