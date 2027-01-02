export interface PanelTarget {
  readonly pluginId: string;
  readonly entry: string;
}

export interface PanelResolutionOptions {
  readonly signal?: AbortSignal;
}

/** WebXUI 宿主拥有的环境与 panel 解析服务；不包含 Agent 会话或能力调用。 */
export interface HostService {
  readonly theme: string;
  readonly locale: string;
  resolvePanel(input: PanelTarget, options?: PanelResolutionOptions): Promise<{ url: string }>;
}

export interface MockHostServiceOptions {
  readonly theme?: string;
  readonly locale?: string;
  readonly resolvePanel?: HostService["resolvePanel"];
}

/**
 * 编辑器、测试和独立预览使用的最小 host 实现。
 * 默认不伪造 panel URL；需要 panel 预览的宿主应显式提供 resolver。
 */
export function createMockHostService(options: MockHostServiceOptions = {}): HostService {
  return {
    get theme() {
      return options.theme ?? "light";
    },
    get locale() {
      return options.locale ?? "en-US";
    },
    resolvePanel:
      options.resolvePanel ??
      (async (input) => {
        throw new Error(`mock host 未配置 panel resolver：${input.pluginId}/${input.entry}`);
      }),
  };
}
