use super::*;

const FRONTEND_ID: &str = "svelte";
const BACKEND_ID: &str = "rust";

fn prompt_text(name: &str) -> String {
    let frontend = if name.ends_with("-headless") || name.ends_with("-self-ui") {
        None
    } else {
        Some(FRONTEND_ID)
    };
    plugin_tools::webxui_template::webxui_compose_prompt(
        name,
        frontend,
        BACKEND_ID,
        name.ends_with("-self-ui"),
    )
        .unwrap_or_else(|error| panic!("读取提示词 {name} 失败：{error}"))
}

#[test]
fn workbench_stage_prompts_do_not_require_tailwind() {
    let mut names =
        plugin_tools::webxui_template::webxui_common_prompt_names().expect("公共提示词列表");
    names.push("prototype".to_string());
    names.sort();
    assert_eq!(
        names,
        vec![
            "delivery-development",
            "delivery-prototype",
            "delivery-quality",
            "delivery-requirement",
            "delivery-tickets",
            "dev-ticket",
            "dev-ticket-headless",
            "dev-ticket-self-ui",
            "prototype",
            "requirement-added",
            "requirement-added-headless",
            "requirement-added-self-ui",
            "requirement-initial",
            "requirement-initial-headless",
            "requirement-initial-self-ui",
            "spec-complete",
            "spec-complete-headless",
            "spec-complete-self-ui",
            "spec-review",
            "spec-review-headless",
            "spec-review-self-ui",
            "triage-ticket",
        ]
    );
    for name in names {
        let text = prompt_text(&name);
        assert!(
            !text.to_lowercase().contains("tailwind"),
            "{name}.md 仍要求 Tailwind，但标准工程脚手架已移除 Tailwind"
        );
        if name.ends_with("-headless") {
            assert!(
                text.contains("无页面应用"),
                "{name}.md 缺少无页面应用约束"
            );
            assert!(!text.contains("webxui/"), "{name}.md 仍提到前端目录");
            assert!(!text.contains("webxui/pages"), "{name}.md 仍提到前端页面目录");
            assert!(
                !text.to_lowercase().contains("svelte"),
                "{name}.md 仍把 Svelte 前端写进 headless 提示词"
            );
            assert!(
                !text.contains("data-wx-id") && !text.contains("PageCodec"),
                "{name}.md 不应要求页面编辑器约束"
            );
            assert!(
                !text.contains("wb_prototype_pages_list"),
                "{name}.md 不应要求读取原型页面"
            );
        } else if name.ends_with("-self-ui") {
            assert!(
                text.contains("自带 UI"),
                "{name}.md 缺少自带 UI 约束"
            );
            assert!(
                text.contains("self_hosted_ui") || text.contains("package/payload/web"),
                "{name}.md 缺少自带 UI 入口说明"
            );
            assert!(
                !text.contains("data-wx-id"),
                "{name}.md 不应要求页面编辑器约束"
            );
        } else if name == "triage-ticket" {
            assert!(text.contains("只读"), "{name}.md 缺少只读分诊约束");
            assert!(
                !text.contains("data-wx-id"),
                "{name}.md 不应要求页面编辑器约束"
            );
        } else {
            assert!(
                text.contains("data-wx-id"),
                "{name}.md 缺少编辑器 data-wx-id 约束"
            );
        }
        for legacy in ["a2ui", "aot", "quickjs", "functioncall", "uistore", "current.json", "express"] {
            assert!(
                !text.to_lowercase().contains(legacy),
                "{name}.md 仍强调已退役技术：{legacy}"
            );
        }
    }
    let prototype = prompt_text("prototype");
    assert!(prototype.contains("data-wx-id=\"root\""));
    assert!(prototype.contains("不要 import 项目自定义组件"));
    assert!(prototype.contains("不要生成单独 JSON 数据文件"));
    assert!(prototype.contains("createPageAction"));
    assert!(prototype.contains("{item.field}"));
    assert!(prototype.contains("PageDoc 扩展模式"));
    assert!(prototype.contains("只读预览"));
    assert!(prototype.contains("AI Refine"));
    assert!(prototype.contains("浏览器内编译"));
    assert!(prototype.contains("不依赖 Node"));
    assert!(prototype.contains("真实预览"));
    assert!(prototype.contains("Shadow DOM"));
    assert!(!prototype.contains("页面语法节点"));
    assert!(!prototype.contains("同级上移"));
    assert!(!prototype.contains("仍必须通过 svelte_build"));
    assert!(!prototype.contains("必须 `ok:true`"));
    assert!(!prototype.contains("静态属性和静态文本"));
    assert!(!prototype.contains("仅静态属性/文本可通过可视化孤岛编辑"));
    assert!(!prototype.contains("标准 Svelte 事件（onclick/oninput 等）"));
    assert!(!prototype.contains("新增节点可省略"));
    assert!(!prototype.contains("read_image"));
    assert!(prototype.contains("不要用 PowerShell/Python/System.Drawing"));
    let dev_ticket = prompt_text("dev-ticket");
    assert!(dev_ticket.contains("直接输出 `question` 围栏并结束本回合，不要先调用"));
    assert!(dev_ticket.contains("调用 `wb_dev_ticket_fail` 后不要在同一回复再输出 `question` 围栏"));
    assert!(dev_ticket.contains("svelte_build({ project_id, workspace })"));
    assert!(dev_ticket.contains("核对返回的 workspace/scope 是当前 worktree"));
    assert!(dev_ticket.contains("不要用主工作区构建结果或临时 junction 替代"));
    for placeholder in [
        "{{worktree_kind}}",
        "{{workspace_rule}}",
        "{{finish_cleanup}}",
        "{{next_ticket_rule}}",
    ] {
        assert!(
            dev_ticket.contains(placeholder),
            "dev-ticket.md 缺少串行模式变量 {placeholder}"
        );
    }
    let dev_headless = prompt_text("dev-ticket-headless");
    assert!(dev_headless.contains("无页面应用"));
    assert!(!dev_headless.contains("webxui/"));
    assert!(!dev_headless.contains("webxui/pages"));
    assert!(!dev_headless.contains("data-wx-id"));
    for placeholder in [
        "{{worktree_kind}}",
        "{{workspace_rule}}",
        "{{finish_cleanup}}",
        "{{next_ticket_rule}}",
    ] {
        assert!(
            dev_headless.contains(placeholder),
            "dev-ticket-headless.md 缺少串行模式变量 {placeholder}"
        );
    }
    let spec_review_headless = prompt_text("spec-review-headless");
    assert!(spec_review_headless.contains("跳过原型/G2"));
    assert!(!spec_review_headless.contains("wb_prototype_pages_list"));
    let dev_self_ui = prompt_text("dev-ticket-self-ui");
    assert!(dev_self_ui.contains("自带 UI"));
    assert!(dev_self_ui.contains("package/payload/web"));
    assert!(!dev_self_ui.contains("data-wx-id"));
    for placeholder in [
        "{{worktree_kind}}",
        "{{workspace_rule}}",
        "{{finish_cleanup}}",
        "{{next_ticket_rule}}",
    ] {
        assert!(
            dev_self_ui.contains(placeholder),
            "dev-ticket-self-ui.md 缺少串行模式变量 {placeholder}"
        );
    }
    let spec_review_self_ui = prompt_text("spec-review-self-ui");
    assert!(spec_review_self_ui.contains("自带 UI"));
    assert!(spec_review_self_ui.contains("package/payload/web"));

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
        assert!(
            text.contains("data-wx-id"),
            "{relative} 缺少编辑器 data-wx-id 约束"
        );
        assert!(
            text.contains("原生 HTML/SVG"),
            "{relative} 缺少原生 HTML/SVG 支持范围"
        );
        assert!(
            text.contains("createPageAction"),
            "{relative} 缺少 PageCodec 事件约束"
        );
        assert!(
            text.contains("PageDoc 扩展模式"),
            "{relative} 缺少 PageDoc 扩展模式说明"
        );
        assert!(
            text.contains("只读预览"),
            "{relative} 缺少扩展模式只读预览说明"
        );
        assert!(
            text.contains("Shadow DOM"),
            "{relative} 缺少 Shadow DOM 画布说明"
        );
        assert!(
            text.contains("AI Refine"),
            "{relative} 缺少 AI Refine 源码修改说明"
        );
        assert!(
            text.contains("浏览器内编译"),
            "{relative} 缺少浏览器内编译预览说明"
        );
        assert!(
            text.contains("不依赖 Node"),
            "{relative} 缺少预览不依赖 Node 的说明"
        );
        assert!(
            !text.contains("页面语法节点"),
            "{relative} 仍宣传已移除的手动节点面板"
        );
        assert!(
            !text.contains("同级上移"),
            "{relative} 仍宣传已移除的同级移动操作"
        );
        assert!(
            !text.contains("Node/pnpm 是构建/预览前置条件"),
            "{relative} 仍把 Node/pnpm 说成预览前置条件"
        );
        assert!(
            !text.contains("预览前必须构建通过"),
            "{relative} 仍要求预览前必须构建"
        );
        assert!(
            text.contains("{item.field}") || text.contains("{item.label}"),
            "{relative} 缺少模板文字限制"
        );
        for legacy in ["a2ui", "aot", "quickjs", "functioncall", "uistore", "current.json", "express"] {
            assert!(
                !text.to_lowercase().contains(legacy),
                "{relative} 仍强调已退役技术：{legacy}"
            );
        }
    }
}
