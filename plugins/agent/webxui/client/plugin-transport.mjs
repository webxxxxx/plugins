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
      const raw = await ui.invokeResult(capability, input ?? {}, {
        timeoutMs,
        ...(context.signal === undefined ? {} : { signal: context.signal }),
      });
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
            // EventSource 自动带 Last-Event-ID 重连；重连后刷新权威状态。
            if (listener !== null) listener({ type: "transport_reset" });
          },
          onError(error) {
            // 暂态断线由 EventSource 自动重连；仅在流被显式取消后上报错误。
            if (closed) errorListener?.(error);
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
          closeListener?.();
        },
      };
    },
  };
}
