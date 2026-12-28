<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { hrefWithQuery, safeFrameSrc } from "./href";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    src = "about:blank",
    query,
    title = "嵌入内容",
    height = 360,
    allow,
    style,
    width,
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
    /** 要加载的页面 URL（http/https 或同源路径）。 */
    src?: string;
    /** 加载参数（对象或查询串，可绑定数据）：自动转成 query string 合并进 src。 */
    query?: unknown;
    /** iframe 的可访问名称。 */
    title?: string;
    /** 高度（DIP）。 */
    height?: number;
    /** iframe allow 属性（如 "clipboard-write; fullscreen"）。 */
    allow?: string;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const inlineStyle = $derived(styleDeclarationsOf(style));
  // `javascript:` / `data:` 等危险 scheme 不能进 iframe；降级到空文档。
  const safeSrc = $derived(safeFrameSrc(hrefWithQuery(src, query)) ?? "about:blank");
</script>

<iframe
  {...rest}
  class="wx-embed"
  src={safeSrc}
  {title}
  {allow}
  height={height}
  loading="lazy"
  referrerpolicy="strict-origin-when-cross-origin"
  style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  {...accessibilityAttributes(a11y)}
></iframe>

<style>
  .wx-embed {
    display: block;
    width: 100%;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }
</style>
