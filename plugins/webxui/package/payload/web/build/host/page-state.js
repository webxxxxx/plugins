const DEFAULT_NAMESPACE = "webxui:page-state";
const DEFAULT_MAX_BYTES = 256 * 1024;
function storageKey(namespace, key) {
  return `${namespace}:${key}`;
}
function newEntryKey() {
  const cryptoObject = globalThis.crypto;
  if (cryptoObject?.randomUUID !== void 0) return cryptoObject.randomUUID();
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}
function isRecord(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
function parseRecord(raw) {
  let value;
  try {
    value = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!isRecord(value) || value["version"] !== 1) return null;
  const key = value["key"];
  const pageId = value["pageId"];
  const data = value["data"];
  const scroll = value["scroll"];
  const savedAt = value["savedAt"];
  if (typeof key !== "string" || typeof pageId !== "string" || typeof savedAt !== "number") {
    return null;
  }
  if (!isRecord(scroll)) return null;
  const x = scroll["x"];
  const y = scroll["y"];
  if (typeof x !== "number" || typeof y !== "number") return null;
  const focus = scroll["focus"];
  if (focus !== void 0 && focus !== null && typeof focus !== "string") return null;
  const rawContainers = scroll["containers"];
  let containers;
  if (rawContainers !== void 0) {
    if (!isRecord(rawContainers)) return null;
    containers = {};
    for (const [name, position] of Object.entries(rawContainers)) {
      if (!isRecord(position)) return null;
      const left = position["x"];
      const top = position["y"];
      if (typeof left !== "number" || typeof top !== "number") return null;
      containers[name] = { x: left, y: top };
    }
  }
  return {
    version: 1,
    key,
    pageId,
    data,
    scroll: {
      x,
      y,
      ...containers !== void 0 ? { containers } : {},
      ...focus !== void 0 ? { focus } : {}
    },
    savedAt
  };
}
function createPageStateStore(options) {
  const namespace = options.namespace ?? DEFAULT_NAMESPACE;
  const maxBytes = options.maxBytes ?? DEFAULT_MAX_BYTES;
  const now = options.now ?? (() => Date.now());
  function report(error) {
    options.onError?.(error);
  }
  return {
    read(key) {
      try {
        const raw = options.storage.getItem(storageKey(namespace, key));
        if (raw === null) return void 0;
        const record = parseRecord(raw);
        if (record === null || record.key !== key) {
          options.storage.removeItem(storageKey(namespace, key));
          return void 0;
        }
        return record;
      } catch (error) {
        report(error);
        return void 0;
      }
    },
    write(record) {
      try {
        const raw = JSON.stringify({
          version: 1,
          key: record.key,
          pageId: record.pageId,
          data: record.data,
          scroll: record.scroll,
          savedAt: now()
        });
        if (raw.length > maxBytes) {
          report(new Error(`\u9875\u9762\u72B6\u6001\u8D85\u8FC7 ${maxBytes} \u5B57\u8282\uFF0C\u5DF2\u8DF3\u8FC7\u6301\u4E45\u5316`));
          return false;
        }
        options.storage.setItem(storageKey(namespace, record.key), raw);
        return true;
      } catch (error) {
        report(error);
        return false;
      }
    },
    remove(key) {
      try {
        options.storage.removeItem(storageKey(namespace, key));
      } catch (error) {
        report(error);
      }
    }
  };
}
export {
  createPageStateStore,
  newEntryKey
};
