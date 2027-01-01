// 交付工作台视图层：只把传入数据渲染成 DOM，用户动作交给回调；
// 不读控制器 state、不调用 RPC。

const byId = (id) => document.getElementById(id);

function createBadge(text, variant) {
  const badge = document.createElement("span");
  badge.className = variant ? `wb-badge ${variant}` : "wb-badge";
  badge.textContent = text;
  return badge;
}

function renderProjectItem(project, selectedId, handlers) {
  const item = document.createElement("li");
  const title = document.createElement("p");
  title.className = "wb-item-title";
  title.textContent = project.title || project.id;
  title.append(createBadge(project.kind === "complex" ? "复杂" : "简单"));
  if (project.id === selectedId) title.append(createBadge("当前", "pending"));
  const meta = document.createElement("p");
  meta.className = "wb-meta";
  meta.textContent = project.workspace;
  const open = document.createElement("button");
  open.type = "button";
  open.className = "wb-btn";
  open.textContent = "打开";
  open.setAttribute("aria-label", `打开项目 ${project.title || project.id}`);
  open.addEventListener("click", () => handlers.onSelectProject(project.id));
  item.append(title, meta, open);
  return item;
}

export function renderProjects(projects, selectedId, handlers) {
  byId("wb-projects").replaceChildren(
    ...projects.map((project) => renderProjectItem(project, selectedId, handlers)),
  );
  byId("wb-projects-empty").hidden = projects.length > 0;
}
