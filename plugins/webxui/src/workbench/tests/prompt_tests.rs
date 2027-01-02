use super::*;

const FRONTEND_ID: &str = "svelte";
const BACKEND_ID: &str = "rust";
const DELIVERY_PROMPTS: [&str; 6] = [
    "delivery-development",
    "delivery-prototype",
    "delivery-quality",
    "delivery-requirement",
    "delivery-tickets",
    "delivery-triage",
];

fn prompt_text(name: &str) -> String {
    plugin_tools::webxui_template::webxui_compose_prompt(
        name,
        Some(FRONTEND_ID),
        BACKEND_ID,
        false,
    )
    .unwrap_or_else(|error| panic!("读取提示词 {name} 失败：{error}"))
}

#[test]
fn delivery_stage_prompts_are_the_only_common_prompts() {
    let names =
        plugin_tools::webxui_template::webxui_common_prompt_names().expect("公共提示词列表");
    assert_eq!(
        names,
        DELIVERY_PROMPTS.map(str::to_string).to_vec(),
        "公共提示词只保留 delivery flow 的六个阶段"
    );
    for name in DELIVERY_PROMPTS {
        let text = prompt_text(name);
        assert!(
            text.contains("{{project_id}}"),
            "{name}.md 缺少由 wb_prompt_render 填充的变量"
        );
        assert!(
            !text.to_lowercase().contains("tailwind"),
            "{name}.md 仍要求 Tailwind，但标准工程脚手架已移除 Tailwind"
        );
        for legacy in [
            "wb_decisions_",
            "wb_dev_ticket",
            "wb_dev_run",
            "wb_requirements_implement",
            "wb_pipeline_start",
            "wb_prototype_page_confirm",
            "wb_stage_check",
            "wb_progress_get",
            "wb_work_item_triage",
        ] {
            assert!(
                !text.contains(legacy),
                "{name}.md 仍引用已删除的旧工作台能力：{legacy}"
            );
        }
    }
    let requirement = prompt_text("delivery-requirement");
    assert!(requirement.contains("G1"));
    assert!(requirement.contains("deck_context"));
    let prototype = prompt_text("delivery-prototype");
    assert!(prototype.contains("G2"));
    assert!(prototype.contains("data-wx-id"));
    let development = prompt_text("delivery-development");
    assert!(development.contains("deck_issue_patch"));
    assert!(development.contains("wb_flow_ticket_project"));
    assert!(development.contains("status=doing"));
    assert!(development.contains("worktree"));
    let quality = prompt_text("delivery-quality");
    assert!(quality.contains("G4"));
    assert!(quality.contains("构建"));
}

#[test]
fn prototype_prompt_still_composes_with_editor_constraints() {
    let prototype = prompt_text("prototype");
    assert!(prototype.contains("data-wx-id=\"root\""));
    assert!(prototype.contains("不要 import 项目自定义组件"));
    assert!(prototype.contains("createPageAction"));
    assert!(prototype.contains("PageDoc 扩展模式"));
    assert!(prototype.contains("浏览器内编译"));
    assert!(!prototype.contains("wb_prototype_source_status"));
}

#[test]
fn delivery_prompts_render_through_the_workbench_capability() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    for name in DELIVERY_PROMPTS {
        let rendered = call_ok(
            &wb,
            &host,
            "wb_prompt_render",
            json!({
                "name": name,
                "variables": {
                    "project_id": "p1",
                    "requirement_id": "req-0001",
                    "effort": "demo-app-req-0001",
                    "workspace": workspace.to_string_lossy(),
                    "ticket_id": "ticket-1",
                    "ticket_title": "实现第一张票",
                }
            }),
        );
        let prompt = rendered["prompt"].as_str().expect("prompt");
        assert!(prompt.contains("项目 id 是 p1"), "{name}: {prompt}");
        assert!(!prompt.contains("{{"), "{name} 有未替换变量：{prompt}");
    }
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn webxui_skill_docs_describe_editor_without_tailwind() {
    let skill_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("skills")
        .join("webxui");
    for relative in ["SKILL.md", "reference/frontend.md"] {
        let text = fs::read_to_string(skill_dir.join(relative)).expect("webxui skill file");
        assert!(
            !text.to_lowercase().contains("tailwind"),
            "{relative} 仍要求 Tailwind"
        );
        for expected in [
            "data-wx-id",
            "原生 HTML/SVG",
            "createPageAction",
            "PageDoc 扩展模式",
            "只读预览",
            "Shadow DOM",
            "AI Refine",
            "浏览器内编译",
            "不依赖 Node",
        ] {
            assert!(text.contains(expected), "{relative} 缺少 {expected}");
        }
        for legacy in [
            "a2ui",
            "aot",
            "quickjs",
            "functioncall",
            "uistore",
            "current.json",
            "express",
        ] {
            assert!(
                !text.to_lowercase().contains(legacy),
                "{relative} 仍强调已退役技术：{legacy}"
            );
        }
    }
}
