/**
 * 轻量浮层定位：不引第三方库，只做“首选方向 + 视口碰撞翻转 + 边界收拢”。
 * 输入是 trigger/floating 的矩形与视口尺寸，输出 fixed 坐标与实际方向。
 */

export type FloatingPlacement = "top" | "right" | "bottom" | "left";

export interface FloatingBox {
  readonly top: number;
  readonly left: number;
  readonly width: number;
  readonly height: number;
}

export interface FloatingViewport {
  readonly width: number;
  readonly height: number;
}

export interface FloatingPosition {
  readonly placement: FloatingPlacement;
  readonly top: number;
  readonly left: number;
}

const OPPOSITE: Record<FloatingPlacement, FloatingPlacement> = {
  top: "bottom",
  bottom: "top",
  left: "right",
  right: "left",
};

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), Math.max(min, max));
}

function fits(
  placement: FloatingPlacement,
  trigger: FloatingBox,
  floating: FloatingBox,
  viewport: FloatingViewport,
  gap: number,
): boolean {
  switch (placement) {
    case "top":
      return trigger.top - floating.height - gap >= 0;
    case "bottom":
      return trigger.top + trigger.height + gap + floating.height <= viewport.height;
    case "left":
      return trigger.left - floating.width - gap >= 0;
    case "right":
      return trigger.left + trigger.width + gap + floating.width <= viewport.width;
  }
}

function coordinates(
  placement: FloatingPlacement,
  trigger: FloatingBox,
  floating: FloatingBox,
  gap: number,
): { top: number; left: number } {
  switch (placement) {
    case "top":
      return {
        top: trigger.top - floating.height - gap,
        left: trigger.left + (trigger.width - floating.width) / 2,
      };
    case "bottom":
      return {
        top: trigger.top + trigger.height + gap,
        left: trigger.left + (trigger.width - floating.width) / 2,
      };
    case "left":
      return {
        top: trigger.top + (trigger.height - floating.height) / 2,
        left: trigger.left - floating.width - gap,
      };
    case "right":
      return {
        top: trigger.top + (trigger.height - floating.height) / 2,
        left: trigger.left + trigger.width + gap,
      };
  }
}

export function resolveFloatingPosition(
  trigger: FloatingBox,
  floating: FloatingBox,
  preferred: FloatingPlacement,
  viewport: FloatingViewport,
  gap = 6,
): FloatingPosition {
  let placement = preferred;
  if (!fits(placement, trigger, floating, viewport, gap)) {
    const flipped = OPPOSITE[placement];
    if (fits(flipped, trigger, floating, viewport, gap)) placement = flipped;
  }
  const point = coordinates(placement, trigger, floating, gap);
  return {
    placement,
    top: clamp(point.top, 0, viewport.height - floating.height),
    left: clamp(point.left, 0, viewport.width - floating.width),
  };
}
