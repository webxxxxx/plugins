use super::*;

#[test]
fn workbench_stage_prompts_do_not_require_tailwind() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("prompts");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .expect("prompts dir")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension().and_then(|value| value.to_str()) == Some("md"))
                .then(|| path.file_stem()?.to_str().map(str::to_string))
                .flatten()
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "dev-ticket",
            "dev-ticket-headless",
            "prototype",
            "requirement-added",
            "requirement-added-headless",
            "requirement-initial",
            "requirement-initial-headless",
            "spec-complete",
            "spec-complete-headless",
            "spec-review",
            "spec-review-headless",
        ]
    );
    for name in names {
        let text = fs::read_to_string(dir.join(format!("{name}.md"))).expect("prompt file");
        assert!(
            !text.to_lowercase().contains("tailwind"),
            "{name}.md 仍要求 Tailwind，但标准工程脚手架已移除 Tailwind"
        );
        if name.ends_with("-headless") {
            assert!(
                text.contains("无页面应用"),
                "{name}.md 缺少无页面应用约束"
            );
            assert!(
                text.contains("webxui/pages/*.svelte"),
                "{name}.md 缺少禁止页面写入的说明"
            );
            assert!(
                !text.contains("data-wx-id") && !text.contains("PageCodec"),
                "{name}.md 不应要求页面编辑器约束"
            );
            assert!(
                !text.contains("wb_prototype_pages_list"),
                "{name}.md 不应要求读取原型页面"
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
    let prototype =
        fs::read_to_string(dir.join("prototype.md")).expect("prototype prompt");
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
    let dev_ticket =
        fs::read_to_string(dir.join("dev-ticket.md")).expect("dev-ticket prompt");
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
    let dev_headless =
        fs::read_to_string(dir.join("dev-ticket-headless.md")).expect("headless dev prompt");
    assert!(dev_headless.contains("无页面应用"));
    assert!(dev_headless.contains("不要创建或修改 `webxui/pages/*.svelte`"));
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
    let spec_review_headless = fs::read_to_string(dir.join("spec-review-headless.md"))
        .expect("headless spec review prompt");
    assert!(spec_review_headless.contains("跳过原型/G2"));
    assert!(!spec_review_headless.contains("wb_prototype_pages_list"));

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
