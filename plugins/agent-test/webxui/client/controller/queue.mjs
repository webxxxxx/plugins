// 待发送队列 controller：运行中排队、编辑/移除与插话。
import { textOf } from "./message-view.mjs";

export function createQueueController({
  invoke,
  publish,
  isDisposed,
  fail,
  sendPrompt,
  appendLocalMessage,
  getRunning,
}) {
  let queuedPrompts = [];
  let queueSeq = 0;
  let queueDrainTimer = null;
  let drainPending = false;

  function displayList() {
    return queuedPrompts.map((item) => ({
      id: item.id,
      text: item.text,
      attachmentCount: item.attachments.length,
      attachments: item.attachments.map((attachment) => {
        const mime = textOf(attachment?.type ?? attachment?.mime);
        const dataBase64 = textOf(attachment?.dataBase64);
        return {
          name: textOf(attachment?.name),
          mime,
          ...(mime.startsWith("image/") && dataBase64 !== ""
            ? { dataUrl: `data:${mime};base64,${dataBase64}` }
            : {}),
        };
      }),
    }));
  }

  function clearDrain() {
    if (queueDrainTimer !== null) {
      clearTimeout(queueDrainTimer);
      queueDrainTimer = null;
    }
    drainPending = false;
  }

  function reset() {
    queuedPrompts = [];
    clearDrain();
  }

  function enqueue(text, attachments) {
    queuedPrompts = [
      ...queuedPrompts,
      { id: `queue-${++queueSeq}`, text, attachments },
    ];
  }

  async function drain() {
    if (isDisposed() || getRunning() || queuedPrompts.length === 0) return;
    const next = queuedPrompts[0];
    queuedPrompts = queuedPrompts.slice(1);
    publish();
    const result = await sendPrompt(
      { text: next.text, attachments: next.attachments },
      { fromQueue: true },
    );
    if (result?.accepted !== true) {
      queuedPrompts = [next, ...queuedPrompts];
      publish();
    }
  }

  function scheduleDrain() {
    if (isDisposed() || queuedPrompts.length === 0) return;
    clearDrain();
    drainPending = true;
    queueDrainTimer = setTimeout(() => {
      queueDrainTimer = null;
      drainPending = false;
      void drain();
    }, 300);
  }

  function drainIfPending() {
    if (!drainPending) return;
    clearDrain();
    void drain();
  }

  async function handle(intent, payload) {
    if (!["queueRemove", "queueEdit", "queueSteer", "steerAll"].includes(intent)) return null;
        if (intent === "queueRemove") {
          const id = textOf(payload?.id);
          if (id === "") return { accepted: false, error: fail("缺少排队消息 id") };
          queuedPrompts = queuedPrompts.filter((item) => item.id !== id);
          publish();
          return { accepted: true };
        }
        if (intent === "queueEdit") {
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
        if (intent === "steerAll") {
          if (!getRunning() || queuedPrompts.length === 0) {
            return { accepted: false, reason: "not-running" };
          }
          const remaining = [];
          let steered = 0;
          for (const item of queuedPrompts) {
            if (item.attachments.length > 0) {
              remaining.push(item);
              continue;
            }
            try {
              await invoke("chat", { prompt: item.text, attachments: [], steer: true });
              appendLocalMessage("user", item.text);
              steered += 1;
            } catch {
              remaining.push(item);
            }
          }
          queuedPrompts = remaining;
          publish();
          return { accepted: true, steered };
        }
        if (intent === "queueSteer") {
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
          if (!getRunning()) {
            return sendPrompt({ text: item.text, attachments: [] }, { fromQueue: true });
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
    return null;
  }

  return { displayList, clearDrain, reset, enqueue, scheduleDrain, drainIfPending, handle };
}
