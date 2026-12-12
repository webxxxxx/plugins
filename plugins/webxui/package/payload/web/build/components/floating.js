const OPPOSITE = {
  top: "bottom",
  bottom: "top",
  left: "right",
  right: "left"
};
function clamp(value, min, max) {
  return Math.min(Math.max(value, min), Math.max(min, max));
}
function fits(placement, trigger, floating, viewport, gap) {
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
function coordinates(placement, trigger, floating, gap) {
  switch (placement) {
    case "top":
      return {
        top: trigger.top - floating.height - gap,
        left: trigger.left + (trigger.width - floating.width) / 2
      };
    case "bottom":
      return {
        top: trigger.top + trigger.height + gap,
        left: trigger.left + (trigger.width - floating.width) / 2
      };
    case "left":
      return {
        top: trigger.top + (trigger.height - floating.height) / 2,
        left: trigger.left - floating.width - gap
      };
    case "right":
      return {
        top: trigger.top + (trigger.height - floating.height) / 2,
        left: trigger.left + trigger.width + gap
      };
  }
}
function resolveFloatingPosition(trigger, floating, preferred, viewport, gap = 6) {
  let placement = preferred;
  if (!fits(placement, trigger, floating, viewport, gap)) {
    const flipped = OPPOSITE[placement];
    if (fits(flipped, trigger, floating, viewport, gap)) placement = flipped;
  }
  const point = coordinates(placement, trigger, floating, gap);
  return {
    placement,
    top: clamp(point.top, 0, viewport.height - floating.height),
    left: clamp(point.left, 0, viewport.width - floating.width)
  };
}
export {
  resolveFloatingPosition
};
