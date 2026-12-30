<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { FALLBACK_ICON_PATHS, ICON_PATHS } from "./icon-paths";

  // 核心图标直接用内置路径；其余 Lucide 图标由页面/编辑器的 sprite symbol 提供。
  let {
    name = "",
    label,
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
    /** 图标名：核心内置名或任意 Lucide 图标名（如 arrow-right / calendar-heart）。 */
    name?: string;
    /** 读屏名；不给时用 name。装饰性图标请把 aria-hidden 交给 @accessibility.hidden。 */
    label?: string;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const paths = $derived(ICON_PATHS[name]);
  const useSymbol = $derived(
    paths === undefined && /^[A-Za-z0-9_-]+$/.test(name) ? `#wx-icon-${name}` : null,
  );

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<svg
  {...rest}
  class="wx-icon"
  width="20"
  height="20"
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.7"
  stroke-linecap="round"
  stroke-linejoin="round"
  role="img"
  aria-label={label ?? name}
  data-icon={name}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#if paths !== undefined}
    {#each paths as path (path)}
      <path d={path}></path>
    {/each}
  {:else if useSymbol !== null}
    <use href={useSymbol}></use>
  {:else}
    {#each FALLBACK_ICON_PATHS as path (path)}
      <path d={path}></path>
    {/each}
  {/if}
</svg>

<style>
  .wx-icon {
    display: inline-block;
    flex: none;
    width: 20px;
    height: 20px;
    color: var(--wx-color-text);
    vertical-align: middle;
  }
</style>
