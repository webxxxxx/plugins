// 工作台 ↔ WebXUI 编辑器 iframe 的 postMessage 协议（纯逻辑，票 10）。
//
// 消息形状：
//   { protocol: 1, type: 'wb.editor.ready'|'wb.editor.dirty'|'wb.editor.saved'|
//     'wb.editor.submit'|'wb.editor.cancel'|'wb.editor.error',
//     bindingId, requestId, payload }
// 只接受同源消息（iframe 与控制页同插件静态源）；bindingId 必须一致；未知 type /
// 版本不符 / 空 requestId 的消息直接忽略（返回 reason），调用方不得据此改状态。

export const EDITOR_PROTOCOL = 1;
export const EDITOR_TYPES = [
  'wb.editor.ready',
  'wb.editor.dirty',
  'wb.editor.saved',
  'wb.editor.submit',
  'wb.editor.cancel',
  'wb.editor.error',
];

export function isAllowedOrigin(origin, selfOrigin) {
  return typeof origin === 'string' && origin !== '' && origin === selfOrigin;
}

export function createEditorMessage(type, bindingId, requestId, payload = {}) {
  if (!EDITOR_TYPES.includes(type)) throw new Error(`unknown editor message type: ${type}`);
  if (typeof bindingId !== 'string' || !bindingId.trim()) throw new Error('bindingId 不能为空');
  if (typeof requestId !== 'string' || !requestId.trim()) throw new Error('requestId 不能为空');
  return { protocol: EDITOR_PROTOCOL, type, bindingId, requestId, payload };
}

/**
 * 校验一条收到的消息（已经过 MessageEvent.origin 检查的调用方仍应传入 origin）。
 * 返回 { ok: true, message } 或 { ok: false, reason }；失败一律忽略不抛错。
 */
export function parseEditorMessage(raw, options = {}) {
  const { origin, selfOrigin, expectedBinding, protocol = EDITOR_PROTOCOL } = options;
  if (selfOrigin !== undefined && !isAllowedOrigin(origin, selfOrigin)) {
    return { ok: false, reason: 'origin_not_allowed' };
  }
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { ok: false, reason: 'not_object' };
  }
  if (raw.protocol !== protocol) {
    return { ok: false, reason: 'protocol_mismatch' };
  }
  if (!EDITOR_TYPES.includes(raw.type)) {
    return { ok: false, reason: 'type_unknown' };
  }
  if (typeof raw.bindingId !== 'string' || !raw.bindingId.trim()) {
    return { ok: false, reason: 'binding_missing' };
  }
  if (expectedBinding !== undefined && raw.bindingId !== expectedBinding) {
    return { ok: false, reason: 'binding_mismatch' };
  }
  if (typeof raw.requestId !== 'string' || !raw.requestId.trim()) {
    return { ok: false, reason: 'request_missing' };
  }
  if (raw.payload !== undefined && (raw.payload === null || typeof raw.payload !== 'object')) {
    return { ok: false, reason: 'payload_not_object' };
  }
  return { ok: true, message: raw };
}

/** 提交/保存前比较草稿 base revision 与当前 revision。 */
export function revisionStale(baseRevision, currentRevision) {
  return typeof baseRevision === 'string' && baseRevision !== currentRevision;
}

/** 已处理 requestId 去重（重复提交只处理一次）。 */
export function takeNewRequest(seen, requestId) {
  if (seen.has(requestId)) return false;
  seen.add(requestId);
  return true;
}
