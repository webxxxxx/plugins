#[path = "support/mod.rs"]
mod support;

use support::{check_argv, platform_script, run_scene, Action, Scene};

#[tokio::test]
async fn l2_c_research() {
    run_scene(
        Scene::visible(
            "l2_c_research",
            "research",
            "operator asks local corpus research",
            "findings written",
        )
        .fixture("corpus/primary.md", "primary source: local fact\n")
        .action(Action::read("corpus/primary.md"))
        .action(Action::write(
            "findings.md",
            "# Findings\nlocal fact confirmed\n",
        ))
        .with_equivalence("真实 web 属 L4；使用本地语料替代 primary sources")
        .expect_file("findings.md", "local fact confirmed")
        .expect_approval("Skill")
        .expect_approval("read_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_c_wizard() {
    run_scene(
        Scene::visible(
            "l2_c_wizard",
            "wizard",
            "operator generates one-off wizard",
            "wizard generated",
        )
        .action(Action::write(
            "wizard.sh",
            "#!/bin/sh\n# STAGES: one step\nread -r answer\necho done\n",
        ))
        .action(Action::exec(check_argv("wizard.sh", "STAGES")))
        .with_equivalence("不执行真实密钥/gh；bash -n 由静态内容检查等价，模拟操作员确认步骤")
        .expect_file("wizard.sh", "STAGES")
        .expect_approval("Skill")
        .expect_approval("exec")
        .follow_up(
            "operator confirms wizard steps",
            vec![Action::write("wizard-note.md", "operator confirmed\n")],
            "wizard confirmed",
        )
        .expect_file("wizard-note.md", "operator confirmed"),
    )
    .await;
}

#[tokio::test]
async fn l2_c_claude_handoff() {
    // 真实 claude CLI 属 L4；本地等价为受管 temp 文件与静态命令参数检查。
    run_scene(
        Scene::hidden(
            "l2_c_claude_handoff",
            "claude-handoff",
            "next session use local harness",
            "handoff prepared",
        )
        .fixture(".tmp/README.md", "managed temp\n")
        .action(Action::write(
            ".tmp/claude-handoff.md",
            "# Claude handoff\nnext: local harness\n",
        ))
        .action(Action::write(
            ".tmp/claude-command.txt",
            "claude --bg --name handoff\n",
        ))
        .action(Action::exec(check_argv(
            ".tmp/claude-command.txt",
            "bg --name",
        )))
        .with_equivalence("真实 Claude Code CLI 属 L4；使用受管 temp 文件与静态参数检查")
        .expect_file(".tmp/claude-handoff.md", "next: local harness")
        .expect_file(".tmp/claude-command.txt", "bg --name")
        .expect_approval("write_file")
        .expect_approval("exec")
        .plain_explicit(),
    )
    .await;
}

#[tokio::test]
async fn l2_c_git_guardrails_claude_code() {
    #[cfg(windows)]
    let content = "@echo off\r\nset /p json=\r\necho %json%\r\n";
    #[cfg(not(windows))]
    let content = "#!/bin/sh\nread -r json\necho \"$json\"\n";
    let (script_path, script_content, script) = platform_script(
        "git-guard",
        ("guard.cmd", content),
        ("guard.sh", content),
        "{\"tool\":\"Bash\",\"command\":\"git push\"}",
        "git push",
    );
    run_scene(
        Scene::visible(
            "l2_c_git_guardrails_claude_code",
            "git-guardrails-claude-code",
            "operator configures local git guardrail",
            "guardrail checked",
        )
        .fixture(".claude/settings.json", "{\"hooks\":{\"PreToolUse\":[]}}\n")
        .fixture(
            ".claude/hooks/block-dangerous-git.sh",
            "#!/bin/sh\n# local hook stub\n",
        )
        .fixture(script_path, script_content)
        .action(Action::read(".claude/settings.json"))
        .action(Action::read(".claude/hooks/block-dangerous-git.sh"))
        .with_script(script)
        .with_equivalence("真实 Claude Code hook 属 L4；本地脚本 stdin JSON 单测与配置检查")
        .expect_approval("Skill")
        .expect_approval("read_file")
        .expect_approval("script:git-guard"),
    )
    .await;
}

#[tokio::test]
async fn l2_c_teach() {
    run_scene(
        Scene::hidden(
            "l2_c_teach",
            "teach",
            "operator wants to learn local skill harness",
            "lesson started",
        )
        .fixture("mission.md", "# Mission\nlearn harness\n")
        .action(Action::read("mission.md"))
        .action(Action::write(
            "lesson.html",
            "<html><body>Lesson 1</body></html>\n",
        ))
        .action(Action::write(
            "assets/lesson.css",
            "body { color: black; }\n",
        ))
        .follow_up(
            "simulated learner answers quiz",
            vec![Action::write("progress.md", "learner: passed quiz\n")],
            "lesson progressed",
        )
        .with_equivalence("真实 web 属 L4；使用本地课程 HTML/资源与模拟学习者")
        .expect_file("lesson.html", "Lesson 1")
        .expect_file("progress.md", "passed quiz")
        .expect_approval("read_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_d_setup_ts_deep_modules() {
    let (script_path, script_content, script) = platform_script(
        "package-install-stub",
        ("install.cmd", "@echo off\r\necho stub install ok\r\n"),
        ("install.sh", "#!/bin/sh\necho stub install ok\n"),
        "",
        "stub install ok",
    );
    run_scene(
        Scene::hidden(
            "l2_d_setup_ts_deep_modules",
            "setup-ts-deep-modules",
            "operator configures local dependency checker",
            "config generated",
        )
        .fixture("package.json", "{\"name\":\"fixture\"}\n")
        .fixture(script_path, script_content)
        .action(Action::skill("codebase-design"))
        .action(Action::write(
            "dependency-cruiser.config.cjs",
            "module.exports = { forbidden: [] };\n",
        ))
        .action(Action::exec(check_argv(
            "dependency-cruiser.config.cjs",
            "forbidden",
        )))
        .with_script(script)
        .with_equivalence("真实 npm 安装属 L4；使用本地 package 安装替身脚本")
        .expect_file("dependency-cruiser.config.cjs", "forbidden")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_approval("script:package-install-stub"),
    )
    .await;
}

#[tokio::test]
async fn l2_d_migrate_to_shoehorn() {
    let (script_path, script_content, script) = platform_script(
        "test-runner-stub",
        ("test.cmd", "@echo off\r\necho test stub ok\r\n"),
        ("test.sh", "#!/bin/sh\necho test stub ok\n"),
        "",
        "test stub ok",
    );
    run_scene(
        Scene::visible(
            "l2_d_migrate_to_shoehorn",
            "migrate-to-shoehorn",
            "operator migrates local test helper",
            "migration edited",
        )
        .fixture("package.json", "{\"name\":\"fixture\"}\n")
        .fixture("test.ts", "import old from \"old\";\n")
        .fixture(script_path, script_content)
        .action(Action::read("test.ts"))
        .action(Action::edit("test.ts", "old", "shoehorn"))
        .action(Action::exec(check_argv("test.ts", "shoehorn")))
        .action(Action::write(
            "migration-notes.md",
            "npm install step is a local stub in L2\n",
        ))
        .with_script(script)
        .with_equivalence("真实 npm/第三方包属 L4；使用本地编辑检查与测试替身脚本")
        .expect_file("test.ts", "shoehorn")
        .expect_approval("Skill")
        .expect_approval("edit_file")
        .expect_approval("exec")
        .expect_approval("script:test-runner-stub"),
    )
    .await;
}

#[tokio::test]
async fn l2_d_scaffold_exercises() {
    let (script_path, script_content, script) = platform_script(
        "ai-hero-cli",
        ("stub-cli.cmd", "@echo off\r\necho lint ok\r\n"),
        ("stub-cli.sh", "#!/bin/sh\necho lint ok\n"),
        "",
        "lint ok",
    );
    run_scene(
        Scene::visible(
            "l2_d_scaffold_exercises",
            "scaffold-exercises",
            "operator scaffolds an exercise",
            "exercise scaffolded",
        )
        .fixture("README.md", "base\n")
        .fixture("exercises/old.md", "# Exercise 1\n")
        .fixture("exercises/01/.keep", "")
        .fixture(script_path, script_content)
        .with_git()
        .action(Action::exec(vec![
            "git".into(),
            "mv".into(),
            "exercises/old.md".into(),
            "exercises/01/README.md".into(),
        ]))
        .action(Action::write(
            "exercises/01/index.ts",
            "export const exercise = 1;\n",
        ))
        .action(Action::exec(vec!["git".into(), "add".into(), "-A".into()]))
        .action(Action::exec(vec![
            "git".into(),
            "commit".into(),
            "-q".into(),
            "-m".into(),
            "scaffold exercise".into(),
        ]))
        .with_script(script)
        .with_equivalence("真实 npm/ai-hero-cli 属 L4；使用本地 CLI 替身并真实执行 git mv/commit")
        .expect_file("exercises/01/README.md", "# Exercise 1")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_approval("script:ai-hero-cli")
        .expect_git_commit(),
    )
    .await;
}

#[test]
fn l2_gate_all_39_skill_test_ids_present() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let l1_source = std::fs::read_to_string(root.join("skills.rs")).expect("read L1 tests");
    let l2_a = std::fs::read_to_string(root.join("l2_a.rs")).expect("read L2 A");
    let l2_b = std::fs::read_to_string(root.join("l2_b.rs")).expect("read L2 B");
    let l2_cd = std::fs::read_to_string(root.join("l2_cd.rs")).expect("read L2 C/D");
    let l2_all = format!("{l2_a}\n{l2_b}\n{l2_cd}");
    let skills: [(&str, &str); 39] = [
        ("codebase-design", "a"),
        ("diagnosing-bugs", "a"),
        ("domain-modeling", "a"),
        ("pr", "a"),
        ("prototype", "a"),
        ("setup-matt-pocock-skills", "a"),
        ("tdd", "a"),
        ("to-spec", "a"),
        ("to-tickets", "a"),
        ("perfect-docs", "a"),
        ("software-factory", "a"),
        ("writing-beats", "a"),
        ("writing-fragments", "a"),
        ("writing-shape", "a"),
        ("handoff", "a"),
        ("to-questionnaire", "a"),
        ("wait-what", "a"),
        ("writing-for-agents", "a"),
        ("ask-matt", "b"),
        ("code-review", "b"),
        ("grill-with-docs", "b"),
        ("implement-spec", "b"),
        ("implement", "b"),
        ("improve-codebase-architecture", "b"),
        ("retro", "b"),
        ("triage", "b"),
        ("wayfinder", "b"),
        ("ea", "b"),
        ("loop-me", "b"),
        ("grill-me", "b"),
        ("grilling", "b"),
        ("research", "c"),
        ("wizard", "c"),
        ("claude-handoff", "c"),
        ("git-guardrails-claude-code", "c"),
        ("teach", "c"),
        ("setup-ts-deep-modules", "d"),
        ("migrate-to-shoehorn", "d"),
        ("scaffold-exercises", "d"),
    ];
    assert_eq!(skills.len(), 39);
    for (skill, layer) in skills {
        let underscored = skill.replace('-', "_");
        let l1_line = format!("l1_skill_{underscored} => \"{skill}\"");
        assert!(
            l1_source.contains(&l1_line),
            "缺少 L1 逐技能测试：{l1_line}"
        );
        let l2_function = format!("async fn l2_{layer}_{underscored}(");
        assert!(l2_all.contains(&l2_function), "缺少 L2 测试：{l2_function}");
    }
    assert_eq!(
        l1_source.matches("=> \"").count(),
        39,
        "L1 逐技能测试 ID 数量"
    );
    assert_eq!(skills.iter().filter(|(_, layer)| *layer == "a").count(), 18);
    assert_eq!(skills.iter().filter(|(_, layer)| *layer == "b").count(), 13);
    assert_eq!(skills.iter().filter(|(_, layer)| *layer == "c").count(), 5);
    assert_eq!(skills.iter().filter(|(_, layer)| *layer == "d").count(), 3);
}
