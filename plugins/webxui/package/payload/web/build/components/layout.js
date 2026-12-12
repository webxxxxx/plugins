function boxStyleOf(input) {
  const declarations = [];
  pushLength(declarations, "width", input.width);
  pushLength(declarations, "height", input.height);
  pushLength(declarations, "min-width", input.minWidth);
  pushLength(declarations, "min-height", input.minHeight);
  pushLength(declarations, "max-width", input.maxWidth);
  pushLength(declarations, "max-height", input.maxHeight);
  return declarations.join(";");
}
const ALIGN_ITEMS = {
  start: "flex-start",
  center: "center",
  end: "flex-end",
  stretch: "stretch"
};
const JUSTIFY_CONTENT = {
  start: "flex-start",
  center: "center",
  end: "flex-end",
  "space-between": "space-between"
};
function layoutStyleOf(input) {
  const declarations = [];
  if (input.align !== void 0) declarations.push(`align-items:${ALIGN_ITEMS[input.align]}`);
  if (input.justify !== void 0) {
    declarations.push(`justify-content:${JUSTIFY_CONTENT[input.justify]}`);
  }
  const gap = dip(input.gap);
  const gapX = dip(input.gapX) ?? gap;
  const gapY = dip(input.gapY) ?? gap;
  if (gapX !== null && gapY !== null && gapX === gapY) declarations.push(`gap:${trim(gapX)}px`);
  else {
    if (gapX !== null) declarations.push(`column-gap:${trim(gapX)}px`);
    if (gapY !== null) declarations.push(`row-gap:${trim(gapY)}px`);
  }
  const all = dip(input.padding);
  const horizontal = dip(input.paddingX) ?? all;
  const vertical = dip(input.paddingY) ?? all;
  if (horizontal !== null || vertical !== null) {
    declarations.push(`padding:${trim(vertical ?? 0)}px ${trim(horizontal ?? 0)}px`);
  }
  pushLength(declarations, "width", input.width);
  pushLength(declarations, "height", input.height);
  pushLength(declarations, "min-width", input.minWidth);
  pushLength(declarations, "min-height", input.minHeight);
  pushLength(declarations, "max-width", input.maxWidth);
  pushLength(declarations, "max-height", input.maxHeight);
  const widthPercent = dip(input.widthPercent);
  if (widthPercent !== null) declarations.push(`width:${trim(Math.min(100, widthPercent))}%`);
  const heightPercent = dip(input.heightPercent);
  if (heightPercent !== null) declarations.push(`height:${trim(Math.min(100, heightPercent))}%`);
  if (input.alignSelf !== void 0) declarations.push(`align-self:${ALIGN_ITEMS[input.alignSelf]}`);
  if (input.order !== void 0 && Number.isFinite(input.order)) {
    declarations.push(`order:${Math.trunc(input.order)}`);
  }
  if (input.overflow !== void 0) declarations.push(`overflow:${input.overflow}`);
  if (input.wrap === true) declarations.push("flex-wrap:wrap");
  const grow = input.grow ?? input.weight;
  if (grow !== void 0 && Number.isFinite(grow)) declarations.push(`flex-grow:${trim(grow)}`);
  if (input.shrink !== void 0 && Number.isFinite(input.shrink)) {
    declarations.push(`flex-shrink:${trim(input.shrink)}`);
  }
  if (input.basis !== void 0 && Number.isFinite(input.basis)) {
    declarations.push(`flex-basis:${trim(input.basis)}px`);
  }
  return declarations.join(";");
}
function flexItemStyleOf(input) {
  return layoutStyleOf(input);
}
function pushLength(declarations, property, value) {
  const length = dip(value);
  if (length !== null) declarations.push(`${property}:${trim(length)}px`);
}
function dip(value) {
  if (value === void 0 || !Number.isFinite(value) || value < 0) return null;
  return value;
}
function trim(value) {
  return Number.isInteger(value) ? String(value) : String(Number(value.toFixed(3)));
}
export {
  boxStyleOf,
  flexItemStyleOf,
  layoutStyleOf
};
