// 测试用外部扩展入口：只注册一个空文本增强器并记录生命周期。
export default {
  activate(context) {
    globalThis.__probeActivated = (globalThis.__probeActivated ?? 0) + 1;
    context.onDispose(() => {
      globalThis.__probeDisposed = true;
    });
    return context.content.register({
      id: 'probe',
      accepts: ['text'],
      detect() {
        return [];
      },
      render() {
        return null;
      },
    });
  },
};
