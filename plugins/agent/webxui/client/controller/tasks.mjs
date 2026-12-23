// 后台任务 controller：jobs_* 与任务输出/清理。
import { textOf } from "./message-view.mjs";
export function createTasksController({ invoke, publish, fail, getSessionId, refresh }) {
  let backgroundTasks = [];
  let backgroundJobs = [];
  let backgroundRunningCount = 0;
  let jobOutputs = {};

  function snapshot() {
    return { backgroundTasks, backgroundJobs, backgroundRunningCount, jobOutputs };
  }

  function applyState(background) {
    if (background === null || typeof background !== "object") return;
    backgroundTasks = Array.isArray(background.tasks) ? background.tasks : [];
    backgroundJobs = Array.isArray(background.jobs) ? background.jobs : [];
    backgroundRunningCount = Number(background.running_count) || 0;
  }

  function applySettledJob(job) {
    if (job === null || typeof job !== "object") return;
    const id = String(job.id ?? "");
    backgroundJobs = backgroundJobs.some((item) => String(item?.id ?? "") === id)
      ? backgroundJobs.map((item) => (String(item?.id ?? "") === id ? job : item))
      : [...backgroundJobs, job];
  }

  async function handle(intent, payload) {
    if (!["jobsRefresh", "jobOutput", "jobKill", "jobRemove", "tasksClear"].includes(intent)) {
      return null;
    }
        if (intent === "jobsRefresh") {
          const data = await invoke("jobs_list", {
            ...(getSessionId() === "" ? {} : { session_id: getSessionId() }),
          });
          if (data !== null && typeof data === "object" && Array.isArray(data.jobs)) {
            backgroundJobs = data.jobs;
            publish();
          }
          return { accepted: true };
        }
        if (intent === "jobOutput") {
          const id = textOf(payload?.id);
          if (id === "") return { accepted: false, error: fail("缺少后台任务 id") };
          const data = await invoke("jobs_output", { id });
          const output = textOf(data?.job?.output ?? data?.output ?? "");
          jobOutputs = { ...jobOutputs, [id]: output };
          publish();
          return { accepted: true };
        }
        if (intent === "jobKill") {
          const id = textOf(payload?.id);
          if (id === "") return { accepted: false, error: fail("缺少后台任务 id") };
          await invoke("jobs_kill", { id });
          await refresh();
          return { accepted: true };
        }
        if (intent === "jobRemove") {
          const id = textOf(payload?.id);
          if (id === "") return { accepted: false, error: fail("缺少后台任务 id") };
          await invoke("jobs_remove", { id });
          const next = { ...jobOutputs };
          delete next[id];
          jobOutputs = next;
          await refresh();
          return { accepted: true };
        }
        if (intent === "tasksClear") {
          await invoke("background_tasks_clear", {
            ...(getSessionId() === "" ? {} : { session_id: getSessionId() }),
          });
          jobOutputs = {};
          await refresh();
          return { accepted: true };
        }
    return null;
  }

  return { snapshot, applyState, applySettledJob, handle };
}
