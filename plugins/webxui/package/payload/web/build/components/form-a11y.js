import { accessibilityAttributes } from "../a2ui/accessibility.js";
function splitControlAccessibility(a11y) {
  const attrs = accessibilityAttributes(a11y);
  const field = {};
  const input = {};
  for (const [key, value] of Object.entries(attrs)) {
    if (key === "aria-label" || key === "aria-description") input[key] = value;
    else field[key] = value;
  }
  return { field, input };
}
export {
  splitControlAccessibility
};
