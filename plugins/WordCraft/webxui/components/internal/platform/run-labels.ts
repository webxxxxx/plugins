/** FlowResult 状态文案：区分手动暂停、人工/信号/计时等待与审批。 */
import type { RunUiState } from "./run-types";

export function runStatusLabel(state: RunUiState): string {
  if (state.status === "idle") return "未开始";
  if (state.status === "running") return state.deadlineMs === null ? "运行中" : "等待计时";
  if (state.status === "paused") {
    switch (state.pauseReason) {
      case "manual":
        return "已手动暂停";
      case "wait_input":
        return "等待人工输入";
      case "wait":
        return state.form?.kind === "wait_duration" ? "等待计时" : "等待信号";
      case "gate":
        return "等待审批";
      case "interrupted":
        return "已中断";
      case "journal_limit":
        return "等待压缩";
      default:
        return "已暂停";
    }
  }
  return state.status === "succeeded" ? "已完成" : state.status === "failed" ? "失败" : "已取消";
}

export function runChildStatusLabel(status: string): string {
  switch (status) {
    case "paused":
      return "已暂停";
    case "running":
      return "运行中";
    case "succeeded":
      return "已完成";
    case "failed":
      return "失败";
    case "cancelled":
      return "已取消";
    default:
      return status;
  }
}
