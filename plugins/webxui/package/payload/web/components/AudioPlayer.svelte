<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { mediaEventContext } from "./media";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    src = "",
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

<audio
  {...rest}
  class="wx-audio"
  {src}
  {controls}
  preload="metadata"
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
  onplay={(event) => actions?.play?.(mediaEventContext(event))}
  onpause={(event) => actions?.pause?.(mediaEventContext(event))}
  onended={(event) => actions?.ended?.(mediaEventContext(event))}
></audio>

<style>
  .wx-audio {
    display: block;
    width: 100%;
    max-width: 480px;
  }
</style>
