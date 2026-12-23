// 文件预览 controller：附件打开、预览关闭、下载与定位。
import { textOf } from "./message-view.mjs";

export function createFileController({ invoke, publish, fail, getSessionId }) {
  let previewState = null;
  let fileDownloadSeq = 0;

  function snapshot() {
    return previewState;
  }

  function setFilePreview(value) {
    previewState = value;
  }

  async function handle(intent, payload) {
    if (!["attachmentOpen", "filePreviewClose", "fileDownload", "fileReveal"].includes(intent)) {
      return null;
    }
        if (intent === "attachmentOpen") {
          const attachment =
            payload?.attachment !== null && typeof payload?.attachment === "object"
              ? payload.attachment
              : payload;
          const target = textOf(attachment?.filePath ?? attachment?.path);
          const name = textOf(attachment?.name);
          if (target === "") return { accepted: false, error: fail("缺少附件路径") };
          const preview = await invoke("file_preview", {
            ...(getSessionId() === "" ? {} : { session_id: getSessionId() }),
            path: target,
          });
          if (preview === null || typeof preview !== "object") {
            return { accepted: false, error: fail("文件预览返回格式错误") };
          }
          previewState = {
            name: textOf(preview.name) || name || "文件",
            path: textOf(preview.path) || target,
            mime: textOf(preview.mime),
            kind: textOf(preview.kind),
            size: Number.isFinite(Number(preview.size)) ? Number(preview.size) : 0,
            revealSupported: preview.reveal_supported !== false,
            ...(typeof preview.data_url === "string" ? { url: preview.data_url } : {}),
            ...(typeof preview.text === "string" ? { text: preview.text } : {}),
            downloadBase64: "",
          };
          publish();
          return { accepted: true };
        }
        if (
          intent === "filePreviewClose"
        ) {
          previewState = null;
          publish();
          return { accepted: true };
        }
        if (intent === "fileDownload") {
          if (previewState === null) return { accepted: false, error: fail("没有打开的文件预览") };
          const downloaded = await invoke("file_download", {
            ...(getSessionId() === "" ? {} : { session_id: getSessionId() }),
            path: previewState.path,
            ...(typeof previewState.workspace === "string" && previewState.workspace !== ""
              ? { workspace: previewState.workspace }
              : {}),
          });
          if (
            downloaded === null ||
            typeof downloaded !== "object" ||
            typeof downloaded.base64 !== "string"
          ) {
            return { accepted: false, error: fail("文件下载返回格式错误") };
          }
          previewState = {
            ...previewState,
            downloadBase64: downloaded.base64,
            downloadSeq: ++fileDownloadSeq,
            downloadName: textOf(downloaded.name) || previewState.name,
            downloadMime: textOf(downloaded.mime) || previewState.mime,
          };
          publish();
          return { accepted: true };
        }
        if (intent === "fileReveal") {
          if (previewState === null) return { accepted: false, error: fail("没有打开的文件预览") };
          await invoke("reveal_path", {
            ...(getSessionId() === "" ? {} : { session_id: getSessionId() }),
            path: previewState.path,
            ...(typeof previewState.workspace === "string" && previewState.workspace !== ""
              ? { workspace: previewState.workspace }
              : {}),
          });
          return { accepted: true };
        }
    return null;
  }

  return { snapshot, setFilePreview, handle };
}
