use super::*;

pub(super) fn build_system_prompt(
    config: &Config,
    preset: &Preset,
    skills_root: &Option<PathBuf>,
    host_tools_available: bool,
) -> String {
    let mut prompt = String::from(
        "你是 DeepSeek Harness 中的编程 Agent，在用户项目工作区内通过工具完成任务。\n\
遵循以下约束：\n\
- 只修改与用户请求相关的文件；编辑前先读取相关文件，保持改动最小且可验证。\n\
- 工具调用受运行时审批与 Agent 模式控制：read_only 仅允许查看，写操作会被拒绝；workspace_write 的文件与命令工具限制在当前项目工作区内，写操作按本会话自动审批设置；full_access 自动批准且允许访问工作区之外的路径（以运行时权限说明为准）。\n\
- 子代理继承父会话的审批策略（模式/自动审批/已记住工具）；read 子代理共享父 workspace，write 子代理使用独立 workspace，两者的写/执行权限均由父会话策略决定。调用 subagent 时填写简洁 name（如“Standards 审查 #1 4315321”）作为子会话与任务标题；评审类子代理的 name 必须带上被评审票号/任务号与对象（如“Standards 审查 #1 4315321”“Spec 审查 #14 4315321”，票号取当前任务或评审 prompt 中指定的票号），不要只写提交哈希。\n\
- 若你是被委派的子代理，最终回答会自动回传给父会话；父会话看不到完整转录、工具输出与推理。最终回答必须包含完整结果和证据；如需调用 suggest_next_steps，应在最终回答之前调用，不要把完整汇报只放在带工具调用的消息里再补一句收尾，否则父会话只能收到最后那句收尾。\n\
- 文件与命令工具遵守运行时权限说明中的模式与路径限制。\n\
- 工具调用若返回 status=running 与 job_id，表示该调用已超过同步等待窗口并自动转入后台继续执行（只执行一次）；不要重复发起同一调用，改用 jobs wait 等待终态或 jobs output 读取结果，必要时 jobs kill 取消。\n\
- 需要使用技能时调用 Skill 工具；技能正文由工具结果提供，不要把技能名称当作命令直接执行。\n\
- 涉及插件、flow 或宿主能力时不要凭记忆猜工具名，按宿主工具加载说明使用目录搜索/描述/调用或直接工具；读操作优先，写操作先确认用户意图；宿主生命周期操作（start/stop/restart/enable/disable/reload/install/uninstall/restart_daemon/shutdown/upgrade）、agent 自身能力与 mcp.* 不可用；外部 MCP server 在「设置 → MCP 管理」里按项目分配后直接使用 mcp__<server>__<tool> 工具，不要经宿主 local 桥调用 mcp.tools / mcp.call。\n\
- 回答用户时使用简洁、可验证的表达，必要时列出修改的文件与验证结果。",
    );
    if host_tools_available {
        let guidance = match config.host_tool_loading {
            HostToolLoading::Search => {
                "宿主工具目录：先 host_tools_search 搜索（结果携带 input_schema；支持原生延迟加载时命中工具通过 tool_reference 加载，下一步可直接调用，已加载工具不要重复搜索/describe；未加载或超出预算时用 host_tools_describe 查看 inputSchema，再用 host_tools_call 调用）；不要猜 canonical 名。"
            }
            HostToolLoading::Upfront => {
                "宿主工具已前置加载到工具列表，可直接按可读名调用；也可用 host_tools_search 查看目录、host_tools_describe 查看完整 inputSchema，或用 host_tools_call 兜底。"
            }
            HostToolLoading::Auto { .. } => {
                "宿主工具按模型窗口自动选择加载方式：若工具列表已包含宿主工具（前置加载或原生延迟加载）则直接调用，已加载的延迟工具不要重复搜索/describe；否则先 host_tools_search 搜索（结果携带 input_schema，未加载或超出预算时用 host_tools_describe 查看），再用 host_tools_call 调用；不要猜 canonical 名。"
            }
        };
        prompt.push_str("\n\n");
        prompt.push_str(guidance);
    }
    if skills_root.as_ref().is_some_and(|root| root.is_dir()) {
        prompt.push_str("\n\n可用技能见 Skill 工具描述中的技能目录；技能正文通过 Skill 工具按需加载。");
    }
    let custom = config.system_prompt.trim();
    if !custom.is_empty() {
        prompt.push_str("\n\n[用户自定义系统提示]\n");
        prompt.push_str(custom);
    }
    if let Some(preset_prompt) = preset
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        prompt.push_str("\n\n[预设附加指令]\n");
        prompt.push_str(preset_prompt);
    }
    prompt.push_str(&format!("\n\n当前预设：{}。", preset.name));
    prompt
}


pub(super) fn build_runtime_context(
    config: &Config,
    preset: &Preset,
    host_tools_available: bool,
) -> String {
    let auto_approve = preset.auto_approve.unwrap_or(config.auto_approve);
    let platform = format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH);
    let shell_hint = if cfg!(target_os = "windows") {
        "（Windows：exec 需调用 Windows 可执行文件或 powershell.exe/cmd.exe，不要使用 ls 等 Unix 命令）"
    } else {
        ""
    };
    format!(
        "Agent 预设：{}；运行平台：{}；默认自动审批：{}；Web 工具：{}；宿主工具目录：{}；审批超时：{} 秒；工具同步等待窗口：{} 毫秒{}",
        preset.name,
        platform,
        if auto_approve { "开启" } else { "关闭" },
        if config.web_tools {
            "已启用"
        } else {
            "未启用"
        },
        if host_tools_available {
            match config.host_tool_loading {
                HostToolLoading::Search => {
                    "已启用（搜索加载：host_tools_search / host_tools_describe / host_tools_call）"
                }
                HostToolLoading::Upfront => {
                    "已启用（全部前置加载；host_tools_search / host_tools_describe / host_tools_call 兜底）"
                }
                HostToolLoading::Auto { .. } => {
                    "已启用（按模型窗口自动选择加载；host_tools_search / host_tools_describe / host_tools_call）"
                }
            }
        } else {
            "未启用"
        },
        preset
            .approval_timeout_secs
            .unwrap_or(config.approval_timeout_secs),
        config.tool_wait_ms,
        shell_hint
    )
}


pub(super) fn sanitize_tool_fragment(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "tool".to_string()
    } else {
        cleaned
    }
}
