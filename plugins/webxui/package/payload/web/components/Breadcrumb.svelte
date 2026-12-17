<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { hrefWithQuery } from "./href";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface Crumb {
    readonly label: string;
    readonly href?: string;
    readonly current: boolean;
    readonly ellipsis?: boolean;
  }

  let {
    items = [],
    maxItems = 0,
    query,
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
    /** `{ label, href?, query? }[]`。 */
    items?: unknown;
    /** 0 不折叠；≥3 时保留首尾、中间用省略号。 */
    maxItems?: number;
    /** 合并到所有链接 href 的查询参数（对象或查询串，可绑定数据）。 */
    query?: unknown;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const crumbs = $derived.by((): Crumb[] => {
    if (!Array.isArray(items)) return [];
    const parsed = items.flatMap((entry): Omit<Crumb, "current">[] => {
      if (typeof entry !== "object" || entry === null) return [];
      const record = entry as Record<string, unknown>;
      const label = typeof record.label === "string" ? record.label : "";
      if (label === "") return [];
      let href =
        typeof record.href === "string" ? hrefWithQuery(record.href, query) : undefined;
      if (href !== undefined && record.query !== undefined) {
        href = hrefWithQuery(href, record.query);
      }
      return [{ label, ...(href === undefined ? {} : { href }) }];
    });
    return parsed.map((crumb, index) => ({ ...crumb, current: index === parsed.length - 1 }));
  });

  const visible = $derived.by((): Crumb[] => {
    const limit = Math.trunc(maxItems);
    if (limit < 3 || crumbs.length <= limit) return crumbs;
    return [
      ...crumbs.slice(0, limit - 2),
      { label: "…", current: false, ellipsis: true },
      ...crumbs.slice(-1),
    ];
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<nav {...rest} class="wx-breadcrumb" aria-label="面包屑" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <ol class="wx-breadcrumb-list">
    {#each visible as crumb, index (index)}
      <li class="wx-breadcrumb-item">
        {#if index > 0}
          <span class="wx-breadcrumb-sep" aria-hidden="true">/</span>
        {/if}
        {#if crumb.ellipsis}
          <span class="wx-breadcrumb-ellipsis" aria-hidden="true" title="已折叠的中间层级">…</span>
        {:else if crumb.current}
          <span class="wx-breadcrumb-current" aria-current="page">{crumb.label}</span>
        {:else if crumb.href !== undefined}
          <a class="wx-breadcrumb-link" href={crumb.href}>{crumb.label}</a>
        {:else}
          <span class="wx-breadcrumb-text">{crumb.label}</span>
        {/if}
      </li>
    {/each}
  </ol>
</nav>

<style>
  .wx-breadcrumb {
    min-width: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-breadcrumb-list {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--wx-space-1);
    min-width: 0;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .wx-breadcrumb-item {
    display: inline-flex;
    align-items: center;
    gap: var(--wx-space-1);
    min-width: 0;
  }

  .wx-breadcrumb-sep {
    color: var(--wx-color-border);
  }

  .wx-breadcrumb-link {
    color: var(--wx-color-primary);
    text-decoration: none;
  }

  .wx-breadcrumb-link:hover {
    text-decoration: underline;
  }

  .wx-breadcrumb-current {
    color: var(--wx-color-text);
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-breadcrumb-ellipsis {
    color: var(--wx-color-muted);
  }
</style>
