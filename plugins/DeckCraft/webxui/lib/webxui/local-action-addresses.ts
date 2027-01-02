/**
 * PageDoc 动作里的本地 UI/数据能力地址。
 *
 * 它们不是 A2UI functionCall，也不走宿主网络：编辑器预览/演示和最终页 SDK
 * 都按同一地址约定处理，其它地址交给宿主能力调用。
 */
export const LOCAL_DATA_SET = "webxui.data.set";
export const LOCAL_COMPONENT_CALL = "webxui.component.call";
export const LOCAL_OVERLAY_OPEN = "webxui.overlay.open";
export const LOCAL_OVERLAY_CLOSE = "webxui.overlay.close";
export const LOCAL_PLUGIN_ACTION = "webxui.plugin.action";

export const LOCAL_ACTION_ADDRESSES = [
  LOCAL_DATA_SET,
  LOCAL_COMPONENT_CALL,
  LOCAL_OVERLAY_OPEN,
  LOCAL_OVERLAY_CLOSE,
  LOCAL_PLUGIN_ACTION,
] as const;
