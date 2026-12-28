<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface Item {
    readonly label: string;
    readonly value: string;
    readonly span: number;
  }

  let {
    items = [],
    columns = 2,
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
    columns?: number;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const entries = $derived.by((): Item[] => {
    if (!Array.isArray(items)) return [];
    return items.flatMap((item) => {
      if (typeof item !== "object" || item === null) return [];
      const record = item as Record<string, unknown>;
      return [
        {
          label: typeof record.label === "string" ? record.label : "",
          value: record.value === undefined || record.value === null ? "" : String(record.value),
          span: typeof record.span === "number" && record.span > 1 ? Math.trunc(record.span) : 1,
        },
      ];
    });
  });

  const count = $derived(Number.isFinite(columns) && columns > 0 ? Math.min(6, Math.trunc(columns)) : 2);

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<dl {...rest} class="wx-descriptions" style:--descriptions-columns={count} style={inlineStyle} {...accessibilityAttributes(a11y)}>
  {#each entries as item, index (index)}
    <div class="wx-descriptions-item" style:grid-column={`span ${Math.min(item.span, count)}`}>
      <dt>{item.label}</dt>
      <dd>{item.value}</dd>
    </div>
  {/each}
</dl>

<style>
  .wx-descriptions {
    display: grid;
    grid-template-columns: repeat(var(--descriptions-columns, 2), minmax(0, 1fr));
    gap: var(--wx-space-2) var(--wx-space-4);
    margin: 0;
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-descriptions-item {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .wx-descriptions dt {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-descriptions dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  @media (max-width: 767px) {
    .wx-descriptions {
      grid-template-columns: 1fr !important;
    }
  }
</style>
