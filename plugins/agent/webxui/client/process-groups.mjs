// Agent 测试页的思考过程分组：把基础 Message 的 reasoning 与 toolCalls 合成旧版的可折叠分组。
const STEP_ICON =
  "M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.4 2.4-2.1-2.1 2.5-3.3Z";

const CATEGORY_BY_TOOL = {
  host_tools_call: "工具",
  search: "搜索代码",
  glob: "搜索代码",
  grep: "搜索代码",
  web_search: "搜索网页",
  web_fetch: "访问网页",
  read_file: "读取文件",
  list_directory: "查看目录",
  exec: "执行命令",
  write_file: "修改文件",
  edit_file: "修改文件",
  skill: "加载上下文",
  Skill: "加载上下文",
};

const LABEL_BY_TOOL = {
  host_tools_call: "调用工具",
  search: "搜索",
  glob: "搜索文件",
  grep: "搜索代码",
  web_search: "搜索网页",
  web_fetch: "访问网页",
  read_file: "读取文件",
  list_directory: "查看目录",
  exec: "执行命令",
  write_file: "写入文件",
  edit_file: "修改文件",
  skill: "加载技能",
  Skill: "加载技能",
};

function parseArgs(raw) {
  try {
    const value = JSON.parse(raw);
    return value !== null && typeof value === "object" && !Array.isArray(value) ? value : {};
  } catch {
    return {};
  }
}

function stepLabel(name, args) {
  const base = LABEL_BY_TOOL[name] ?? name ?? "工具调用";
  if (name === "host_tools_call") {
    const inner = String(args.name ?? "");
    return inner === "" ? base : `${base} · host_tools_call · ${inner}`;
  }
  if (name === "search" || name === "grep" || name === "glob") {
    const query = String(args.query ?? args.pattern ?? "");
    return query === "" ? base : `${base} · ${query}`;
  }
  const target = String(args.path ?? args.file_path ?? args.command ?? "");
  return target === "" ? base : `${base} · ${target}`;
}

function stepIcon() {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "13");
  svg.setAttribute("height", "13");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", STEP_ICON);
  svg.append(path);
  return svg;
}

function groupMessage(message) {
  const tools = message.querySelector(".wx-message-tools");
  const reasoning = message.querySelector(".wx-reasoning");
  if (tools === null && reasoning === null) {
    message.dataset.agentProcess = "none";
    return;
  }
  message.dataset.agentProcess = "busy";
  const categories = new Map();
  const calls = tools === null ? [] : [...tools.querySelectorAll(".wx-tool-call")];
  const summaries = calls.map((call) => {
    const name = String(call.querySelector(".wx-tool-call-name")?.textContent ?? "");
    const argsText = String(call.querySelector(".wx-tool-call-args")?.textContent ?? "");
    const args = parseArgs(argsText);
    const category = CATEGORY_BY_TOOL[name] ?? name;
    categories.set(category, (categories.get(category) ?? 0) + 1);
    return { name, args, argsText };
  });
  const summaryText = [...categories.entries()]
    .sort((left, right) => right[1] - left[1])
    .slice(0, 3)
    .map(([name]) => name)
    .join("、") || "思考";
  const details = document.createElement("details");
  details.className = "agent-process-group";
  const summary = document.createElement("summary");
  summary.className = "agent-process-summary";
  const chevron = document.createElement("span");
  chevron.className = "agent-process-chevron";
  const title = document.createElement("span");
  title.className = "agent-process-title";
  title.textContent = "思考过程";
  const latest = document.createElement("span");
  latest.className = "agent-process-latest";
  latest.textContent = summaryText;
  summary.append(chevron, title, latest);
  const body = document.createElement("div");
  body.className = "agent-process-body";
  if (reasoning !== null) {
    const text = String(reasoning.querySelector(".wx-reasoning-body")?.textContent ?? "");
    if (text.trim() !== "") {
      const reasoningNode = document.createElement("div");
      reasoningNode.className = "agent-process-reasoning";
      reasoningNode.textContent = text;
      body.append(reasoningNode);
    }
    reasoning.remove();
  }
  for (const call of summaries) {
    const step = document.createElement("details");
    step.className = "agent-process-step";
    const stepSummary = document.createElement("summary");
    stepSummary.append(stepIcon());
    const label = document.createElement("span");
    label.textContent = stepLabel(call.name, call.args);
    stepSummary.append(label);
    step.append(stepSummary);
    if (call.argsText.trim() !== "") {
      const args = document.createElement("pre");
      args.className = "agent-process-step-args";
      args.textContent = call.argsText;
      step.append(args);
    }
    body.append(step);
  }
  if (tools !== null) tools.remove();
  details.append(summary, body);
  const content = message.querySelector(".wx-message-content");
  message.insertBefore(details, content ?? null);
  message.dataset.agentProcess = "grouped";
  message.classList.add("has-agent-process");
}

export function installProcessGroups(root = document) {
  let scheduled = false;
  const scan = () => {
    for (const message of root.querySelectorAll(".wx-message")) {
      if (message.dataset.agentProcess === "grouped" || message.dataset.agentProcess === "busy") continue;
      if (message.dataset.agentProcess === "none") continue;
      if (message.dataset.status === "streaming") continue;
      groupMessage(message);
    }
  };
  const schedule = () => {
    if (scheduled) return;
    scheduled = true;
    queueMicrotask(() => {
      scheduled = false;
      scan();
    });
  };
  const observer = new MutationObserver(schedule);
  observer.observe(document.body, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ["data-status"],
  });
  scan();
  return () => observer.disconnect();
}
