export interface PanelProtocol {
  buildPanelMessage: (
    type: string,
    snapshot?: Record<string, unknown>,
    permissions?: string[],
  ) => Record<string, unknown>;
  validatePanelMessage: (
    raw: unknown,
    permissions?: string[],
  ) => { ok: boolean; message?: unknown; error?: string };
  validatePanelToken: (
    data: unknown,
    pluginId: string,
    locationHref?: string,
  ) => { baseUrl: string; token: string; expiresIn: number };
  resolvePanelEntryUrl: (entry: string, tokenBaseUrl: string) => string;
}

let protocol: Promise<PanelProtocol> | null = null;

export function loadPanelProtocol(): Promise<PanelProtocol> {
  if (protocol === null) {
    protocol = import(
      /* @vite-ignore */ new URL("../../agent-panel-bridge.js", import.meta.url).href
    ) as Promise<PanelProtocol>;
  }
  return protocol;
}
