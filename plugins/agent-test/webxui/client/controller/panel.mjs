// 扩展面板 controller：panel 扩展入口列表、iframe 令牌/打开/关闭与面板命令。
import { getExtensionBridge } from "../extensions/bridge.mjs";
import {
  panelPlacement,
  resolvePanelEntryUrl,
  validatePanelToken,
} from "../extensions/panel-bridge.mjs";
import { textOf } from "./message-view.mjs";

export function createPanelController({
  invoke,
  publish,
  isDisposed,
  reportError,
  sendPrompt,
  getSelectedProject,
  getSessionId,
  resolvePanel,
  setDraft,
  setFilePreview,
  resetSessionView,
  refresh,
}) {
  let panel = null;
  let panelSeq = 0;
  let panelRequestSeq = 0;
  let notice = "";

  function snapshot() {
    return panel;
  }

  function noticeText() {
    return notice;
  }

  function extensionsList() {
    const bridge = getExtensionBridge();
    if (bridge === null) return [];
    return bridge.activeExtensions("panel").map((record) => ({
      id: record.id,
      title: record.title || record.id,
      placement: panelPlacement(record.placement),
      icon: record.icon ?? null,
      permissions: Array.isArray(record.permissions) ? record.permissions : [],
    }));
  }

  function dropInactivePanel() {
    if (panel === null) return;
    if (!extensionsList().some((item) => item.id === panel.id)) {
      panel = null;
      panelRequestSeq += 1;
    }
  }

  async function handle(intent, payload) {
    if (!intent.startsWith("panel")) return null;
        if (intent === "panelOpen") {
          const id = textOf(payload?.id);
          const bridge = getExtensionBridge();
          const record = bridge?.activeExtensions("panel").find((item) => item.id === id);
          if (!record) return { accepted: false, error: reportError("面板扩展不存在或未启用") };
          const pluginId =
            record.source?.kind === "plugin"
              ? textOf(record.source.pluginId || record.pluginId)
              : "";
          if (pluginId === "") {
            return { accepted: false, error: reportError("内置 panel 扩展暂不支持 iframe 宿主") };
          }
          const requestSeq = ++panelRequestSeq;
          const token = await resolvePanel(pluginId);
          if (isDisposed() || requestSeq !== panelRequestSeq) {
            return { accepted: false, reason: "stale" };
          }
          const validated = validatePanelToken(
            token,
            pluginId,
            globalThis.location?.href ?? "http://localhost/",
          );
          const entryUrl = resolvePanelEntryUrl(record.entry, validated.baseUrl);
          const view = typeof payload?.view === "string" ? payload.view : "";
          const filter =
            payload?.filter !== null && typeof payload?.filter === "object"
              ? payload.filter
              : null;
          panel = {
            seq: ++panelSeq,
            id: record.id,
            title: textOf(record.title) || record.id,
            placement: panelPlacement(record.placement),
            entryUrl,
            permissions: Array.isArray(record.permissions) ? record.permissions : [],
            pluginId,
            ...(view === "" ? {} : { view }),
            ...(filter === null ? {} : { filter }),
            expiresAt: Date.now() + validated.expiresIn * 1000,
          };
          publish();
          return { accepted: true };
        }
        if (intent === "panelClose") {
          panelRequestSeq += 1;
          panel = null;
          publish();
          return { accepted: true };
        }
        if (intent === "panelInsertPrompt") {
          const text = textOf(payload?.text);
          setDraft(text);
          if (payload?.send === true) return sendPrompt({ text, attachments: [] });
          publish();
          return { accepted: true };
        }
        if (intent === "panelNewSession") {
          const text = textOf(payload?.text);
          const title = textOf(payload?.title).trim();
          const project = getSelectedProject();
          await invoke("session_new", {
            ...(project === "" ? {} : { project }),
            ...(title === "" ? {} : { title }),
          });
          resetSessionView();
          setDraft(text);
          await refresh();
          return { accepted: true };
        }
        if (intent === "panelOpenFile") {
          const path = textOf(payload?.filePath ?? payload?.path).trim();
          const panelWorkspace = textOf(payload?.workspace).trim();
          if (path === "") return { accepted: false, error: reportError("缺少文件路径") };
          const sessionId = getSessionId();
          const baseArgs = {
            ...(sessionId === "" ? {} : { session_id: sessionId }),
            path,
          };
          let preview = null;
          let usedWorkspace = panelWorkspace;
          if (panelWorkspace !== "") {
            try {
              preview = await invoke("file_preview", { ...baseArgs, workspace: panelWorkspace });
            } catch {
              preview = null;
            }
          }
          if (preview === null || typeof preview !== "object") {
            try {
              preview = await invoke("file_preview", baseArgs);
            } catch {
              preview = null;
            }
            usedWorkspace = "";
          }
          if (preview === null || typeof preview !== "object") {
            return { accepted: false, error: reportError("文件预览返回格式错误") };
          }
          setFilePreview({
            name: textOf(preview.name) || path,
            path: textOf(preview.path) || path,
            mime: textOf(preview.mime),
            kind: textOf(preview.kind),
            size: Number.isFinite(Number(preview.size)) ? Number(preview.size) : 0,
            revealSupported: preview.reveal_supported !== false,
            ...(typeof preview.data_url === "string" ? { url: preview.data_url } : {}),
            ...(typeof preview.text === "string" ? { text: preview.text } : {}),
            ...(usedWorkspace === "" ? {} : { workspace: usedWorkspace }),
            downloadBase64: "",
          });
          panel = null;
          publish();
          return { accepted: true };
        }
        if (intent === "panelRevealPath") {
          const path = textOf(payload?.filePath ?? payload?.path).trim();
          const panelWorkspace = textOf(payload?.workspace).trim();
          if (path === "") return { accepted: false, error: reportError("缺少文件路径") };
          await invoke("reveal_path", {
            ...(getSessionId() === "" ? {} : { session_id: getSessionId() }),
            path,
            ...(panelWorkspace === "" ? {} : { workspace: panelWorkspace }),
          });
          return { accepted: true };
        }
        if (intent === "panelNotify") {
          notice = textOf(payload?.message);
          publish();
          return { accepted: true };
        }
    return null;
  }

  return {
    snapshot,
    noticeText,
    extensionsList,
    dropInactivePanel,
    handle,
  };
}
