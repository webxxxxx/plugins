/**
 * 节点输出里的文件识别：支持 URL/路径字符串、`$blob` 引用与
 * `format: path|uri|binary|file` 的 schema 字段；按扩展名选预览方式。
 */
export type OutputFileKind = "text" | "image" | "audio" | "video" | "other";

export interface OutputFileRef {
  readonly name: string;
  readonly src: string | null;
  readonly download: string | null;
  readonly kind: OutputFileKind;
}

const TEXT_EXTENSIONS = new Set([
  "md", "markdown", "txt", "text", "log", "json", "jsonl", "yaml", "yml", "toml",
  "xml", "html", "htm", "css", "js", "mjs", "cjs", "ts", "tsx", "py", "rs", "go",
  "java", "c", "h", "cpp", "sh", "ps1", "csv", "tsv", "ini", "conf", "env", "sql",
]);
const IMAGE_EXTENSIONS = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "ico"]);
const AUDIO_EXTENSIONS = new Set(["mp3", "wav", "ogg", "oga", "m4a", "aac", "flac", "opus"]);
const VIDEO_EXTENSIONS = new Set(["mp4", "webm", "mov", "m4v", "ogv", "mkv"]);

const FILE_FORMATS = new Set(["path", "uri", "binary", "file", "blob"]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function extensionOf(name: string): string {
  const clean = name.split(/[?#]/)[0] ?? name;
  const base = clean.replaceAll("\\", "/").split("/").pop() ?? clean;
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : "";
}

function fileNameOf(src: string): string {
  const clean = src.split(/[?#]/)[0] ?? src;
  const base = clean.replaceAll("\\", "/").split("/").pop() ?? clean;
  return base === "" ? src : decodeURIComponent(base);
}

function kindOfExtension(extension: string): OutputFileKind {
  if (IMAGE_EXTENSIONS.has(extension)) return "image";
  if (AUDIO_EXTENSIONS.has(extension)) return "audio";
  if (VIDEO_EXTENSIONS.has(extension)) return "video";
  if (TEXT_EXTENSIONS.has(extension)) return "text";
  return "other";
}

/** 是否是能交给浏览器加载/下载的地址（同源相对路径、http(s)、blob、媒体 data URL）。 */
export function usableFileSrc(src: string): string | null {
  const value = src.trim();
  if (value === "" || /[\x00-\x1f]/.test(value)) return null;
  if (value.startsWith("//")) return null;
  if (/^(https?:|blob:|\/(?!\/)|\.{1,2}\/)/i.test(value)) return value;
  if (/^data:(image|audio|video|text)\//i.test(value)) return value;
  return null;
}

export function schemaFormat(schema: unknown): string | null {
  if (!isRecord(schema)) return null;
  return typeof schema["format"] === "string" ? schema["format"] : null;
}

export function schemaIsFile(schema: unknown): boolean {
  const format = schemaFormat(schema);
  return format !== null && FILE_FORMATS.has(format);
}

function fileRefFromString(src: string, name?: string, forced = false): OutputFileRef | null {
  const value = src.trim();
  if (value === "") return null;
  const extension = extensionOf(name ?? value);
  const usable = usableFileSrc(value);
  const looksLikeUrl = /^(https?:|blob:|\/(?!\/)|\.{1,2}\/)/i.test(value);
  const looksLikePath = /^[A-Za-z]:[\\/]|^\\\\|^[^:]+\.\w{1,10}$/.test(value);
  if (!forced && !looksLikeUrl && !looksLikePath) return null;
  if (!forced && extension === "" && !looksLikeUrl && !looksLikePath) return null;
  return {
    name: name ?? fileNameOf(value),
    src: usable,
    download: usable,
    kind: kindOfExtension(extension),
  };
}

/**
 * 把扫描结果归类为文件引用；不是文件返回 null（调用方按普通文本/JSON 展示）。
 * schema 标记 format 为文件时，任何字符串/对象都按文件处理。
 */
export function fileRefOf(value: unknown, schema: unknown): OutputFileRef | null {
  const forced = schemaIsFile(schema);
  if (typeof value === "string") return fileRefFromString(value, undefined, forced);
  if (!isRecord(value)) return null;
  const blobId =
    (typeof value["$blob"] === "string" && value["$blob"]) ||
    (isRecord(value["blob"]) && typeof value["blob"]["id"] === "string" && value["blob"]["id"]) ||
    (typeof value["sha256"] === "string" && value["sha256"]);
  const name = typeof value["name"] === "string" ? value["name"] : undefined;
  if (blobId) {
    const src = `/api/v1/blobs/${encodeURIComponent(blobId)}`;
    const extension = extensionOf(name ?? (typeof value["path"] === "string" ? value["path"] : ""));
    return {
      name: name ?? blobId,
      src,
      download: src,
      kind: kindOfExtension(extension),
    };
  }
  const path =
    (typeof value["url"] === "string" && value["url"]) ||
    (typeof value["src"] === "string" && value["src"]) ||
    (typeof value["path"] === "string" && value["path"]) ||
    null;
  if (path === null) return null;
  return fileRefFromString(path, name, forced || value["url"] !== undefined || value["path"] !== undefined);
}

export function isTextFile(kind: OutputFileKind): boolean {
  return kind === "text";
}
