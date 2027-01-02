/** 插件 UI 入口加载：换取短期 token 并校验返回地址。 */
import { createHttpClient } from "../../../shared/http";
import { isRecord } from "../../../shared/json";

export function sameOriginPluginUiUrl(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const url = raw.trim();
  if (url === "") return null;
  if (url.startsWith("/plugin-ui/")) return url;
  if (/^https?:\/\//i.test(url)) return url;
  return null;
}

export async function loadPluginUiUrl(pluginId: string): Promise<string> {
  const id = pluginId.trim();
  if (id === "") throw new Error("缺少插件 id");
  const client = createHttpClient();
  const payload = await client.request(
    `/api/v1/plugins/${encodeURIComponent(id)}/ui-token`,
    { method: "POST" },
  );
  const url = isRecord(payload) ? sameOriginPluginUiUrl(payload["url"]) : null;
  if (url === null) throw new Error("宿主没有返回插件 UI 地址");
  return url;
}
