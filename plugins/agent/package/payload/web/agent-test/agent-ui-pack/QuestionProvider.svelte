<script lang="ts">
  type Option = { id: string; label: string };
  type QuestionView = { id: string; title: string; description: string; multiple: boolean; options: Option[] };

  let {
    interaction,
    selected = [],
    disabled = false,
    submitting = false,
    actions = {},
  }: {
    interaction?: unknown;
    selected?: readonly string[];
    disabled?: boolean;
    submitting?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
  } = $props();

  const view = $derived.by((): QuestionView => {
    const raw =
      interaction !== null && typeof interaction === "object"
        ? (interaction as Record<string, unknown>)
        : {};
    const options = Array.isArray(raw.options) ? raw.options : [];
    return {
      id: String(raw.id ?? ""),
      title: String(raw.title ?? ""),
      description: typeof raw.description === "string" ? raw.description : "",
      multiple: raw.multiple === true,
      options: options.map((option) => {
        const item = option !== null && typeof option === "object" ? (option as Record<string, unknown>) : {};
        return { id: String(item.id ?? ""), label: String(item.label ?? "") };
      }),
    };
  });
  let current = $state<string[]>([]);
  let last = "";
  $effect(() => {
    const next = Array.isArray(selected) ? selected.map(String) : [];
    const key = next.join("\u0000");
    if (key !== last) {
      last = key;
      current = next;
    }
  });

  function toggle(id: string): void {
    if (disabled || submitting) return;
    const next = view.multiple
      ? current.includes(id)
        ? current.filter((item) => item !== id)
        : [...current, id]
      : [id];
    current = next;
    actions.change?.({ interactionId: view.id, selected: [...next] });
  }

  function submit(): void {
    if (disabled || submitting || current.length === 0) return;
    actions.submit?.({ interactionId: view.id, selected: [...current] });
  }

  function cancel(): void {
    if (disabled) return;
    actions.cancel?.({ interactionId: view.id, selected: [...current] });
  }
</script>

<section class="agent-question-provider" data-interaction-id={view.id}>
  <div class="agent-question-title-row">{view.title}</div>
  {#if view.description !== ""}<p>{view.description}</p>{/if}
  <div class="agent-question-options">
    {#each view.options as option (option.id)}
      <label class="agent-question-option">
        <input
          type={view.multiple ? "checkbox" : "radio"}
          value={option.id}
          checked={current.includes(option.id)}
          disabled={disabled || submitting}
          onchange={() => toggle(option.id)}
        />
        <span>{option.label}</span>
      </label>
    {/each}
  </div>
  <div class="agent-question-actions">
    <button type="button" data-interaction-submit disabled={disabled || submitting || current.length === 0} onclick={submit}>提交</button>
    <button type="button" data-interaction-cancel disabled={disabled} onclick={cancel}>取消</button>
  </div>
</section>
