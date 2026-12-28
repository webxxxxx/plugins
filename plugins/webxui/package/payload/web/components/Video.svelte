<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { mediaEventContext } from "./media";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    src = "",
    poster,
    controls = true,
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
    src?: string;
    poster?: string;
    controls?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<video
  {...rest}
  class="wx-video"
  {src}
  {poster}
  {controls}
  preload="metadata"
  playsinline
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
  onplay={(event) => actions?.play?.(mediaEventContext(event))}
  onpause={(event) => actions?.pause?.(mediaEventContext(event))}
  onended={(event) => actions?.ended?.(mediaEventContext(event))}
></video>

<style>
  .wx-video {
    display: block;
    max-width: 100%;
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
  }
</style>
