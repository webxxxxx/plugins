/** completionProviders 服务契约：按 trigger 查询候选；不内置 Agent 命令。 */
export interface CompletionCandidate {
  readonly id: string;
  readonly label: string;
  /** 选中后替换 trigger token 的完整文本（例如 "@alice " 或 "/clear"）。 */
  readonly insert: string;
  readonly description?: string;
}

export interface CompletionContext {
  readonly text: string;
  readonly caret: number;
  readonly trigger: string;
  readonly query: string;
}

export interface CompletionProvider {
  readonly id: string;
  readonly triggers: readonly string[];
  candidates(context: CompletionContext): readonly CompletionCandidate[];
}

export interface CompletionSession {
  readonly providerId: string;
  readonly trigger: string;
  readonly query: string;
  readonly start: number;
  readonly end: number;
  readonly candidates: readonly CompletionCandidate[];
}

export interface CompletionProvidersService {
  register(provider: CompletionProvider): () => void;
  list(): readonly CompletionProvider[];
  find(text: string, caret: number): CompletionSession | undefined;
  subscribe(listener: () => void): () => void;
  dispose(): void;
}
