/** 最终页 visible 非空条件 helper：与 PageDoc/PageRenderer 的 nonEmpty 语义一致。 */
export function visibleMatches(value: unknown, nonEmpty: boolean): boolean {
  if (value === null || value === undefined) return nonEmpty ? false : true;
  let empty: boolean;
  if (typeof value === "string" || Array.isArray(value)) empty = value.length === 0;
  else if (typeof value === "object") empty = Object.keys(value as object).length === 0;
  else empty = false;
  return nonEmpty ? !empty : empty;
}
