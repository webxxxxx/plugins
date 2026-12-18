#[path = "support/mod.rs"]
mod support;

use support::{check_argv, run_scene, Action, Scene, ScriptRun};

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
    // 真实 claude CLI 属 L4；本地等价为受管 temp handoff 文件与静态参数。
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
        .expect_file(".tmp/claude-handoff.md", "next: local harness")
        .expect_approval("write_file")
        .plain_explicit(),
    )
    .await;
}

#[tokio::test]
async fn l2_c_git_guardrails() {
    #[cfg(windows)]
    let (script, content, argv) = (
        "guard.cmd",
        "@echo off\r\nset /p json=\r\necho blocked\r\n",
        vec![
            "cmd.exe".to_string(),
            "/C".to_string(),
            "guard.cmd".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (script, content, argv) = (
        "guard.sh",
        "#!/bin/sh\nread -r json\necho blocked\n",
        vec!["sh".to_string(), "guard.sh".to_string()],
    );
    run_scene(
        Scene::visible(
            "l2_c_git_guardrails",
            "git-guardrails-claude-code",
            "operator configures local git guardrail",
            "guardrail checked",
        )
        .fixture(".claude/settings.json", "{\"hooks\":{\"PreToolUse\":[]}}\n")
        .fixture(script, content)
        .action(Action::read(".claude/settings.json"))
        .with_script(ScriptRun::new(
            "git-guard",
            argv,
            "{\"tool\":\"Bash\",\"command\":\"git push\"}",
            "blocked",
        ))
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
        .expect_file("lesson.html", "Lesson 1")
        .expect_file("progress.md", "passed quiz")
        .expect_approval("read_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_d_setup_ts_deep_modules() {
    run_scene(
        Scene::hidden(
            "l2_d_setup_ts_deep_modules",
            "setup-ts-deep-modules",
            "operator configures local dependency checker",
            "config generated",
        )
        .fixture("package.json", "{\"name\":\"fixture\"}\n")
        .action(Action::skill("codebase-design"))
        .action(Action::write(
            "dependency-cruiser.config.cjs",
            "module.exports = { forbidden: [] };\n",
        ))
        .action(Action::exec(check_argv(
            "dependency-cruiser.config.cjs",
            "forbidden",
        )))
        .expect_file("dependency-cruiser.config.cjs", "forbidden")
        .expect_approval("Skill")
        .expect_approval("exec"),
    )
    .await;
}

#[tokio::test]
async fn l2_d_migrate_to_shoehorn() {
    run_scene(
        Scene::visible(
            "l2_d_migrate_to_shoehorn",
            "migrate-to-shoehorn",
            "operator migrates local test helper",
            "migration edited",
        )
        .fixture("package.json", "{\"name\":\"fixture\"}\n")
        .fixture("test.ts", "import old from \"old\";\n")
        .action(Action::read("test.ts"))
        .action(Action::edit("test.ts", "old", "shoehorn"))
        .action(Action::exec(check_argv("test.ts", "shoehorn")))
        .action(Action::write(
            "migration-notes.md",
            "npm install step is a local stub in L2\n",
        ))
        .expect_file("test.ts", "shoehorn")
        .expect_approval("Skill")
        .expect_approval("edit_file")
        .expect_approval("exec"),
    )
    .await;
}

#[tokio::test]
async fn l2_d_scaffold_exercises() {
    #[cfg(windows)]
    let (script, content, argv) = (
        "stub-cli.cmd",
        "@echo off\r\necho lint ok\r\n",
        vec![
            "cmd.exe".to_string(),
            "/C".to_string(),
            "stub-cli.cmd".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (script, content, argv) = (
        "stub-cli.sh",
        "#!/bin/sh\necho lint ok\n",
        vec!["sh".to_string(), "stub-cli.sh".to_string()],
    );
    run_scene(
        Scene::visible(
            "l2_d_scaffold_exercises",
            "scaffold-exercises",
            "operator scaffolds an exercise",
            "exercise scaffolded",
        )
        .fixture(script, content)
        .action(Action::write("exercises/01/README.md", "# Exercise 1\n"))
        .action(Action::write(
            "exercises/01/index.ts",
            "export const exercise = 1;\n",
        ))
        .with_script(ScriptRun::new("ai-hero-cli", argv, "", "lint ok"))
        .expect_file("exercises/01/README.md", "Exercise 1")
        .expect_approval("Skill")
        .expect_approval("script:ai-hero-cli"),
    )
    .await;
}

#[test]
fn l2_gate_all_39_skill_test_ids_present() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let l2 = ["l2_a.rs", "l2_b.rs", "l2_cd.rs"]
        .iter()
        .map(|name| std::fs::read_to_string(root.join(name)).expect("read L2 test"))
        .collect::<String>();
    let mut ids = Vec::new();
    for line in l2.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("async fn l2_") {
            let end = rest.find('(').expect("fn name end");
            ids.push(rest[..end].to_string());
        }
    }
    assert_eq!(ids.len(), 18 + 13 + 8, "L2 技能测试 ID 数量");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 39, "L2 技能测试 ID 唯一");
    let l1 = std::fs::read_to_string(root.join("skills.rs")).expect("read L1 tests");
    let l1_ids = l1.matches("=> \"").count();
    assert_eq!(l1_ids, 39, "L1 逐技能测试 ID 数量");
}
