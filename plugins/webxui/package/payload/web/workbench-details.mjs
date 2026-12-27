// 工作台独立详情页：票据详情与发布详情；要求详情沿用需求模块的详情渲染。

import { renderAttachmentList } from "./workbench-attachments.mjs";
import { renderMarkdown } from "./workbench-markdown.mjs";
import { commentTimestamp, isCompletionComment, ticketStatusTone } from "./workbench-model.mjs";

const TICKET_STATUS_LABELS = {
  todo: "待实施",
  doing: "实施中",
  blocked: "被阻塞",
  done: "已完成",
};

function byId(id) {
  return document.getElementById(id);
}

function text(value, fallback = "—") {
  if (value === null || value === undefined || value === "") return fallback;
  return typeof value === "string" ? value : JSON.stringify(value, null, 2);
}

function badge(label, tone) {
  const node = document.createElement("span");
  node.className = `wb-badge ${tone}`;
  node.textContent = label;
  return node;
}

function section(title) {
  const block = document.createElement("section");
  block.className = "wb-detail-section";
  const head = document.createElement("div");
  head.className = "wb-section-head";
  const heading = document.createElement("h3");
  heading.textContent = title;
  head.append(heading);
  block.append(head);
  return block;
}

function field(label, value) {
  const row = document.createElement("div");
  row.className = "wb-detail-field";
  const term = document.createElement("dt");
  term.textContent = label;
  const detail = document.createElement("dd");
  detail.textContent = text(value);
  row.append(term, detail);
  return row;
}

function markdownField(label, value) {
  const row = document.createElement("div");
  row.className = "wb-detail-field";
  const term = document.createElement("dt");
  term.textContent = label;
  const detail = document.createElement("dd");
  detail.className = "wb-detail-markdown wb-markdown";
  renderMarkdown(detail, value || "（无说明）");
  row.append(term, detail);
  return row;
}

function attachmentList(attachments, handlers) {
  const list = document.createElement("ul");
  list.className = "wb-attachments";
  const rows = Array.isArray(attachments) ? attachments : [];
  if (rows.length === 0) {
    const empty = document.createElement("p");
    empty.className = "wb-empty";
    empty.textContent = "暂无附件。";
    return empty;
  }
  renderAttachmentList(list, rows, {
    onOpen: (attachment) => handlers.ViewAttachment(attachment),
    blobIdFor: (attachment) => handlers.AttachmentBlobId(attachment),
  });
  return list;
}

function commentItem(comment) {
  const item = document.createElement("li");
  const completion = isCompletionComment(comment);
  item.className = completion ? "wb-comment completion" : "wb-comment";
  const header = document.createElement("div");
  header.className = "wb-comment-head";
  const author = document.createElement("span");
  author.className = "wb-comment-author";
  author.textContent = comment.author || "未知作者";
  const timeText = commentTimestamp(comment) || "时间未知";
  const time = document.createElement("span");
  time.className = "wb-comment-time";
  time.textContent = timeText;
  time.title = timeText;
  header.append(author, time);
  if (completion) {
    const tag = document.createElement("span");
    tag.className = "wb-comment-tag";
    tag.textContent = "完成";
    header.append(tag);
  }
  const body = document.createElement("p");
  body.className = "wb-comment-body";
  body.textContent = comment.body || "";
  item.append(header, body);
  return item;
}

function commentsSection(item) {
  const block = section("评论");
  const rows = Array.isArray(item.comment_items) ? item.comment_items : [];
  if (rows.length === 0) {
    const empty = document.createElement("p");
    empty.className = "wb-empty";
    empty.textContent = "暂无评论";
    block.append(empty);
    return block;
  }
  const list = document.createElement("ol");
  list.className = "wb-comments";
  list.replaceChildren(...rows.map(commentItem));
  block.append(list);
  return block;
}

export function renderTicketDetail(item, handlers) {
  const root = byId("wb-ticket-detail");
  root.hidden = false;
  root.replaceChildren();
  const title = document.createElement("h2");
  title.className = "wb-detail-title";
  title.textContent = `#${item.id} ${item.title || ""}`;
  const statusLine = document.createElement("div");
  statusLine.className = "wb-detail-status-line";
  statusLine.append(
    badge(TICKET_STATUS_LABELS[item.status] || item.status || "待实施", ticketStatusTone(item.status)),
    badge(item.kind === "bug" ? "缺陷" : "实施票", item.kind === "bug" ? "danger" : "pending"),
  );
  const meta = document.createElement("dl");
  meta.className = "wb-detail-fields";
  meta.append(
    field("来源需求", item.requirement_title || item.requirement_id || "未归属"),
    field("effort", item.effort || "—"),
    markdownField("说明", item.description || item.body),
  );
  root.append(title, statusLine, meta);
  root.append(commentsSection(item));
  const attachments = section("附件");
  attachments.append(attachmentList(item.attachments, handlers));
  const actions = document.createElement("div");
  actions.className = "wb-detail-actions";
  const implement = document.createElement("button");
  implement.type = "button";
  implement.className = "wb-btn primary";
  implement.textContent = "实施";
  implement.disabled = !(item.status === "todo" && item.ready === true);
  implement.title = implement.disabled
    ? item.status !== "todo"
      ? `当前状态：${TICKET_STATUS_LABELS[item.status] || item.status}`
      : "被阻塞项未完成"
    : "";
  implement.addEventListener("click", () => handlers.Implement(item));
  actions.append(implement);
  attachments.append(actions);
  root.append(attachments);
}

export function renderTicketDetailEmpty() {
  const root = byId("wb-ticket-detail");
  root.hidden = true;
  root.replaceChildren();
}

export function renderReleaseDetail(row) {
  const root = byId("wb-release-detail");
  root.hidden = false;
  root.replaceChildren();
  const title = document.createElement("h2");
  title.className = "wb-detail-title";
  title.textContent = row.version || "?";
  const statusLine = document.createElement("div");
  statusLine.className = "wb-detail-status-line";
  statusLine.append(badge("已发布", "done"));
  const meta = document.createElement("dl");
  meta.className = "wb-detail-fields";
  meta.append(
    field("发布时间", row.publishedAtMs ? new Date(row.publishedAtMs).toLocaleString() : "—"),
    field("打包形态", row.packaging || "—"),
    field("发布路径", row.releasePath || "—"),
    field("git", row.gitHead || "—"),
  );
  root.append(title, statusLine, meta);

  const completed = section("已完成票");
  const completedRows = Array.isArray(row.completedTickets) ? row.completedTickets : [];
  if (completedRows.length === 0) {
    const empty = document.createElement("p");
    empty.className = "wb-empty";
    empty.textContent = "发布时没有已完成票据。";
    completed.append(empty);
  } else {
    const list = document.createElement("ul");
    list.className = "wb-list";
    list.replaceChildren(
      ...completedRows.map((ticket) => {
        const item = document.createElement("li");
        item.textContent = `#${ticket.id} [${ticket.kind === "bug" ? "缺陷" : "实施票"}] ${ticket.title || ""}`;
        return item;
      }),
    );
    completed.append(list);
  }
  const open = section("未完成票");
  const openRows = Array.isArray(row.openTickets) ? row.openTickets : [];
  if (openRows.length === 0) {
    const empty = document.createElement("p");
    empty.className = "wb-empty";
    empty.textContent = "发布时没有未完成票据。";
    open.append(empty);
  } else {
    const list = document.createElement("ul");
    list.className = "wb-list";
    list.replaceChildren(
      ...openRows.map((ticket) => {
        const item = document.createElement("li");
        item.textContent = `#${ticket.id} [${ticket.kind === "bug" ? "缺陷" : "实施票"}] ${ticket.title || ""}`;
        return item;
      }),
    );
    open.append(list);
  }
  root.append(completed, open);
}

export function renderReleaseDetailEmpty() {
  const root = byId("wb-release-detail");
  root.hidden = true;
  root.replaceChildren();
}
