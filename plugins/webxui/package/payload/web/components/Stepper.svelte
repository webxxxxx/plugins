<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface Step {
    readonly title: string;
    readonly description: string;
  }

  let {
    items = [],
    current = $bindable(0),
    direction = "horizontal",
    actions,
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
    items?: unknown;
    current?: number;
    direction?: "horizontal" | "vertical";
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const steps = $derived.by((): Step[] => {
    if (!Array.isArray(items)) return [];
    return items.flatMap((entry) => {
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      return [
        {
          title: typeof record.title === "string" ? record.title : "步骤",
          description: typeof record.description === "string" ? record.description : "",
        },
      ];
    });
  });

  const active = $derived(
    steps.length === 0 ? 0 : Math.min(Math.max(0, Math.trunc(current)), steps.length - 1),
  );

  function select(index: number): void {
    if (index === active) return;
    current = index;
    actions?.change?.({ index });
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<ol
  {...rest}
  class="wx-stepper"
  data-direction={direction}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#each steps as step, index (index)}
    <li class="wx-step" data-state={index < active ? "done" : index === active ? "active" : "pending"}>
      <button type="button" class="wx-step-button" aria-current={index === active ? "step" : undefined} onclick={() => select(index)}>
        <span class="wx-step-index" aria-hidden="true">{index < active ? "✓" : index + 1}</span>
        <span class="wx-step-text">
          <span class="wx-step-title">{step.title}</span>
          {#if step.description}
            <span class="wx-step-description">{step.description}</span>
          {/if}
        </span>
      </button>
      {#if index < steps.length - 1}
        <span class="wx-step-line" aria-hidden="true"></span>
      {/if}
    </li>
  {/each}
</ol>

<style>
  .wx-stepper {
    display: flex;
    gap: var(--wx-space-2);
    min-width: 0;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .wx-stepper[data-direction="vertical"] {
    flex-direction: column;
  }

  .wx-step {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    min-width: 0;
    flex: 1;
  }

  .wx-stepper[data-direction="vertical"] .wx-step {
    flex: none;
    align-items: flex-start;
  }

  .wx-step-button {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-2);
    padding: var(--wx-space-1);
    border: 0;
    border-radius: var(--wx-radius-2);
    background: transparent;
    color: var(--wx-color-muted);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    text-align: left;
    cursor: pointer;
  }

  .wx-step[data-state="active"] .wx-step-button,
  .wx-step[data-state="done"] .wx-step-button {
    color: var(--wx-color-text);
  }

  .wx-step-button:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 1px;
  }

  .wx-step-index {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 24px;
    height: 24px;
    border: 1px solid var(--wx-color-border);
    border-radius: 50%;
    background: var(--wx-color-surface);
    font-size: var(--wx-font-size-xs);
  }

  .wx-step[data-state="active"] .wx-step-index {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-step[data-state="done"] .wx-step-index {
    border-color: var(--wx-color-success);
    color: var(--wx-color-success);
  }

  .wx-step-text {
    display: inline-flex;
    flex-direction: column;
    min-width: 0;
  }

  .wx-step-title {
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-step-description {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-step-line {
    flex: 1;
    min-width: 12px;
    height: 1px;
    background: var(--wx-color-border);
  }

  .wx-stepper[data-direction="vertical"] .wx-step-line {
    display: none;
  }
</style>
