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

//! The repository's tooling pins: every version written in more than one file is one value (the
//! Rust line and the image's release, zig, cargo-zigbuild and `ShellCheck`), Trivy is never pinned,
//! and no flag makes a gate pass on nothing. The checks are `repo_meta::toolchain::one_value` over
//! this repository's pin sources and `repo_meta::vacuous`'s; the negative controls run them on
//! altered copies of the real files and on samples.
//!
//! The Makefile is the one record of the zig, cargo-zigbuild and `rust-std` pins, the settings
//! make-common's `rust-release.mk` builds the release binaries with: the Dockerfile's build stage
//! carries copies of the versions and of the zig and `rust-std` digests, CI and the release pass
//! the zig and cargo-zigbuild versions and their `x86_64` archive digests (the ones a runner
//! downloads) to gh-composite-actions' setup-zigbuild, and every copy is checked against the
//! Makefile. Each pin is a `:=` there, so an environment variable cannot change it.

use repo_meta::toolchain::{PinSource, PinValue, one_value, rust_release, toolchain_targets};
use repo_meta::vacuous::{AllowedFragment, VacuousFlags};
use repo_meta::yaml;
use repo_meta::{Problem, report};

const DOCKERFILE: &str = "deployments/docker/Dockerfile";
/// The record of the release pins, for make-common's `rust-release.mk`.
const RELEASE_PINS: &str = "Makefile";
const RUST_TOOLCHAIN: &str = "rust-toolchain.toml";
const PRE_COMMIT: &str = ".pre-commit-config.yaml";
const CI_WORKFLOW: &str = ".github/workflows/ci.yaml";
const RELEASE_WORKFLOW: &str = ".github/workflows/release.yaml";
const SCHEDULED_SCAN: &str = ".github/workflows/scheduled-scan.yaml";

/// The `X.Y` line of the release in the `dhi.io/rust` tag of a `FROM`.
const IMAGE_TAG_LINE: &str = r"(?mi)^[ \t]*FROM[ \t]+(?:--\S+[ \t]+)*dhi\.io/rust:(\d+\.\d+)\.\d+-";
const ZIG_DOCKERFILE: &str = r"(?m)^ARG ZIG_VERSION=(\S+)$";
/// gh-composite-actions' setup-zigbuild, whose version and digest inputs CI and the
/// release set.
const SETUP_ZIGBUILD: &str = "leinardi/gh-composite-actions/setup-zigbuild";
const ZIGBUILD_DOCKERFILE: &str = r"(?m)^ARG CARGO_ZIGBUILD_VERSION=(\S+)$";
/// shellcheck-py adds a fourth component of its own (v0.11.0.1), so only the first three count.
const SHELLCHECK_HOOK: &str =
    r"repo: https://github\.com/shellcheck-py/shellcheck-py\s+rev:\s*v?(\d+\.\d+\.\d+)(?:\.\d+)?";
/// The `version` input of every gh-composite-actions setup-shellcheck step in CI.
const SHELLCHECK_ACTION: &str =
    r"setup-shellcheck@[0-9a-f]{40}[^\n]*\n\s*with:\s*\n\s*version:\s*v?(\d+\.\d+\.\d+)";
/// A Trivy version written down anywhere under .github: trivy-gate's `trivy-version` input, a
/// `TRIVY_VERSION`, or a setup-trivy step of its own.
const TRIVY_PIN: &str = r"(?m)trivy-version:|TRIVY_VERSION|aquasecurity/setup-trivy";

/// The zig archives' build hosts in the Makefile and the Dockerfile, with the Dockerfile's `case`
/// arm text before the digest: (zig architecture, arm text).
const ZIG_ARMS: [(&str, &str); 2] = [
    ("x86_64", "amd64) zig_arch=x86_64; zig_sha256="),
    ("aarch64", "arm64) zig_arch=aarch64; zig_sha256="),
];
/// The cargo-zigbuild archive setup-zigbuild downloads on the `x86_64` runners. The Dockerfile's
/// build stage compiles cargo-zigbuild from crates.io instead, so it writes no digest of it.
const ZIGBUILD_RUNNER: &str = "x86_64-unknown-linux-musl";
/// The musl standard libraries in the Makefile and the Dockerfile, with the Dockerfile's `case`
/// arm text before the digest: (Rust target, arm text).
const RUST_STD_ARMS: [(&str, &str); 2] = [
    (
        "x86_64-unknown-linux-musl",
        "amd64) triple=x86_64-unknown-linux-musl; std_sha256=",
    ),
    (
        "aarch64-unknown-linux-musl",
        "arm64) triple=aarch64-unknown-linux-musl; std_sha256=",
    ),
];

/// Every YAML file under .github, with its text; none is a failure, since the scans would check
/// nothing.
fn github_yaml() -> Vec<(String, String)> {
    let repo = meta::repo();
    let files = repo.files_under(".github", &[".yaml", ".yml"]);
    assert!(
        !files.is_empty(),
        "no YAML files under .github; the scan would check nothing"
    );
    repo.read_all(&files)
}

/// `content` with its first `from` replaced by `to`; `from` must be there, so an edit cannot
/// silently change nothing.
fn edited(content: &str, from: &str, to: &str) -> String {
    assert!(content.contains(from), "{from:?} is gone");
    content.replacen(from, to, 1)
}

/// What the pin checks read of a file: `edit` applied to its path and its content.
type Edit<'edit> = &'edit dyn Fn(&str, String) -> String;

/// A source of `pattern` in `file`, whose content `edit` has applied.
fn source(edit: Edit, file: &str, pattern: &str) -> PinSource {
    PinSource::new(file, &edit(file, meta::repo().read(file)), pattern)
}

/// The same file for a preset source.
fn read(edit: Edit, file: &str) -> String {
    edit(file, meta::repo().read(file))
}

/// The whole `input` of every setup-zigbuild step in `file` (whose content `edit` has applied),
/// read from its parsed `with:`; a file with no such step, or a step without the input, is a
/// problem.
fn zigbuild_inputs(edit: Edit, file: &str, input: &str) -> (Vec<PinValue>, Vec<Problem>) {
    let document = match yaml::parse(file, &read(edit, file)) {
        Ok(document) => document,
        Err(problem) => return (Vec::new(), vec![problem]),
    };
    let steps: Vec<_> = yaml::action_steps(file, &document)
        .into_iter()
        .filter(|step| step.action == SETUP_ZIGBUILD)
        .collect();
    if steps.is_empty() {
        return (
            Vec::new(),
            vec![Problem::at(file, format!("has no {SETUP_ZIGBUILD} step"))],
        );
    }
    let mut values = Vec::new();
    let mut problems = Vec::new();
    for step in steps {
        match step.with.get(input) {
            Some(value) => values.push(PinValue::new(value, file)),
            None => problems.push(Problem::at(
                file,
                format!("a {SETUP_ZIGBUILD} step sets no {input}"),
            )),
        }
    }
    (values, problems)
}

/// One value of `what` across `sources` and the setup-zigbuild `input` of CI and the release, if
/// any.
fn with_zigbuild_inputs(
    edit: Edit,
    what: &str,
    sources: &[PinSource],
    input: Option<&str>,
) -> Vec<Problem> {
    let mut values = Vec::new();
    let mut problems = Vec::new();
    if let Some(input) = input {
        for file in [CI_WORKFLOW, RELEASE_WORKFLOW] {
            let (found, missing) = zigbuild_inputs(edit, file, input);
            values.extend(found);
            problems.extend(missing);
        }
    }
    problems.extend(one_value(what, sources, &values));
    problems
}

/// A release pin in the Makefile: `NAME := value`.
fn release_pin(edit: Edit, name: &str) -> PinSource {
    source(
        edit,
        RELEASE_PINS,
        &format!(r"(?m)^{}\s*:=\s*(\S+)\s*$", regex_escape(name)),
    )
}

/// `text` as a regex that matches it literally.
fn regex_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if r"\.+*?()|[]{}^$".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// A digest in the Dockerfile, the 64 hex digits after `arm`.
fn dockerfile_digest(dockerfile: &str, arm: &str) -> PinSource {
    PinSource::new(
        DOCKERFILE,
        dockerfile,
        &format!("{}([0-9a-f]{{64}})", regex_escape(arm)),
    )
}

/// Every pin the repository writes in more than one file, each one value: the Rust line
/// (rust-toolchain.toml, Cargo's `rust-version`, the image's tag), the exact Rust release
/// (rust-toolchain.toml's channel, the image's tag and `ARG RUST_VERSION`, the release the musl
/// standard libraries are downloaded for, the Makefile's `rust-std` release), zig, cargo-zigbuild,
/// the zig, cargo-zigbuild and `rust-std` digests, and `ShellCheck`. `edit` is applied to the
/// content of each file read.
fn pin_problems(edit: Edit) -> Vec<Problem> {
    let dockerfile = read(edit, DOCKERFILE);
    let mut problems = one_value(
        "the Rust line",
        &[
            PinSource::rust_channel_line(RUST_TOOLCHAIN, &read(edit, RUST_TOOLCHAIN)),
            PinSource::rust_version_line("Cargo.toml", &read(edit, "Cargo.toml")),
            PinSource::new(DOCKERFILE, &dockerfile, IMAGE_TAG_LINE),
        ],
        &[],
    );
    problems.extend(one_value(
        "the Rust release",
        &[
            PinSource::rust_channel(RUST_TOOLCHAIN, &read(edit, RUST_TOOLCHAIN)),
            PinSource::rust_image_tag(DOCKERFILE, &dockerfile),
            PinSource::rust_version_arg(DOCKERFILE, &dockerfile),
            release_pin(edit, "RUST_RELEASE_RUST_STD_VERSION"),
        ],
        &[],
    ));
    problems.extend(with_zigbuild_inputs(
        edit,
        "zig",
        &[
            release_pin(edit, "RUST_RELEASE_ZIG_VERSION"),
            source(edit, DOCKERFILE, ZIG_DOCKERFILE),
        ],
        Some("zig-version"),
    ));
    problems.extend(with_zigbuild_inputs(
        edit,
        "cargo-zigbuild",
        &[
            release_pin(edit, "RUST_RELEASE_CARGO_ZIGBUILD_VERSION"),
            source(edit, DOCKERFILE, ZIGBUILD_DOCKERFILE),
        ],
        Some("cargo-zigbuild-version"),
    ));
    for (arch, arm) in ZIG_ARMS {
        problems.extend(with_zigbuild_inputs(
            edit,
            &format!("the zig {arch} digest"),
            &[
                release_pin(edit, &format!("RUST_RELEASE_ZIG_SHA256_{arch}")),
                dockerfile_digest(&dockerfile, arm),
            ],
            // setup-zigbuild downloads the x86_64 archives, so its digests are those.
            (arch == "x86_64").then_some("zig-sha256"),
        ));
    }
    problems.extend(with_zigbuild_inputs(
        edit,
        &format!("the cargo-zigbuild digest for {ZIGBUILD_RUNNER}"),
        &[release_pin(
            edit,
            &format!("RUST_RELEASE_CARGO_ZIGBUILD_SHA256_{ZIGBUILD_RUNNER}"),
        )],
        Some("cargo-zigbuild-sha256"),
    ));
    for (target, arm) in RUST_STD_ARMS {
        problems.extend(one_value(
            &format!("the rust-std digest for {target}"),
            &[
                release_pin(edit, &format!("RUST_RELEASE_RUST_STD_SHA256_{target}")),
                dockerfile_digest(&dockerfile, arm),
            ],
            &[],
        ));
    }
    problems.extend(one_value(
        "ShellCheck",
        &[
            source(edit, PRE_COMMIT, SHELLCHECK_HOOK),
            source(edit, CI_WORKFLOW, SHELLCHECK_ACTION),
        ],
        &[],
    ));
    problems
}

/// The pins hold: rust-toolchain.toml pins an exact release and the MSRV in Cargo.toml and the
/// image's tag are its line; that release, the image's tag and `ARG RUST_VERSION` are one release;
/// CI's and the release's binaries and the image's build stage are built with the same zig and
/// cargo-zigbuild, and CI and the release download the archives the Makefile records; and the `ShellCheck` CI installs is the release the shellcheck-py hook wraps.
#[test]
fn pins_are_one_value() {
    let problems = pin_problems(&|_, content| content);
    assert!(problems.is_empty(), "{}", report(&problems));
    rust_release(RUST_TOOLCHAIN, &meta::repo().read(RUST_TOOLCHAIN))
        .unwrap_or_else(|problem| panic!("{problem}"));
}

/// Every musl target rust-toolchain.toml installs has a `rust-std` digest in the Makefile, which
/// the image's build stage downloads it by.
#[test]
fn every_toolchain_target_has_a_rust_std_digest() {
    let pins = meta::repo().read(RELEASE_PINS);
    let targets = toolchain_targets(&meta::repo().read(RUST_TOOLCHAIN));
    assert!(!targets.is_empty(), "{RUST_TOOLCHAIN} names no target");
    for target in targets {
        assert!(
            pins.contains(&format!("RUST_RELEASE_RUST_STD_SHA256_{target} :=")),
            "{RELEASE_PINS} records no rust-std digest for {target}"
        );
    }
}

/// The release settings the Makefile owns, in its order: the toolchain pins and digests, the Rust
/// target of each platform, the platforms checksums.txt covers and the output directory.
const RELEASE_SETTINGS: [&str; 13] = [
    "RUST_RELEASE_ZIG_VERSION",
    "RUST_RELEASE_ZIG_SHA256_x86_64",
    "RUST_RELEASE_ZIG_SHA256_aarch64",
    "RUST_RELEASE_CARGO_ZIGBUILD_VERSION",
    "RUST_RELEASE_CARGO_ZIGBUILD_SHA256_x86_64-unknown-linux-musl",
    "RUST_RELEASE_CARGO_ZIGBUILD_SHA256_aarch64-unknown-linux-gnu",
    "RUST_RELEASE_RUST_STD_VERSION",
    "RUST_RELEASE_RUST_STD_SHA256_x86_64-unknown-linux-musl",
    "RUST_RELEASE_RUST_STD_SHA256_aarch64-unknown-linux-musl",
    "RUST_RELEASE_TRIPLE_linux_amd64",
    "RUST_RELEASE_TRIPLE_linux_arm64",
    "RUST_RELEASE_SHIPPED_PLATFORMS",
    "RUST_RELEASE_DIR",
];

/// make against the repository, without the flags of a parent make or commit hook.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs make to read the pins it records"
)]
fn make() -> std::process::Command {
    let mut command = std::process::Command::new("make");
    command
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .arg("--no-print-directory")
        .env_remove("MAKEFLAGS")
        .env_remove("MFLAGS")
        .env_remove("MAKEOVERRIDES");
    command
}

/// Every `RUST_RELEASE_*` setting of the Makefile keeps its value under an environment variable of
/// the same name, and a command-line assignment still overrides it.
#[test]
fn release_pins_ignore_environment_but_keep_command_line_overrides() {
    let pins = meta::repo().read(RELEASE_PINS);
    let names: Vec<&str> = pins
        .lines()
        .filter(|line| line.starts_with("RUST_RELEASE_"))
        .filter_map(|line| line.split_once(" := ").map(|(name, _)| name))
        .collect();
    assert_eq!(
        names, RELEASE_SETTINGS,
        "{RELEASE_PINS}'s release settings, each set with :="
    );
    for name in names {
        let print = format!("--eval=print-release-pin: ; @printf '%s' '$({name})'");
        let run = |arguments: &[String], environment: Option<&str>| {
            let mut command = make();
            command.arg(&print).arg("print-release-pin").args(arguments);
            if let Some(value) = environment {
                command.env(name, value);
            }
            let output = command
                .output()
                .unwrap_or_else(|error| panic!("cannot run make: {error}"));
            assert!(output.status.success(), "{name}: {output:?}");
            output.stdout
        };
        let baseline = run(&[], None);
        assert!(!baseline.is_empty(), "{name} is empty");
        assert_eq!(
            run(&[], Some("environment-override")),
            baseline,
            "{name} follows the environment"
        );
        assert_eq!(
            run(&[format!("{name}=override")], Some("environment-override")),
            b"override",
            "{name} ignores the command line"
        );
    }
}

/// One negative control: `from` replaced by `to` in `file` breaks `want` problems.
type Refusal = (&'static str, &'static str, String, String, usize);

/// Each edit of the real files is refused with the problems it breaks.
fn assert_refused(refusals: Vec<Refusal>) {
    for (name, file, from, to, want) in refusals {
        let problems = pin_problems(&|path, content| {
            if path == file {
                edited(&content, &from, &to)
            } else {
                content
            }
        });
        assert_eq!(problems.len(), want, "{name}: {}", report(&problems));
    }
}

/// The negative control of the Rust pins, on the real files: another line or release, or a source
/// that no longer writes the pin.
#[test]
fn rust_pin_rules_refuse_each_edit() {
    let release = rust_release(RUST_TOOLCHAIN, &meta::repo().read(RUST_TOOLCHAIN))
        .unwrap_or_else(|problem| panic!("{problem}"));
    let line = release
        .rsplit_once('.')
        .map_or(release.as_str(), |(line, _)| line);
    let other_line = format!("{line}0");
    let channel = format!("channel = \"{release}\"");
    let msrv = format!("rust-version = \"{line}\"");
    let image_tag = format!("dhi.io/rust:{release}-");
    let argument = format!("ARG RUST_VERSION={release}");

    assert_refused(vec![
        (
            "a toolchain of another line",
            RUST_TOOLCHAIN,
            channel.clone(),
            format!("channel = \"{other_line}.1\""),
            2,
        ),
        (
            "a toolchain of another patch",
            RUST_TOOLCHAIN,
            channel.clone(),
            format!("channel = \"{line}.99\""),
            1,
        ),
        (
            "a channel that is not a release",
            RUST_TOOLCHAIN,
            channel,
            "channel = \"stable\"".to_owned(),
            2,
        ),
        (
            "an MSRV of another line",
            "Cargo.toml",
            msrv,
            format!("rust-version = \"{other_line}\""),
            1,
        ),
        (
            "an image of another line",
            DOCKERFILE,
            image_tag,
            format!("dhi.io/rust:{other_line}.1-"),
            2,
        ),
        (
            "standard libraries of another patch",
            DOCKERFILE,
            argument,
            format!("ARG RUST_VERSION={line}.99"),
            1,
        ),
        (
            "the Makefile's rust-std of another patch",
            RELEASE_PINS,
            format!("RUST_RELEASE_RUST_STD_VERSION := {release}"),
            format!("RUST_RELEASE_RUST_STD_VERSION := {line}.99"),
            1,
        ),
        (
            "a Makefile that no longer writes the rust-std release",
            RELEASE_PINS,
            "RUST_RELEASE_RUST_STD_VERSION :=".to_owned(),
            "RUST_RELEASE_RUST_STD_VERSION ?=".to_owned(),
            1,
        ),
    ]);
}

/// The negative control of the tool pins, on the real files: a second version, or a source that no
/// longer writes the pin.
#[test]
fn tool_pin_rules_refuse_each_edit() {
    assert_refused(vec![
        (
            "zig",
            DOCKERFILE,
            "ARG ZIG_VERSION=".to_owned(),
            "ARG ZIG_VERSION=9".to_owned(),
            1,
        ),
        (
            "zig in the Makefile",
            RELEASE_PINS,
            "RUST_RELEASE_ZIG_VERSION := ".to_owned(),
            "RUST_RELEASE_ZIG_VERSION := 9".to_owned(),
            1,
        ),
        (
            "zig in CI",
            CI_WORKFLOW,
            "zig-version:".to_owned(),
            "zig-version-gone:".to_owned(),
            1,
        ),
        (
            "zig in the release",
            RELEASE_WORKFLOW,
            "zig-version: ".to_owned(),
            "zig-version: 9".to_owned(),
            1,
        ),
        (
            "cargo-zigbuild in the Makefile",
            RELEASE_PINS,
            "RUST_RELEASE_CARGO_ZIGBUILD_VERSION := ".to_owned(),
            "RUST_RELEASE_CARGO_ZIGBUILD_VERSION := 9".to_owned(),
            1,
        ),
        (
            "cargo-zigbuild in CI",
            CI_WORKFLOW,
            "cargo-zigbuild-version: ".to_owned(),
            "cargo-zigbuild-version: 9".to_owned(),
            1,
        ),
        (
            "cargo-zigbuild in the release",
            RELEASE_WORKFLOW,
            "cargo-zigbuild-version:".to_owned(),
            "cargo-zigbuild-version-gone:".to_owned(),
            1,
        ),
        (
            "a zig digest in the Makefile",
            RELEASE_PINS,
            "RUST_RELEASE_ZIG_SHA256_aarch64 := ".to_owned(),
            "RUST_RELEASE_ZIG_SHA256_aarch64 := 0".to_owned(),
            1,
        ),
        (
            "a zig digest in the Dockerfile",
            DOCKERFILE,
            "zig_arch=x86_64; zig_sha256=".to_owned(),
            "zig_arch=x86_64; zig_sha256=0".to_owned(),
            1,
        ),
        (
            "a rust-std digest in the Makefile",
            RELEASE_PINS,
            "RUST_RELEASE_RUST_STD_SHA256_x86_64-unknown-linux-musl := ".to_owned(),
            "RUST_RELEASE_RUST_STD_SHA256_x86_64-unknown-linux-musl := 0".to_owned(),
            1,
        ),
        (
            "a rust-std digest in the Dockerfile",
            DOCKERFILE,
            "triple=aarch64-unknown-linux-musl; std_sha256=".to_owned(),
            "triple=aarch64-unknown-linux-musl; std_sha256=0".to_owned(),
            1,
        ),
        (
            "ShellCheck",
            CI_WORKFLOW,
            "version: v0.".to_owned(),
            "version: v9.0.".to_owned(),
            1,
        ),
    ]);
}

/// The negative control of the workflow inputs, on the real files: an input that only starts with
/// the pin is another version.
#[test]
fn workflow_tool_versions_are_compared_whole() {
    let input_line = |file: &str, input: &str| {
        meta::repo()
            .read(file)
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{input}: ")))
            .unwrap_or_else(|| panic!("{file} sets no {input}"))
            .to_owned()
    };
    let zig_ci = input_line(CI_WORKFLOW, "zig-version");
    let zigbuild_release = input_line(RELEASE_WORKFLOW, "cargo-zigbuild-version");
    assert_refused(vec![
        (
            "zig in CI with a suffix",
            CI_WORKFLOW,
            format!("{zig_ci}\n"),
            format!("{zig_ci}-dev\n"),
            1,
        ),
        (
            "cargo-zigbuild in the release with a suffix",
            RELEASE_WORKFLOW,
            format!("{zigbuild_release}\n"),
            format!("{zigbuild_release}-dev\n"),
            1,
        ),
    ]);
}

/// The negative control of the setup-zigbuild digests, on the real files: another digest in one
/// workflow's step is one problem, whichever input, and so is a step that no longer sets one.
#[test]
fn workflow_zigbuild_digests_are_compared() {
    // The one `input` line of the setup-zigbuild step of `file`.
    let input_line = |file: &str, input: &str| {
        let content = meta::repo().read(file);
        let lines: Vec<&str> = content
            .lines()
            .filter(|line| line.trim_start().starts_with(&format!("{input}: ")))
            .collect();
        let [line] = lines.as_slice() else {
            panic!("{file} sets {input} {} times", lines.len())
        };
        format!("{line}\n")
    };
    // The line with its digest's last hex digit changed.
    let other = |line: &str| {
        let digest = line.trim_end();
        let last = if digest.ends_with('0') { '1' } else { '0' };
        format!("{}{last}\n", &digest[..digest.len() - 1])
    };
    let ci_zig = input_line(CI_WORKFLOW, "zig-sha256");
    let release_zigbuild = input_line(RELEASE_WORKFLOW, "cargo-zigbuild-sha256");
    for (name, file, from, to, want) in [
        (
            "another zig digest in CI",
            CI_WORKFLOW,
            ci_zig.clone(),
            other(&ci_zig),
            "the zig x86_64 digest is not one value",
        ),
        (
            "another cargo-zigbuild digest in the release",
            RELEASE_WORKFLOW,
            release_zigbuild.clone(),
            other(&release_zigbuild),
            "the cargo-zigbuild digest for x86_64-unknown-linux-musl is not one value",
        ),
        (
            "no zig digest in CI",
            CI_WORKFLOW,
            ci_zig.clone(),
            String::new(),
            "step sets no zig-sha256",
        ),
        (
            "no cargo-zigbuild digest in the release",
            RELEASE_WORKFLOW,
            release_zigbuild.clone(),
            String::new(),
            "step sets no cargo-zigbuild-sha256",
        ),
    ] {
        let problems = pin_problems(&|path, content| {
            if path == file {
                let broken = edited(&content, &from, &to);
                assert_ne!(broken, content, "{name}: the edit changed nothing");
                broken
            } else {
                content
            }
        });
        assert_eq!(problems.len(), 1, "{name}: {}", report(&problems));
        assert!(
            problems[0].message.contains(want),
            "{name}: {}",
            report(&problems)
        );
    }
}

/// The Trivy pins under .github, one problem per file that writes one.
fn trivy_pin_problems(files: &[(String, String)]) -> Vec<Problem> {
    let pin = repo_meta::pattern(TRIVY_PIN);
    files
        .iter()
        .filter(|(_, content)| pin.is_match(content))
        .map(|(file, _)| {
            Problem::at(
                file,
                "pins Trivy: trivy-gate installs its latest release, so every scan runs the newest \
                 checks",
            )
        })
        .collect()
}

/// Trivy is never pinned: every scan is trivy-gate's, at its default `latest`, and no workflow
/// installs a Trivy of its own.
#[test]
fn trivy_is_never_pinned() {
    let problems = trivy_pin_problems(&github_yaml());
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// The negative control: each way of pinning Trivy is found, in the file that writes it.
#[test]
fn trivy_pins_are_recognized() {
    for sample in [
        "        with:\n          trivy-version: 0.76.2\n",
        "env:\n  TRIVY_VERSION: v0.76.2\n",
        "      - uses: aquasecurity/setup-trivy@0000000000000000000000000000000000000000 # v0.3.1\n",
    ] {
        let problems = trivy_pin_problems(&[(SCHEDULED_SCAN.to_owned(), sample.to_owned())]);
        assert_eq!(problems.len(), 1, "{sample:?}: {}", report(&problems));
    }
}

/// The flags no gate may carry: the core set, the Rust set with the rule that clippy denies
/// warnings.
fn vacuous_flags() -> VacuousFlags {
    VacuousFlags::core().with_rust()
}

/// The reviewed exceptions, each an exact fragment of one file. Each must still match at least
/// one line, so an entry cannot outlive the code it excuses and quietly cover a new line later.
const ALLOWED: &[AllowedFragment<'static>] = &[
    // grep exits 1 when it selects nothing, and "no release tag yet" is an answer here, not a
    // failure; the brace group confines the || true to that one grep under pipefail.
    AllowedFragment {
        file: RELEASE_WORKFLOW,
        fragment: r#"{ grep -E "$RELEASE_TAG_REGEX" || true; }"#,
        reason: "a tag filter that may select nothing",
    },
    // pre-commit-all restores the rust job's Rust cache and never saves it, so one job writes it.
    AllowedFragment {
        file: CI_WORKFLOW,
        fragment: "save-if: false",
        reason: "a restore-only Rust cache",
    },
    // A recovery that reuses a published image scans it again, but cannot change it: its findings
    // are reported as a warning by the step after, not a failure of the publish.
    AllowedFragment {
        file: RELEASE_WORKFLOW,
        fragment: "continue-on-error: true # findings in an image already published are warnings",
        reason: "the scan of a reused, already published image",
    },
];

/// Go: `TestNoVacuousFlags`. Scans the files that define gates: the Makefile and every make
/// fragment, the pre-commit configuration and every YAML file under .github, the workflows
/// included.
#[test]
fn no_vacuous_flags() {
    let repo = meta::repo();
    let fragments = repo.files_under(".mk", &[".mk"]);
    assert!(
        !fragments.is_empty(),
        "no make fragments found under .mk/; the scan would check nothing"
    );
    let mut files = repo.read_all(&["Makefile".to_owned(), PRE_COMMIT.to_owned()]);
    files.extend(repo.read_all(&fragments));
    files.extend(github_yaml());
    let problems = vacuous_flags().problems(&files, ALLOWED);
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// Go: `TestVacuousFlagsAreRecognized`, the negative control: each flag, written as a gate would
/// carry it, is found, and an allowed fragment excuses only itself, in its own file.
#[test]
fn vacuous_flags_are_recognized() {
    let flags = vacuous_flags();
    let hits = |file: &str, line: &str| {
        let mut used = vec![false; ALLOWED.len()];
        flags.hits(file, line, ALLOWED, &mut used).len()
    };
    for sample in [
        "\tcargo clippy -- -D warnings || true",
        "\tcargo clippy -- -D warnings ||:",
        "\tcargo clippy -- -D warnings || exit 0",
        "\t-cargo test",
        "\t@-cargo test",
        ".IGNORE: rust-clippy",
        "\t$(MAKE) -i rust-test",
        "\t$(MAKE) --ignore-errors rust-test",
        "        continue-on-error: true",
        "    if: false",
        "    if: ${{ false }}",
        "    if: 'false'",
        "    if: \"${{ false }}\"",
        "\tcargo clippy --workspace",
        "\tcargo test --no-run",
        "\t$(CARGO) test -- --skip broker",
    ] {
        assert_eq!(hits("Makefile", sample), 1, "{sample:?}");
    }

    let release_filter = r#"{ grep -E "$RELEASE_TAG_REGEX" || true; } | sort -V | tail -n1"#;
    assert_eq!(
        hits(RELEASE_WORKFLOW, release_filter),
        0,
        "the release tag filter is not allowed in release.yaml"
    );
    assert_eq!(
        hits(CI_WORKFLOW, release_filter),
        1,
        "the release tag filter is allowed outside release.yaml"
    );
    assert_eq!(
        hits(RELEASE_WORKFLOW, &format!("{release_filter} || true")),
        1,
        "a second || true beside the allowed one is allowed in release.yaml"
    );
    assert_eq!(
        hits(RELEASE_WORKFLOW, "make rust-test || true"),
        1,
        "an unrelated || true is allowed in release.yaml"
    );

    let reuse_scan =
        "        continue-on-error: true # findings in an image already published are warnings";
    assert_eq!(
        hits(RELEASE_WORKFLOW, reuse_scan),
        0,
        "the reused image's scan is not allowed in release.yaml"
    );
    assert_eq!(
        hits(CI_WORKFLOW, reuse_scan),
        1,
        "the reused image's scan is allowed outside release.yaml"
    );
    assert_eq!(
        hits(RELEASE_WORKFLOW, "        continue-on-error: true"),
        1,
        "another continue-on-error is allowed in release.yaml"
    );
}
