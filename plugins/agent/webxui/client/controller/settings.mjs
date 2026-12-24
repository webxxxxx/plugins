// 设置面板 controller：设置读取、预设/MCP/扩展/项目设置 intent 与错误状态。
import { errorMessage, textOf } from "./message-view.mjs";
export function createSettingsController({
  invoke,
  publish,
  isDisposed,
  refresh,
  refreshProjectState,
  onExtensionsChanged,
  setExtensionState,
}) {
  let open = false;
  let state = {
    loaded: false,
    loading: false,
    error: "",
    preferences: null,
    presets: null,
    mcp: null,
    mcpDiagnostics: null,
    extensions: null,
    extensionsLoading: false,
    projects: null,
    directoryListing: null,
    tab: "general",
    actionSeq: 0,
    actionAccepted: false,
  };
  let version = 0;
  let actionSeq = 0;
  const ERROR_TOAST_MS = 4000;
  let errorTimer = null;
  const writeIntents = new Set([
    "settingsSetPreference",
    "settingsPresetSave",
    "settingsPresetActivate",
    "settingsPresetDelete",
    "settingsMcpSave",
    "settingsMcpDelete",
    "settingsMcpToggleTool",
    "settingsExtensionsRefresh",
    "settingsExtensionsSetEnabled",
    "settingsUngroupedMigrate",
    "settingsProjectOpen",
    "settingsProjectCreate",
    "settingsProjectRename",
    "settingsProjectMigrate",
    "settingsProjectDelete",
  ]);

  function snapshot() {
    return state;
  }

  function isOpen() {
    return open;
  }

  function cancelErrorTimer() {
    if (errorTimer !== null) {
      clearTimeout(errorTimer);
      errorTimer = null;
    }
  }

  function scheduleErrorClear(message) {
    cancelErrorTimer();
    errorTimer = setTimeout(() => {
      errorTimer = null;
      if (isDisposed() || state.error !== message) return;
      state = { ...state, error: "" };
      publish();
    }, ERROR_TOAST_MS);
    errorTimer?.unref?.();
  }

  function fail(cause) {
    const message = errorMessage(cause);
    state = { ...state, loading: false, extensionsLoading: false, error: message };
    publish();
    scheduleErrorClear(message);
    return message;
  }

  async function load() {
    const current = ++version;
    cancelErrorTimer();
    state = { ...state, loading: true, error: "" };
    publish();
    try {
      const [presets, preferences, mcp, extensions, projects] = await Promise.all([
        invoke("presets_list", {}),
        invoke("preferences_get", {}),
        invoke("mcp_list", {}),
        invoke("extensions_list", {}),
        invoke("projects_list", {}),
      ]);
      if (isDisposed() || current !== version) return "";
      state = {
        loaded: true,
        loading: false,
        error: "",
        preferences,
        presets,
        mcp,
        mcpDiagnostics: state.mcpDiagnostics,
        extensions,
        extensionsLoading: false,
        projects,
        directoryListing: state.directoryListing,
        tab: state.tab,
        actionSeq: state.actionSeq,
        actionAccepted: state.actionAccepted,
      };
      publish();
      return "";
    } catch (cause) {
      if (isDisposed() || current !== version) return "";
      return fail(cause);
    }
  }

  async function refreshIfOpen() {
    if (!open) return "";
    return load();
  }

  function markAction(result) {
    if (result?.accepted === true && state.error !== "") {
      cancelErrorTimer();
      state = { ...state, error: "" };
    }
    state = {
      ...state,
      actionSeq: ++actionSeq,
      actionAccepted: result?.accepted === true,
    };
    publish();
  }

  async function handle(intent, payload) {
    const tracked = writeIntents.has(intent);
    try {
      const result = await handleIntent(intent, payload);
      if (tracked && result !== null) markAction(result);
      return result;
    } catch (cause) {
      if (tracked) markAction({ accepted: false, error: errorMessage(cause) });
      throw cause;
    }
  }

  async function handleIntent(intent, payload) {
        if (intent === "settingsDirectoryList") {
          const directory = textOf(payload?.directory).trim();
          try {
            const listing = await invoke(
              "list_directories",
              directory === "" ? {} : { path: directory },
            );
            state = {
              ...state,
              directoryListing:
                listing !== null && typeof listing === "object"
                  ? { ...listing, error: "" }
                  : { path: "", parent: null, entries: [], truncated: false, error: "" },
            };
            publish();
            return { accepted: true };
          } catch (cause) {
            const message = cause instanceof Error ? cause.message : String(cause);
            state = {
              ...state,
              directoryListing: {
                ...(state.directoryListing ?? {}),
                error: message,
              },
            };
            publish();
            return { accepted: false, error: message };
          }
        }
        if (intent === "settingsUngroupedMigrate") {
          const location = textOf(payload?.location).trim();
          if (location === "") {
            return { accepted: false, error: fail("缺少迁移位置") };
          }
          await invoke("ungrouped_migrate", { location });
          const message = await refreshProjectState();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsProjectOpen") {
          const path = textOf(payload?.directory).trim();
          if (path === "") return { accepted: false, error: fail("缺少项目目录") };
          await invoke("project_open", { path });
          const message = await refreshProjectState();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsProjectCreate") {
          const name = textOf(payload?.name).trim();
          if (name === "") return { accepted: false, error: fail("缺少项目名称") };
          const location = textOf(payload?.location).trim();
          await invoke("project_create", location === "" ? { name } : { name, location });
          const message = await refreshProjectState();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsProjectRename") {
          const name = textOf(payload?.name);
          const newName = textOf(payload?.new_name).trim();
          if (name === "" || newName === "") {
            return { accepted: false, error: fail("缺少项目名称") };
          }
          await invoke("project_rename", { name, new_name: newName });
          const message = await refreshProjectState();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsProjectMigrate") {
          const name = textOf(payload?.name);
          const location = textOf(payload?.location).trim();
          if (name === "" || location === "") {
            return { accepted: false, error: fail("缺少项目名称或迁移位置") };
          }
          await invoke("project_migrate", { name, location });
          const message = await refreshProjectState();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsProjectDelete") {
          const name = textOf(payload?.name);
          if (name === "") return { accepted: false, error: fail("缺少项目名称") };
          await invoke("project_delete", { name });
          const message = await refreshProjectState();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsProjectReveal") {
          const name = textOf(payload?.name);
          if (name === "") return { accepted: false, error: fail("缺少项目名称") };
          await invoke("project_reveal", { name });
          return { accepted: true };
        }
        if (intent === "settingsOpen") {
          open = true;
          const tab = textOf(payload?.tab);
          if (["general", "presets", "mcp", "extensions", "projects"].includes(tab)) {
            state = { ...state, tab };
          }
          publish();
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsTabSelect") {
          const tab = textOf(payload?.tab);
          if (!["general", "presets", "mcp", "extensions", "projects"].includes(tab)) {
            return { accepted: false, error: fail("未知设置页签") };
          }
          cancelErrorTimer();
          state = { ...state, tab, error: "" };
          publish();
          return { accepted: true };
        }
        if (intent === "settingsClose") {
          cancelErrorTimer();
          open = false;
          state = { ...state, error: "" };
          publish();
          return { accepted: true };
        }
        if (intent === "settingsRefresh") {
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsSetPreference") {
          const enabled = payload?.suggestionsEnabled;
          if (typeof enabled !== "boolean") {
            return { accepted: false, error: fail("suggestionsEnabled 必须是布尔值") };
          }
          const preferences = await invoke("preferences_set", { suggestionsEnabled: enabled });
          state = {
            ...state,
            preferences:
              preferences !== null && typeof preferences === "object"
                ? preferences
                : { suggestionsEnabled: enabled },
            error: "",
          };
          publish();
          return { accepted: true };
        }
        if (intent === "settingsPresetSave") {
          const input = {};
          for (const key of [
            "id",
            "name",
            "description",
            "system_prompt",
            "skills_root",
            "auto_approve",
            "approval_timeout_secs",
            "tool_groups",
            "host_tools",
            "resident_host_tools",
          ]) {
            if (payload !== null && typeof payload === "object" && key in payload) {
              input[key] = payload[key];
            }
          }
          if (typeof input.name !== "string" || input.name.trim() === "") {
            return { accepted: false, error: fail("缺少预设名称") };
          }
          await invoke("preset_save", input);
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsPresetActivate") {
          const id = textOf(payload?.id);
          if (id === "") return { accepted: false, error: fail("缺少预设 id") };
          await invoke("preset_activate", { id });
          await refresh();
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsPresetDelete") {
          const id = textOf(payload?.id);
          if (id === "") return { accepted: false, error: fail("缺少预设 id") };
          await invoke("preset_delete", { id });
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsMcpSave") {
          const input = {};
          for (const key of [
            "id",
            "name",
            "description",
            "projects",
            "all_projects",
            "enabled",
            "allow_tools",
            "deny_tools",
          ]) {
            if (payload !== null && typeof payload === "object" && key in payload) {
              input[key] = payload[key];
            }
          }
          if (typeof input.name !== "string" || input.name.trim() === "") {
            return { accepted: false, error: fail("缺少 MCP server 名称") };
          }
          await invoke("mcp_save", input);
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsMcpDelete") {
          const id = textOf(payload?.id);
          if (id === "") return { accepted: false, error: fail("缺少 MCP 分配 id") };
          await invoke("mcp_delete", { id });
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsMcpDiagnostics") {
          const diagnostics = await invoke("mcp_diagnostics", {});
          state = { ...state, mcpDiagnostics: diagnostics };
          publish();
          return { accepted: true };
        }
        if (intent === "settingsMcpToggleTool") {
          const server = textOf(payload?.server);
          const tool = textOf(payload?.tool);
          if (server === "" || tool === "" || typeof payload?.allowed !== "boolean") {
            return { accepted: false, error: fail("缺少 MCP 工具切换参数") };
          }
          await invoke("mcp_toggle_tool", { server, tool, allowed: payload.allowed });
          const diagnostics = await invoke("mcp_diagnostics", {});
          state = { ...state, mcpDiagnostics: diagnostics };
          const message = await load();
          return message === "" ? { accepted: true } : { accepted: false, error: message };
        }
        if (intent === "settingsExtensionsRefresh") {
          cancelErrorTimer();
          state = { ...state, extensionsLoading: true, error: "" };
          publish();
          try {
            const extensions = await invoke("extensions_refresh", {});
            state = { ...state, extensions, extensionsLoading: false };
            await setExtensionState(extensions);
            onExtensionsChanged();
            publish();
            return { accepted: true };
          } catch (cause) {
            const message = fail(cause);
            return { accepted: false, error: message };
          }
        }
        if (
          intent === "settingsExtensionsSetEnabled"
        ) {
          const id = textOf(payload?.id);
          if (id === "" || typeof payload?.enabled !== "boolean") {
            return { accepted: false, error: fail("缺少扩展 id 或启用状态") };
          }
          const extensions = await invoke("extensions_set_enabled", {
            id,
            enabled: payload.enabled,
          });
          state = { ...state, extensions };
          await setExtensionState(extensions);
          onExtensionsChanged();
          publish();
          return { accepted: true };
        }
  return null;
  }

  return {
    snapshot,
    isOpen,
    fail,
    load,
    refreshIfOpen,
    handle,
  };
}
