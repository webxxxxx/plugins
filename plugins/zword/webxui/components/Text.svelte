<script lang="ts">
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, lineClampDeclarations, styleDeclarationsOf } from "./style";
  import { accessibilityAttributes } from "./accessibility";
  import { displayTextValue } from "../shared/text-value";

  let {
    text = "",
    variant = "body",
    weight,
    ariaLabel,
    tone = "default",
    align = "start",
    verticalAlign = "start",
    maxLines,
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
    text?: unknown;
    variant?: "caption" | "body";
    weight?: number;
    ariaLabel?: string;
    /** 语义色调：default 继承正文色，其余映射到主题的语义色。 */
    tone?: "default" | "muted" | "primary" | "success" | "warning" | "danger";
    /** 水平对齐。 */
    align?: "start" | "center" | "end";
    /** 竖直对齐；需要组件有确定高度（height / minHeight / 容器拉伸）才可见。 */
    verticalAlign?: "start" | "center" | "end";
    /** 最多显示行数；超出用 line-clamp 截断。 */
    maxLines?: number;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const clamp = $derived(lineClampDeclarations(maxLines));
  // 契约上 text 是 string（或 { path } 解析后的值）；绑定到对象/数组（例如
  // capability.invoke 的返回值）时按 JSON 显示，与 TextField/Textarea 一致，
  // 既不显示 [object Object]，也不静默变成空白。
  const renderedText = $derived(displayTextValue(text));

  // 布局/样式分离：weight 是 flex-grow（布局），style 是外观。
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      clamp,
      weight !== undefined && Number.isFinite(weight) ? `flex-grow:${weight}` : "",
    ),
  );
</script>

<span
  {...rest}
  class="wx-text"
  class:wx-text-caption={variant === "caption"}
  data-tone={tone}
  data-align={align}
  data-vertical-align={verticalAlign}
  style={joinDeclarations(
    inlineStyle,
    boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
    flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
  )}
  aria-label={ariaLabel}
  {...accessibilityAttributes(a11y)}
>
  <span class="wx-text-content">{renderedText}</span>
</span>

<style>
  .wx-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    color: var(--wx-text-color, var(--wx-color-text));
    font-size: var(--wx-text-font-size, var(--wx-font-size-md));
    line-height: 1.55;
    overflow-wrap: anywhere;
  }

  .wx-text-content {
    display: block;
    width: 100%;
  }

  .wx-text[data-vertical-align="center"] {
    justify-content: center;
  }

  .wx-text[data-vertical-align="end"] {
    justify-content: flex-end;
  }

  .wx-text-caption {
    color: var(--wx-text-caption-color, var(--wx-color-muted));
    font-size: var(--wx-text-caption-size, var(--wx-font-size-sm));
  }

  /* 语义色调：压过 variant 的默认颜色（属性选择器优先级更高）。 */
  .wx-text[data-tone="muted"] {
    color: var(--wx-text-muted-tone, var(--wx-color-muted));
  }

  .wx-text[data-tone="primary"] {
    color: var(--wx-text-primary-tone, var(--wx-color-primary));
  }

  .wx-text[data-tone="success"] {
    color: var(--wx-text-success-tone, var(--wx-color-success-text));
  }

  .wx-text[data-tone="warning"] {
    color: var(--wx-text-warning-tone, var(--wx-color-warning-text));
  }

  .wx-text[data-tone="danger"] {
    color: var(--wx-text-danger-tone, var(--wx-color-danger-text));
  }

  .wx-text[data-align="center"] {
    text-align: center;
  }

  .wx-text[data-align="end"] {
    text-align: end;
  }
</style>
