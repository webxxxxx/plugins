#[path = "support/mod.rs"]
mod support;

use support::{run_scene, Action, Scene};

#[tokio::test]
async fn l2_b_ask_matt() {
    run_scene(
        Scene::hidden(
            "l2_b_ask_matt",
            "ask-matt",
            "operator asks which skills to use",
            "route selected",
        )
        .fixture(
            "docs/skills.md",
            "code-review and wayfinder are available\n",
        )
        .action(Action::read("docs/skills.md"))
        .action(Action::skill("code-review"))
        .action(Action::skill("wayfinder"))
        .expect_approval("read_file")
        .expect_approval("Skill")
        .plain_explicit(),
    )
    .await;
}

#[tokio::test]
async fn l2_b_code_review() {
    run_scene(
        Scene::visible(
            "l2_b_code_review",
            "code-review",
            "operator asks review since fixed point",
            "review complete",
        )
        .fixture("README.md", "base\n")
        .with_git()
        .action(Action::exec(vec![
            "git".into(),
            "log".into(),
            "--oneline".into(),
            "-1".into(),
        ]))
        .action(Action::write("review.md", "Standards: ok\nSpec: ok\n"))
        .expect_file("review.md", "Spec: ok")
        .expect_approval("Skill")
        .expect_approval("exec"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_grill_with_docs() {
    run_scene(
        Scene::hidden(
            "l2_b_grill_with_docs",
            "grill-with-docs",
            "operator grills plan with glossary",
            "plan sharpened",
        )
        .fixture("GLOSSARY.md", "# Glossary\n")
        .action(Action::skill("grilling"))
        .action(Action::skill("domain-modeling"))
        .action(Action::write(
            "GLOSSARY.md",
            "# Glossary\nPlan: confirmed scope\n",
        ))
        .expect_file("GLOSSARY.md", "confirmed scope")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_implement_spec() {
    run_scene(
        Scene::hidden(
            "l2_b_implement_spec",
            "implement-spec",
            "operator gives local tracker spec",
            "spec implemented",
        )
        .fixture("README.md", "base\n")
        .fixture(".scratch/tickets/001.md", "# Ticket 1\n")
        .with_git()
        .action(Action::skill("tdd"))
        .action(Action::skill("code-review"))
        .action(Action::write("src.txt", "implemented\n"))
        .action(Action::exec(vec!["git".into(), "add".into(), "-A".into()]))
        .action(Action::exec(vec![
            "git".into(),
            "commit".into(),
            "-q".into(),
            "-m".into(),
            "impl".into(),
        ]))
        .action(Action::write(
            ".scratch/tickets/001.md",
            "# Ticket 1\nstatus: done\n",
        ))
        .expect_file("src.txt", "implemented")
        .expect_file(".scratch/tickets/001.md", "status: done")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_git_commit(),
    )
    .await;
}

#[tokio::test]
async fn l2_b_implement() {
    run_scene(
        Scene::hidden(
            "l2_b_implement",
            "implement",
            "operator gives local ticket",
            "ticket implemented",
        )
        .fixture("README.md", "base\n")
        .with_git()
        .action(Action::skill("tdd"))
        .action(Action::skill("code-review"))
        .action(Action::write("code.txt", "fixed\n"))
        .action(Action::exec(vec!["git".into(), "add".into(), "-A".into()]))
        .action(Action::exec(vec![
            "git".into(),
            "commit".into(),
            "-q".into(),
            "-m".into(),
            "implement".into(),
        ]))
        .expect_file("code.txt", "fixed")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_git_commit(),
    )
    .await;
}

#[tokio::test]
async fn l2_b_improve_codebase_architecture() {
    run_scene(
        Scene::hidden(
            "l2_b_improve_codebase_architecture",
            "improve-codebase-architecture",
            "operator asks for architecture report",
            "report written",
        )
        .fixture("src/main.rs", "fn main() {}\n")
        .action(Action::skill("codebase-design"))
        .action(Action::write(
            "report.html",
            "<html><body>seam report</body></html>\n",
        ))
        .action(Action::write(
            "architecture.md",
            "# Architecture\nDeep module seam\n",
        ))
        .expect_file("report.html", "seam report")
        .expect_file("architecture.md", "Deep module")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_retro() {
    run_scene(
        Scene::hidden(
            "l2_b_retro",
            "retro",
            "operator asks retro from local session log",
            "retro written",
        )
        .fixture(
            "sessions/session-1.jsonl",
            "{\"version\":1,\"type\":\"message\",\"content\":\"done\"}\n",
        )
        .action(Action::read("sessions/session-1.jsonl"))
        .action(Action::skill("writing-for-agents"))
        .action(Action::write("retro.md", "# Retro\nWhat went well\n"))
        .expect_file("retro.md", "What went well")
        .expect_approval("read_file")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_triage() {
    run_scene(
        Scene::hidden(
            "l2_b_triage",
            "triage",
            "operator triages local ticket",
            "ticket triaged",
        )
        .fixture(".scratch/tickets/001.md", "# Ticket 1\nstatus: open\n")
        .action(Action::read(".scratch/tickets/001.md"))
        .action(Action::write(
            ".scratch/tickets/001.md",
            "# Ticket 1\nstatus: closed\ncomment: accepted\n",
        ))
        .expect_file(".scratch/tickets/001.md", "status: closed")
        .expect_approval("read_file")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_wayfinder() {
    run_scene(
        Scene::hidden(
            "l2_b_wayfinder",
            "wayfinder",
            "operator maps local effort",
            "map created",
        )
        .fixture(".scratch/map/README.md", "local map\n")
        .action(Action::skill("research"))
        .action(Action::write(
            ".scratch/map/issue-1.md",
            "# Map\nchild: local research\n",
        ))
        .expect_file(".scratch/map/issue-1.md", "local research")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_ea() {
    run_scene(
        Scene::hidden(
            "l2_b_ea",
            "ea",
            "operator asks for background research",
            "wiki updated",
        )
        .fixture("wiki/index.md", "# Wiki\n")
        .action(Action::skill("research"))
        .action(Action::write(
            "wiki/topic.md",
            "# Topic\nlocal research result\n",
        ))
        .expect_file("wiki/topic.md", "local research result")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_loop_me() {
    run_scene(
        Scene::hidden(
            "l2_b_loop_me",
            "loop-me",
            "operator designs workflow",
            "notes written",
        )
        .action(Action::skill("grilling"))
        .action(Action::write("NOTES.md", "# Notes\nworkflow: triage\n"))
        .follow_up(
            "operator confirms workflow loop",
            vec![Action::write(
                "NOTES.md",
                "# Notes\nworkflow: triage and review\n",
            )],
            "loop recorded",
        )
        .expect_file("NOTES.md", "review")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_grill_me() {
    run_scene(
        Scene::hidden(
            "l2_b_grill_me",
            "grill-me",
            "operator starts grill interview",
            "interview recorded",
        )
        .action(Action::skill("grilling"))
        .action(Action::write(
            "interview.md",
            "Q1: goal?\nA1: local harness\n",
        ))
        .expect_file("interview.md", "local harness")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_grilling() {
    run_scene(
        Scene::visible(
            "l2_b_grilling",
            "grilling",
            "operator answers grilling questions",
            "grill complete",
        )
        .fixture("plan.md", "# Plan\n")
        .action(Action::read("plan.md"))
        .action(Action::write("grill.md", "Q1: scope?\nA1: local only\n"))
        .follow_up(
            "operator confirms no external service",
            vec![Action::edit(
                "grill.md",
                "A1: local only",
                "A1: local only\nA2: no external",
            )],
            "grill finished",
        )
        .expect_file("grill.md", "no external")
        .expect_approval("Skill")
        .expect_approval("read_file"),
    )
    .await;
}
