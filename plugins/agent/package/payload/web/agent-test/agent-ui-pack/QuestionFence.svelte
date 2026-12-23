<script lang="ts">
  import QuestionProvider from "./QuestionProvider.svelte";
  import type { AgentQuestionQuery } from "./bridge.ts";
  import { getExtensionBridge } from "./bridge.ts";

  type QuestionDefinition = {
    readonly id?: unknown;
    readonly title?: unknown;
    readonly description?: unknown;
    readonly multiple?: unknown;
    readonly options?: unknown;
  };

  let {
    code = "",
    messageIndex = -1,
    streaming = false,
  }: {
    code?: string;
    language?: string;
    messageId?: string;
    messageIndex?: number;
    streaming?: boolean;
    closed?: boolean;
  } = $props();

  let revision = $state(0);
  $effect(() => {
    const bridge = getExtensionBridge();
    if (bridge === null) return;
    const stopBridge = bridge.subscribe(() => {
      revision += 1;
    });
    const stopStore = bridge.interactions?.store?.subscribe(() => {
      revision += 1;
    });
    return () => {
      stopBridge();
      stopStore?.();
    };
  });

  const parsed = $derived.by((): QuestionDefinition | null => {
    try {
      const value: unknown = JSON.parse(code);
      return value !== null && typeof value === "object" && !Array.isArray(value)
        ? (value as QuestionDefinition)
        : null;
    } catch {
      return null;
    }
  });
  const interactionId = $derived(parsed === null ? "" : String(parsed.id ?? ""));
  const interaction = $derived(
    parsed === null ? null : { ...parsed, kind: "question" },
  );
  const multiple = $derived(parsed?.multiple === true);
  const optionIds = $derived.by(() => {
    if (parsed === null || !Array.isArray(parsed.options)) return [];
    return parsed.options.flatMap((option) => {
      if (option === null || typeof option !== "object") return [];
      const value = (option as Record<string, unknown>).id;
      const id = String(value ?? "");
      return id === "" ? [] : [id];
    });
  });
  const sourceMessageIndex = $derived(Number(messageIndex));
  const valid = $derived(
    interactionId !== "" && Number.isInteger(sourceMessageIndex) && sourceMessageIndex >= 0,
  );
  const sessionId = $derived.by(() => {
    revision;
    const snapshot = getExtensionBridge()?.extensionHost?.snapshot?.();
    return String(snapshot?.sessionId ?? "");
  });
  const store = $derived.by(() => {
    revision;
    return getExtensionBridge()?.interactions?.store ?? null;
  });
  const query = $derived<AgentQuestionQuery>({
    sessionId,
    kind: "question",
    interactionId,
    sourceMessageIndex,
  });
  const answered = $derived.by(() => {
    revision;
    return store !== null && valid && store.isAnswered(query);
  });
  const selection = $derived.by((): string[] => {
    revision;
    if (store === null || !valid) return [];
    const answer = store.isAnswered(query) ? store.answerFor(query)?.selected : undefined;
    if (Array.isArray(answer)) return answer.map(String);
    return store.selectionFor(query).map(String);
  });

  function syncSelection(selected: unknown): void {
    if (store === null || answered) return;
    const desired = new Set(Array.isArray(selected) ? selected.map(String) : []);
    const current = new Set(store.selectionFor(query).map(String));
    for (const optionId of optionIds) {
      if (current.has(optionId) !== desired.has(optionId)) {
        store.toggle(query, optionId, multiple);
      }
    }
  }

  function submit(): void {
    if (answered || store === null) return;
    window.dispatchEvent(
      new CustomEvent("a2ui-action", {
        detail: {
          name: "submit",
          context: { interactionId },
          source: { sourceComponentId: "questionInline" },
        },
      }),
    );
  }

  function cancel(): void {
    if (answered || store === null) return;
    store.clearSelection(query);
  }
</script>

{#if parsed !== null && valid}
  <div class="agent-question-inline" data-question-index={messageIndex}>
    <QuestionProvider
      {interaction}
      {selection}
      disabled={answered || streaming}
      submitting={false}
      actions={{ change: (context) => syncSelection(context?.["selected"]), submit, cancel }}
    />
  </div>
{:else if !streaming && code.trim() !== ""}
  <pre class="agent-question-raw">{code}</pre>
{/if}

<style>
  .agent-question-inline {
    margin: 10px 0 4px;
  }
  .agent-question-raw {
    margin: 8px 0;
    padding: 8px 10px;
    overflow-x: auto;
    border: 1px solid #e5e7eb;
    border-radius: 8px;
    background: #f8fafc;
    font-size: 12px;
  }
</style>
