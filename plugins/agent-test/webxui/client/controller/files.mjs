// 文件预览 controller：附件打开、文件标签切换/关闭、下载与定位。
import { textOf } from "./message-view.mjs";

function isMarkdownName(name) {
  return /\.(?:md|markdown)$/i.test(name);
}

function stripMarkdownFrontmatter(text) {
  return text.replace(/^\uFEFF?---\r?\n[\s\S]*?\r?\n---(?:\r?\n|$)/, "");
}

export function createFileController({ invoke, publish, fail, getSessionId }) {
  let previewState = null;
  let fileDownloadSeq = 0;
  let fileTabs = [];
  let activeKey = "";

  function snapshot() {
    return previewState;
  }

  function tabs() {
    return fileTabs.map((tab) => ({ key: tab.key, name: tab.name, title: tab.name }));
  }

  function activeFileKey() {
    return activeKey;
  }

  function previewOf(value, fallbackName, fallbackPath, workspace) {
    const path = textOf(value.path) || fallbackPath;
    const name = textOf(value.name) || fallbackName || "文件";
    const rawText = typeof value.text === "string" ? value.text : "";
    const markdownText = isMarkdownName(name) && rawText !== "" ? stripMarkdownFrontmatter(rawText) : "";
    return {
      name,
      path,
      mime: textOf(value.mime),
      kind: textOf(value.kind),
      size: Number.isFinite(Number(value.size)) ? Number(value.size) : 0,
      revealSupported: value.reveal_supported !== false && value.revealSupported !== false,
      ...(typeof value.data_url === "string"
        ? { url: value.data_url }
        : typeof value.url === "string"
          ? { url: value.url }
          : {}),
      ...(typeof value.text === "string" ? { text: value.text } : {}),
      ...(markdownText === "" ? {} : { markdownText }),
      ...(workspace === "" ? {} : { workspace }),
      downloadBase64: "",
    };
  }

  function openPreviewTab(value) {
    if (value === null || typeof value !== "object") return;
    const workspace = textOf(value.workspace);
    const preview = previewOf(value, textOf(value.name), textOf(value.path), workspace);
    if (preview.path === "") return;
    const key = `file:${workspace === "" ? "" : `${workspace}:`}${preview.path}`;
    const existing = fileTabs.find(
      (tab) => tab.data?.path === preview.path || tab.key === key,
    );
    const targetKey = existing?.key ?? key;
    fileTabs = existing
      ? fileTabs.map((tab) =>
          tab.key === targetKey ? { ...tab, name: preview.name, data: preview } : tab,
        )
      : [...fileTabs, { key, name: preview.name, data: preview }];
    activeKey = targetKey;
    previewState = preview;
  }

  function closeActiveTab() {
    if (activeKey !== "") {
      fileTabs = fileTabs.filter((tab) => tab.key !== activeKey);
    }
    activeKey = "";
    previewState = null;
  }

  function deactivate() {
    activeKey = "";
    previewState = null;
  }

  function reset() {
    fileTabs = [];
    activeKey = "";
    previewState = null;
  }

  function setFilePreview(value) {
    if (value === null || value === undefined) {
      closeActiveTab();
      return;
    }
    openPreviewTab(value);
  }

  async function handle(intent, payload) {
    if (
      ![
        "attachmentOpen",
        "fileTabSelect",
        "fileTabClose",
        "filePreviewClose",
        "fileDownload",
        "fileReveal",
      ].includes(intent)
    ) {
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
      openPreviewTab({
        ...preview,
        ...(name === "" ? {} : { name }),
        ...(textOf(attachment?.workspace) === ""
          ? {}
          : { workspace: textOf(attachment?.workspace) }),
      });
      publish();
      return { accepted: true };
    }
    if (intent === "fileTabSelect") {
      const key = textOf(payload?.key);
      const tab = fileTabs.find((item) => item.key === key);
      if (tab === undefined) return { accepted: false, error: fail("文件标签不存在") };
      activeKey = key;
      previewState = tab.data;
      publish();
      return { accepted: true };
    }
    if (intent === "fileTabClose") {
      const key = textOf(payload?.key);
      fileTabs = fileTabs.filter((tab) => tab.key !== key);
      if (activeKey === key) {
        activeKey = "";
        previewState = null;
      }
      publish();
      return { accepted: true };
    }
    if (intent === "filePreviewClose") {
      closeActiveTab();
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
      if (activeKey !== "") {
        fileTabs = fileTabs.map((tab) =>
          tab.key === activeKey ? { ...tab, data: previewState } : tab,
        );
      }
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

  return {
    snapshot,
    tabs,
    activeFileKey,
    setFilePreview,
    deactivate,
    reset,
    handle,
  };
}
