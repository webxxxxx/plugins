// 工作台异步操作调度：前台操作互斥并向 UI 报告忙碌；后台刷新仍按队列串行。

export function createOperationRunner({ onBusyChange, onError, onDuplicate } = {}) {
  let chain = Promise.resolve();
  let busy = false;

  return {
    get busy() {
      return busy;
    },

    run(action, { background = false } = {}) {
      if (typeof action !== "function") return Promise.resolve();
      if (!background) {
        if (busy) {
          onDuplicate?.();
          return Promise.resolve();
        }
        busy = true;
        onBusyChange?.(true);
      }

      const next = chain.then(async () => {
        try {
          await action();
        } catch (error) {
          onError?.(error);
        }
      });
      chain = next.catch(() => {});

      if (!background) {
        next
          .finally(() => {
            busy = false;
            onBusyChange?.(false);
          })
          .catch(() => {});
      }
      return next;
    },
  };
}
