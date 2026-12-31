import { getServiceScope } from "../../service/context";
import type { CompletionProvidersService } from "../../service/completion-providers";
import type { ContentRenderersService } from "../../service/content-renderers/types";
import type { InteractionsService } from "../../service/interactions/types";
import { isRecord } from "../../shared/json";

function readService<T>(name: string, predicate: (service: unknown) => boolean): T | undefined {
  let scope: ReturnType<typeof getServiceScope>;
  try {
    scope = getServiceScope();
  } catch {
    // AOT SSR 当前没有服务内核上下文；基础组件应退回内置 fallback。
    return undefined;
  }
  if (scope === undefined) return undefined;
  const service: unknown = scope.get(name);
  return isRecord(service) && predicate(service) ? (service as unknown as T) : undefined;
}

/** 读取当前页面/预览 scope 的 contentRenderers 服务；没有服务时组件走内置 fallback。 */
export function getContentRenderersService(): ContentRenderersService | undefined {
  return readService<ContentRenderersService>(
    "contentRenderers",
    (service) => typeof (service as { resolveRenderer?: unknown }).resolveRenderer === "function",
  );
}

/** 读取当前页面/预览 scope 的 interactions 服务；没有服务时使用内置问答 UI。 */
export function getInteractionsService(): InteractionsService | undefined {
  return readService<InteractionsService>(
    "interactions",
    (service) => typeof (service as { resolveProvider?: unknown }).resolveProvider === "function",
  );
}

/** 读取当前页面/预览 scope 的 completionProviders 服务；缺失时 Composer 用进程内 fallback。 */
export function getCompletionProvidersService(): CompletionProvidersService | undefined {
  return readService<CompletionProvidersService>(
    "completionProviders",
    (service) => typeof (service as { find?: unknown }).find === "function",
  );
}
