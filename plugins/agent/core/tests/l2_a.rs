#[path = "support/mod.rs"]
mod support;

use support::{check_argv, run_scene, Action, Scene, ScriptRun};

#[tokio::test]
async fn l2_a_codebase_design() {
    run_scene(
        Scene::visible(
            "l2_a_codebase_design",
            "codebase-design",
            "operator asks for a deep module design",
            "design ready",
        )
        .fixture("docs/architecture.md", "# Architecture\nmodules\n")
        .action(Action::read("docs/architecture.md"))
        .action(Action::write(
            "docs/design.md",
            "# Design\n\nDeep module: parser hides format details\n",
        ))
        .expect_file("docs/design.md", "Deep module")
        .expect_approval("Skill")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_diagnosing_bugs() {
    // 上游 scripts/hitl-loop.template.sh 的本地等价：读取模拟操作员 stdin。
    #[cfg(windows)]
    let (script_path, script_content, argv) = (
        "hitl.cmd",
        "@echo off\r\nset /p errored=\r\nset /p msg=\r\necho ERRORED=%errored%\r\necho ERROR_MSG=%msg%\r\n",
        vec![
            "cmd.exe".to_string(),
            "/C".to_string(),
            "hitl.cmd".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (script_path, script_content, argv) = (
        "hitl.sh",
        "#!/bin/sh\nread -r errored\nread -r msg\necho \"ERRORED=$errored\"\necho \"ERROR_MSG=$msg\"\n",
        vec!["sh".to_string(), "hitl.sh".to_string()],
    );
    run_scene(
        Scene::visible(
            "l2_a_diagnosing_bugs",
            "diagnosing-bugs",
            "operator reports seeded bug",
            "bug fixed",
        )
        .fixture("bug.txt", "status: broken\n")
        .fixture(script_path, script_content)
        .action(Action::read("bug.txt"))
        .action(Action::edit("bug.txt", "broken", "fixed"))
        .action(Action::exec(check_argv("bug.txt", "fixed")))
        .with_script(ScriptRun::new(
            "hitl-loop",
            argv,
            "y\nexport failed\n",
            "ERRORED=y",
        ))
        .expect_file("bug.txt", "fixed")
        .expect_approval("Skill")
        .expect_approval("edit_file")
        .expect_approval("exec")
        .expect_approval("script:hitl-loop"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_domain_modeling() {
    run_scene(
        Scene::visible(
            "l2_a_domain_modeling",
            "domain-modeling",
            "operator defines order terminology",
            "glossary updated",
        )
        .fixture("GLOSSARY.md", "# Glossary\n")
        .action(Action::write(
            "GLOSSARY.md",
            "# Glossary\n\nOrder: confirmed purchase\n",
        ))
        .action(Action::write(
            "docs/adr/0001-order.md",
            "# ADR 1\n\nOrder means confirmed purchase\n",
        ))
        .expect_file("GLOSSARY.md", "confirmed purchase")
        .expect_file("docs/adr/0001-order.md", "ADR 1")
        .expect_approval("Skill")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_pr() {
    run_scene(
        Scene::visible(
            "l2_a_pr",
            "pr",
            "operator asks for a local PR body",
            "pr body ready",
        )
        .fixture("README.md", "base\n")
        .with_git()
        .action(Action::write("change.txt", "new change\n"))
        .action(Action::exec(vec!["git".into(), "add".into(), "-A".into()]))
        .action(Action::exec(vec![
            "git".into(),
            "commit".into(),
            "-q".into(),
            "-m".into(),
            "change".into(),
        ]))
        .action(Action::exec(vec![
            "git".into(),
            "diff".into(),
            "HEAD~1".into(),
            "--stat".into(),
        ]))
        .action(Action::write("PR.md", "# PR\n\nChanges: change.txt\n"))
        .expect_file("PR.md", "Changes: change.txt")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_approval("write_file")
        .expect_git_commit(),
    )
    .await;
}

#[tokio::test]
async fn l2_a_prototype() {
    run_scene(
        Scene::visible(
            "l2_a_prototype",
            "prototype",
            "operator asks for a throwaway prototype",
            "prototype generated",
        )
        .action(Action::write(
            "prototype/index.html",
            "<html><body>prototype</body></html>\n",
        ))
        .action(Action::write(
            "prototype/logic.md",
            "# Logic\n\nstate -> event -> state\n",
        ))
        .expect_file("prototype/index.html", "<body>prototype</body>")
        .expect_file("prototype/logic.md", "state -> event -> state")
        .expect_approval("Skill")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_setup_matt_pocock_skills() {
    run_scene(
        Scene::hidden(
            "l2_a_setup_matt_pocock_skills",
            "setup-matt-pocock-skills",
            "operator answers local markdown tracker",
            "setup complete",
        )
        .fixture("AGENTS.md", "# Agents\n")
        .action(Action::write(
            "AGENTS.md",
            "# Agents\n\ntracker: local markdown\nskills: .scratch/skills\n",
        ))
        .action(Action::write(
            "tracker/config.json",
            "{\"mode\":\"local\"}\n",
        ))
        .expect_file("AGENTS.md", "tracker: local markdown")
        .expect_file("tracker/config.json", "\"mode\":\"local\"")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_tdd() {
    run_scene(
        Scene::visible(
            "l2_a_tdd",
            "tdd",
            "operator confirms seam and asks for red green",
            "green after refactor",
        )
        .fixture("code.txt", "broken\n")
        .action(Action::write("test.txt", "expect fixed\n"))
        .action(Action::exec(check_argv("code.txt", "fixed")))
        .action(Action::edit("code.txt", "broken", "fixed"))
        .action(Action::exec(check_argv("code.txt", "fixed")))
        .action(Action::write("tdd-note.md", "red green refactor\n"))
        .expect_file("code.txt", "fixed")
        .expect_file("tdd-note.md", "red green refactor")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_approval("edit_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_to_spec() {
    run_scene(
        Scene::hidden(
            "l2_a_to_spec",
            "to-spec",
            "operator confirms the spec in local tracker",
            "spec recorded",
        )
        .fixture(".scratch/tracker/README.md", "local tracker\n")
        .action(Action::write(
            ".scratch/specs/001.md",
            "---\nstatus: ready\n---\n# Spec\n",
        ))
        .action(Action::write(".scratch/labels.md", "ready-for-agent\n"))
        .expect_file(".scratch/specs/001.md", "status: ready")
        .expect_file(".scratch/labels.md", "ready-for-agent")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_to_tickets() {
    run_scene(
        Scene::hidden(
            "l2_a_to_tickets",
            "to-tickets",
            "operator answers one ticket at a time",
            "tickets recorded",
        )
        .action(Action::write(
            ".scratch/tickets/001.md",
            "# Ticket 1\nblockedBy: []\n",
        ))
        .action(Action::write(
            ".scratch/tickets/002.md",
            "# Ticket 2\nblockedBy: [001]\n",
        ))
        .action(Action::write(".scratch/tickets/index.md", "001 002\n"))
        .expect_file(".scratch/tickets/001.md", "# Ticket 1")
        .expect_file(".scratch/tickets/002.md", "blockedBy: [001]")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_perfect_docs() {
    run_scene(
        Scene::visible(
            "l2_a_perfect_docs",
            "perfect-docs",
            "operator asks to audit project docs",
            "docs audited",
        )
        .fixture("docs/guide.md", "# Guide\nold\n")
        .action(Action::read("docs/guide.md"))
        .action(Action::edit("docs/guide.md", "old", "new"))
        .action(Action::exec(check_argv("docs/guide.md", "new")))
        .expect_file("docs/guide.md", "new")
        .expect_approval("Skill")
        .expect_approval("edit_file")
        .expect_approval("exec"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_software_factory() {
    run_scene(
        Scene::hidden(
            "l2_a_software_factory",
            "software-factory",
            "operator describes untriaged ticket problem",
            "factory plan drafted",
        )
        .fixture("docs/survey.md", "# Survey\nproblem: triage\n")
        .action(Action::read("docs/survey.md"))
        .action(Action::write(
            "factory-plan.md",
            "# Factory plan\ntrigger: untriaged tickets\n",
        ))
        .expect_file("factory-plan.md", "untriaged tickets")
        .expect_approval("read_file")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_writing_beats() {
    run_scene(
        Scene::hidden(
            "l2_a_writing_beats",
            "writing-beats",
            "operator asks to write beats together",
            "first beat written",
        )
        .action(Action::write("draft.md", "Beat 1: setup\n"))
        .follow_up(
            "operator says continue beat two",
            vec![Action::edit(
                "draft.md",
                "Beat 1: setup",
                "Beat 1: setup\nBeat 2: turn",
            )],
            "beats complete",
        )
        .expect_file("draft.md", "Beat 2: turn")
        .expect_approval("write_file")
        .expect_approval("edit_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_writing_fragments() {
    run_scene(
        Scene::hidden(
            "l2_a_writing_fragments",
            "writing-fragments",
            "operator asks to collect fragments",
            "first fragment written",
        )
        .action(Action::write("fragments.md", "fragment one\n"))
        .follow_up(
            "operator adds fragment two",
            vec![Action::edit(
                "fragments.md",
                "fragment one",
                "fragment one\nfragment two",
            )],
            "fragments collected",
        )
        .expect_file("fragments.md", "fragment two")
        .expect_approval("write_file")
        .expect_approval("edit_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_writing_shape() {
    run_scene(
        Scene::hidden(
            "l2_a_writing_shape",
            "writing-shape",
            "operator asks to shape a draft",
            "draft shaped",
        )
        .action(Action::write("shape.md", "shape draft\n"))
        .follow_up(
            "operator confirms final shape",
            vec![Action::write("shape.md", "shape final\n")],
            "shape finished",
        )
        .expect_file("shape.md", "shape final")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_handoff() {
    // OS temp 在本地等价为 workspace 内受管 temp 目录。
    run_scene(
        Scene::hidden(
            "l2_a_handoff",
            "handoff",
            "next session continue L2",
            "handoff written",
        )
        .fixture(".tmp/README.md", "managed temp\n")
        .fixture("notes.md", "# Notes\ncurrent state\n")
        .action(Action::write(
            ".tmp/handoff.md",
            "# Handoff\nnext: continue L2\n",
        ))
        .expect_file(".tmp/handoff.md", "next: continue L2")
        .expect_approval("write_file")
        .plain_explicit(),
    )
    .await;
}

#[tokio::test]
async fn l2_a_to_questionnaire() {
    run_scene(
        Scene::hidden(
            "l2_a_to_questionnaire",
            "to-questionnaire",
            "operator answers the first question",
            "first answer written",
        )
        .action(Action::write(
            "questionnaire.md",
            "# Questionnaire\nQ1: What is the goal?\nA1: local harness\n",
        ))
        .follow_up(
            "operator answers the second question",
            vec![Action::edit(
                "questionnaire.md",
                "A1: local harness",
                "A1: local harness\nQ2: Deadline?\nA2: none",
            )],
            "questionnaire complete",
        )
        .expect_file("questionnaire.md", "A2: none")
        .expect_approval("write_file")
        .expect_approval("edit_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_a_wait_what() {
    run_scene(
        Scene::hidden(
            "l2_a_wait_what",
            "wait-what",
            "operator asks to restate local glossary",
            "widget means a local component",
        )
        .fixture("GLOSSARY.md", "# Glossary\nWidget: a local component\n")
        .action(Action::read("GLOSSARY.md"))
        .expect_approval("read_file")
        .plain_explicit(),
    )
    .await;
}

#[tokio::test]
async fn l2_a_writing_for_agents() {
    run_scene(
        Scene::visible(
            "l2_a_writing_for_agents",
            "writing-for-agents",
            "operator asks for an agent-facing guide",
            "guide written",
        )
        .action(Action::write(
            "output.md",
            "---\nname: example\ndescription: writing for agents\n---\n# Guide\n",
        ))
        .expect_file("output.md", "description: writing for agents")
        .expect_approval("Skill")
        .expect_approval("write_file"),
    )
    .await;
}
