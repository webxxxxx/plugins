// 插件宿主桥到 #154 CapabilityTransport 的适配：页面级代码不直接写 RPC/SSE。
// pluginUI 由同目录 ../plugin-ui.mjs 提供；测试可注入 fake ui。

function parseResult(result) {
  if (result === null || typeof result !== "object") return result;
  if (result.isError === true) {
    throw new Error(result.text || "capability failed");
  }
  if (result.structuredContent !== null && result.structuredContent !== undefined) {
    return result.structuredContent;
  }
  const text = typeof result.text === "string" ? result.text : "";
  if (text === "") return null;
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

function abortError(signal) {
  return signal.reason instanceof Error ? signal.reason : new DOMException("已取消", "AbortError");
}

/** pluginUI → CapabilityTransport。request/blob 直通插件能力，subscribe 映射 SSE notifications/message。 */
export function createPluginUiTransport(ui, options = {}) {
  const timeoutMs = Number(options.timeoutMs ?? 30000);
  return {
    async request(capability, input, context) {
      if (context.signal?.aborted === true) throw abortError(context.signal);
      const raw = await ui.invokeResult(capability, input ?? {}, { timeoutMs });
      if (context.signal?.aborted === true) throw abortError(context.signal);
      return parseResult(raw);
    },
    async blob(capability, input, context) {
      return this.request(capability, input, context);
    },
    subscribe(_capability, _input, _context) {
      let listener = null;
      let errorListener = null;
      let closeListener = null;
      let connection = null;
      let closed = false;
      const start = () => {
        if (connection !== null || closed) return;
        connection = ui.subscribe({
          onMessage(method, params) {
            if (method !== "notifications/message" || listener === null) return;
            listener(params ?? {});
          },
          onReset() {
            if (listener !== null) listener({ type: "transport_reset" });
          },
          onError(error) {
            errorListener?.(error);
          },
          onClose() {
            closeListener?.();
          },
        });
      };
      return {
        onEvent(next) {
          listener = next;
          start();
          return () => {
            if (listener === next) listener = null;
          };
        },
        onError(next) {
          errorListener = next;
        },
        onClose(next) {
          closeListener = next;
        },
        cancel() {
          if (closed) return;
          closed = true;
          connection?.close();
          connection = null;
        },
      };
    },
  };
}

/** 测试/无 SSE 环境可注入不订阅的 transport；页面真实使用 createPluginUiTransport。 */
export function createPluginCapabilityTransport(ui, options = {}) {
  return createPluginUiTransport(ui, options);
}
