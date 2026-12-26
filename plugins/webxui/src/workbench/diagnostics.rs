//! 宿主/环境诊断（票 14 引导切片）：自动检查可验证的前置，手动前置在清单里列明。
//!
//! 不自动修改危险配置（安装/签名/权限/宿主设置）；只报告缺什么、怎么修。

use serde_json::{json, Value};

use super::flows::FlowHost;
use super::store::{project, require_string};
use super::tasks::Workbench;
use super::tracker;
use crate::components::Paths;

fn command_available(program: &str, args: &[&str]) -> bool {
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

pub fn diagnostics(
    workbench: &Workbench,
    host: &dyn FlowHost,
    arguments: &Value,
) -> Result<Value, String> {
    let paths: &Paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = object
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let mut checks = Vec::new();
    let mut push = |id: &str, ok: bool, required: bool, detail: String| {
        checks.push(json!({
            "id": id,
            "ok": ok,
            "required": required,
            "detail": detail,
        }));
    };

    let git_ok = command_available("git", &["--version"]);
    push("git", git_ok, true, if git_ok { "git 可用".into() } else { "未找到 git：安装 git 并加入 PATH".into() });

    if let Some(project_id) = project_id {
        let _ = require_string(object, "project_id")?;
        match project(paths, project_id) {
            Ok(project) => {
                push(
                    "project",
                    true,
                    true,
                    format!("{}（{}）@ {}", project.title, project.kind, project.workspace.display()),
                );
                push(
                    "workspace",
                    project.workspace.is_dir(),
                    true,
                    if project.workspace.is_dir() {
                        "工作区目录存在".to_string()
                    } else {
                        format!("工作区目录不存在：{}", project.workspace.display())
                    },
                );
                if project.kind == "complex" {
                    let layout_ok = project.workspace.join(".workbench").is_dir()
                        && project.workspace.join(".scratch").join(&project.slug).is_dir();
                    push(
                        "workbench_layout",
                        layout_ok,
                        true,
                        if layout_ok {
                            ".workbench 与 .scratch/<slug> 存在".into()
                        } else {
                            "缺少 .workbench 或 .scratch/<slug>；重新创建 complex 项目或升级".into()
                        },
                    );
                    match tracker::snapshot(workbench, &project) {
                        Ok(_) => push(
                            "deck_tracker",
                            true,
                            true,
                            format!("deck tracker 可达；effort={}（spec/票据以 deck 为唯一事实源）", project.slug),
                        ),
                        Err(error) => push(
                            "deck_tracker",
                            false,
                            true,
                            format!("deck tracker 不可用：{error}；请安装/启用 deck 插件并确认宿主桥可用"),
                        ),
                    }
                    let releases = std::fs::read_dir(project.workspace.join("releases"))
                        .map(|entries| entries.flatten().filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("json")).count())
                        .unwrap_or(0);
                    push(
                        "release_metadata",
                        true,
                        false,
                        format!("已有发布记录 {releases} 个（0 个表示尚未发布）"),
                    );
                }
            }
            Err(error) => push("project", false, true, error),
        }
    }

    let agent_status = workbench.agent.call("status", json!({}));
    match &agent_status {
        Ok(value) => push(
            "agent",
            true,
            true,
            format!("agent 插件可达：{}", value.get("model").and_then(Value::as_str).unwrap_or("status ok")),
        ),
        Err(error) => push("agent", false, true, format!("agent 插件不可用：{error}")),
    }

    match host.flow_def("webxui.workbench.pipeline") {
        Ok(Some(_)) => push("flow_registered", true, true, "flow webxui.workbench.pipeline 已注册".into()),
        Ok(None) => push(
            "flow_registered",
            false,
            true,
            "flow webxui.workbench.pipeline 未注册：重启/重载 webxui 触发 package/workbench-flows 同步，或调用 wb_flows_register".into(),
        ),
        Err(error) => push("flow_registered", false, true, format!("读取 flow 失败：{error}")),
    }

    let required_ok = checks
        .iter()
        .filter(|check| check["required"] == json!(true))
        .all(|check| check["ok"] == json!(true));
    let missing: Vec<String> = checks
        .iter()
        .filter(|check| check["ok"] == json!(false))
        .filter_map(|check| check["id"].as_str().map(str::to_string))
        .collect();
    Ok(json!({
        "ok": required_ok,
        "checks": checks,
        "missing": missing,
        "manual": [
            "template 插件（构建生成组件）",
            "store 插件 + 本地签名密钥（发布/安装）",
            "turso（表数据）与 openai（complex 为硬依赖，不写可降级）",
            "Rust 工具链（构建生成组件）",
            "allow_insecure_install=true + 受限本地安装权限（开发验证用未签名安装）",
            "flow_max_runs 调高（>= 暂停根 run 数 + 1）",
            "共享技能目录：matt（agent 包 payload/skills）+ svcd-plugin/WebXUI 技能（plugins 仓 skills/），并设 agent skills_root",
        ],
        "note": "诊断只报告可自动验证项与手动前置清单，不自动修改宿主配置/签名/权限",
    }))
}
