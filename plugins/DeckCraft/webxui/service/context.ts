import { getContext, setContext } from "svelte";
import type { EventMap, ServiceMap, ServiceScope } from "./service-scope";

/** 文档化的字符串 Svelte context key；基础组件与 pack 组件都从此读取当前 scope。 */
export const SERVICE_SCOPE_CONTEXT = "webxui:service-scope";

export function setServiceScope<
  Services extends object = ServiceMap,
  Events extends object = EventMap,
>(scope: ServiceScope<Services, Events>): void {
  setContext(SERVICE_SCOPE_CONTEXT, scope);
}

export function getServiceScope<
  Services extends object = ServiceMap,
  Events extends object = EventMap,
>(): ServiceScope<Services, Events> | undefined {
  return getContext<ServiceScope<Services, Events> | undefined>(SERVICE_SCOPE_CONTEXT);
}
