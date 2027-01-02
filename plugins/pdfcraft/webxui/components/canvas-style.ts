import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
import { joinDeclarations, styleDeclarationsOf } from "./style";

/** Canvas 的内联样式输入：固定尺寸/百分比/flex item 与受控样式。 */
export interface CanvasStyleInput extends BoxProps, FlexItemProps {
  /** 已套默认值的有效宽高（静态场景默认 320×200）。 */
  width?: number;
  height?: number;
  style?: unknown;
}

export function canvasStyleOf(input: CanvasStyleInput): string {
  return joinDeclarations(
    styleDeclarationsOf(input.style),
    boxStyleOf(input),
    flexItemStyleOf(input),
  );
}
