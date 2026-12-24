export interface CompletionCandidate {
  readonly id: string;
  readonly label: string;
  /** 选中后替换 trigger token 的完整文本（例如 `@alice ` 或 `/clear`）。 */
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

/** 可注册补全 provider；组件不内置 agent 命令，@ / 等由安装模块提供。 */
export class CompletionRegistry {
  private providers: CompletionProvider[] = [];

  register(provider: CompletionProvider): () => void {
    this.providers.push(provider);
    return () => {
      const index = this.providers.indexOf(provider);
      if (index >= 0) this.providers.splice(index, 1);
    };
  }

  list(): readonly CompletionProvider[] {
    return [...this.providers];
  }

  find(text: string, caret: number): CompletionSession | undefined {
    const end = Math.max(0, Math.min(text.length, caret));
    let start = end;
    while (start > 0 && !/\s/.test(text.charAt(start - 1))) start -= 1;
    const token = text.slice(start, end);
    const trigger = token.charAt(0);
    if (trigger === "" || !this.providers.some((provider) => provider.triggers.includes(trigger))) {
      return undefined;
    }
    const query = token.slice(1);
    for (const provider of this.providers) {
      if (!provider.triggers.includes(trigger)) continue;
      const candidates = provider.candidates({ text, caret: end, trigger, query });
      if (candidates.length > 0) {
        return { providerId: provider.id, trigger, query, start, end, candidates };
      }
    }
    return undefined;
  }
}

export function applyCompletion(
  text: string,
  caret: number,
  session: CompletionSession,
  candidate: CompletionCandidate,
): { text: string; caret: number } {
  const end = Math.max(session.end, Math.min(text.length, caret));
  const next = `${text.slice(0, session.start)}${candidate.insert}${text.slice(end)}`;
  return { text: next, caret: session.start + candidate.insert.length };
}

export const completionProviders = new CompletionRegistry();

export function registerCompletionProvider(provider: CompletionProvider): () => void {
  return completionProviders.register(provider);
}

/** 常见触发器字符检测，供组件在输入/选区变化时快速判断是否需要查 registry。 */
export function completionTriggerBeforeCaret(text: string, caret: number): string | undefined {
  let start = Math.max(0, Math.min(text.length, caret));
  while (start > 0 && !/\s/.test(text.charAt(start - 1))) start -= 1;
  const trigger = text.charAt(start);
  return trigger === "" ? undefined : trigger;
}
