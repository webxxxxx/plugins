// 内置内容扩展：产出文件链接。匹配与渲染逻辑留在 agent-content-files.js。
import { producedFilesEnhancer } from '../../agent-content-files.js';

export default {
  activate(context) {
    return context.content.register({ ...producedFilesEnhancer });
  },
};
