import { getServiceScope } from "../../service/context";
import type { HostService } from "../../service/host";
import type { PanelProvidersService } from "../../service/panel-providers";
import { isRecord } from "../../shared/json";

function readService<T>(name: string, predicate: (service: unknown) => boolean): T | undefined {
  let scope: ReturnType<typeof getServiceScope>;
  try {
    scope = getServiceScope();
  } catch {
    // AOT SSR 当前没有服务内核上下文；基础组件退回空状态。
    return undefined;
  }
  if (scope === undefined) return undefined;
  const service: unknown = scope.get(name);
  return isRecord(service) && predicate(service) ? (service as unknown as T) : undefined;
}

export function getHostService(): HostService | undefined {
  return readService<HostService>(
    "host",
    (service) => typeof (service as { resolvePanel?: unknown }).resolvePanel === "function",
  );
}

export function getPanelProvidersService(): PanelProvidersService | undefined {
  return readService<PanelProvidersService>(
    "panelProviders",
    (service) =>
      typeof (service as { active?: unknown }).active === "function" &&
      typeof (service as { subscribe?: unknown }).subscribe === "function",
  );
}
