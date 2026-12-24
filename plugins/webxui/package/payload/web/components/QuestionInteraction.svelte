<script module lang="ts">
  let nextInteractionInstance = 0;
</script>

<script lang="ts">
  import { getContext, untrack } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { isRecord } from "../shared/json";
  import { textOf } from "./conversation/coerce";
  import {
    interactionView,
    selectedStrings,
    type InteractionView,
  } from "./conversation/transforms";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { getInteractionsService } from "./conversation/services";
  import { INTERACTION_PROVIDER_GUARD } from "./conversation/interaction-context";
  import InteractionProviderDelegate from "./conversation/InteractionProviderDelegate.svelte";
  import type { InteractionContext, InteractionUnit } from "../service/interactions/types";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    interaction,
    selected,
    disabled = false,
    submitting = false,
    messageId,
    messageIndex,
    actions = {},
    style,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    a11y,
    ...rest
  }: {
    interaction?: unknown;
    selected?: unknown;
    disabled?: boolean;
    submitting?: boolean;
    messageId?: string;
    messageIndex?: number;
    actions?: Record<string, Handler>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const instanceId = ++nextInteractionInstance;
  const titleId = `wx-interaction-title-${instanceId}`;

  const view = $derived<InteractionView>(interactionView(interaction, instanceId));

  const interactionKind = $derived.by(() => {
    const raw = isRecord(interaction) ? interaction : {};
    return textOf(raw["kind"]);
  });
  const interactions = getInteractionsService();
  let inProvider = false;
  try {
    inProvider = getContext<boolean | undefined>(INTERACTION_PROVIDER_GUARD) === true;
  } catch {
    // AOT SSR 的运行时上下文不可用时按未委派处理，provider 只在客户端渲染。
  }
  const lifecycle = new AbortController();
  let providerRevision = $state(0);
  $effect(() => {
    if (interactions === undefined) return;
    return interactions.subscribe(() => {
      providerRevision += 1;
    });
  });
  $effect(() => () => lifecycle.abort());
  const providerContext = $derived<InteractionContext>({
    ...(messageId === undefined ? {} : { messageId }),
    ...(messageIndex === undefined ? {} : { messageIndex }),
    readOnly: disabled,
    signal: lifecycle.signal,
  });
  const provider = $derived.by(() => {
    providerRevision;
    if (inProvider || interactions === undefined) return undefined;
    const byKind =
      interactionKind === "" ? undefined : interactions.resolveProvider(interactionKind);
    if (byKind !== undefined) return byKind;
    const raw = isRecord(interaction) ? interaction : {};
    let code = "";
    try {
      code = JSON.stringify(raw);
    } catch {
      code = String(interaction);
    }
    const unit: InteractionUnit = {
      kind: "interaction",
      lang: textOf(raw["lang"] ?? raw["language"] ?? raw["kind"]),
      code,
    };
    for (const candidate of interactions.listProviders()) {
      if (candidate.match === undefined) continue;
      try {
        if (candidate.match(unit, providerContext)) return candidate;
      } catch {
        // 单个 provider 匹配异常不影响其它 provider。
      }
    }
    return undefined;
  });

  let lastSelected = untrack(() => selected);
  let selection = $state<string[]>(untrack(() => selectedStrings(selected)));

  $effect(() => {
    if (selected === lastSelected) return;
    lastSelected = selected;
    selection = selectedStrings(selected, view.multiple);
  });

  const selectedLabels = $derived(
    selection
      .map((id) => view.options.find((option) => option.id === id)?.label ?? id)
      .join("、"),
  );

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  function toggle(id: string): void {
    if (disabled || submitting) return;
    const next = view.multiple
      ? selection.includes(id)
        ? selection.filter((item) => item !== id)
        : [...selection, id]
      : [id];
    selection = next;
    actions.change?.({ interactionId: view.id, selected: [...next] });
  }

  function submit(): void {
    if (disabled || submitting || selection.length === 0) return;
    actions.submit?.({ interactionId: view.id, selected: [...selection] });
  }

  function cancel(): void {
    if (disabled) return;
    actions.cancel?.({ interactionId: view.id, selected: [...selection] });
  }
</script>

<section
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-interaction"
  role="group"
  aria-labelledby={provider === undefined ? titleId : undefined}
  aria-label={provider === undefined ? undefined : view.title}
  data-interaction-id={view.id}
  data-disabled={disabled}
  style={inlineStyle}
>
  {#if provider !== undefined}
    <InteractionProviderDelegate
      {provider}
      {interaction}
      selected={[...selection]}
      {disabled}
      {submitting}
      {actions}
      context={providerContext}
    />
  {:else}
  <div class="wx-interaction-head">
    <h3 class="wx-interaction-title" id={titleId}>{view.title}</h3>
    <span class="wx-interaction-mode">{view.multiple ? "多选" : "单选"}</span>
  </div>
  {#if view.description !== ""}
    <p class="wx-interaction-description">{view.description}</p>
  {/if}
  {#if view.options.length === 0}
    <div class="wx-interaction-empty" role="alert">交互内容不可用</div>
  {:else}
    <div class="wx-interaction-options">
      {#each view.options as option (option.id)}
        <label class="wx-interaction-option" class:is-selected={selection.includes(option.id)}>
          <input
            type={view.multiple ? "checkbox" : "radio"}
            name={`wx-interaction-${instanceId}`}
            value={option.id}
            checked={selection.includes(option.id)}
            disabled={disabled || submitting}
            onchange={() => toggle(option.id)}
          />
          <span>{option.label}</span>
        </label>
      {/each}
    </div>
  {/if}
  <div class="wx-interaction-status" role="status">
    {selectedLabels === "" ? "尚未选择" : `已选择：${selectedLabels}`}
  </div>
  <div class="wx-interaction-actions">
    {#if actions.submit !== undefined}
      <button
        type="button"
        data-interaction-submit
        disabled={disabled || submitting || selection.length === 0}
        onclick={submit}
      >{submitting ? "提交中…" : "提交"}</button>
    {/if}
    {#if actions.cancel !== undefined}
      <button
        type="button"
        data-interaction-cancel
        disabled={disabled || submitting}
        onclick={cancel}
      >取消</button>
    {/if}
  </div>
  {/if}
</section>

<style>
  .wx-interaction {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
    padding: var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }

  .wx-interaction-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
  }

  .wx-interaction-title {
    margin: 0;
    font-size: var(--wx-font-size-md);
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-interaction-mode {
    flex: none;
    padding: 0 var(--wx-space-2);
    border-radius: var(--wx-radius-full);
    background: var(--wx-color-info-soft);
    color: var(--wx-color-info-text);
    font-size: var(--wx-font-size-xs);
  }

  .wx-interaction-description,
  .wx-interaction-status {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-interaction-options {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
  }

  .wx-interaction-option {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    cursor: pointer;
  }

  .wx-interaction-option.is-selected {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-surface-2);
  }

  .wx-interaction-option input {
    margin: 0;
  }

  .wx-interaction-actions {
    display: flex;
    gap: var(--wx-space-2);
  }

  .wx-interaction-actions button {
    min-height: var(--wx-control-height-sm);
    padding: 0 var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    cursor: pointer;
    font: inherit;
    font-size: var(--wx-font-size-sm);
  }

  .wx-interaction-actions button[data-interaction-submit] {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-interaction-actions button:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }
</style>
