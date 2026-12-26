项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。{{feedback}}

你负责原型阶段。若工具未加载，先调用 tools_search 搜索并加载 webxui.wb_artifact_put 与 webxui.wb_artifact_get。先读取需求（webxui.wb_requirements_get requirement_id={{requirement_id}}）与 deck tracker 的 spec（deck_context / deck_issue_list，effort={{effort}}），再必须只调用一次 webxui.wb_artifact_put 写入 kind=prototype 的原型工件：content 是 WebXUI 项目文件对象，format='webxui-file/1'，含 id、name、app、pages（最多 2 页，snapshot 保持最小），不要复制设计系统或大段现成 JSON。不要运行 shell、不要重复重写或读取其他文件；写入成功后立即结束回复（回合结束会自动通知 prototype.generated）。
