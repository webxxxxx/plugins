项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。{{feedback}}

你负责原型阶段。若工具未加载，先调用 tools_search 搜索并加载 webxui.wb_artifact_put 与 webxui.wb_artifact_get；并先调用 Skill 工具加载 webxui 了解页面/组件/action 规范（页面源是 WebXUI 快照，交互用 functionCall/capability.invoke/UiStore，不写事件脚本/独立 SPA）。

必读（按顺序）：
1. 需求：webxui.wb_requirements_get(project_id={{project_id}}, requirement_id={{requirement_id}})。
2. deck tracker 的 spec 与地图：deck_context / deck_issue_list（effort={{effort}}），并读取 spec 正文里引用的基线需求/参考图/附件路径；若 spec 提到参考图、原需求附图或已确认 G2 快照，用 read_file/read_image 打开查看。不要只看文字摘要就自行发明视觉。
3. 当前项目 webxui/current.json（若存在）和 .workbench/prototype-confirmation.json（若存在），对照已确认基线。

只调用一次 webxui.wb_artifact_put 写入 kind=prototype 的原型工件：content 是 WebXUI 项目文件对象，format='webxui-file/1'，含 id、name、app、pages（最多 2 页）。不要运行 shell、不要重复重写或读取其他文件；写入成功后立即结束回复（回合结束会自动通知 prototype.generated）。

原型质量硬要求：
- 必须忠实还原参考图和已确认基线的布局、比例、颜色、圆角、间距、图标与中文文案；不要发明额外区块。结构保持精简，但视觉与内容必须完整、可直接评审。
- 页面 UI 里禁止出现需求编号、effort、AC/验收项、spec、实现/技术说明、protoNote、TODO/占位提示（例如「原型基线（req-0009）…」「存储失败静默降级」等）；只保留产品界面本身。
- 动态列表/卡片必须带代表性示例数据到 dataModel（例如 2–3 条任务、含完成/星标状态，以及 smart/created 排序展示结果），让原型评审时能直接看到真实效果；不要把主列表留空、只有一个卡片或只有骨架线。示例数据只用于原型评审，后续开发票会改为后端 state 加载。
- 浮层/菜单/确认态默认隐藏，或用可点击触发器打开；不要把菜单项/清空按钮常驻在页面上。输入框草稿、菜单开关等临时状态按 spec 放到 UiStore 绑定的 dataModel 路径。
- 装饰性图标（如 house）不要伪装成可点击按钮；真正可交互的按钮/输入/菜单项要有对应的 functionCall 或绑定语义。
- 生成后自检：对照参考图检查顶栏、任务卡列表、占位淡线、输入条与整体背景；确认没有内部说明文字或常驻浮层，再写入工件。
