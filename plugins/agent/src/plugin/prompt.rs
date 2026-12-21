use super::*;

pub(super) fn skill_catalog_lines(skills_root: &Option<PathBuf>) -> Vec<String> {
    let Some(root) = skills_root else {
        return Vec::new();
    };
    if !root.is_dir() {
        return Vec::new();
    }
    match SkillCatalog::load_from_dir(root) {
        Ok(catalog) => catalog
            .list()
            .into_iter()
            .map(|summary| {
                let mut line = format!("- {}: {}", summary.name, summary.description);
                if let Some(hint) = summary
                    .argument_hint
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    line.push_str(&format!("（参数提示：{hint}）"));
                }
                if summary.disable_model_invocation {
                    line.push_str("（仅允许用户手动调用）");
                }
                line
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}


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
- 文件与命令工具默认以当前项目工作区为根目录；只有在运行时权限说明显示当前为 full_access（完全权限）模式时，才允许访问工作区之外的路径，其他模式不要访问工作区之外的路径。\n\
- 需要使用技能时调用 Skill 工具；技能正文由工具结果提供，不要把技能名称当作命令直接执行。\n\
- 涉及插件、flow 或宿主能力时不要凭记忆猜工具名，先搜索工具目录；读操作优先，写操作先确认用户意图；宿主生命周期操作（start/stop/restart/enable/disable/reload/install/uninstall/restart_daemon/shutdown/upgrade）、agent 自身能力与 mcp.call 不可用。\n\
- 回答用户时使用简洁、可验证的表达，必要时列出修改的文件与验证结果。",
    );
    if host_tools_available {
        prompt.push_str("\n\n宿主工具目录：涉及宿主插件能力、flow 或 svcd 管理工具时，先调用 host_tools_search 搜索，再用 host_tools_describe 查看 inputSchema，最后用 host_tools_call 调用；不要凭记忆猜 canonical 工具名。生命周期操作、agent 自身能力与 mcp.call 不可用。读操作优先，写操作先确认用户意图。");
    }
    let catalog = skill_catalog_lines(skills_root);
    if !catalog.is_empty() {
        prompt.push_str("\n\n可用技能目录（通过 Skill 工具加载正文）：\n");
        prompt.push_str(&catalog.join("\n"));
    } else {
        prompt.push_str("\n\n当前没有可用技能目录。");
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
    let auto_approve = preset.auto_approve.unwrap_or(config.auto_approve);
    let timeout = preset
        .approval_timeout_secs
        .unwrap_or(config.approval_timeout_secs);
    prompt.push_str(&format!(
        "\n\n当前预设：{}；默认自动审批：{}；审批超时：{} 秒。",
        preset.name,
        if auto_approve { "开启" } else { "关闭" },
        timeout
    ));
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
        "Agent 预设：{}；运行平台：{}；默认自动审批：{}；Web 工具：{}；宿主工具目录：{}；工具规则：先搜索目录/读操作优先/写操作确认/生命周期与 mcp.call 不可用；审批超时：{} 秒{}",
        preset.name,
        platform,
        if auto_approve { "开启" } else { "关闭" },
        if config.web_tools {
            "已启用"
        } else {
            "未启用"
        },
        if host_tools_available {
            "已启用（host_tools_search / host_tools_describe / host_tools_call）"
        } else {
            "未启用"
        },
        preset
            .approval_timeout_secs
            .unwrap_or(config.approval_timeout_secs),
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
