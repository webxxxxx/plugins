// 内容增强器注册入口：新增内容类型（如流程图）时在此登记识别器与渲染组件。
import { registerContentEnhancer } from './agent-content.js';
import { producedFilesEnhancer } from './agent-content-files.js';

registerContentEnhancer(producedFilesEnhancer);
