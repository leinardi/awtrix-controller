/*
 * MIT License
 *
 * Copyright (c) 2026 Roberto Leinardi
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

//! Which CI jobs a change may skip, and the gate that stands for them: `scripts/ci-changes.sh` (the
//! decision, run end to end on scratch merge commits), `scripts/ci-result.sh` (the aggregator's
//! verdict) and the wiring in `ci.yaml` that connects them (parsed, so an edited condition fails
//! here). A skip is allowed only on an explicit, lowercase `false` from the changes decision;
//! anything it cannot judge runs every check.

use std::path::{Path, PathBuf};
use std::process::Command;

use repo_meta::ci::CiGates;
use repo_meta::scratch::ScratchRepo;
use repo_meta::yaml::{self, Value};
use repo_meta::{Problem, report};

const CI_WORKFLOW: &str = ".github/workflows/ci.yaml";
const CHANGES_SCRIPT: &str = "scripts/ci-changes.sh";
const RESULT_SCRIPT: &str = "scripts/ci-result.sh";

/// The jobs of `ci.yaml` that a documentation-only pull request skips.
const CODE_JOBS: [&str; 2] = ["rust", "image"];
/// Their condition: skipped only on a pull request with an explicit false.
const JOB_IF: &str = "github.event_name != 'pull_request' || needs.changes.outputs.code != 'false'";
/// The aggregator's condition: it runs, and decides, when a needed job failed or was skipped.
const RESULT_IF: &str = "always()";
/// The audit's condition: skipped only on an explicit false.
const AUDIT_IF: &str = "needs.changes.outputs.deps != 'false'";
/// How the changes job runs the decision.
const CHANGES_RUN: &str = r#"scripts/ci-changes.sh "${GITHUB_EVENT_NAME}" "${GITHUB_OUTPUT}""#;

/// The reviewdog jobs: annotation only, not needed by ci-result.
const ANNOTATE_ONLY: [&str; 5] = [
    "actionlint",
    "pre-commit-hooks",
    "markdownlint",
    "shellcheck",
    "yamllint",
];

fn script(relative: &str) -> PathBuf {
    meta::repo().path(relative)
}

// --- scripts/ci-changes.sh ---------------------------------------------------------------------

/// Where the script writes its decision: inside `.git`, so it is never part of a diff.
const OUTPUT: &str = ".git/ci-output";

/// A scratch repository whose `HEAD` is a merge commit, as GitHub makes for a pull request: its
/// first parent the base (`base` written and committed on `main`), its second the pull request
/// (`change` run on a branch, then committed).
fn merge_commit(base: &[&str], change: impl FnOnce(&ScratchRepo)) -> ScratchRepo {
    let scratch = ScratchRepo::new();
    for path in base {
        scratch.write(path, "base\n");
    }
    scratch.git(&["add", "-A"]);
    scratch.git(&["commit", "-q", "-m", "base"]);
    scratch.git(&["switch", "-q", "-c", "pull"]);
    change(&scratch);
    scratch.git(&["add", "-A"]);
    scratch.git(&["commit", "-q", "-m", "pull"]);
    scratch.git(&["switch", "-q", "main"]);
    scratch.git(&["merge", "-q", "--no-ff", "-m", "merge", "pull"]);
    scratch
}

/// Runs the script in `scratch` for `event`: whether it succeeded, what it printed, and the
/// output file.
fn changes(scratch: &ScratchRepo, event: &str) -> (bool, String, String) {
    let (ok, printed) = scratch.run(&script(CHANGES_SCRIPT), &[event, OUTPUT]);
    let written = std::fs::read_to_string(scratch.path().join(OUTPUT)).unwrap_or_default();
    (ok, printed, written)
}

fn decided(code: bool, deps: bool) -> String {
    format!("code={code}\ndeps={deps}\n")
}

/// A named change to a pull request branch, and the decision it must get.
type Case = (&'static str, Box<dyn FnOnce(&ScratchRepo)>, String);

/// Each change, the decision a pull request with it gets.
#[test]
fn a_pull_request_skips_only_what_it_cannot_affect() {
    let base = ["src/lib.rs", "docs/a.md", "Cargo.toml", "crate/Cargo.toml"];
    let cases: [Case; 13] = [
        (
            "documentation only",
            Box::new(|repo: &ScratchRepo| {
                repo.write("docs/a.md", "changed\n");
                repo.write("README.md", "new\n");
                repo.write(".agents/skills/x/SKILL.md", "new\n");
                repo.write(".serena/memories/core.md", "new\n");
                repo.write(".coderabbit.yaml", "new\n");
                repo.write("LICENSE", "new\n");
            }),
            decided(false, false),
        ),
        (
            "documentation and one source file",
            Box::new(|repo: &ScratchRepo| {
                repo.write("docs/a.md", "changed\n");
                repo.write("src/lib.rs", "changed\n");
            }),
            decided(true, false),
        ),
        (
            "a source file moved into docs/",
            Box::new(|repo: &ScratchRepo| repo.git(&["mv", "src/lib.rs", "docs/lib.rs"])),
            decided(true, false),
        ),
        (
            "a documentation file deleted",
            Box::new(|repo: &ScratchRepo| repo.git(&["rm", "-q", "docs/a.md"])),
            decided(false, false),
        ),
        (
            "a documentation path holding a newline and a source-like line",
            Box::new(|repo: &ScratchRepo| repo.write("docs/a b\nsrc.rs", "new\n")),
            decided(false, false),
        ),
        (
            "the lock file only",
            Box::new(|repo: &ScratchRepo| repo.write("Cargo.lock", "new\n")),
            decided(true, true),
        ),
        (
            "a member's manifest",
            Box::new(|repo: &ScratchRepo| repo.write("crate/Cargo.toml", "changed\n")),
            decided(true, true),
        ),
        (
            "the Makefile only, which can change make rust-deny's arguments",
            Box::new(|repo: &ScratchRepo| repo.write("Makefile", "new\n")),
            decided(true, true),
        ),
        (
            "the CI workflow",
            Box::new(|repo: &ScratchRepo| repo.write(".github/workflows/ci.yaml", "new\n")),
            decided(true, true),
        ),
        (
            "a path the script does not know, which runs every check",
            Box::new(|repo: &ScratchRepo| repo.write("unknown/file", "new\n")),
            decided(true, true),
        ),
        (
            "the make-common bootstrap, which make runs before rust-deny exists",
            Box::new(|repo: &ScratchRepo| repo.write("scripts/bootstrap-mk-common.sh", "new\n")),
            decided(true, true),
        ),
        (
            "known code that is no input of make rust-deny",
            Box::new(|repo: &ScratchRepo| {
                repo.write("scripts/image-test.sh", "new\n");
                repo.write("deployments/docker/Dockerfile", "new\n");
                repo.write(".github/workflows/release.yaml", "new\n");
                repo.write("meta/src/lib.rs", "new\n");
            }),
            decided(true, false),
        ),
        (
            "the sample configuration, which a unit test loads",
            Box::new(|repo: &ScratchRepo| repo.write("deployments/config.sample.yaml", "new\n")),
            decided(true, false),
        ),
    ];
    for (name, change, expected) in cases {
        let scratch = merge_commit(&base, change);
        let (ok, printed, written) = changes(&scratch, "pull_request");
        assert!(ok, "{name}: {printed}");
        assert_eq!(written, expected, "{name}: {printed}");
    }
}

/// A push or a dispatch checks everything but the advisories, without reading git.
#[test]
fn a_push_checks_everything_but_the_advisories() {
    let scratch = ScratchRepo::new();
    for event in ["push", "workflow_dispatch"] {
        std::fs::write(scratch.path().join(OUTPUT), "").unwrap_or_else(|error| panic!("{error}"));
        let (ok, printed, written) = changes(&scratch, event);
        assert!(ok, "{event}: {printed}");
        assert_eq!(written, decided(true, false), "{event}");
    }
}

/// What the script cannot judge runs every check: the fallback goes through the output file like
/// any decision, with its warning on stdout only, earlier lines of the file kept, and success.
#[test]
fn what_cannot_be_judged_checks_everything() {
    // HEAD is no merge commit.
    let plain = ScratchRepo::new();
    plain.write("docs/a.md", "a\n");
    plain.git(&["add", "-A"]);
    plain.git(&["commit", "-q", "-m", "one"]);
    plain.write("docs/a.md", "b\n");
    plain.git(&["commit", "-q", "-am", "two"]);
    std::fs::write(plain.path().join(OUTPUT), "earlier=1\n")
        .unwrap_or_else(|error| panic!("{error}"));
    let (ok, printed, written) = changes(&plain, "pull_request");
    assert!(ok, "{printed}");
    assert_eq!(written, format!("earlier=1\n{}", decided(true, true)));
    assert!(printed.contains("::warning"), "{printed}");
    assert!(!written.contains("::"), "{written}");

    // A merge commit that changes nothing.
    let empty = merge_commit(&["docs/a.md"], |repo| {
        repo.write("docs/b.md", "added, then removed\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "add"]);
        repo.git(&["rm", "-q", "docs/b.md"]);
    });
    let (ok, printed, written) = changes(&empty, "pull_request");
    assert!(ok, "{printed}");
    assert_eq!(written, decided(true, true), "{printed}");

    // A shallow clone of a documentation-only merge commit: its parents are not there.
    let source = merge_commit(&["docs/a.md"], |repo| repo.write("docs/a.md", "changed\n"));
    let url = format!("file://{}", source.path().display());
    source.git(&["clone", "-q", "--depth=1", &url, "shallow"]);
    let shallow = source.path().join("shallow");
    let output = shallow.join(".git/ci-output");
    let ran = isolated(&script(CHANGES_SCRIPT), &shallow)
        .args(["pull_request", &output.display().to_string()])
        .output()
        .unwrap_or_else(|error| panic!("run {CHANGES_SCRIPT}: {error}"));
    let printed = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success(), "{printed}");
    assert_eq!(
        std::fs::read_to_string(&output).unwrap_or_default(),
        decided(true, true),
        "{printed}"
    );
    assert!(printed.contains("::warning"), "{printed}");
}

#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs the CI scripts it checks"
)]
fn isolated(program: &Path, directory: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(directory);
    testenv_core::gitenv::isolate(&mut command);
    command
}

// --- scripts/ci-result.sh ----------------------------------------------------------------------

/// The jobs ci-result needs.
const NEEDED: [&str; 6] = [
    "changes",
    "pre-commit-all",
    "conventional-commits",
    "rust",
    "image",
    "audit",
];

/// The needs context of a run with these `jobs`: every one successful, but those in `results`.
fn needs_of(jobs: &[&str], results: &[(&str, &str)]) -> String {
    let entries: Vec<String> = jobs
        .iter()
        .map(|job| {
            let result = results
                .iter()
                .find(|(name, _)| name == job)
                .map_or("success", |(_, result)| *result);
            format!(r#""{job}":{{"result":"{result}","outputs":{{}}}}"#)
        })
        .collect();
    format!("{{{}}}", entries.join(","))
}

fn needs(results: &[(&str, &str)]) -> String {
    needs_of(&NEEDED, results)
}

/// Whether ci-result passes a run of `event` with these `needs` and the changes job's `code`
/// and `deps`.
fn result(needs: &str, event: &str, code: &str, deps: &str) -> bool {
    let root = meta::repo().root().to_path_buf();
    isolated(&script(RESULT_SCRIPT), &root)
        .env("NEEDS", needs)
        .env("EVENT", event)
        .env("CODE", code)
        .env("DEPS", deps)
        .output()
        .unwrap_or_else(|error| panic!("run {RESULT_SCRIPT}: {error}"))
        .status
        .success()
}

#[test]
fn ci_result_allows_only_the_skips_that_were_asked_for() {
    let skipped_code = needs(&[("rust", "skipped"), ("image", "skipped")]);
    let pr_skips = needs(&[("conventional-commits", "skipped")]);
    let cases: [(&str, String, &str, &str, bool); 13] = [
        ("all succeeded", needs(&[]), "pull_request", "true", true),
        (
            "documentation-only skips",
            skipped_code.clone(),
            "pull_request",
            "false",
            true,
        ),
        (
            "the skips with code=true",
            skipped_code.clone(),
            "pull_request",
            "true",
            false,
        ),
        (
            "the skips with no decision",
            skipped_code.clone(),
            "pull_request",
            "",
            false,
        ),
        (
            "the skips with FALSE",
            skipped_code.clone(),
            "pull_request",
            "FALSE",
            false,
        ),
        ("the skips on a push", skipped_code, "push", "false", false),
        (
            "a failure",
            needs(&[("rust", "failure")]),
            "pull_request",
            "true",
            false,
        ),
        (
            "a cancellation",
            needs(&[("image", "cancelled")]),
            "pull_request",
            "true",
            false,
        ),
        (
            "changes failed",
            needs(&[("changes", "failure")]),
            "pull_request",
            "",
            false,
        ),
        (
            "changes failed, its dependents skipped",
            needs(&[
                ("changes", "failure"),
                ("rust", "skipped"),
                ("image", "skipped"),
            ]),
            "pull_request",
            "",
            false,
        ),
        (
            "changes skipped",
            needs(&[("changes", "skipped")]),
            "pull_request",
            "false",
            false,
        ),
        (
            "conventional-commits skipped on a push",
            pr_skips.clone(),
            "push",
            "true",
            true,
        ),
        (
            "conventional-commits skipped on a pull request",
            pr_skips,
            "pull_request",
            "true",
            false,
        ),
    ];
    for (name, needs, event, code, passes) in cases {
        assert_eq!(result(&needs, event, code, "true"), passes, "{name}");
    }
}

/// The audit skips only on an explicit, lowercase deps=false, on any event.
#[test]
fn ci_result_allows_the_audit_skip_only_on_deps_false() {
    let skipped = needs(&[("audit", "skipped")]);
    let cases = [
        ("a push", "push", "false", true),
        (
            "a pull request with no dependency input",
            "pull_request",
            "false",
            true,
        ),
        ("deps=true", "pull_request", "true", false),
        ("no decision", "pull_request", "", false),
        ("FALSE", "push", "FALSE", false),
    ];
    for (name, event, deps, passes) in cases {
        assert_eq!(result(&skipped, event, "true", deps), passes, "{name}");
    }
    let failed = needs(&[("audit", "failure")]);
    assert!(
        !result(&failed, "pull_request", "true", "true"),
        "a failed audit"
    );
}

/// Needs that do not hold a result for exactly the expected jobs fail, on inputs that would
/// otherwise pass: a gate dropped from ci-result's needs cannot fail unnoticed.
#[test]
fn ci_result_refuses_needs_that_are_not_the_expected_jobs() {
    for dropped in NEEDED {
        let rest: Vec<&str> = NEEDED.into_iter().filter(|job| *job != dropped).collect();
        for (event, code) in [
            ("pull_request", "true"),
            ("pull_request", "false"),
            ("push", "true"),
        ] {
            assert!(
                !result(&needs_of(&rest, &[]), event, code, "false"),
                "{dropped} missing on a {event} with code={code}"
            );
        }
    }
    let mut more = NEEDED.to_vec();
    more.push("another");
    for (name, needs) in [
        ("only pre-commit-all", needs_of(&["pre-commit-all"], &[])),
        ("a job the script does not know", needs_of(&more, &[])),
        (
            "a job with no result",
            needs(&[]).replacen(r#""result":"success","#, "", 1),
        ),
        ("no needs at all", "{}".to_owned()),
        ("needs that are no object", "[]".to_owned()),
        ("needs that are no JSON", "{".to_owned()),
    ] {
        assert!(!result(&needs, "pull_request", "true", "true"), "{name}");
    }
}

// --- the wiring --------------------------------------------------------------------------------

fn text(value: Option<&Value>) -> String {
    value.map(yaml::scalar_text).unwrap_or_default()
}

fn steps(job: &Value) -> Vec<Value> {
    job.get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The checkout a changes decision needs: both parents of the merge commit, no credentials.
fn checkout_problems(file: &str, job: &str, steps: &[Value]) -> Vec<Problem> {
    let Some(checkout) = steps.first() else {
        return vec![Problem::at(file, format!("{job} has no steps"))];
    };
    let with = checkout.get("with");
    let mut problems = Vec::new();
    if !text(checkout.get("uses")).starts_with("actions/checkout@")
        || text(with.and_then(|inputs| inputs.get("fetch-depth"))) != "2"
        || text(with.and_then(|inputs| inputs.get("persist-credentials"))) != "false"
    {
        problems.push(Problem::at(
            file,
            format!("{job}'s first step is not a checkout with fetch-depth 2 and no credentials"),
        ));
    }
    problems
}

/// Every problem of the wiring in this text of `ci.yaml`.
fn wiring_problems(ci_text: &str) -> Vec<Problem> {
    let ci = match yaml::parse(CI_WORKFLOW, ci_text) {
        Ok(document) => document,
        Err(problem) => return vec![problem],
    };
    let mut problems = Vec::new();
    let job = |document: &Value, name: &str| {
        document
            .get("jobs")
            .and_then(|jobs| jobs.get(name))
            .cloned()
    };

    // The changes job, its outputs, and the jobs that read them.
    match job(&ci, "changes") {
        None => problems.push(Problem::at(CI_WORKFLOW, "has no changes job")),
        Some(changes) => {
            let steps = steps(&changes);
            problems.extend(checkout_problems(CI_WORKFLOW, "changes", &steps));
            if !steps.iter().any(|step| {
                text(step.get("id")) == "changes" && text(step.get("run")) == CHANGES_RUN
            }) {
                problems.push(Problem::at(
                    CI_WORKFLOW,
                    format!("changes has no step with id changes running {CHANGES_RUN}"),
                ));
            }
            for output in ["code", "deps"] {
                let expected = format!("${{{{ steps.changes.outputs.{output} }}}}");
                if text(
                    changes
                        .get("outputs")
                        .and_then(|outputs| outputs.get(output)),
                ) != expected
                {
                    problems.push(Problem::at(
                        CI_WORKFLOW,
                        format!("changes does not declare its {output} output as {expected}"),
                    ));
                }
            }
        }
    }
    problems.extend(cargo_deny_problems(&ci));
    for name in CODE_JOBS {
        let Some(gated) = job(&ci, name) else {
            problems.push(Problem::at(CI_WORKFLOW, format!("has no {name} job")));
            continue;
        };
        if text(gated.get("needs")) != "changes" || text(gated.get("if")) != JOB_IF {
            problems.push(Problem::at(
                CI_WORKFLOW,
                format!("{name} does not need changes with if: {JOB_IF}"),
            ));
        }
    }
    problems.extend(result_job_problems(&ci));
    problems.extend(
        CiGates {
            result_job: "ci-result",
            pre_commit_job: "pre-commit-all",
            annotate_only: &ANNOTATE_ONLY,
            skipped_hook_runners: &[],
        }
        .result_problems(&yaml::jobs(&ci)),
    );
    problems.extend(expected_job_problems(&ci));

    problems.extend(writer_problems(&ci));
    problems
}

/// cargo-deny's two halves: the rust job's offline checks, since pre-commit-all skips the hook and an
/// advisory must not fail a change that touched no dependency; and the audit job's advisories. Each
/// in a step with no `if` of its own: a step that is skipped checks nothing, and its job passes.
fn cargo_deny_problems(ci: &Value) -> Vec<Problem> {
    let mut problems = Vec::new();
    let job = |name: &str| ci.get("jobs").and_then(|jobs| jobs.get(name));
    let runs_always = |job: &Value, command: &str| {
        steps(job)
            .iter()
            .any(|step| text(step.get("run")) == command && step.get("if").is_none())
    };
    match job("audit") {
        None => problems.push(Problem::at(CI_WORKFLOW, "has no audit job")),
        Some(audit) => {
            if text(audit.get("needs")) != "changes" || text(audit.get("if")) != AUDIT_IF {
                problems.push(Problem::at(
                    CI_WORKFLOW,
                    format!("audit does not need changes with if: {AUDIT_IF}"),
                ));
            }
            if !runs_always(audit, "make rust-deny") {
                problems.push(Problem::at(
                    CI_WORKFLOW,
                    "audit does not run make rust-deny unconditionally",
                ));
            }
        }
    }
    let Some(rust) = job("rust") else {
        problems.push(Problem::at(CI_WORKFLOW, "has no rust job"));
        return problems;
    };
    if !runs_always(rust, "make rust-deny-offline")
        || steps(rust)
            .iter()
            .any(|step| text(step.get("run")) == "make rust-deny")
    {
        problems.push(Problem::at(
            CI_WORKFLOW,
            "rust does not run make rust-deny-offline, and only that, of cargo-deny, unconditionally",
        ));
    }
    problems
}

/// ci.yaml's ci-result: it runs whatever the needed jobs did, since GitHub counts a skipped required
/// job as passing; it checks out, then runs ci-result.sh, unconditionally, with every needed job's
/// result, the run's event and the changes job's decision.
fn result_job_problems(ci: &Value) -> Vec<Problem> {
    let mut problems = Vec::new();
    let job = |document: &Value, name: &str| {
        document
            .get("jobs")
            .and_then(|jobs| jobs.get(name))
            .cloned()
    };
    match job(ci, "ci-result") {
        None => problems.push(Problem::at(CI_WORKFLOW, "has no ci-result job")),
        Some(result) => {
            if text(result.get("if")) != RESULT_IF {
                problems.push(Problem::at(
                    CI_WORKFLOW,
                    format!("ci-result does not run if: {RESULT_IF}"),
                ));
            }
            let steps = steps(&result);
            let checkout = steps
                .iter()
                .position(|step| text(step.get("uses")).starts_with("actions/checkout@"));
            let run = steps
                .iter()
                .position(|step| text(step.get("run")) == RESULT_SCRIPT);
            if !matches!((checkout, run), (Some(checkout_at), Some(run_at)) if checkout_at < run_at)
            {
                problems.push(Problem::at(
                    CI_WORKFLOW,
                    format!("ci-result does not check out before running {RESULT_SCRIPT}"),
                ));
            }
            if run.is_some_and(|index| steps[index].get("if").is_some()) {
                problems.push(Problem::at(
                    CI_WORKFLOW,
                    format!("ci-result runs {RESULT_SCRIPT} only under a condition"),
                ));
            }
            let env = run.and_then(|index| steps[index].get("env"));
            for (name, expected) in [
                ("NEEDS", "${{ toJSON(needs) }}"),
                ("CODE", "${{ needs.changes.outputs.code }}"),
                ("EVENT", "${{ github.event_name }}"),
                ("DEPS", "${{ needs.changes.outputs.deps }}"),
            ] {
                if text(env.and_then(|vars| vars.get(name))) != expected {
                    problems.push(Problem::at(
                        CI_WORKFLOW,
                        format!("ci-result does not pass {name} as {expected}"),
                    ));
                }
            }
        }
    }
    problems
}

/// ci-result.sh passes a push on which exactly the jobs ci-result needs succeeded, so the jobs the
/// script expects and the jobs the workflow hands it are the same.
fn expected_job_problems(ci: &Value) -> Vec<Problem> {
    let jobs = yaml::jobs(ci);
    let needed: Vec<&str> = jobs
        .get("ci-result")
        .map(|job| job.needs.iter().map(String::as_str).collect())
        .unwrap_or_default();
    if result(&needs_of(&needed, &[]), "push", "true", "true") {
        return Vec::new();
    }
    vec![Problem::at(
        CI_WORKFLOW,
        format!("ci-result's needs are not the jobs {RESULT_SCRIPT} expects"),
    )]
}

/// No step but ci-changes.sh writes code or deps: every step's whole run block is read, so a
/// write spread over several lines is found too.
fn writer_problems(ci: &Value) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (name, job) in yaml::jobs(ci) {
        for step in job.steps {
            let run = text(step.get("run"));
            if run.contains("GITHUB_OUTPUT") && (run.contains("code=") || run.contains("deps=")) {
                problems.push(Problem::at(
                    CI_WORKFLOW,
                    format!(
                        "a step of {name} writes code= or deps= to GITHUB_OUTPUT: only \
                         ci-changes.sh may"
                    ),
                ));
            }
        }
    }
    problems
}

#[test]
fn the_workflow_skips_only_on_the_decision() {
    let problems = wiring_problems(&meta::repo().read(CI_WORKFLOW));
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// `ci` with the checkout step of ci-result cut, whatever pin it carries; `ci` as it is when the
/// step is not found, which the caller refuses.
fn without_result_checkout(ci: &str) -> String {
    let cut = || {
        let (before, result) = ci.split_at(ci.find("\n  ci-result:\n")?);
        let checkout = result.find("      - name: Checkout\n")?;
        let check = result.find("      - name: Check the needed jobs\n")?;
        Some(format!(
            "{before}{}{}",
            &result[..checkout],
            &result[check..]
        ))
    };
    cut().unwrap_or_else(|| ci.to_owned())
}

/// Each named alteration applied to `ci`, and is refused.
fn assert_refused(ci: &str, cases: &[(&str, String)]) {
    for (name, altered) in cases {
        assert_ne!(altered, ci, "{name}: the alteration did not apply");
        assert!(!wiring_problems(altered).is_empty(), "{name}");
    }
}

/// Each alteration of the real workflow that would let a check pass on nothing is found.
#[test]
fn the_wiring_controls_fail() {
    let ci = meta::repo().read(CI_WORKFLOW);
    let cases: [(&str, String); 17] = [
        (
            "an audit condition that skips on no decision",
            ci.replace(AUDIT_IF, "needs.changes.outputs.deps == 'true'"),
        ),
        (
            "ci-result without DEPS",
            ci.replace("          DEPS: ${{ needs.changes.outputs.deps }}\n", ""),
        ),
        (
            "a changes job that does not run the decision",
            ci.replacen(CHANGES_RUN, "true", 1),
        ),
        ("a job condition that skips on no decision", ci.replace(JOB_IF, "needs.changes.outputs.code == 'true'")),
        ("an undeclared output", ci.replace("      deps: ${{ steps.changes.outputs.deps }}\n", "")),
        ("a shallow checkout", ci.replacen("          fetch-depth: 2\n", "", 1)),
        ("ci-result without a checkout", without_result_checkout(&ci)),
        (
            "a ci-result that a failed job skips",
            ci.replace("    if: always()\n    needs:\n", "    needs:\n"),
        ),
        (
            "a ci-result that runs only on success",
            ci.replace("    if: always()\n    needs:\n", "    if: success()\n    needs:\n"),
        ),
        (
            "a decision step under a condition",
            ci.replace(
                "      - name: Check the needed jobs\n",
                "      - name: Check the needed jobs\n        if: success()\n",
            ),
        ),
        (
            "hardcoded NEEDS",
            ci.replace("          NEEDS: ${{ toJSON(needs) }}\n", "          NEEDS: '{}'\n"),
        ),
        (
            "a hardcoded CODE",
            ci.replace(
                "          CODE: ${{ needs.changes.outputs.code }}\n",
                "          CODE: \"false\"\n",
            ),
        ),
        ("ci-result not needing changes", ci.replace("      - changes\n      - rust\n", "      - rust\n")),
        (
            "ci-result needing a job the script does not expect",
            ci.replace("      - changes\n      - rust\n", "      - changes\n      - yamllint\n      - rust\n"),
        ),
        (
            "a hardcoded EVENT",
            ci.replace(
                "          EVENT: ${{ github.event_name }}\n          CODE:",
                "          EVENT: pull_request\n          CODE:",
            ),
        ),
        (
            "a writer of code over two lines",
            ci.replace(
                "        run: scripts/ci-result.sh",
                "        run: scripts/ci-result.sh\n      - run: |\n          { echo code=false; } \\\n            >>\"${GITHUB_OUTPUT}\"",
            ),
        ),
        ("another writer of code", ci.replace(
            "        run: scripts/ci-result.sh",
            "        run: scripts/ci-result.sh\n      - run: echo code=false >>\"${GITHUB_OUTPUT}\"",
        )),
    ];
    assert_refused(&ci, &cases);
}

/// The same for cargo-deny's two steps.
#[test]
fn the_cargo_deny_controls_fail() {
    const AUDIT_RUN: &str = "        run: make rust-deny\n";
    const OFFLINE_RUN: &str = "        run: make rust-deny-offline\n";
    const CONDITION: &str = "        if: github.event_name != 'pull_request'\n";
    let ci = meta::repo().read(CI_WORKFLOW);
    let cases = [
        (
            "an audit that runs no advisories",
            ci.replace(AUDIT_RUN, OFFLINE_RUN),
        ),
        (
            "an audit step under a condition",
            ci.replace(AUDIT_RUN, &format!("{CONDITION}{AUDIT_RUN}")),
        ),
        (
            "a rust job that runs the advisories",
            ci.replace(OFFLINE_RUN, AUDIT_RUN),
        ),
        (
            "a rust job without cargo-deny",
            ci.replace(OFFLINE_RUN, "        run: \"true\"\n"),
        ),
        (
            "a rust job's cargo-deny step under a condition",
            ci.replace(OFFLINE_RUN, &format!("{CONDITION}{OFFLINE_RUN}")),
        ),
    ];
    assert_refused(&ci, &cases);
}
