// WebXUI Agent 会话页 controller/transport 回归（#109）。
// 运行：node --test plugins/agent/tests/webxui-app-controller.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { createChatController } from "../webxui/client/chat-controller.mjs";
import { createPluginUiTransport } from "../webxui/client/plugin-transport.mjs";
import { setExtensionBridge } from "../webxui/client/extensions/bridge.mjs";

function createViewModel() {
  const values = {};
  return {
    values,
    get(path) {
      if (path === undefined || path === "/") return structuredClone(values);
      return structuredClone(values[path.slice(1)]);
    },
    set(path, value) {
      values[path.slice(1)] = structuredClone(value);
    },
    replace(value) {
      for (const key of Object.keys(values)) delete values[key];
      for (const [key, item] of Object.entries(value)) values[key] = structuredClone(item);
    },
  };
}

function createEffects(initialState, overrides = {}) {
  const calls = [];
  let listener = null;
  let disposed = false;
  let state = initialState;
  return {
    calls,
    emit(event) {
      listener?.(event);
    },
    subscriptionDisposed() {
      return disposed;
    },
    setState(next) {
      state = next;
    },
    async invoke(capability, input) {
      calls.push({ capability, input });
      if (capability === "state") return structuredClone(state);
      if (overrides[capability] !== undefined) return overrides[capability](input);
      if (capability === "chat") return { session_id: state.session_id, accepted: true };
      if (capability === "attachment_upload") {
        return {
          attachment: {
            name: input.name,
            path: `workspace/default/attachments/${input.name}`,
            mime: input.mime,
            kind: "file",
            size: input.data_base64.length,
          },
        };
      }
      if (
        [
          "approve",
          "cancel",
          "session_switch",
          "session_new",
          "session_pin",
          "session_rename",
          "session_archive",
          "session_unarchive",
          "session_fork",
          "session_delete",
        ].includes(capability)
      ) {
        return { ok: true };
      }
      throw new Error(`unexpected capability ${capability}`);
    },
    subscribe(capability, input, nextListener) {
      calls.push({ capability, input, subscribe: true });
      listener = nextListener;
      return {
        dispose() {
          disposed = true;
          listener = null;
        },
      };
    },
  };
}

const initialState = {
  ok: true,
  session_id: "s1",
  workspace: "C:/work/proj",
  model: "deepseek",
  running: false,
  messages: [
    { role: "user", content: "旧问题" },
    { role: "assistant", content: "旧回答" },
  ],
  messages_offset: 3,
  messages_total: 5,
  sessions: [{ id: "s1", title: "会话一" }],
  projects: [{ name: "proj" }],
  pending_approvals: [],
};

test("controller 初始化：state → viewModel，订阅 agent.events，dispose 释放", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.equal(viewModel.values.sessionId, "s1");
  assert.equal(viewModel.values.running, false);
  assert.equal(viewModel.values.workspace, "C:/work/proj");
  assert.equal(viewModel.values.ready, true);
  assert.deepEqual(viewModel.values.sessions, [{ id: "s1", title: "会话一" }]);
  assert.deepEqual(viewModel.values.messages.map((item) => item.id), ["message-3", "message-4"]);
  assert.equal(viewModel.values.messages[0].content, "旧问题");
  assert.ok(effects.calls.some((call) => call.capability === "agent.events" && call.subscribe === true));
  await controller.dispose();
  assert.equal(effects.subscriptionDisposed(), true);
});

test("message.send：上传附件 + chat，流式 delta/tool/turn_done 更新 viewModel", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  const result = await controller.handle("send", {
    text: "新问题",
    attachments: [{ id: "a1", name: "note.txt", size: 5, type: "text/plain", dataBase64: "aGVsbG8=" }],
  });
  assert.deepEqual(result, { accepted: true });
  const upload = effects.calls.find((call) => call.capability === "attachment_upload");
  assert.equal(upload.input.session_id, "s1");
  assert.equal(upload.input.name, "note.txt");
  assert.equal(upload.input.data_base64, "aGVsbG8=");
  const chat = effects.calls.find((call) => call.capability === "chat");
  assert.equal(chat.input.prompt, "新问题");
  assert.equal(chat.input.attachments[0].path, "workspace/default/attachments/note.txt");
  assert.equal(viewModel.values.running, true);
  assert.equal(viewModel.values.messages.at(-2).role, "user");
  assert.equal(viewModel.values.messages.at(-1).status, "streaming");

  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "text_delta", delta: "流式" },
  });
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "reasoning_delta", delta: "先读文件" },
  });
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "tool_call_finished", name: "read_file", arguments: '{"path":"a.txt"}' },
  });
  const streamingMessage = viewModel.values.messages.at(-1);
  assert.equal(streamingMessage.content, "流式");
  assert.equal(streamingMessage.reasoning, "先读文件");
  assert.deepEqual(streamingMessage.toolCalls, [
    { name: "read_file", arguments: '{"path":"a.txt"}' },
  ]);
  assert.equal(streamingMessage.process?.title, "思考过程");
  assert.equal(streamingMessage.process?.reasoning, "先读文件");
  assert.equal(typeof streamingMessage.startedAt, "number");
  assert.ok(streamingMessage.startedAt > 0, "流式消息应带启动时间，供已用时间计时");
  assert.deepEqual(
    streamingMessage.process?.steps?.map((step) => step.label),
    ["读取文件 · a.txt"],
  );
  effects.emit({
    type: "turn_done",
    session_id: "s1",
    messages: initialState.messages,
    messages_offset: 0,
    user_turns_before: 0,
  });
  assert.equal(viewModel.values.running, false);
  assert.equal(viewModel.values.messages.at(-1).status, undefined);
  await controller.dispose();
});

test("会话置顶/重命名/归档/恢复走语义 intent 并刷新状态", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.deepEqual(await controller.handle("sessionPin", { session_id: "s1", pinned: true }), {
    accepted: true,
  });
  assert.deepEqual(
    effects.calls.find((call) => call.capability === "session_pin").input,
    { session_id: "s1", pinned: true },
  );
  assert.deepEqual(
    await controller.handle("sessionRename", { session_id: "s1", title: "  新标题  " }),
    { accepted: true },
  );
  assert.deepEqual(
    effects.calls.find((call) => call.capability === "session_rename").input,
    { session_id: "s1", title: "新标题" },
  );
  await controller.handle("sessionFork", { session_id: "s1" });
  assert.deepEqual(
    effects.calls.find((call) => call.capability === "session_fork").input,
    { session_id: "s1" },
  );
  await controller.handle("sessionDelete", { session_id: "s1" });
  assert.deepEqual(
    effects.calls.find((call) => call.capability === "session_delete").input,
    { session_id: "s1" },
  );
  await controller.handle("sessionArchive", { session_id: "s1" });
  await controller.handle("sessionUnarchive", { session_id: "s1" });
  assert.equal(
    effects.calls.filter((call) => call.capability === "session_archive").length,
    1,
  );
  assert.equal(
    effects.calls.filter((call) => call.capability === "session_unarchive").length,
    1,
  );
  assert.equal(
    (await controller.handle("sessionRename", { session_id: "s1", title: "  " })).accepted,
    false,
  );
});

test("审批、取消、会话切换/新建与错误路径走语义 intent", async () => {
  const effects = createEffects(initialState, {
    cancel: () => ({ ok: true }),
    approve: () => ({ ok: true }),
    session_switch: () => ({ ok: true }),
    session_new: () => ({ ok: true }),
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  effects.emit({
    type: "approval_request",
    session_id: "s1",
    request: { tool_call_id: "t1", tool: "exec", prompt: "运行命令" },
  });
  assert.deepEqual(viewModel.values.pendingApprovals.map((item) => item.tool_call_id), ["t1"]);
  await controller.handle("approve", { tool_call_id: "t1", decision: "approve", remember: true });
  const approve = effects.calls.find((call) => call.capability === "approve");
  assert.deepEqual(approve.input, {
    tool_call_id: "t1",
    session_id: "s1",
    decision: "approve",
    remember: true,
  });
  assert.equal(viewModel.values.pendingApprovals.length, 0);
  await controller.handle("stop", {});
  assert.ok(effects.calls.some((call) => call.capability === "cancel"));
  await controller.handle("sessionSelect", { session_id: "s2" });
  assert.equal(effects.calls.find((call) => call.capability === "session_switch").input.session_id, "s2");
  await controller.handle("sessionNew", { project: "proj" });
  assert.equal(effects.calls.find((call) => call.capability === "session_new").input.project, "proj");

  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "error", message: "模型断开" },
  });
  assert.equal(viewModel.values.running, false);
  assert.equal(viewModel.values.error, "模型断开");
  await controller.dispose();
});

test("settings：读取预设/偏好，保存偏好与预设增改切换删除", async () => {
  let preferences = { suggestionsEnabled: true };
  let mcpState = {
    ok: true,
    servers: [
      {
        id: "m1",
        name: "docs",
        description: "旧说明",
        projects: ["proj"],
        all_projects: false,
        enabled: true,
        allow_tools: [],
        deny_tools: [],
      },
    ],
    core_servers: [{ name: "docs", transport: "stdio", reserved: false }],
    projects: ["proj"],
    host_tools: true,
  };
  let diagnostics = {
    ok: true,
    servers: [
      {
        name: "docs",
        assigned: true,
        tools: [
          { name: "search", allowed: true },
          { name: "write", allowed: false },
        ],
      },
    ],
  };
  let modelSelection = {
    provider: "default",
    model: "m1",
    reasoning_effort: null,
    base_url: "http://127.0.0.1:1/v1",
    api_key: "configured",
  };
  let agentMode = "workspace_write";
  let projectState = {
    ok: true,
    root: "C:/work",
    selected_project: null,
    active_project: null,
    projects: [{ name: "alpha", path: "C:/work/alpha", session_count: 1 }],
  };
  let extensionState = {
    ok: true,
    types: [],
    warnings: [],
    extensions: [
      {
        id: "agent/mermaid",
        title: "Mermaid",
        description: "渲染 Mermaid 图表",
        type: "content",
        typeLabel: "内容",
        enabled: true,
        status: "active",
        source: { kind: "builtin", version: "1" },
      },
    ],
  };
  let presetData = {
    ok: true,
    active: "standard",
    presets: [
      { id: "standard", name: "标准", description: "默认", builtin: true, active: true },
      { id: "custom", name: "自定义", description: "旧说明", builtin: false, active: false },
    ],
    defaults: { approval_timeout_secs: 60 },
  };
  const effects = createEffects(initialState, {
    presets_list: () => structuredClone(presetData),
    preferences_get: () => structuredClone(preferences),
    preferences_set: (input) => {
      preferences = { suggestionsEnabled: input.suggestionsEnabled };
      return structuredClone(preferences);
    },
    preset_save: (input) => {
      const existing = presetData.presets.find((preset) => preset.id === input.id);
      if (existing === undefined) {
        presetData.presets.push({ ...input, id: "new-preset", builtin: false, active: false });
      } else {
        Object.assign(existing, input);
      }
      return { ok: true };
    },
    preset_activate: (input) => {
      presetData = {
        ...presetData,
        active: input.id,
        presets: presetData.presets.map((preset) => ({
          ...preset,
          active: preset.id === input.id,
        })),
      };
      return { ok: true, active: input.id };
    },
    preset_delete: (input) => {
      presetData.presets = presetData.presets.filter((preset) => preset.id !== input.id);
      return { ok: true };
    },
    mcp_list: () => structuredClone(mcpState),
    mcp_save: (input) => {
      const existing = mcpState.servers.find((server) => server.id === input.id);
      if (existing === undefined) {
        mcpState.servers.push({ ...input, id: "m2" });
      } else {
        Object.assign(existing, input);
      }
      return { ok: true };
    },
    mcp_delete: (input) => {
      mcpState.servers = mcpState.servers.filter((server) => server.id !== input.id);
      return { ok: true };
    },
    mcp_diagnostics: () => structuredClone(diagnostics),
    mcp_toggle_tool: (input) => {
      const target = diagnostics.servers.find((server) => server.name === input.server);
      const tool = target?.tools.find((item) => item.name === input.tool);
      if (tool !== undefined) tool.allowed = input.allowed;
      return { ok: true };
    },
    extensions_list: () => structuredClone(extensionState),
    extensions_refresh: () => structuredClone(extensionState),
    extensions_set_enabled: (input) => {
      extensionState = {
        ...extensionState,
        extensions: extensionState.extensions.map((extension) =>
          extension.id === input.id
            ? {
                ...extension,
                enabled: input.enabled,
                status: input.enabled ? "active" : "disabled",
              }
            : extension,
        ),
      };
      return structuredClone(extensionState);
    },
    projects_list: () => structuredClone(projectState),
    project_open: (input) => {
      const name = input.path.split("/").pop();
      projectState.projects.push({ name, path: input.path, session_count: 0 });
      return { ok: true, project: { name, path: input.path } };
    },
    project_create: (input) => {
      const location = input.location ?? projectState.root;
      const path = `${location}/${input.name}`;
      projectState.projects.push({ name: input.name, path, session_count: 0 });
      return { ok: true, project: { name: input.name, path } };
    },
    project_rename: (input) => {
      const project = projectState.projects.find((item) => item.name === input.name);
      if (project !== undefined) {
        project.name = input.new_name;
        project.path = project.path.replace(/[^/]+$/, input.new_name);
      }
      return { ok: true };
    },
    project_migrate: (input) => {
      const project = projectState.projects.find((item) => item.name === input.name);
      if (project !== undefined) project.path = `${input.location}/${input.name}`;
      return { ok: true };
    },
    project_delete: (input) => {
      projectState.projects = projectState.projects.filter((item) => item.name !== input.name);
      return { ok: true };
    },
    project_reveal: () => ({ ok: true }),
    list_directories: (input) => ({
      path: input.path ?? "C:/work",
      parent: input.path ? "C:/work" : "",
      entries: input.path ? [] : [{ name: "alpha", path: "C:/work/alpha" }],
      truncated: false,
    }),
    ungrouped_migrate: (input) => ({
      ok: true,
      workspaces: [input.location],
      projects: [],
    }),
    provider_catalog: () => ({
      ok: true,
      default_provider: "default",
      default_model: "m1",
      providers: [
        {
          id: "default",
          name: "Default",
          models: [
            { id: "m1", name: "Model One", effort_levels: ["low", "high"], default_effort: "low" },
            { id: "m2", name: "Model Two", effort_levels: [] },
          ],
        },
      ],
    }),
    session_set_options: (input) => {
      if (typeof input.mode === "string") agentMode = input.mode;
      if (typeof input.model === "string") {
        modelSelection = {
          ...modelSelection,
          provider: input.provider ?? modelSelection.provider,
          model: input.model,
          reasoning_effort: input.reasoning_effort ?? null,
        };
      }
      return {
        ok: true,
        mode: agentMode,
        model_selection: structuredClone(modelSelection),
        model: modelSelection.model,
      };
    },
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("settingsOpen", {});
  assert.equal(viewModel.values.settingsOpen, true);
  assert.equal(viewModel.values.settings.loaded, true);
  assert.equal(viewModel.values.settings.tab, "general");
  await controller.handle("settingsTabSelect", { tab: "mcp" });
  assert.equal(viewModel.values.settings.tab, "mcp");
  await controller.handle("optionsLoad", {});
  assert.equal(viewModel.values.modelCatalog.providers[0].models.length, 2);
  assert.equal(viewModel.values.presetOptions.length, 2);
  await controller.handle("sessionSetOptions", { mode: "full_access" });
  assert.equal(viewModel.values.agentMode, "full_access");
  await controller.handle("sessionSetOptions", {
    provider: "default",
    model: "m1",
    reasoning_effort: "high",
  });
  assert.equal(viewModel.values.modelSelection.model, "m1");
  assert.equal(viewModel.values.modelSelection.reasoning_effort, "high");
  assert.equal(viewModel.values.model, "m1");
  await controller.handle("presetActivate", { id: "custom" });
  assert.equal(viewModel.values.activePreset, "custom");
  assert.equal(
    effects.calls.filter((call) => call.capability === "preset_activate").at(-1).input.id,
    "custom",
  );
  assert.equal(viewModel.values.settings.presets.active, "standard");
  assert.deepEqual(viewModel.values.settings.preferences, { suggestionsEnabled: true });
  await controller.handle("settingsSetPreference", { suggestionsEnabled: false });
  assert.equal(effects.calls.at(-1).capability, "preferences_set");
  assert.deepEqual(viewModel.values.settings.preferences, { suggestionsEnabled: false });
  await controller.handle("settingsPresetSave", {
    name: "新预设",
    description: "说明",
    auto_approve: false,
    tool_groups: [],
  });
  const saved = effects.calls.filter((call) => call.capability === "preset_save").at(-1);
  assert.deepEqual(saved.input, {
    name: "新预设",
    description: "说明",
    auto_approve: false,
    tool_groups: [],
  });
  assert.equal(viewModel.values.settings.presets.presets.length, 3);
  await controller.handle("settingsPresetActivate", { id: "new-preset" });
  assert.equal(viewModel.values.settings.presets.active, "new-preset");
  await controller.handle("settingsPresetDelete", { id: "custom" });
  assert.equal(viewModel.values.settings.presets.presets.length, 2);
  assert.equal(
    effects.calls
      .filter((call) => call.capability === "preset_save")
      .every((call) => call.input.id === undefined),
    true,
  );
  assert.equal(viewModel.values.settings.mcp.servers[0].name, "docs");
  await controller.handle("settingsMcpSave", {
    name: "web",
    description: "网页读取",
    all_projects: true,
    enabled: true,
    projects: [],
    allow_tools: ["read*"],
    deny_tools: [],
  });
  assert.equal(viewModel.values.settings.mcp.servers.length, 2);
  const mcpSave = effects.calls.filter((call) => call.capability === "mcp_save").at(-1);
  assert.deepEqual(mcpSave.input, {
    name: "web",
    description: "网页读取",
    all_projects: true,
    enabled: true,
    projects: [],
    allow_tools: ["read*"],
    deny_tools: [],
  });
  await controller.handle("settingsMcpDiagnostics", {});
  assert.equal(viewModel.values.settings.mcpDiagnostics.servers[0].tools[0].allowed, true);
  await controller.handle("settingsMcpToggleTool", {
    server: "docs",
    tool: "search",
    allowed: false,
  });
  assert.equal(viewModel.values.settings.mcpDiagnostics.servers[0].tools[0].allowed, false);
  await controller.handle("settingsMcpDelete", { id: "m2" });
  assert.equal(viewModel.values.settings.mcp.servers.length, 1);
  assert.equal(viewModel.values.settings.extensions.extensions[0].enabled, true);
  await controller.handle("settingsExtensionsSetEnabled", {
    id: "agent/mermaid",
    enabled: false,
  });
  assert.equal(viewModel.values.settings.extensions.extensions[0].enabled, false);
  assert.equal(viewModel.values.settings.extensions.extensions[0].status, "disabled");
  await controller.handle("settingsExtensionsRefresh", {});
  assert.equal(
    effects.calls.filter((call) => call.capability === "extensions_refresh").length,
    1,
  );
  assert.equal(viewModel.values.settings.projects.projects[0].name, "alpha");
  await controller.handle("settingsProjectCreate", { name: "beta" });
  assert.equal(viewModel.values.settings.projects.projects.length, 2);
  await controller.handle("settingsProjectRename", { name: "beta", new_name: "gamma" });
  assert.equal(
    viewModel.values.settings.projects.projects.some((project) => project.name === "gamma"),
    true,
  );
  await controller.handle("settingsProjectMigrate", {
    name: "gamma",
    location: "D:/work",
  });
  assert.equal(effects.calls.filter((call) => call.capability === "project_migrate").length, 1);
  await controller.handle("settingsProjectReveal", { name: "gamma" });
  assert.equal(
    effects.calls.filter((call) => call.capability === "project_reveal").at(-1).input.name,
    "gamma",
  );
  await controller.handle("settingsProjectDelete", { name: "gamma" });
  assert.equal(
    viewModel.values.settings.projects.projects.some((project) => project.name === "gamma"),
    false,
  );
  await controller.handle("settingsProjectOpen", { directory: "C:/work/existing" });
  assert.equal(
    viewModel.values.settings.projects.projects.some((project) => project.name === "existing"),
    true,
  );
  await controller.handle("settingsDirectoryList", {});
  assert.equal(viewModel.values.settings.directoryListing.path, "C:/work");
  assert.equal(viewModel.values.settings.directoryListing.entries[0].name, "alpha");
  await controller.handle("settingsDirectoryList", { directory: "C:/work/alpha" });
  assert.equal(viewModel.values.settings.directoryListing.path, "C:/work/alpha");
  await controller.handle("settingsUngroupedMigrate", { location: "D:/space" });
  assert.equal(
    effects.calls.filter((call) => call.capability === "ungrouped_migrate").at(-1).input.location,
    "D:/space",
  );
  await controller.handle("projectSelect", { name: "alpha" });
  assert.equal(viewModel.values.selectedProject, "alpha");
  await controller.handle("sessionNew", {});
  assert.deepEqual(
    effects.calls.filter((call) => call.capability === "session_new").at(-1).input,
    { project: "alpha" },
  );
  await controller.handle("projectReveal", { name: "alpha" });
  await controller.handle("projectRename", { name: "alpha", new_name: "delta" });
  assert.deepEqual(
    effects.calls.filter((call) => call.capability === "project_rename").at(-1).input,
    { name: "alpha", new_name: "delta" },
  );
  await controller.handle("projectDelete", { name: "delta" });
  assert.deepEqual(
    effects.calls.filter((call) => call.capability === "project_delete").at(-1).input,
    { name: "delta" },
  );
  await controller.handle("settingsClose", {});
  assert.equal(viewModel.values.settingsOpen, false);
  await controller.dispose();
});

test("settings：扩展刷新失败时复位 loading 并保留错误", async () => {
  const effects = createEffects(initialState, {
    extensions_refresh: () => {
      throw new Error("扩展刷新失败");
    },
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.equal(await controller.handle("settingsExtensionsRefresh", {}).then((r) => r.accepted), false);
  assert.equal(viewModel.values.settings.extensionsLoading, false);
  assert.match(viewModel.values.settings.error, /扩展刷新失败/);
  await controller.dispose();
});

test("子会话标签与历史轮次：切换/关闭标签、子会话只读、轮次标注", async () => {
  const state = {
    ...initialState,
    messages: [
      { role: "user", content: "问题一" },
      { role: "assistant", content: "回答一" },
      { role: "user", content: "问题二" },
      { role: "assistant", content: "回答二" },
    ],
    messages_offset: 0,
    user_turns_before: 0,
    history_turns: {
      turns: [
        { turn: 1, prompt: "问题一", response: "回答一" },
        { turn: 2, prompt: "问题二", response: "回答二" },
      ],
      has_more: false,
    },
    subagent_children: {
      children: [{ id: "child-1", title: "子任务", status: "done", prompt: "子任务说明" }],
      pending: [{ prompt: "运行中的子代理" }],
    },
  };
  const effects = createEffects(state, {
    session_view: (input) => ({
      ok: true,
      title: "子任务",
      messages: [{ role: "assistant", content: `子会话 ${input.session_id} 回复` }],
      messages_offset: 0,
      user_turns_before: 0,
    }),
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.deepEqual(
    viewModel.values.messages.map((message) => message.turn),
    [1, 1, 2, 2],
  );
  assert.equal(viewModel.values.displayTurns.length, 2);
  assert.equal(viewModel.values.subagentChildren.length, 1);
  assert.equal(viewModel.values.subagentPending.length, 1);
  assert.equal(viewModel.values.tabReadOnly, false);

  await controller.handle("subagentOpen", { id: "child-1", title: "子任务" });
  assert.equal(viewModel.values.activeTab, "child-1");
  assert.equal(viewModel.values.tabReadOnly, true);
  assert.equal(viewModel.values.childTabs[0].title, "子任务");
  assert.equal(viewModel.values.displayMessages[0].content, "子会话 child-1 回复");
  assert.equal(viewModel.values.displayTurns.length, 0);
  const rejected = await controller.handle("send", { text: "子会话里发送" });
  assert.equal(rejected.accepted, false);
  assert.equal(rejected.reason, "tab-readonly");

  await controller.handle("tabSelect", { tab: "main" });
  assert.equal(viewModel.values.activeTab, "main");
  assert.equal(viewModel.values.tabReadOnly, false);
  assert.equal(viewModel.values.displayMessages.length, 4);
  await controller.handle("tabSelect", { tab: "child-1" });
  assert.equal(viewModel.values.activeTab, "child-1");
  await controller.handle("subagentClose", { id: "child-1" });
  assert.equal(viewModel.values.activeTab, "main");
  assert.equal(viewModel.values.childTabs.length, 0);
  await controller.dispose();
});

test("跨轮队列：运行中排队、编辑/移除、插话与 turn_done 后自动发送", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("send", { text: "第一轮" });
  assert.equal(viewModel.values.running, true);
  const queued = await controller.handle("send", {
    text: "第二轮",
    attachments: [{ id: "a1", name: "a.txt", size: 1, type: "text/plain", dataBase64: "YQ==" }],
  });
  assert.equal(queued.accepted, true);
  assert.equal(queued.queued, true);
  assert.deepEqual(viewModel.values.queuedPrompts[0], {
    id: viewModel.values.queuedPrompts[0].id,
    text: "第二轮",
    attachmentCount: 1,
    attachments: [{ name: "a.txt", mime: "text/plain" }],
  });
  const firstId = viewModel.values.queuedPrompts[0].id;
  await controller.handle("queueEdit", { id: firstId, text: "第二轮改" });
  assert.equal(viewModel.values.queuedPrompts[0].text, "第二轮改");
  await controller.handle("send", { text: "第三轮" });
  const secondId = viewModel.values.queuedPrompts[1].id;
  const rejected = await controller.handle("queueSteer", { id: firstId });
  assert.equal(rejected.accepted, false);
  assert.equal(viewModel.values.queuedPrompts.length, 2);
  const steered = await controller.handle("queueSteer", { id: secondId });
  assert.equal(steered.accepted, true);
  assert.ok(
    effects.calls.some(
      (call) =>
        call.capability === "chat" &&
        call.input.prompt === "第三轮" &&
        call.input.steer === true,
    ),
  );
  assert.equal(viewModel.values.queuedPrompts.length, 1);
  await controller.handle("send", { text: "第四轮" });
  const thirdId = viewModel.values.queuedPrompts[1].id;
  await controller.handle("queueRemove", { id: thirdId });
  assert.equal(viewModel.values.queuedPrompts.length, 1);

  effects.emit({
    type: "turn_done",
    session_id: "s1",
    messages: initialState.messages,
    messages_offset: 0,
    user_turns_before: 0,
  });
  effects.emit({ type: "state", session_id: "s1", running: false });
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.equal(viewModel.values.queuedPrompts.length, 0);
  assert.ok(
    effects.calls.some(
      (call) =>
        call.capability === "chat" &&
        call.input.prompt === "第二轮改" &&
        Array.isArray(call.input.attachments),
    ),
  );
  await controller.dispose();
});

test("运行中 Ctrl/Cmd+Enter 插话发送全部排队消息", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("send", { text: "第一轮" });
  assert.equal(viewModel.values.running, true);
  await controller.handle("send", { text: "排队一" });
  await controller.handle("send", { text: "排队二" });
  assert.equal(viewModel.values.queuedCount, 2);
  assert.match(viewModel.values.composerPlaceholder, /插话发送全部排队消息/);
  const result = await controller.handle("steerAll", {});
  assert.equal(result.accepted, true);
  assert.equal(viewModel.values.queuedCount, 0);
  assert.match(viewModel.values.composerPlaceholder, /输入指令/);
  for (const prompt of ["排队一", "排队二"]) {
    assert.ok(
      effects.calls.some(
        (call) =>
          call.capability === "chat" &&
          call.input.prompt === prompt &&
          call.input.steer === true,
      ),
      `应插话发送 ${prompt}`,
    );
    assert.ok(
      viewModel.values.displayMessages.some(
        (message) => message.role === "user" && message.content === prompt,
      ),
      `应乐观显示用户消息 ${prompt}`,
    );
  }
  await controller.dispose();
});

test("取消路径：真实 cancelled → turn_done → state 顺序不丢队列、不重复 drain", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("send", { text: "第一轮" });
  await controller.handle("send", { text: "取消后保留" });
  const beforeCancelChats = effects.calls.filter((call) => call.capability === "chat").length;
  assert.deepEqual(await controller.handle("stop", {}), { accepted: true });
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "cancelled" },
  });
  assert.equal(viewModel.values.running, true);
  assert.equal(
    effects.calls.filter((call) => call.capability === "chat").length,
    beforeCancelChats,
  );
  effects.emit({
    type: "turn_done",
    session_id: "s1",
    messages: initialState.messages,
    messages_offset: 0,
    user_turns_before: 0,
  });
  assert.equal(viewModel.values.running, false);
  effects.emit({ type: "state", session_id: "s1", running: false });
  await new Promise((resolve) => setTimeout(resolve, 30));
  assert.equal(viewModel.values.queuedPrompts.length, 1);
  assert.equal(
    effects.calls.filter((call) => call.capability === "chat").length,
    beforeCancelChats,
  );
  await controller.dispose();
});

test("取消后新回合不受迟到 state(false) 影响", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("send", { text: "第一轮" });
  effects.emit({
    type: "turn_done",
    session_id: "s1",
    messages: initialState.messages,
    messages_offset: 0,
    user_turns_before: 0,
  });
  await controller.handle("send", { text: "新回合" });
  assert.equal(viewModel.values.running, true);
  effects.emit({ type: "state", session_id: "s1", running: false });
  assert.equal(viewModel.values.running, true);
  await controller.dispose();
});

test("切换会话清空待发送队列与标签状态", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("send", { text: "第一轮" });
  await controller.handle("send", { text: "第二轮" });
  assert.equal(viewModel.values.queuedPrompts.length, 1);
  await controller.handle("sessionSelect", { session_id: "s2" });
  assert.equal(viewModel.values.queuedPrompts.length, 0);
  assert.equal(viewModel.values.activeTab, "main");
  await controller.dispose();
});

test("斜杠命令本地执行：help/export/rewind/retry/new/model 与 skill 透传", async () => {
  const effects = createEffects(initialState, {
    session_export: (input) => ({
      ok: true,
      filename: `s1.${input.format === "json" ? "json" : "md"}`,
      content: "{}\n",
    }),
    retry_turn: () => ({ ok: true, accepted: true, turn_id: "t9" }),
    session_rewind: () => ({ ok: true }),
    session_new: () => ({ ok: true }),
    chat: (input) => ({ ok: true, accepted: true, prompt: input.prompt }),
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("send", { text: "/help" });
  assert.match(viewModel.values.messages.at(-1).content, /可用命令/);
  await controller.handle("send", { text: "/export json" });
  assert.deepEqual(
    effects.calls.filter((call) => call.capability === "session_export").at(-1).input,
    { session_id: "s1", format: "json" },
  );
  assert.equal(viewModel.values.download.name, "s1.json");
  assert.equal(viewModel.values.download.mime, "application/json");
  await controller.handle("send", { text: "/rewind" });
  assert.deepEqual(
    effects.calls.filter((call) => call.capability === "session_rewind").at(-1).input,
    { session_id: "s1", turn: 1 },
  );
  await controller.handle("send", { text: "/model" });
  assert.equal(viewModel.values.toolbarMenu.name, "model");
  await controller.handle("send", { text: "/skill:demo" });
  assert.equal(
    effects.calls.some(
      (call) => call.capability === "chat" && call.input.prompt === "/skill:demo",
    ),
    true,
  );
  await controller.handle("send", { text: "/new" });
  assert.equal(effects.calls.some((call) => call.capability === "session_new"), true);
  // /new 后上一轮 chat 的 running 仍来自本地状态，这里先模拟真实终态再测 /retry。
  effects.emit({
    type: "turn_done",
    session_id: "s1",
    messages: initialState.messages,
    messages_offset: 0,
    user_turns_before: 0,
  });
  effects.emit({ type: "state", session_id: "s1", running: false });
  await controller.handle("send", { text: "/retry" });
  assert.equal(effects.calls.some((call) => call.capability === "retry_turn"), true);
  assert.equal(viewModel.values.running, true);
  await controller.dispose();
});

test("压缩上下文：/compact 隐藏发送 chat 且不插入用户消息", async () => {
  const effects = createEffects(initialState, {
    chat: (input) => ({ ok: true, accepted: true, prompt: input.prompt }),
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  const userMessagesBefore = viewModel.values.messages.filter(
    (message) => message.role === "user",
  ).length;
  const result = await controller.handle("send", { text: "/compact" });
  assert.equal(result.accepted, true);
  assert.equal(
    effects.calls.some(
      (call) => call.capability === "chat" && call.input.prompt === "/compact",
    ),
    true,
  );
  assert.equal(viewModel.values.running, true);
  assert.equal(
    viewModel.values.messages.filter((message) => message.role === "user").length,
    userMessagesBefore,
    "压缩上下文不应插入可见的用户消息",
  );
  await controller.dispose();
});

test("历史轮次分页：state 的 last-20 轮之外自动补拉", async () => {
  const state = {
    ...initialState,
    messages: [
      { role: "user", content: "第一轮问题" },
      { role: "assistant", content: "第一轮回答" },
      { role: "user", content: "第二轮问题" },
      { role: "assistant", content: "第二轮回答" },
      { role: "user", content: "第三轮问题" },
      { role: "assistant", content: "第三轮回答" },
    ],
    messages_offset: 0,
    user_turns_before: 0,
    history_turns: {
      turns: [
        { turn: 2, prompt: "第二轮问题", response: "第二轮回答" },
        { turn: 3, prompt: "第三轮问题", response: "第三轮回答" },
      ],
      has_more: true,
    },
  };
  const effects = createEffects(state, {
    history_turns: (input) => {
      assert.equal(input.before_turn, 2);
      return { ok: true, turns: [{ turn: 1, prompt: "第一轮问题", response: "第一轮回答" }], has_more: false };
    },
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.deepEqual(
    viewModel.values.historyTurns.map((turn) => turn.turn),
    [1, 2, 3],
  );
  const call = effects.calls.find((entry) => entry.capability === "history_turns");
  assert.deepEqual(call.input, { session_id: "s1", before_turn: 2, limit: 20 });
  await controller.dispose();
});

test("真实事件：会话标题、后台任务结束、子代理启动、拒绝与压缩摘要", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  effects.emit({ type: "session_title", session_id: "s1", title: "自动标题" });
  assert.equal(viewModel.values.sessions[0].title, "自动标题");
  effects.emit({
    type: "job_settled",
    session_id: "s1",
    job: { id: "j9", command: ["echo"], status: "settled", exit_code: 0 },
  });
  assert.equal(viewModel.values.backgroundJobs[0].status, "settled");
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "subagent_started", session_id: "child-9", prompt: "查资料", name: "检索" },
  });
  assert.equal(viewModel.values.subagentPending[0].session_id, "child-9");
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "refusal", text: "不能执行" },
  });
  assert.match(viewModel.values.messages.at(-1).content, /不能执行/);
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "compaction", summary: "摘要", tokens_after: 100 },
  });
  assert.equal(viewModel.values.compactions.at(-1).summary, "摘要");
  await controller.dispose();
});

test("队列自动续发不覆盖用户正在输入的新草稿", async () => {
  const effects = createEffects(initialState);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  await controller.handle("send", { text: "第一轮" });
  await controller.handle("send", { text: "队列消息" });
  await controller.handle("change", { text: "用户新草稿" });
  effects.emit({
    type: "turn_done",
    session_id: "s1",
    messages: initialState.messages,
    messages_offset: 0,
    user_turns_before: 0,
  });
  effects.emit({ type: "state", session_id: "s1", running: false });
  await new Promise((resolve) => setTimeout(resolve, 30));
  assert.equal(
    effects.calls.filter(
      (call) => call.capability === "chat" && call.input.prompt === "队列消息",
    ).length,
    1,
  );
  assert.equal(viewModel.values.draft, "用户新草稿");
  await controller.dispose();
});

test("question 提交气泡显示原文与人类摘要，不暴露协议 JSON", async () => {
  const state = {
    ...initialState,
    messages: [
      { role: "user", content: "请选择部署方式" },
      {
        role: "assistant",
        content:
          '```question\n{"id":"q1","title":"部署方式","options":[{"id":"a","label":"Docker"}]}\n```',
      },
      {
        role: "user",
        content:
          '[交互选择]\n{"kind":"question","interactionId":"q1","selected":["a"]}',
        interaction_responses: [
          {
            kind: "question",
            interactionId: "q1",
            sourceMessageIndex: 1,
            selected: ["a"],
          },
        ],
      },
    ],
    user_prompts: ["请选择部署方式", ""],
    user_turns_before: 0,
  };
  const effects = createEffects(state);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.equal(viewModel.values.messages[0].content, "请选择部署方式");
  const user = viewModel.values.messages.at(-1);
  assert.equal(user.role, "user");
  assert.match(user.content, /交互选择/);
  assert.match(user.content, /a/);
  assert.ok(!user.content.includes("interactionId"));
  assert.ok(!user.content.includes("{"));
  await controller.dispose();
});

test("panel intents：打开/插入/发送/打开文件/定位/通知/新建会话与工作区透传", async () => {
  const bridge = {
    activeExtensions(type) {
      if (type !== "panel") return [];
      return [
        {
          id: "deck/board",
          title: "Deck 看板",
          type: "panel",
          placement: "topbar",
          entry: "panel.html",
          permissions: ["file.open", "file.reveal", "composer.insert"],
          source: { kind: "plugin", pluginId: "deck" },
        },
      ];
    },
    isExtensionActive: () => true,
    updateContext() {},
    interactions: {
      store: { subscribe: () => () => {} },
      applyMessages() {},
      collectResponses: () => [],
      hasPendingSelections: () => false,
      describeResponses: () => [],
    },
  };
  setExtensionBridge(bridge);
  try {
    const effects = createEffects(initialState, {
      file_preview: (input) => ({
        ok: true,
        kind: "text",
        name: "a.txt",
        path: input.path,
        mime: "text/plain",
        size: 1,
        text: "x",
        reveal_supported: true,
      }),
      reveal_path: () => ({ ok: true }),
      session_new: () => ({ ok: true }),
    });
    const viewModel = createViewModel();
    const controller = await createChatController({
      viewModel,
      effects,
      signal: new AbortController().signal,
      resolvePanel: () => ({ token: "tok", url: "/plugin-ui/deck/tok/", expiresIn: 3600 }),
      reportError(error) {
        throw error;
      },
    });
    assert.equal(viewModel.values.panelExtensions.length, 1);
    await controller.handle("panelOpen", { id: "deck/board" });
    assert.equal(
      viewModel.values.panel.entryUrl,
      "http://localhost/plugin-ui/deck/tok/panel.html",
    );
    await controller.handle("panelInsertPrompt", { text: "面板插入", send: false });
    assert.equal(viewModel.values.draft, "面板插入");
    await controller.handle("panelInsertPrompt", { text: "面板发送", send: true });
    assert.equal(
      effects.calls.filter(
        (call) => call.capability === "chat" && call.input.prompt === "面板发送",
      ).length,
      1,
    );
    await controller.handle("panelInsertPrompt", { text: "再次插入", send: false });
    await controller.handle("panelOpenFile", {
      filePath: "C:/other/a.txt",
      workspace: "C:/other",
    });
    assert.deepEqual(
      effects.calls.filter((call) => call.capability === "file_preview").at(-1).input,
      { session_id: "s1", path: "C:/other/a.txt", workspace: "C:/other" },
    );
    assert.equal(viewModel.values.filePreview.workspace, "C:/other");
    assert.equal(viewModel.values.panel, null);
    await controller.handle("fileDownload", {});
    assert.deepEqual(
      effects.calls.filter((call) => call.capability === "file_download").at(-1).input,
      { session_id: "s1", path: "C:/other/a.txt", workspace: "C:/other" },
    );
    await controller.handle("fileReveal", {});
    assert.deepEqual(
      effects.calls.filter((call) => call.capability === "reveal_path").at(-1).input,
      { session_id: "s1", path: "C:/other/a.txt", workspace: "C:/other" },
    );
    await controller.handle("panelRevealPath", {
      filePath: "C:/other/a.txt",
      workspace: "C:/other",
    });
    assert.deepEqual(
      effects.calls.filter((call) => call.capability === "reveal_path").at(-1).input,
      { session_id: "s1", path: "C:/other/a.txt", workspace: "C:/other" },
    );
    await controller.handle("panelNotify", { message: "面板通知", level: "info" });
    assert.equal(viewModel.values.notice, "面板通知");
    await controller.handle("panelNewSession", { text: "新会话提示", title: "面板新会话" });
    assert.deepEqual(
      effects.calls.filter((call) => call.capability === "session_new").at(-1).input,
      { title: "面板新会话" },
    );
    assert.equal(viewModel.values.draft, "新会话提示");
    await controller.dispose();
  } finally {
    setExtensionBridge(null);
  }
});

test("消息附件：按用户轮次映射附件并打开图片预览", async () => {
  const state = {
    ...initialState,
    messages: [
      { role: "user", content: "看图" },
      {
        role: "assistant",
        content: "已查看",
        tool_calls: [
          { name: "write_file", arguments: '{"path":"src/a.txt","content":"x"}' },
          { name: "edit_file", arguments: '{"path":"src/a.txt"}' },
        ],
      },
    ],
    messages_offset: 0,
    user_turns_before: 0,
    user_attachments: [
      [
        {
          name: "pic.png",
          path: "attachments/s1/pic.png",
          mime: "image/png",
          kind: "image",
          size: 10,
        },
      ],
    ],
  };
  const effects = createEffects(state, {
    file_preview: (input) => ({
      ok: true,
      kind: "image",
      name: "pic.png",
      path: input.path,
      mime: "image/png",
      size: 10,
      reveal_supported: true,
      data_url: "data:image/png;base64,AAAA",
    }),
    file_download: (input) => ({
      ok: true,
      name: "pic.png",
      path: input.path,
      mime: "image/png",
      base64: "AAAA",
    }),
    reveal_path: () => ({ ok: true }),
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.equal(viewModel.values.messages[0].attachments[0].name, "pic.png");
  assert.equal(viewModel.values.messages[1].attachments, undefined);
  assert.deepEqual(viewModel.values.messages[1].producedFiles, [
    { name: "a.txt", path: "src/a.txt" },
  ]);
  assert.equal(viewModel.values.filePreview, null);
  await controller.handle("attachmentOpen", {
    name: "pic.png",
    filePath: "attachments/s1/pic.png",
    mime: "image/png",
    kind: "image",
    size: 10,
  });
  const previewCall = effects.calls.filter((call) => call.capability === "file_preview").at(-1);
  assert.equal(previewCall.input.path, "attachments/s1/pic.png");
  assert.equal(viewModel.values.filePreview.name, "pic.png");
  assert.equal(viewModel.values.filePreview.url, "data:image/png;base64,AAAA");
  assert.equal(viewModel.values.filePreview.revealSupported, true);
  await controller.handle("fileDownload", {});
  assert.equal(
    effects.calls.filter((call) => call.capability === "file_download").at(-1).input.path,
    "attachments/s1/pic.png",
  );
  assert.equal(viewModel.values.filePreview.downloadBase64, "AAAA");
  await controller.handle("fileReveal", {});
  assert.equal(
    effects.calls.filter((call) => call.capability === "reveal_path").at(-1).input.path,
    "attachments/s1/pic.png",
  );
  await controller.handle("filePreviewClose", {});
  assert.equal(viewModel.values.filePreview, null);
  await controller.dispose();
});

test("上下文用量：state 字段与 usage/压缩/维护事件更新", async () => {
  const state = {
    ...initialState,
    context_tokens: 1200,
    context_window: 4000,
    compaction_threshold: 3200,
    context_policy: { keep_recent_messages: 8, keep_recent_tokens: 1000, overflow_retries: 2 },
    usage: {
      input_tokens: 100,
      output_tokens: 20,
      total_tokens: 120,
      cache_hit_tokens: 40,
      cache_miss_tokens: 60,
    },
    compactions: [{ turn_id: "1", content: "历史摘要" }],
    context_maintenance: [
      { kind: "tool_result_pruned", detail: "裁剪工具结果", tokens_before: 100, tokens_after: 40 },
    ],
    context_savings: { events: 1, saved_tokens: 60, saved_chars: 120 },
  };
  const effects = createEffects(state);
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.equal(viewModel.values.contextTokens, 1200);
  assert.equal(viewModel.values.contextWindow, 4000);
  assert.equal(viewModel.values.compactionThreshold, 3200);
  assert.equal(viewModel.values.usage.cache_hit_tokens, 40);
  assert.equal(viewModel.values.compactions.length, 1);
  assert.equal(viewModel.values.contextMaintenance[0].kind, "tool_result_pruned");
  assert.equal(viewModel.values.contextSavings.events, 1);
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: {
      type: "usage",
      session_usage: {
        input_tokens: 200,
        output_tokens: 30,
        total_tokens: 230,
        cache_hit_tokens: 80,
        cache_miss_tokens: 120,
      },
    },
  });
  assert.equal(viewModel.values.usage.total_tokens, 230);
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: { type: "compaction", turn_id: "2", tokens_after: 900, summary: "新的摘要" },
  });
  assert.equal(viewModel.values.compactions.length, 2);
  assert.equal(viewModel.values.contextTokens, 900);
  effects.emit({
    type: "agent_event",
    session_id: "s1",
    event: {
      type: "context_maintenance",
      kind: "summary_degraded",
      detail: "摘要重试耗尽",
      tokens_after: 700,
    },
  });
  assert.equal(viewModel.values.contextMaintenance.length, 2);
  assert.equal(viewModel.values.contextMaintenance[1].detail, "摘要重试耗尽");
  assert.equal(viewModel.values.contextTokens, 700);
  await controller.dispose();
});

test("后台任务：列表、输出、停止、移除与清空", async () => {
  const state = {
    ...initialState,
    background_tasks: {
      session_id: "s1",
      running_count: 1,
      tasks: [
        { id: "main-turn", kind: "session", label: "主会话", status: "running", detail: "运行中" },
      ],
      jobs: [
        { id: "j1", command: ["sleep", "10"], status: "running", exit_code: null },
        { id: "j2", command: ["echo", "hi"], status: "settled", exit_code: 0 },
      ],
    },
  };
  let jobs = structuredClone(state.background_tasks.jobs);
  const effects = createEffects(state, {
    jobs_list: () => ({ ok: true, jobs: structuredClone(jobs) }),
    jobs_output: (input) => ({ ok: true, job: { id: input.id, output: `输出 ${input.id}` } }),
    jobs_kill: (input) => {
      jobs = jobs.map((job) => (job.id === input.id ? { ...job, status: "stopping" } : job));
      return { ok: true };
    },
    jobs_remove: (input) => {
      jobs = jobs.filter((job) => job.id !== input.id);
      return { ok: true, removed: true };
    },
    background_tasks_clear: () => {
      jobs = jobs.filter((job) => job.status === "running" || job.status === "stopping");
      return { ok: true, removed_jobs: 1 };
    },
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.equal(viewModel.values.backgroundTasks.length, 1);
  assert.equal(viewModel.values.backgroundJobs.length, 2);
  assert.equal(viewModel.values.backgroundRunningCount, 1);
  await controller.handle("jobsRefresh", {});
  assert.equal(viewModel.values.backgroundJobs.length, 2);
  await controller.handle("jobOutput", { id: "j2" });
  assert.equal(viewModel.values.jobOutputs.j2, "输出 j2");
  await controller.handle("jobKill", { id: "j1" });
  assert.equal(effects.calls.filter((call) => call.capability === "jobs_kill").length, 1);
  await controller.handle("jobRemove", { id: "j2" });
  assert.equal(effects.calls.filter((call) => call.capability === "jobs_remove").length, 1);
  assert.equal(viewModel.values.jobOutputs.j2, undefined);
  await controller.handle("tasksClear", {});
  assert.equal(
    effects.calls.filter((call) => call.capability === "background_tasks_clear").length,
    1,
  );
  await controller.dispose();
});

test("长会话分页：加载更早消息后前置并更新 hasMore", async () => {
  const state = {
    ...initialState,
    messages: [
      { role: "user", content: "第十轮问题" },
      { role: "assistant", content: "第十轮回答" },
    ],
    messages_offset: 20,
    messages_total: 30,
    user_turns_before: 9,
  };
  const effects = createEffects(state, {
    session_view: (input) => ({
      ok: true,
      session_id: input.session_id,
      title: "会话一",
      messages: [
        { role: "user", content: "更早问题" },
        { role: "assistant", content: "更早回答" },
      ],
      messages_offset: 0,
      messages_total: 30,
      user_turns_before: 0,
      user_attachments: [],
    }),
  });
  const viewModel = createViewModel();
  const controller = await createChatController({
    viewModel,
    effects,
    signal: new AbortController().signal,
    reportError(error) {
      throw error;
    },
  });
  assert.equal(viewModel.values.hasMoreMessages, true);
  assert.equal(viewModel.values.messages.length, 2);
  assert.equal(viewModel.values.messages[0].turn, 10);
  const result = await controller.handle("loadMore", {});
  assert.equal(result.accepted, true);
  const call = effects.calls.filter((entry) => entry.capability === "session_view").at(-1);
  assert.deepEqual(call.input, { session_id: "s1", offset: 0, limit: 20 });
  assert.equal(viewModel.values.messages.length, 4);
  assert.equal(viewModel.values.messages[0].content, "更早问题");
  assert.equal(viewModel.values.messages[0].turn, 1);
  assert.equal(viewModel.values.hasMoreMessages, false);
  const again = await controller.handle("loadMore", {});
  assert.equal(again.accepted, false);
  assert.equal(again.reason, "no-more");
  await controller.dispose();
});

test("pluginUI transport：request 解析 structuredContent/text，subscribe 映射 SSE 并释放", async () => {
  const calls = [];
  let subscribed = null;
  const ui = {
    async invokeResult(name, input) {
      calls.push({ name, input });
      if (name === "structured") return { structuredContent: { ok: true }, text: "" };
      return { text: JSON.stringify({ ok: true, echoed: input.x }), structuredContent: null };
    },
    subscribe(handlers) {
      subscribed = handlers;
      return {
        close() {
          subscribed.closed = true;
        },
      };
    },
  };
  const transport = createPluginUiTransport(ui);
  assert.deepEqual(
    await transport.request("structured", {}, { signal: new AbortController().signal }),
    { ok: true },
  );
  assert.deepEqual(
    await transport.request("text", { x: 1 }, { signal: new AbortController().signal }),
    { ok: true, echoed: 1 },
  );
  const received = [];
  const stream = transport.subscribe("agent.events", undefined, {
    signal: new AbortController().signal,
  });
  const unsubscribe = stream.onEvent((event) => received.push(event));
  subscribed.onMessage("notifications/message", { type: "agent_event", event: { type: "turn_done" } });
  subscribed.onMessage("ignored/method", { type: "agent_event" });
  subscribed.onReset({});
  assert.deepEqual(received, [
    { type: "agent_event", event: { type: "turn_done" } },
    { type: "transport_reset" },
  ]);
  unsubscribe();
  stream.cancel();
  assert.equal(subscribed.closed, true);
  await assert.rejects(
    transport.request("text", {}, { signal: AbortSignal.abort(new Error("停止")) }),
    /停止/,
  );
});
