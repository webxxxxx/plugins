<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface Entry {
    readonly title: string;
    readonly description: string;
    readonly time: string;
    readonly tone: "default" | "success" | "warning" | "danger";
  }

  let {
    items = [],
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
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const entries = $derived.by((): Entry[] => {
    if (!Array.isArray(items)) return [];
    return items.flatMap((item) => {
      if (typeof item !== "object" || item === null) return [];
      const record = item as Record<string, unknown>;
      const tone = record.tone;
      return [
        {
          title: typeof record.title === "string" ? record.title : "",
          description: typeof record.description === "string" ? record.description : "",
          time: typeof record.time === "string" ? record.time : "",
          tone: tone === "success" || tone === "warning" || tone === "danger" ? tone : "default",
        },
      ];
    });
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<ol {...rest} class="wx-timeline" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#each entries as entry, index (index)}
    <li class="wx-timeline-item" data-tone={entry.tone}>
      <span class="wx-timeline-rail" aria-hidden="true">
        <span class="wx-timeline-dot"></span>
        {#if index < entries.length - 1}<span class="wx-timeline-line"></span>{/if}
      </span>
      <div class="wx-timeline-body">
        {#if entry.time}<span class="wx-timeline-time">{entry.time}</span>{/if}
        {#if entry.title}<span class="wx-timeline-title">{entry.title}</span>{/if}
        {#if entry.description}<span class="wx-timeline-description">{entry.description}</span>{/if}
      </div>
    </li>
  {/each}
</ol>

<style>
  .wx-timeline {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    margin: 0;
    padding: 0;
    list-style: none;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-timeline-item {
    display: flex;
    gap: var(--wx-space-2);
  }

  .wx-timeline-rail {
    display: flex;
    flex-direction: column;
    align-items: center;
    flex: none;
    width: 12px;
    padding-top: 4px;
  }

  .wx-timeline-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--wx-color-primary);
  }

  .wx-timeline-item[data-tone="success"] .wx-timeline-dot {
    background: var(--wx-color-success);
  }

  .wx-timeline-item[data-tone="warning"] .wx-timeline-dot {
    background: var(--wx-color-warning);
  }

  .wx-timeline-item[data-tone="danger"] .wx-timeline-dot {
    background: var(--wx-color-danger);
  }

  .wx-timeline-line {
    flex: 1;
    width: 1px;
    min-height: 24px;
    background: var(--wx-color-border);
  }

  .wx-timeline-body {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding-bottom: var(--wx-space-2);
  }

  .wx-timeline-time {
    color: var(--wx-color-muted);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
  }

  .wx-timeline-title {
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-timeline-description {
    color: var(--wx-color-muted);
  }
</style>
