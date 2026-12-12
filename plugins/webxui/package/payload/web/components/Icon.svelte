<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { FALLBACK_ICON_PATHS, ICON_PATHS } from "./icon-paths";

  // 路径表与 Canvas 节点共用（见 icon-paths.ts）。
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
    /** 图标名（check/close/plus/minus/star/search/info/warning/user/mail/arrowRight/calendar/clock/inbox）。 */
    name?: string;
    /** 读屏名；不给时用 name。装饰性图标请把 aria-hidden 交给 @accessibility.hidden。 */
    label?: string;
    /** 受控样式子集；见 `src/a2ui/style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const paths = $derived(ICON_PATHS[name] ?? FALLBACK_ICON_PATHS);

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
  {#each paths as path (path)}
    <path d={path}></path>
  {/each}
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
