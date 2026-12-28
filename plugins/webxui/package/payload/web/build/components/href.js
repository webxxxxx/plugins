const ALLOWED_SCHEME = /^(https?|mailto|tel):/i;
const HAS_SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;
function safeHref(raw) {
  if (typeof raw !== "string") return void 0;
  const value = raw.trim();
  if (value === "" || value.startsWith("//")) return void 0;
  if (/[\x00-\x1f]/.test(value)) return void 0;
  if (HAS_SCHEME.test(value)) return ALLOWED_SCHEME.test(value) ? value : void 0;
  return value;
}
function safeFrameSrc(raw) {
  const value = safeHref(raw);
  if (value === void 0) return void 0;
  if (/^(mailto|tel):/i.test(value)) return void 0;
  return value;
}
export {
  safeFrameSrc,
  safeHref
};
