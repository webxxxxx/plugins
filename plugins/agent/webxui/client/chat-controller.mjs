// Agent 会话页 controller（WebXUI App Runtime）。
// 规则：页面只通过 controller intent 发送操作；会话/运行状态在 viewModel；
// 真实 RPC/SSE 只经 #154 capability transport，不在页面模块监听 DOM/RPC。

function parseJson(value) {
  if (typeof value !== "string") return value ?? null;
  try {
    return JSON.parse(value);
  } catch {
    return null;
  }
}

function textOf(value) {
  return typeof value === "string" ? value : value === null || value === undefined ? "" : String(value);
}

function messageParts(message) {
  if (message === null || typeof message !== "object") {
    return { content: textOf(message), reasoning: "", toolCalls: [], producedFiles: [] };
  }
  const content =
    typeof message.content === "string"
      ? message.content
      : message.tool_call_id !== undefined
        ? textOf(message.content ?? "[tool result]")
        : "";
  const reasoning = Array.isArray(message.reasoning)
    ? message.reasoning.map(textOf).join("\n")
    : textOf(message.reasoning);
  const toolCalls = Array.isArray(message.tool_calls)
    ? message.tool_calls.flatMap((call) => {
        if (call === null || typeof call !== "object") return [];
        const name = textOf(call.name);
        if (name === "") return [];
        return [
          {
            name,
            arguments:
              typeof call.arguments === "string"
                ? call.arguments
                : JSON.stringify(call.arguments ?? {}),
          },
        ];
      })
    : [];
  const producedFiles = [];
  for (const call of toolCalls) {
    if (call.name !== "write_file" && call.name !== "edit_file") continue;
    try {
      const args = JSON.parse(call.arguments);
      const path = typeof args?.path === "string" ? args.path.trim() : "";
      if (path === "" || producedFiles.some((item) => item.path === path)) continue;
      const parts = path.replaceAll("\\", "/").split("/");
      producedFiles.push({ name: parts.at(-1) || path, path });
    } catch {
      // 工具参数不是合法 JSON 时无法提取产出文件，保留工具调用展示即可。
    }
  }
  return { content, reasoning, toolCalls, producedFiles };
}

function transcriptAttachments(value) {
  if (!Array.isArray(value)) return [];
  return value.flatMap((item) => {
    if (item === null || typeof item !== "object") return [];
    const name = textOf(item.name);
    if (name === "") return [];
    return [
      {
        name,
        path: textOf(item.path),
        mime: textOf(item.mime),
        kind: textOf(item.kind),
        size: Number.isFinite(Number(item.size)) ? Number(item.size) : 0,
      },
    ];
  });
}

function toTranscriptMessages(messages, offset = 0, userTurnsBefore = 0, userAttachments = []) {
  if (!Array.isArray(messages)) return [];
  const base = Number.isFinite(offset) ? Number(offset) : 0;
  let turn = Number.isFinite(Number(userTurnsBefore)) ? Number(userTurnsBefore) : 0;
  return messages.map((message, index) => {
    const record = message !== null && typeof message === "object" ? message : {};
    const role = textOf(record.role) || "assistant";
    const id = `${textOf(record.id) || `message-${base + index}`}`;
    let attachments = [];
    if (role === "user") {
      turn += 1;
      attachments = transcriptAttachments(
        Array.isArray(userAttachments) ? userAttachments[turn - 1] : undefined,
      );
    }
    const parts = messageParts(record);
    return {
      id,
      role,
      content: parts.content,
      ...(turn > 0 ? { turn } : {}),
      ...(parts.reasoning === "" ? {} : { reasoning: parts.reasoning }),
      ...(parts.toolCalls.length === 0 ? {} : { toolCalls: parts.toolCalls }),
      ...(parts.producedFiles.length === 0 ? {} : { producedFiles: parts.producedFiles }),
      ...(attachments.length > 0 ? { attachments } : {}),
    };
  });
}

function normalizeAttachments(value) {
  if (!Array.isArray(value)) return [];
  return value.flatMap((item) => {
    if (item === null || typeof item !== "object") return [];
    const name = textOf(item.name);
    if (name === "") return [];
    return [
      {
        id: textOf(item.id) || name,
        name,
        size: Number.isFinite(Number(item.size)) ? Number(item.size) : 0,
        type: textOf(item.type || item.mime),
        status: "uploading",
      },
    ];
  });
}

/**
 * 创建会话 controller。
 * effects 由 App Runtime 注入（真实实现走 #154 CapabilityRuntime + pluginUI transport）。
 */
export async function createChatController(context) {
  const { viewModel, effects, signal, reportError } = context;
  let messages = [];
  let sessions = [];
  let projects = [];
  let running = false;
  let streamingId = null;
  let streamingReasoning = "";
  let streamingText = "";
  let streamingTools = [];
  let streamSeq = 0;
  let refreshVersion = 0;
  let sessionId = "";
  let workspace = "";
  let selectedProject = "";
  let model = "";
  let modelSelection = { provider: null, model: "", reasoning_effort: null };
  let activePreset = "";
  let agentMode = "workspace_write";
  let modelCatalog = null;
  let presetOptions = null;
  let subagentChildren = [];
  let subagentPending = [];
  let historyTurns = [];
  let childTabs = [];
  let activeTab = "main";
  let childMessages = {};
  let queuedPrompts = [];
  let queueSeq = 0;
  let messagesOffset = 0;
  let messagesTotal = 0;
  let loadingOlder = false;
  let filePreview = null;
  let usage = null;
  let contextTokens = 0;
  let contextWindow = 0;
  let compactionThreshold = 0;
  let contextPolicy = null;
  let compactions = [];
  let contextMaintenance = [];
  let contextSavings = null;
  let backgroundTasks = [];
  let backgroundJobs = [];
  let backgroundRunningCount = 0;
  let jobOutputs = {};
  let error = "";
  let pendingApprovals = [];
  let settingsOpen = false;
  let settings = {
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
  };
  let settingsVersion = 0;
  let disposed = false;
  let subscription = null;

  const write = (path, value) => viewModel.set(path, value);
  const publish = () => {
    if (disposed) return;
    const displayMessages = activeTab === "main" ? messages : childMessages[activeTab] ?? [];
    const displayTurns = activeTab === "main" ? historyTurns : [];
    write("/messages", messages);
    write("/displayMessages", displayMessages);
    write("/displayTurns", displayTurns);
    write("/hasMoreMessages", activeTab === "main" && messagesOffset > 0);
    write("/loadingOlder", loadingOlder);
    write("/activeTab", activeTab);
    write("/tabReadOnly", activeTab !== "main");
    write("/childTabs", childTabs);
    write("/subagentChildren", subagentChildren);
    write("/subagentPending", subagentPending);
    write("/historyTurns", historyTurns);
    write(
      "/queuedPrompts",
      queuedPrompts.map((item) => ({
        id: item.id,
        text: item.text,
        attachmentCount: item.attachments.length,
      })),
    );
    write("/filePreview", filePreview);
    write("/usage", usage);
    write("/contextTokens", contextTokens);
    write("/contextWindow", contextWindow);
    write("/compactionThreshold", compactionThreshold);
    write("/contextPolicy", contextPolicy);
    write("/compactions", compactions);
    write("/contextMaintenance", contextMaintenance);
    write("/contextSavings", contextSavings);
    write("/backgroundTasks", backgroundTasks);
    write("/backgroundJobs", backgroundJobs);
    write("/backgroundRunningCount", backgroundRunningCount);
    write("/jobOutputs", jobOutputs);
    write("/sessions", sessions);
    write("/projects", projects);
    write("/running", running);
    write("/sessionId", sessionId);
    write("/workspace", workspace);
    write("/selectedProject", selectedProject);
    write("/model", model);
    write("/modelSelection", modelSelection);
    write("/activePreset", activePreset);
    write("/agentMode", agentMode);
    write("/modelCatalog", modelCatalog);
    write("/presetOptions", presetOptions);
    write("/error", error);
    write("/pendingApprovals", pendingApprovals);
    write("/settingsOpen", settingsOpen);
    write("/settings", settings);
  };

  function fail(cause) {
    const message = cause instanceof Error ? cause.message : String(cause);
    error = message;
    publish();
    return message;
  }

  function settingsFail(cause) {
    const message = cause instanceof Error ? cause.message : String(cause);
    settings = { ...settings, loading: false, error: message };
    publish();
    return message;
  }

  async function loadSettings() {
    const version = ++settingsVersion;
    settings = { ...settings, loading: true, error: "" };
    publish();
    try {
      const [presets, preferences, mcp, extensions, projects] = await Promise.all([
        invoke("presets_list", {}),
        invoke("preferences_get", {}),
        invoke("mcp_list", {}),
        invoke("extensions_list", {}),
        invoke("projects_list", {}),
      ]);
      if (disposed || version !== settingsVersion) return "";
      settings = {
        loaded: true,
        loading: false,
        error: "",
        preferences,
        presets,
        mcp,
        mcpDiagnostics: settings.mcpDiagnostics,
        extensions,
        extensionsLoading: false,
        projects,
        directoryListing: settings.directoryListing,
        tab: settings.tab,
      };
      publish();
      return "";
    } catch (cause) {
      if (disposed || version !== settingsVersion) return "";
      return settingsFail(cause);
    }
  }

  async function invoke(name, input) {
    return parseJson(await effects.invoke(name, input, { signal }));
  }

  async function refresh() {
    const version = ++refreshVersion;
    const data = await invoke("state", {});
    if (disposed || version !== refreshVersion) return;
    if (data === null || typeof data !== "object") {
      throw new Error("state capability 返回格式错误");
    }
    if (Array.isArray(data.messages)) {
      messages = toTranscriptMessages(
        data.messages,
        data.messages_offset,
        data.user_turns_before,
        data.user_attachments,
      );
    }
    if (data.messages_offset !== undefined) messagesOffset = Number(data.messages_offset) || 0;
    if (data.messages_total !== undefined) messagesTotal = Number(data.messages_total) || 0;
    if (Array.isArray(data.sessions)) sessions = data.sessions;
    if (Array.isArray(data.projects)) projects = data.projects;
    if (typeof data.session_id === "string") sessionId = data.session_id;
    if (typeof data.workspace === "string") workspace = data.workspace;
    if ("selected_project" in data) {
      selectedProject = typeof data.selected_project === "string" ? data.selected_project : "";
    } else if (typeof data.project === "string") {
      selectedProject = data.project;
    }
    if (typeof data.model === "string") model = data.model;
    if (data.model_selection !== null && typeof data.model_selection === "object") {
      modelSelection = data.model_selection;
    } else {
      modelSelection = { ...modelSelection, model };
    }
    if (typeof data.active_preset === "string") activePreset = data.active_preset;
    if (typeof data.agent_mode === "string") agentMode = data.agent_mode;
    if (typeof data.running === "boolean") running = data.running;
    if (Array.isArray(data.pending_approvals)) pendingApprovals = data.pending_approvals;
    if (data.subagent_children !== null && typeof data.subagent_children === "object") {
      subagentChildren = Array.isArray(data.subagent_children.children)
        ? data.subagent_children.children
        : [];
      subagentPending = Array.isArray(data.subagent_children.pending)
        ? data.subagent_children.pending
        : [];
    }
    if (data.history_turns !== null && typeof data.history_turns === "object") {
      historyTurns = Array.isArray(data.history_turns.turns) ? data.history_turns.turns : [];
    }
    if (data.usage !== null && typeof data.usage === "object") usage = data.usage;
    if (data.context_tokens !== undefined) contextTokens = Number(data.context_tokens) || 0;
    if (data.context_window !== undefined) contextWindow = Number(data.context_window) || 0;
    if (data.compaction_threshold !== undefined) {
      compactionThreshold = Number(data.compaction_threshold) || 0;
    }
    if (data.context_policy !== null && typeof data.context_policy === "object") {
      contextPolicy = data.context_policy;
    }
    if (Array.isArray(data.compactions)) compactions = data.compactions;
    if (Array.isArray(data.context_maintenance)) contextMaintenance = data.context_maintenance;
    if (data.context_savings !== null && typeof data.context_savings === "object") {
      contextSavings = data.context_savings;
    }
    if (data.background_tasks !== null && typeof data.background_tasks === "object") {
      backgroundTasks = Array.isArray(data.background_tasks.tasks) ? data.background_tasks.tasks : [];
      backgroundJobs = Array.isArray(data.background_tasks.jobs) ? data.background_tasks.jobs : [];
      backgroundRunningCount = Number(data.background_tasks.running_count) || 0;
    }
    if (running) {
      streamingId = messages.at(-1)?.role === "assistant" ? messages.at(-1).id : streamingId;
    }
    error = "";
    publish();
  }

  async function refreshProjectState() {
    await refresh();
    if (!settingsOpen) return "";
    return loadSettings();
  }

  function appendLocalMessage(role, content, status) {
    const id = `local-${role}-${++streamSeq}`;
    messages = [...messages, { id, role, content, ...(status === undefined ? {} : { status }) }];
    if (role === "assistant" && status === "streaming") {
      streamingId = id;
      streamingReasoning = "";
      streamingText = "";
      streamingTools = [];
    }
    publish();
    return id;
  }

  function updateStreaming() {
    if (streamingId === null) {
      appendLocalMessage("assistant", streamingText, "streaming");
      return;
    }
    messages = messages.map((message) => {
      if (message.id !== streamingId) return message;
      return {
        ...message,
        content: streamingText,
        ...(streamingReasoning === "" ? {} : { reasoning: streamingReasoning }),
        ...(streamingTools.length === 0 ? {} : { toolCalls: streamingTools }),
      };
    });
    publish();
  }

  function settleStreaming() {
    if (streamingId === null) return;
    messages = messages.map((message) => {
      if (message.id !== streamingId) return message;
      const { status: _status, ...rest } = message;
      return rest;
    });
    streamingId = null;
    streamingReasoning = "";
    streamingText = "";
    streamingTools = [];
    publish();
  }

  function settleStreamingWithoutPublish() {
    if (streamingId === null) return;
    messages = messages.map((message) => {
      if (message.id !== streamingId) return message;
      const { status: _status, ...rest } = message;
      return rest;
    });
    streamingId = null;
    streamingReasoning = "";
    streamingText = "";
    streamingTools = [];
  }

  function drainQueue() {
    if (disposed || running || queuedPrompts.length === 0) return;
    const [next, ...rest] = queuedPrompts;
    queuedPrompts = rest;
    publish();
    void send({ text: next.text, attachments: next.attachments }, { fromQueue: true });
  }

  function handleEvent(event) {
    if (disposed || event === null || typeof event !== "object") return;
    if (event.type === "transport_reset") {
      void refresh().catch(reportError);
      return;
    }
    if (event.type === "transcript") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      if (typeof event.session_id === "string" && event.session_id !== "") sessionId = event.session_id;
      if (typeof event.running === "boolean") running = event.running;
      if (Array.isArray(event.messages)) {
        messages = toTranscriptMessages(
          event.messages,
          event.messages_offset,
          event.user_turns_before,
          event.user_attachments,
        );
        if (event.messages_offset !== undefined) {
          messagesOffset = Number(event.messages_offset) || 0;
        }
        if (event.messages_total !== undefined) messagesTotal = Number(event.messages_total) || 0;
        streamingId = null;
        streamingReasoning = "";
        streamingText = "";
        streamingTools = [];
      }
      publish();
      return;
    }
    if (event.type === "state") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      if (typeof event.running === "boolean") {
        running = event.running;
        publish();
      }
      return;
    }
    if (event.type === "turn_done") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      running = false;
      if (Array.isArray(event.messages)) {
        messages = toTranscriptMessages(
          event.messages,
          event.messages_offset,
          event.user_turns_before,
          event.user_attachments,
        );
        if (event.messages_offset !== undefined) {
          messagesOffset = Number(event.messages_offset) || 0;
        }
        if (event.messages_total !== undefined) messagesTotal = Number(event.messages_total) || 0;
      } else {
        settleStreamingWithoutPublish();
      }
      streamingId = null;
      streamingReasoning = "";
      streamingText = "";
      streamingTools = [];
      publish();
      void refresh().catch(reportError);
      drainQueue();
      return;
    }
    if (event.type === "agent_event") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const inner = event.event ?? {};
      if (inner.type === "text_delta") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        streamingText += textOf(inner.delta);
        updateStreaming();
        return;
      }
      if (inner.type === "reasoning_delta") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        streamingReasoning += textOf(inner.delta);
        updateStreaming();
        return;
      }
      if (inner.type === "tool_call_finished") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        const name = textOf(inner.name ?? inner.tool_name) || "tool";
        const args =
          typeof inner.arguments === "string"
            ? inner.arguments
            : JSON.stringify(inner.arguments ?? {});
        streamingTools = [...streamingTools, { name, arguments: args }];
        updateStreaming();
        return;
      }
      if (inner.type === "tool_call_started" || inner.type === "tool_call_completed") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        updateStreaming();
        return;
      }
      if (inner.type === "turn_done" || inner.type === "cancelled") {
        running = false;
        const last = messages.at(-1);
        if (last?.role === "assistant") {
          messages = messages.map((message) => {
            if (message.id !== last.id) return message;
            const { status: _status, ...rest } = message;
            return {
              ...rest,
              content:
                rest.content === "" ? textOf(inner.message?.content ?? "") : rest.content,
            };
          });
        }
        streamingId = null;
        streamingReasoning = "";
        streamingText = "";
        streamingTools = [];
        publish();
        void refresh().catch(reportError);
        drainQueue();
        return;
      }
      if (inner.type === "error" || inner.type === "model_error") {
        running = false;
        settleStreaming();
        fail(textOf(inner.message || inner.error) || "运行失败");
        return;
      }
      if (inner.type === "model_done") return;
      if (inner.type === "usage") {
        if (inner.session_usage !== null && typeof inner.session_usage === "object") {
          usage = inner.session_usage;
          publish();
        }
        return;
      }
      if (inner.type === "compaction") {
        compactions = [...compactions, inner];
        if (typeof inner.tokens_after === "number") contextTokens = inner.tokens_after;
        publish();
        return;
      }
      if (inner.type === "context_maintenance") {
        contextMaintenance = [...contextMaintenance, inner].slice(-50);
        if (typeof inner.tokens_after === "number") contextTokens = inner.tokens_after;
        publish();
        return;
      }
      return;
    }
    if (event.type === "approval_request") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const request = event.request ?? event;
      const toolCallId = textOf(request.tool_call_id);
      if (toolCallId === "" || pendingApprovals.some((item) => textOf(item.tool_call_id) === toolCallId)) return;
      pendingApprovals = [...pendingApprovals, request];
      publish();
      return;
    }
    if (event.type === "approval_timeout") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const toolCallId = textOf(event.tool_call_id);
      pendingApprovals = pendingApprovals.filter((item) => textOf(item.tool_call_id) !== toolCallId);
      publish();
    }
  }

  async function send(payload, options = {}) {
    if (activeTab !== "main" && options.fromQueue !== true) {
      return { accepted: false, reason: "tab-readonly" };
    }
    const text = textOf(payload?.text);
    const rawAttachments = Array.isArray(payload?.attachments) ? payload.attachments : [];
    if (running) {
      if (text.trim() === "" && rawAttachments.length === 0) {
        return { accepted: false, reason: "empty" };
      }
      queuedPrompts = [
        ...queuedPrompts,
        { id: `queue-${++queueSeq}`, text, attachments: rawAttachments },
      ];
      publish();
      return { accepted: true, queued: true };
    }
    refreshVersion += 1;
    const attachments = normalizeAttachments(payload?.attachments);
    if (text.trim() === "" && attachments.length === 0) return { accepted: false, reason: "empty" };
    running = true;
    error = "";
    publish();
    appendLocalMessage("user", text);
    appendLocalMessage("assistant", "", "streaming");
    try {
      if (sessionId === "") await refresh();
      const uploaded = [];
      for (const attachment of attachments) {
        const file = Array.isArray(payload.attachments)
          ? payload.attachments.find((item) => item && item.id === attachment.id)
          : undefined;
        const result = await invoke("attachment_upload", {
          session_id: sessionId,
          name: attachment.name,
          mime: attachment.type,
          data_base64: typeof file?.dataBase64 === "string" ? file.dataBase64 : "",
        });
        if (result?.attachment !== undefined) uploaded.push(result.attachment);
      }
      await invoke("chat", {
        prompt: text,
        ...(uploaded.length === 0 ? {} : { attachments: uploaded }),
      });
      return { accepted: true };
    } catch (cause) {
      running = false;
      settleStreaming();
      const message = fail(cause);
      return { accepted: false, error: message };
    }
  }

  async function handle(intent, payload) {
    if (intent === "message.send" || intent === "send") return send(payload);
    try {
      if (intent === "run.cancel" || intent === "stop") {
        await invoke("cancel", {});
        return { accepted: true };
      }
      if (intent === "approval.respond" || intent === "approve" || intent === "deny") {
        const toolCallId = textOf(payload.tool_call_id);
        const decision =
          intent === "deny" || textOf(payload.decision) === "deny" ? "deny" : "approve";
        const response = {
          tool_call_id: toolCallId,
          session_id: textOf(payload.session_id) || sessionId,
          decision,
          ...(payload.remember === true ? { remember: true } : {}),
        };
        await invoke("approve", response);
        pendingApprovals = pendingApprovals.filter((item) => textOf(item.tool_call_id) !== toolCallId);
        publish();
        return { accepted: true };
      }
      if (intent === "session.select" || intent === "sessionSelect") {
        await invoke("session_switch", { session_id: textOf(payload.session_id) });
        streamingId = null;
        childTabs = [];
        activeTab = "main";
        childMessages = {};
        await refresh();
        return { accepted: true };
      }
      if (intent === "session.new" || intent === "sessionNew") {
        const project = textOf(payload?.project) || selectedProject;
        await invoke("session_new", project === "" ? {} : { project });
        streamingId = null;
        childTabs = [];
        activeTab = "main";
        childMessages = {};
        await refresh();
        return { accepted: true };
      }
      if (intent === "session.pin" || intent === "sessionPin") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_pin", { session_id: target, pinned: payload?.pinned === true });
        await refresh();
        return { accepted: true };
      }
      if (intent === "session.rename" || intent === "sessionRename") {
        const target = textOf(payload?.session_id);
        const title = textOf(payload?.title).trim();
        if (target === "" || title === "") {
          return { accepted: false, error: fail("缺少 session_id 或标题") };
        }
        await invoke("session_rename", { session_id: target, title });
        await refresh();
        return { accepted: true };
      }
      if (intent === "session.archive" || intent === "sessionArchive") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_archive", { session_id: target });
        await refresh();
        return { accepted: true };
      }
      if (intent === "session.unarchive" || intent === "sessionUnarchive") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_unarchive", { session_id: target });
        await refresh();
        return { accepted: true };
      }
      if (intent === "session.fork" || intent === "sessionFork") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_fork", { session_id: target });
        streamingId = null;
        childTabs = [];
        activeTab = "main";
        childMessages = {};
        await refresh();
        return { accepted: true };
      }
      if (intent === "session.delete" || intent === "sessionDelete") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_delete", { session_id: target });
        if (target === sessionId) {
          streamingId = null;
          childTabs = [];
          activeTab = "main";
          childMessages = {};
        }
        await refresh();
        return { accepted: true };
      }
      if (intent === "state.refresh" || intent === "stateRefresh") {
        await refresh();
        return { accepted: true };
      }
      if (
        intent === "loadMore" ||
        intent === "history.loadOlder" ||
        intent === "loadOlderMessages"
      ) {
        if (loadingOlder || messagesOffset <= 0 || sessionId === "") {
          return { accepted: false, reason: "no-more" };
        }
        loadingOlder = true;
        publish();
        try {
          const start = Math.max(0, messagesOffset - 80);
          const data = await invoke("session_view", {
            session_id: sessionId,
            offset: start,
            limit: messagesOffset - start,
          });
          const older = toTranscriptMessages(
            Array.isArray(data?.messages) ? data.messages : [],
            data?.messages_offset,
            data?.user_turns_before,
            data?.user_attachments,
          );
          const nextOffset = Number(data?.messages_offset ?? start);
          messages = [...older, ...messages];
          messagesOffset = Number.isFinite(nextOffset) ? nextOffset : start;
          if (typeof data?.messages_total === "number") messagesTotal = data.messages_total;
          loadingOlder = false;
          publish();
          return { accepted: true };
        } catch (cause) {
          loadingOlder = false;
          publish();
          return { accepted: false, error: fail(cause) };
        }
      }
      if (intent === "jobs.refresh" || intent === "jobsRefresh") {
        const data = await invoke("jobs_list", {
          ...(sessionId === "" ? {} : { session_id: sessionId }),
        });
        if (data !== null && typeof data === "object" && Array.isArray(data.jobs)) {
          backgroundJobs = data.jobs;
          publish();
        }
        return { accepted: true };
      }
      if (intent === "job.output" || intent === "jobOutput") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少后台任务 id") };
        const data = await invoke("jobs_output", { id });
        const output = textOf(data?.job?.output ?? data?.output ?? "");
        jobOutputs = { ...jobOutputs, [id]: output };
        publish();
        return { accepted: true };
      }
      if (intent === "job.kill" || intent === "jobKill") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少后台任务 id") };
        await invoke("jobs_kill", { id });
        await refresh();
        return { accepted: true };
      }
      if (intent === "job.remove" || intent === "jobRemove") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少后台任务 id") };
        await invoke("jobs_remove", { id });
        const next = { ...jobOutputs };
        delete next[id];
        jobOutputs = next;
        await refresh();
        return { accepted: true };
      }
      if (intent === "tasks.clear" || intent === "tasksClear") {
        await invoke("background_tasks_clear", {
          ...(sessionId === "" ? {} : { session_id: sessionId }),
        });
        jobOutputs = {};
        await refresh();
        return { accepted: true };
      }
      if (intent === "attachment.open" || intent === "attachmentOpen") {
        const attachment =
          payload?.attachment !== null && typeof payload?.attachment === "object"
            ? payload.attachment
            : payload;
        const target = textOf(attachment?.filePath ?? attachment?.path);
        const name = textOf(attachment?.name);
        if (target === "") return { accepted: false, error: fail("缺少附件路径") };
        const preview = await invoke("file_preview", {
          ...(sessionId === "" ? {} : { session_id: sessionId }),
          path: target,
        });
        if (preview === null || typeof preview !== "object") {
          return { accepted: false, error: fail("文件预览返回格式错误") };
        }
        filePreview = {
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
        intent === "filePreview.close" ||
        intent === "filePreviewClose" ||
        intent === "imagePreviewClose"
      ) {
        filePreview = null;
        publish();
        return { accepted: true };
      }
      if (intent === "filePreview.download" || intent === "fileDownload") {
        if (filePreview === null) return { accepted: false, error: fail("没有打开的文件预览") };
        const downloaded = await invoke("file_download", {
          ...(sessionId === "" ? {} : { session_id: sessionId }),
          path: filePreview.path,
        });
        if (
          downloaded === null ||
          typeof downloaded !== "object" ||
          typeof downloaded.base64 !== "string"
        ) {
          return { accepted: false, error: fail("文件下载返回格式错误") };
        }
        filePreview = {
          ...filePreview,
          downloadBase64: downloaded.base64,
          downloadName: textOf(downloaded.name) || filePreview.name,
          downloadMime: textOf(downloaded.mime) || filePreview.mime,
        };
        publish();
        return { accepted: true };
      }
      if (intent === "filePreview.reveal" || intent === "fileReveal") {
        if (filePreview === null) return { accepted: false, error: fail("没有打开的文件预览") };
        await invoke("reveal_path", {
          ...(sessionId === "" ? {} : { session_id: sessionId }),
          path: filePreview.path,
        });
        return { accepted: true };
      }
      if (intent === "queue.remove" || intent === "queueRemove") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少排队消息 id") };
        queuedPrompts = queuedPrompts.filter((item) => item.id !== id);
        publish();
        return { accepted: true };
      }
      if (intent === "queue.edit" || intent === "queueEdit") {
        const id = textOf(payload?.id);
        const text = textOf(payload?.text).trim();
        const existing = queuedPrompts.find((item) => item.id === id);
        if (existing === undefined) return { accepted: false, error: fail("排队消息不存在") };
        if (text === "" && existing.attachments.length === 0) {
          return { accepted: false, error: fail("消息内容不能为空") };
        }
        queuedPrompts = queuedPrompts.map((item) =>
          item.id === id ? { ...item, text } : item,
        );
        publish();
        return { accepted: true };
      }
      if (intent === "queue.steer" || intent === "queueSteer") {
        const id = textOf(payload?.id);
        const item = queuedPrompts.find((entry) => entry.id === id);
        if (item === undefined) return { accepted: false, error: fail("排队消息不存在") };
        if (item.attachments.length > 0) {
          return {
            accepted: false,
            error: fail("运行中插话暂不支持附件，请等待当前回合结束或先停止"),
          };
        }
        queuedPrompts = queuedPrompts.filter((entry) => entry.id !== id);
        publish();
        if (!running) {
          return send({ text: item.text, attachments: [] }, { fromQueue: true });
        }
        try {
          await invoke("chat", { prompt: item.text, attachments: [], steer: true });
          appendLocalMessage("user", item.text);
          return { accepted: true };
        } catch (cause) {
          queuedPrompts = [item, ...queuedPrompts];
          publish();
          return { accepted: false, error: fail(cause) };
        }
      }
      if (intent === "subagent.open" || intent === "subagentOpen") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少子会话 id") };
        const data = await invoke("session_view", { session_id: id });
        childMessages = {
          ...childMessages,
          [id]: toTranscriptMessages(
            Array.isArray(data?.messages) ? data.messages : [],
            data?.messages_offset,
            data?.user_turns_before,
            data?.user_attachments,
          ),
        };
        const title = textOf(payload?.title) || textOf(data?.title) || id;
        childTabs = childTabs.some((tab) => tab.id === id)
          ? childTabs.map((tab) => (tab.id === id ? { ...tab, title } : tab))
          : [...childTabs, { id, title }];
        activeTab = id;
        publish();
        return { accepted: true };
      }
      if (intent === "subagent.close" || intent === "subagentClose") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少子会话 id") };
        childTabs = childTabs.filter((tab) => tab.id !== id);
        const next = { ...childMessages };
        delete next[id];
        childMessages = next;
        if (activeTab === id) activeTab = "main";
        publish();
        return { accepted: true };
      }
      if (intent === "tab.select" || intent === "tabSelect") {
        const tab = textOf(payload?.tab);
        if (tab === "main") {
          activeTab = "main";
          publish();
          return { accepted: true };
        }
        if (!childTabs.some((entry) => entry.id === tab)) {
          return { accepted: false, error: fail("子会话标签不存在") };
        }
        const data = await invoke("session_view", { session_id: tab });
        childMessages = {
          ...childMessages,
          [tab]: toTranscriptMessages(
            Array.isArray(data?.messages) ? data.messages : [],
            data?.messages_offset,
            data?.user_turns_before,
            data?.user_attachments,
          ),
        };
        activeTab = tab;
        publish();
        return { accepted: true };
      }
      if (intent === "options.load" || intent === "optionsLoad") {
        const [catalog, presetsData] = await Promise.all([
          invoke("provider_catalog", {}),
          invoke("presets_list", {}),
        ]);
        modelCatalog = catalog;
        presetOptions =
          presetsData !== null &&
          typeof presetsData === "object" &&
          Array.isArray(presetsData.presets)
            ? presetsData.presets
            : [];
        publish();
        return { accepted: true };
      }
      if (intent === "session.setOptions" || intent === "sessionSetOptions") {
        const patch = {};
        for (const key of [
          "auto_approve",
          "mode",
          "provider",
          "model",
          "reasoning_effort",
        ]) {
          if (payload !== null && typeof payload === "object" && key in payload) {
            patch[key] = payload[key];
          }
        }
        const response = await invoke("session_set_options", {
          ...(sessionId === "" ? {} : { session_id: sessionId }),
          ...patch,
        });
        if (response !== null && typeof response === "object") {
          if (response.model_selection !== null && typeof response.model_selection === "object") {
            modelSelection = response.model_selection;
          }
          if (typeof response.model === "string") model = response.model;
          if (typeof response.mode === "string") agentMode = response.mode;
        }
        publish();
        return { accepted: true };
      }
      if (intent === "preset.activate" || intent === "presetActivate") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少预设 id") };
        await invoke("preset_activate", { id });
        activePreset = id;
        await refresh();
        return { accepted: true };
      }
      if (intent === "project.select" || intent === "projectSelect") {
        selectedProject = textOf(payload?.name);
        publish();
        return { accepted: true };
      }
      if (intent === "project.reveal" || intent === "projectReveal") {
        const name = textOf(payload?.name);
        if (name === "") return { accepted: false, error: fail("缺少项目名称") };
        await invoke("project_reveal", { name });
        return { accepted: true };
      }
      if (intent === "project.rename" || intent === "projectRename") {
        const name = textOf(payload?.name);
        const newName = textOf(payload?.new_name).trim();
        if (name === "" || newName === "") {
          return { accepted: false, error: fail("缺少项目名称") };
        }
        await invoke("project_rename", { name, new_name: newName });
        await refreshProjectState();
        return { accepted: true };
      }
      if (intent === "project.delete" || intent === "projectDelete") {
        const name = textOf(payload?.name);
        if (name === "") return { accepted: false, error: fail("缺少项目名称") };
        await invoke("project_delete", { name });
        await refreshProjectState();
        return { accepted: true };
      }
      if (intent === "settings.directoryList" || intent === "settingsDirectoryList") {
        const directory = textOf(payload?.directory).trim();
        try {
          const listing = await invoke(
            "list_directories",
            directory === "" ? {} : { path: directory },
          );
          settings = {
            ...settings,
            directoryListing:
              listing !== null && typeof listing === "object"
                ? { ...listing, error: "" }
                : { path: "", parent: null, entries: [], truncated: false, error: "" },
          };
          publish();
          return { accepted: true };
        } catch (cause) {
          const message = cause instanceof Error ? cause.message : String(cause);
          settings = {
            ...settings,
            directoryListing: {
              ...(settings.directoryListing ?? {}),
              error: message,
            },
          };
          publish();
          return { accepted: false, error: message };
        }
      }
      if (intent === "settings.ungroupedMigrate" || intent === "settingsUngroupedMigrate") {
        const location = textOf(payload?.location).trim();
        if (location === "") {
          return { accepted: false, error: settingsFail("缺少迁移位置") };
        }
        await invoke("ungrouped_migrate", { location });
        const message = await refreshProjectState();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.projectOpen" || intent === "settingsProjectOpen") {
        const path = textOf(payload?.directory).trim();
        if (path === "") return { accepted: false, error: settingsFail("缺少项目目录") };
        await invoke("project_open", { path });
        const message = await refreshProjectState();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.projectCreate" || intent === "settingsProjectCreate") {
        const name = textOf(payload?.name).trim();
        if (name === "") return { accepted: false, error: settingsFail("缺少项目名称") };
        const location = textOf(payload?.location).trim();
        await invoke("project_create", location === "" ? { name } : { name, location });
        const message = await refreshProjectState();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.projectRename" || intent === "settingsProjectRename") {
        const name = textOf(payload?.name);
        const newName = textOf(payload?.new_name).trim();
        if (name === "" || newName === "") {
          return { accepted: false, error: settingsFail("缺少项目名称") };
        }
        await invoke("project_rename", { name, new_name: newName });
        const message = await refreshProjectState();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.projectMigrate" || intent === "settingsProjectMigrate") {
        const name = textOf(payload?.name);
        const location = textOf(payload?.location).trim();
        if (name === "" || location === "") {
          return { accepted: false, error: settingsFail("缺少项目名称或迁移位置") };
        }
        await invoke("project_migrate", { name, location });
        const message = await refreshProjectState();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.projectDelete" || intent === "settingsProjectDelete") {
        const name = textOf(payload?.name);
        if (name === "") return { accepted: false, error: settingsFail("缺少项目名称") };
        await invoke("project_delete", { name });
        const message = await refreshProjectState();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.projectReveal" || intent === "settingsProjectReveal") {
        const name = textOf(payload?.name);
        if (name === "") return { accepted: false, error: settingsFail("缺少项目名称") };
        await invoke("project_reveal", { name });
        return { accepted: true };
      }
      if (intent === "settings.open" || intent === "settingsOpen") {
        settingsOpen = true;
        const tab = textOf(payload?.tab);
        if (["general", "presets", "mcp", "extensions", "projects"].includes(tab)) {
          settings = { ...settings, tab };
        }
        publish();
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.tab" || intent === "settingsTabSelect") {
        const tab = textOf(payload?.tab);
        if (!["general", "presets", "mcp", "extensions", "projects"].includes(tab)) {
          return { accepted: false, error: settingsFail("未知设置页签") };
        }
        settings = { ...settings, tab };
        publish();
        return { accepted: true };
      }
      if (intent === "settings.close" || intent === "settingsClose") {
        settingsOpen = false;
        publish();
        return { accepted: true };
      }
      if (intent === "settings.refresh" || intent === "settingsRefresh") {
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.setPreference" || intent === "settingsSetPreference") {
        const enabled = payload?.suggestionsEnabled;
        if (typeof enabled !== "boolean") {
          return { accepted: false, error: settingsFail("suggestionsEnabled 必须是布尔值") };
        }
        const preferences = await invoke("preferences_set", { suggestionsEnabled: enabled });
        settings = {
          ...settings,
          preferences:
            preferences !== null && typeof preferences === "object"
              ? preferences
              : { suggestionsEnabled: enabled },
          error: "",
        };
        publish();
        return { accepted: true };
      }
      if (intent === "settings.presetSave" || intent === "settingsPresetSave") {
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
          return { accepted: false, error: settingsFail("缺少预设名称") };
        }
        await invoke("preset_save", input);
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.presetActivate" || intent === "settingsPresetActivate") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: settingsFail("缺少预设 id") };
        await invoke("preset_activate", { id });
        await refresh();
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.presetDelete" || intent === "settingsPresetDelete") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: settingsFail("缺少预设 id") };
        await invoke("preset_delete", { id });
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.mcpSave" || intent === "settingsMcpSave") {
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
          return { accepted: false, error: settingsFail("缺少 MCP server 名称") };
        }
        await invoke("mcp_save", input);
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.mcpDelete" || intent === "settingsMcpDelete") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: settingsFail("缺少 MCP 分配 id") };
        await invoke("mcp_delete", { id });
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.mcpDiagnostics" || intent === "settingsMcpDiagnostics") {
        const diagnostics = await invoke("mcp_diagnostics", {});
        settings = { ...settings, mcpDiagnostics: diagnostics };
        publish();
        return { accepted: true };
      }
      if (intent === "settings.mcpToggleTool" || intent === "settingsMcpToggleTool") {
        const server = textOf(payload?.server);
        const tool = textOf(payload?.tool);
        if (server === "" || tool === "" || typeof payload?.allowed !== "boolean") {
          return { accepted: false, error: settingsFail("缺少 MCP 工具切换参数") };
        }
        await invoke("mcp_toggle_tool", { server, tool, allowed: payload.allowed });
        const diagnostics = await invoke("mcp_diagnostics", {});
        settings = { ...settings, mcpDiagnostics: diagnostics };
        const message = await loadSettings();
        return message === "" ? { accepted: true } : { accepted: false, error: message };
      }
      if (intent === "settings.extensionsRefresh" || intent === "settingsExtensionsRefresh") {
        settings = { ...settings, extensionsLoading: true, error: "" };
        publish();
        const extensions = await invoke("extensions_refresh", {});
        settings = { ...settings, extensions, extensionsLoading: false };
        publish();
        return { accepted: true };
      }
      if (
        intent === "settings.extensionsSetEnabled" ||
        intent === "settingsExtensionsSetEnabled"
      ) {
        const id = textOf(payload?.id);
        if (id === "" || typeof payload?.enabled !== "boolean") {
          return { accepted: false, error: settingsFail("缺少扩展 id 或启用状态") };
        }
        const extensions = await invoke("extensions_set_enabled", {
          id,
          enabled: payload.enabled,
        });
        settings = { ...settings, extensions };
        publish();
        return { accepted: true };
      }
      if (["quote", "complete", "change", "attach", "attachError", "removeAttachment", "cancelUpload", "retryUpload"].includes(intent)) {
        return { accepted: true };
      }
      return { accepted: false, reason: "unknown-intent" };
    } catch (cause) {
      const message = intent.startsWith("settings") ? settingsFail(cause) : fail(cause);
      return { accepted: false, error: message };
    }
  }

  publish();
  await refresh();
  subscription = effects.subscribe("agent.events", undefined, handleEvent, { signal });
  write("/ready", true);
  return {
    async handle(intent, payload) {
      return handle(intent, payload);
    },
    async dispose() {
      disposed = true;
      await subscription?.dispose?.();
      subscription = null;
    },
  };
}
