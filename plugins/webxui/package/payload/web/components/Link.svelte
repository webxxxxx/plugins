<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { hrefWithQuery } from "./href";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    label = "",
    href = "#",
    query,
    target = "self",
    tone = "default",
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
    /** 链接文字。 */
    label?: string;
    /** 目标 URL；站内跳转直接写页面路径。 */
    href?: string;
    /** 跳转参数（对象或查询串，可绑定数据）：自动转成 query string 合并进 href。 */
    query?: unknown;
    /** self = 当前页，blank = 新标签（自动带 noopener）。 */
    target?: "self" | "blank";
    /** 语义色调。 */
    tone?: "default" | "muted" | "primary";
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const isBlank = $derived(target === "blank");
  const inlineStyle = $derived(styleDeclarationsOf(style));
  // 文档/agent 给的 href 一律走白名单；`javascript:`/`data:` 不渲染成可点击锚点。
  const safeLink = $derived(hrefWithQuery(href, query));
  const styleText = $derived(
    joinDeclarations(
      inlineStyle,
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

{#if safeLink !== undefined}
  <a
    {...rest}
    class="wx-link"
    href={safeLink}
    target={isBlank ? "_blank" : undefined}
    rel={isBlank ? "noopener noreferrer" : undefined}
    data-tone={tone}
    data-target={target}
    style={styleText}
    {...accessibilityAttributes(a11y)}
  >{label}</a>
{:else}
  <!-- 不安全协议降级成不可点击文本，保留排版但不给 XSS 入口。 -->
  <span
    {...rest}
    class="wx-link wx-link-blocked"
    data-tone={tone}
    data-target={target}
    data-unsafe-href="true"
    style={styleText}
    {...accessibilityAttributes(a11y)}
  >{label}</span>
{/if}

<style>
  .wx-link {
    color: var(--wx-color-primary);
    font-size: var(--wx-font-size-md);
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }

  .wx-link:hover {
    color: var(--wx-color-primary-strong);
  }

  .wx-link-blocked {
    cursor: default;
    text-decoration: none;
  }

  .wx-link[data-tone="muted"] {
    color: var(--wx-color-muted);
  }

  .wx-link[data-tone="default"] {
    color: var(--wx-color-text);
    text-decoration: none;
  }
</style>
