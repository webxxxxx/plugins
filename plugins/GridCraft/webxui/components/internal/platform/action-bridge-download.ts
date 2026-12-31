/**
 * capability.invoke 结果里的 `$blob` 浏览器下载：顶层 `download` 为 true 或
 * 非空文件名时，用隐藏锚点触发下载，文件名优先用 `download` 字符串，其次
 * 能力入参里的 `filename`。下载失败不能影响动作结果与 dataModel 写回。
 */
import { isRecord } from "../../../shared/json";

export interface BlobDownloadTarget {
  readonly href: string;
  readonly filename: string;
}

export function capabilityDownloadTarget(
  result: unknown,
  args: Record<string, unknown>,
): BlobDownloadTarget | null {
  if (!isRecord(result)) return null;
  const blob = result["$blob"];
  if (typeof blob !== "string" || blob.trim() === "") return null;
  const download = args["download"];
  const requested = typeof download === "string" ? download.trim() : "";
  const input = isRecord(args["input"]) ? args["input"] : null;
  const inputName = input !== null && typeof input["filename"] === "string" ? input["filename"].trim() : "";
  const resultName = typeof result["name"] === "string" ? result["name"].trim() : "";
  const filename = requested !== "" ? requested : inputName !== "" ? inputName : resultName !== "" ? resultName : "download.bin";
  return {
    href: "/api/v1/blobs/" + encodeURIComponent(blob),
    filename,
  };
}

/** 只有显式要求下载（`download` 为 true 或非空字符串）且结果是 blob 时才触发。 */
export function downloadCapabilityResult(result: unknown, args: Record<string, unknown>): void {
  const download = args["download"];
  if (download !== true && !(typeof download === "string" && download.trim() !== "")) return;
  const target = capabilityDownloadTarget(result, args);
  if (target === null || typeof document === "undefined" || typeof document.body === "undefined") {
    return;
  }
  const anchor = document.createElement("a");
  anchor.href = target.href;
  anchor.download = target.filename;
  anchor.rel = "noopener";
  anchor.style.display = "none";
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
}
