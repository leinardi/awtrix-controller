# AGENTS.md

## What this is

A self-contained MQTT broker and automation controller for
[Awtrix3](https://blueforcer.github.io/awtrix3/) LED matrix clocks, written in Rust. Devices
connect to its embedded broker (rmqtt); the controller then pushes day/night themes and display
settings, runs an energy-saving window, fires scheduled notifications and overlays the Open-Meteo
weather forecast. The README and `deployments/config.sample.yaml` are the user-facing contract:
configuration keys, CLI flags and behaviour.

## Common commands

```bash
make rust-build    # cargo build --workspace --all-targets --all-features --locked, unstamped
make rust-test     # cargo test --workspace --locked (the meta-tests in meta/ included)
make rust-fmt      # cargo fmt --all; rust-fmt-check only checks
make rust-clippy   # cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
make verify        # verify-rust: rust-build, rust-fmt-check, rust-clippy, rust-test and rust-doc
make rust-doc      # cargo doc --workspace --all-features --no-deps --locked, warnings as errors
make rust-run ARGS="--config config.yaml"   # run with AWTRIX_CONTROLLER_VERSION/_COMMIT/_DATE set from git
make rust-dist     # stamped release binary in dist/awtrix-controller
make rust-deny     # cargo deny check: advisories, licences, bans, sources (network required)
make rust-deny-offline # cargo deny check bans licenses sources, offline (after cargo fetch --locked); CI's rust job
make audit-deps    # cargo deny check advisories only (network required)
make check         # pre-commit on all files: rustfmt, clippy, tests, linters
make check-stage   # pre-commit on the staging area only
make rust-release-binaries  # the static release binaries, dist/awtrix-controller-linux-{amd64,arm64} (zig, cargo-zigbuild)
make rust-release-checksums # dist/checksums.txt over both shipped platforms' binaries
make image-build-prebuilt   # the image's prebuilt target from dist/, for IMAGE_PLATFORM (default: the host's)
make image-test    # scripts/image-test.sh on that image, IMAGE_TEST_TIER full (default), reduced or smoke
make image-build-test       # image-build-prebuilt, then image-test (ordered, safe under make -j)
make docker-build  # the image's default target, which compiles the binary itself
make docker-run
```

Before calling a change done, run the rows of the [validation matrix](#validation-matrix) that
match it.

Single test (a unit test is named by its module path, an integration test by its file):

```bash
cargo test --locked -p awtrix-controller --lib scheduler::tests::job_fires_once_then_reschedules
cargo test --locked -p awtrix-controller --test broker
```

The Makefile pulls shared snippets from `leinardi/make-common@v1` into `.mk/` on first run,
`rust.mk`, `rust-release.mk` and `image.mk` among them, configured by the Makefile's
`RUST_STAMP_PREFIX` and `RUST_RELEASE_*` settings. To refresh: `make mk-common-update`. Project
targets live in the local `.mk/*.mk` files listed in `MK_LOCAL_FILES` (`verify.mk`,
`audit-deps.mk`, `docker-run.mk`), never as recipes in the Makefile.

## Layout

A Cargo workspace: the root package `awtrix-controller` (a library plus the binary) and `meta`.
`rust-toolchain.toml` pins the toolchain, `rustfmt.toml` and `clippy.toml` sit at the root,
`deny.toml` configures cargo-deny, and the lint set is `[workspace.lints]` in the root
`Cargo.toml`.

- `src/main.rs` — the entry point: builds the runtime (service-kit's `build_runtime`) and ends it
  within the shutdown budget (`run_until_exit`). `src/lib.rs` holds the module tree.
- `src/cli/` — the clap flags, Go-compatible value parsing, and the debug-only test-notification
  flags.
- `src/run/` — wiring: config, logger, broker, controllers, the device event queue, the signal
  wait and the 2 s `SHUTDOWN_BUDGET`; `run::Exit` is service-kit's `Exit`, the exit code and the
  deadline `main` ends the runtime by. `src/version.rs` — the version strings (`buildinfo!`).
- `src/state.rs` — `StateError` for a poisoned lock, and the first-failure signal that ends the run.
- `src/broker/` — the embedded rmqtt broker: TCP and optional WebSocket listeners, and the hook
  that authenticates clients and reacts to connects.
- `src/clientstate/` — the thread-safe registry of connected clients.
- `src/config/` — loading and validating the YAML configuration, with defaults.
- `src/daynight/`, `src/energysaving/` — sunrise/sunset from the configured coordinates, and the
  nightly window.
- `src/settings/`, `src/notification/`, `src/weather/` — what is published to the devices:
  settings and themes, scheduled notifications, forecast overlays and severe-weather alerts
  (`src/weather/simulate/` is the debug `--weather-wmo` simulation).
- `src/scheduler/`, `src/clock/` — the recurring-job scheduler and the injectable clock the tests
  drive; `clock::resolve_local` is the one local-date-and-time-to-instant conversion.
- `src/model/` — the JSON payloads Awtrix3 accepts.
- `src/logger/` — the tracing subscriber (text or JSON), built by `tracing-setup` with the `log`
  facade bridged in; the level and format are resolved here.
- `src/test_support.rs` — test-only helpers: `install` scopes the JSON subscriber over a
  `tracing-setup` `Capture`.
- `tests/` — integration tests: `broker.rs` (MQTT clients over real sockets) and `run.rs` (the
  whole run, shutdown and exit codes, and the built binary).
- `meta/` — the repository meta-tests, `publish = false`. The header of each file in `meta/tests/`
  says what it holds: `toolchain.rs` (every pin written in more than one file is one value, Trivy
  never pinned, no vacuous flags), `dockerfiles.rs`, `workspace_lints.rs`, `rust_common_pins.rs`,
  `rust_common_boundary.rs`, `ci_gates.rs` (the skip rules and the `ci.yaml` wiring) and
  `release.rs` (the release's build has no write access and its publisher builds nothing; needs
  `jq`). Most run rust-common's `repo-meta` checks with this repository's parameters.
  `meta/src/lib.rs` holds `repo()`, the repository under test.
- `deployments/` — the Dockerfile, a compose example and the sample config. The Dockerfile has two
  targets on one `base` stage: `runtime`, the default, compiles the binary, and `prebuilt` COPYs
  the release's. Its `dhi.io` bases are pinned by tag, deliberately not by digest (dhi.io rebuilds
  its tags too often), and the `# syntax` frontend by digest.
- `.github/ci-changes.rules` — what each changed path needs in CI, read by gh-composite-actions'
  `ci-changes`.
- `.github/workflows/` — `ci.yaml` (`pre-commit-all`, `changes`, `rust`, `image`, `audit`,
  `conventional-commits` and the `ci-result` aggregator; the reviewdog jobs on pull requests),
  `release.yaml` (`dependabot` on a push, `guard`, `ci-green`, `audit`, `build`, `release`;
  [`docs/release.md`](docs/release.md)), `scheduled-scan.yaml`, `pre-commit-warmup.yaml` and
  `ai-review.yaml` ([Pull request reviews](#pull-request-reviews)). Shared steps come from
  [gh-composite-actions](https://github.com/leinardi/gh-composite-actions), pinned by SHA, as every
  action and reusable workflow is, except ai-code-review at `@v1` in `ai-review.yaml`.
  `.trivyignore.yaml` holds the scans' accepted findings.
- `.ai-code-review.yaml` — the settings of the automatic pull request review.
- `droast.toml` — the Dockerfile Roast policy: the seven required OCI labels, strict labels, a
  required ShellCheck bridge.
- `docs/release.md` — how a release is cut and recovered.
- `.license-headers.conf` — which files carry the license header and its text, for make-common's
  `check-license-headers` hook.
- `scripts/` — `image-test.sh` (the image tests in three tiers: CI's full amd64 and reduced arm64
  suites, and the release's smoke test), `hooks/rustfmt-on-edit.sh` (the Claude Code edit hook in
  `.claude/settings.json`) and make-common's `bootstrap-mk-common.sh`.

### Generated or vendored: never hand-edit

- `.mk/{docker,help,password,pre-commit,rust,rust-release,image}.mk` and
  `scripts/bootstrap-mk-common.sh`: fetched from make-common; refresh them with
  `make mk-common-update`, and port a change upstream.
- `Cargo.lock`: written by cargo; change it with `cargo update -p <crate>`, never by hand.

### Shared crates (rust-common)

`clock` (re-exported by `src/clock`), `service-kit` and `tracing-setup` are the root package's,
`repo-meta` and `testenv-core` the meta crate's. They come from
[leinardi/rust-common](https://github.com/leinardi/rust-common), a git dependency pinned by release
tag in the root `Cargo.toml`'s `[workspace.dependencies]`. The comments in the manifests say what
each one is for.

The current pin is `v5.0.0`. <!-- rust-pin-current -->

- **A behaviour difference is a parameter of the shared crate**, passed from here, never a fork of
  its code into this repository. A fix to shared code lands in rust-common first, then reaches here
  by moving the `tag`.
- **Moving the `tag`** needs the network: `make rust-pin-bump TAG=vX.Y.Z` rewrites `tag` and
  `version` on all five lines and the current-pin line above, re-resolves `Cargo.lock` and fails
  unless only rust-common's packages moved (`cargo update -p <crate>` would also move unrelated
  edges). Commit `Cargo.toml`, `Cargo.lock` and this file together. `deny.toml` allow-lists the
  source (`allow-git`); it changes with the URL.
- **A crate whose types cross rust-common's API is one package with rust-common's**:
  tracing-subscriber comes through `tracing_setup::tracing_subscriber`, never a declaration of its
  own; jiff is declared here, at the version clock uses. `meta/tests/rust_common_boundary.rs` checks
  it.
- **The configuration loader stays local**: do not move `src/config` to rust-common's
  `config-layer`, which would change what a configuration file is accepted with (`src/config/mod.rs`
  says why).
- **Local work on a shared crate** uses an uncommitted
  `[patch."https://github.com/leinardi/rust-common"]` table in the root `Cargo.toml`, one
  `<name> = { path = "../rust-common/crates/<name>" }` line for each of the five crates (a patched
  crate's own rust-common dependencies, such as `go-compat`, are path dependencies there, so they
  follow). The patch re-locks the crates, so refresh `Cargo.lock` once without `--locked`
  (`cargo fetch`). When done, remove the table and `git checkout Cargo.lock`: neither
  the table nor the patched lock is ever committed, since CI and the image build cannot see the
  path.

This repository's intentional differences from the other Rust services:

- **The signal wait stays local** (`run::wait_for_stop`, not service-kit's `shutdown_signal`): it
  also ends on the `CancellationToken` `run_with_options` is given, which the tests stop the run
  with, and when SIGTERM cannot be installed it warns and keeps waiting on SIGINT, where
  service-kit's future would never resolve.
- **The local-time conversions stay local** (`clock::resolve_local`, `clock::next_local_midnight`):
  they are this controller's daylight-saving policy on jiff's zones, not part of the injected
  clock; only `Clock`, `TokioClock` and the tests' `FakeClock` come from
  `clock`.

## Validation matrix

Run before considering an edit done. `make check` applies to every row.

| You edited | Run |
| --- | --- |
| `**/*.rs` | `make verify`, then `make check-stage` |
| the rust-common `tag` in the root `Cargo.toml` | `make rust-pin-bump TAG=vX.Y.Z` (never by hand), then `make verify`, `make rust-deny` and `cargo test --locked -p meta`, with the network ([Shared crates](#shared-crates-rust-common)); the `[patch]` table and a patched `Cargo.lock` are never committed |
| `Cargo.toml`, `meta/Cargo.toml`, `Cargo.lock`, `deny.toml` | `make verify`, `make rust-deny` (network; the commit hook runs it too), `cargo test --locked -p meta --test toolchain --test workspace_lints` |
| `rust-toolchain.toml`, `clippy.toml`, `rustfmt.toml` | `make verify`, `cargo test --locked -p meta --test toolchain` |
| `deployments/docker/Dockerfile`, `droast.toml`, `.dockerignore` | `cargo test --locked -p meta --test dockerfiles --test toolchain` (droast runs in `make check`); gh-composite-actions' `check-pinned-bases/check-pinned-bases.sh --tag-only dhi.io deployments/docker/Dockerfile`; `make rust-release-binaries`, then `make image-build-test`, and with QEMU `make image-build-test IMAGE_PLATFORM=linux/arm64 IMAGE_TEST_TIER=reduced`; `make docker-build` (the image builds need a `dhi.io` login) |
| `scripts/image-test.sh`, the Makefile's `RUST_RELEASE_*` settings | `make rust-release-binaries`, then `make image-build-test` (and the arm64 run above); keep `docs/release.md#what-ci-proves` true |
| `.trivyignore.yaml` | every entry scoped to paths or purls, with a statement and an `expired_at`; scan the prebuilt image with the latest Trivy as `trivy-gate` runs it (`--ignore-unfixed --severity HIGH,CRITICAL --ignorefile .trivyignore.yaml`) |
| `.github/ci-changes.rules` | `cargo test --locked -p meta --test ci_gates`; keep the skip rule in [GitHub conventions](#github-conventions) and `docs/release.md#required-checks` true |
| `.license-headers.conf` | `pre-commit run check-license-headers --all-files --verbose` |
| `scripts/hooks/rustfmt-on-edit.sh` | shellcheck (in `make check`); run it once by editing a `.rs` file in Claude Code |
| `.github/workflows/**`, `.github/dependabot.yml` | `pre-commit run actionlint --all-files`, `cargo test --locked -p meta --test toolchain --test dockerfiles --test ci_gates --test release`; reason through each trigger the workflow has (pull request, fork pull request, push, dispatch, schedule); for `release.yaml`, keep `docs/release.md` in step and dispatch a dry run once CI passed on the commit; for `ci.yaml`'s `image` job, keep `docs/release.md#what-ci-proves` true |
| `.pre-commit-config.yaml`, `Makefile`, `.mk/**` | `make check`, `cargo test --locked -p meta --test toolchain`, `make help` |
| `meta/**` | `cargo test --locked -p meta` |
| `**/*.md` | `pre-commit run markdownlint-cli2 --all-files` (relative links and fragments, prose wrapped at 100 columns; without `--all-files`, pre-commit hides unstaged edits from the hook) |

## Rust coding rules

Use the maintainer's user-level Rust skills for general coding guidance. The lints live once, in
`[workspace.lints]` of the root `Cargo.toml`, with their settings in `clippy.toml`; every member
declares `[lints] workspace = true`, and every lint and test command runs workspace-wide. In short:

- **Lint baseline:** `unsafe_code` is forbidden; `clippy::pedantic` warns, and clippy runs with
  `-D warnings`.
- **Suppressions:** only `#[expect(lint, reason = "...")]`. `#[allow]` is denied
  (`allow_attributes`), and so is a suppression without a reason. The reason says why the fix does
  not apply here, not which lint fired.
- **No panics outside tests:** `unwrap_used` and `expect_used` are denied (tests may use both).
  Return an error, one `thiserror` enum per module.
- **No direct printing:** `print_stdout` and `print_stderr` are denied. Log through `tracing`; the
  version output is an explicit `writeln!` to stdout.
- **Exhaustive matches:** `wildcard_enum_match_arm` is denied: a match on an enum names every
  variant.
- **Descriptive names:** `min_ident_chars` refuses single-letter names except `x` and `y`. Prefer
  `index`, `state`, `timezone`, `client_id`.
- **Item order:** public items before private ones within an `impl`.
- **Tests:** unit tests sit in a `#[cfg(test)] mod tests` beside the code (or a `tests.rs` in the
  module directory). Timers are driven by the paused tokio clock (`#[tokio::test(start_paused =
  true)]`), not by sleeping. A test ported from Go carries a doc comment naming the Go function it
  replaces (``/// Go: `TestJobFiresOnceThenReschedules` ``).

## Conventions worth knowing

- **Clock discipline:** `clippy.toml` bans the wall-clock reads (`disallowed-methods`) and
  `clock::SystemClock` (`disallowed-types`). Scheduling and window code reads the time from the
  injected `src/clock` clock (rust-common's `clock`, re-exported without `SystemClock`), so the
  tests can drive it, through `run::Options::clock`; only the production wiring in `src/run`
  (`#[expect(clippy::disallowed_types, reason = "...")]` on its `use`) and the debug weather
  simulation (`#[expect(clippy::disallowed_methods, reason = "...")]`) read the wall clock.
- **No child process:** `clippy.toml` also bans `std::process::Command::new` and
  `tokio::process::Command::new`: the controller spawns nothing. Only a test or meta-test that runs
  a program (the built controller, `make`) carries an
  `#[expect(clippy::disallowed_methods, reason = "...")]` for it.
- **Daylight saving:** every "local date and wall time to instant" conversion goes through
  `clock::resolve_local` (a gap moves forward by its length, a fold takes the earlier instant). No
  other module calls jiff's disambiguation directly.
- **Version strings:** `src/version.rs` reads the `AWTRIX_CONTROLLER_VERSION`, `_COMMIT` and `_DATE`
  stamps at compile time (their defaults: [README](README.md#how-to-build)); an empty stamp stays
  empty. The date is always the commit's, never the clock's, so a rebuild gives the same bytes.
  Every stamped build sets all three: `make rust-dist` and `make rust-run`,
  `make rust-release-binaries` and the Dockerfile's build stage, whose arguments also fill the image
  labels. `make rust-build` is unstamped on purpose, as the tests are (the Makefile says why).
- Every Rust and shell file, the Dockerfile, the Makefile and the repo-local `.mk` fragments carry
  the MIT license header, with the year of the file's first commit (copy it from a file of the same
  kind). The `check-license-headers` pre-commit hook checks the header but not the year.
- A new `#[expect]`, `# shellcheck disable=` or `# droast ignore=` explains why the fix does not
  apply here, not which rule fired (droast also refuses one without a `reason="..."`).

## GitHub conventions

- **Jobs:** every job with steps of its own sets `timeout-minutes` (a composite action cannot time
  out its own steps, and a job that calls a reusable workflow cannot set it). Every checkout sets
  `persist-credentials: false`, the release's too: its tag push passes the token to that one
  `git push`. Only the `release` job, in the `release` environment, may write packages or
  attestations or hold `id-token`. The only write permissions outside it are the reviewdog jobs'
  `pull-requests`, the warm-up's `actions`, and the `contents` and `pull-requests` of
  `ai-review.yaml`'s `resolve` job, which holds no secret; the scheduled scan's `ignorefile` job
  writes with a GitHub App token.
- **No gate passes on nothing, and only `changes` decides a skip**, apart from
  `conventional-commits`, which runs on pull requests only. The decision fails closed
  ([Required checks](docs/release.md#required-checks)) and `ci_gates.rs` checks the wiring. What no
  test can judge: a path given a `none` rule in `.github/ci-changes.rules` must be one no build,
  test or image job reads. A new top-level file needs a rule. A new `ci.yaml` gate joins
  `ci-result`'s `needs` and the `jobs` it passes the action together.
- **Concurrency:** a pull request's CI runs share a group and the newer one cancels the older; every
  other CI run gets a group of its own (`${{ github.run_id }}`), because GitHub keeps one pending
  run per group and the release gate needs CI on the exact commit. A warm-up uses
  `<name>-${{ github.ref }}`, never a static group. A dispatched release and a push that merges a
  Dependabot pull request share the one `release` group; no run of `release.yaml` is cancelled once
  it started.
- **Caches:** the default branch is the only writer, because every pull request can restore its
  caches and the default branch cannot restore a pull request's. The pre-commit cache is saved only
  by `pre-commit-warmup.yaml`; CI only restores it, under the same key, with the same exact Python.
  A `Swatinem/rust-cache` is saved on `main` only, by one writer per `shared-key`, never with a
  `key` beside it; the release's `build` job writes its own, and no image build uses a layer cache
  ([What the workflows trust](docs/release.md#what-the-workflows-trust)).
- **pre-commit** has one version: the one `ci.yaml` installs has to equal the default of the pinned
  warm-up workflow (`pre_commit_version`) and of the pinned `gha-pre-commit-reviewdog-actions`
  (`pre-commit-version`), which no job here sets. No test checks it.
- **Release:** [`docs/release.md`](docs/release.md) is the contract. The `build` job compiles the
  binaries with `contents: read` and no secret; the `release` job, the only one that can publish,
  takes them by sha256 and runs no cargo, zig or make. svu is installed only when no version is
  given, so a version entered by hand releases even when GitHub's release downloads fail. Trivy is
  never pinned. A merged Dependabot pull request with a `fix(deps)` commit can release a patch on
  its own ([Dependabot releases](docs/release.md#dependabot-releases)).
- **Dependabot:** monthly, `cooldown: default-days: 7`, labels `dependencies` and `ci`, one group
  per ecosystem. What ships uses `fix(deps)`: the production crates and the runtime base's tag. The
  development crates, in a group of their own, GitHub Actions and pre-commit use `chore(deps)`.
- **Issue and pull request templates:** keep the Step 1/2/3 structure of template-default, with
  this repository's project name, version command, environment block, snippet language and extra
  checkboxes. The pull request checklist always keeps the Conventional Commits and
  validation-matrix items.

## Project skills

Skills live in `.agents/skills/` (symlinked as `.claude/skills`). Load them before the work, not
after review:

- `adversarial-review` — for any review request ("review my diff", "is this ready to merge").

## Pull request reviews

[ai-code-review](https://github.com/leinardi/ai-code-review) reviews every pull request with Claude
(`.github/workflows/ai-review.yaml`, settings in `.ai-code-review.yaml`; the versions on `main`
count). The App `leinardi-ai-review-public` posts the results. It replaces CodeRabbit: do not comment
`@coderabbitai` any more.

- **It starts by itself** when a pull request is opened, marked ready or pushed to. Comment `/review`,
  with nothing else in the comment, to get a review again or after a failed one. Every review uses the
  maintainer's Claude plan, so push finished work, not every small step.
- **One comment is the summary**, edited after each round: the result, the open findings and a prompt
  with all of them. New findings on the diff also get inline comments. Older reviews are hidden.
- **Check each finding against the code.** Fix it, or answer in its conversation why it does not hold:
  the next round reads the answer. Conversations about fixed findings are resolved automatically.
- **The required check `ai-code-review (main)`** is green when nothing blocks the merge, yellow while
  there is no result, and red for blocking findings or a failed review; its text gives the reason.
- **Approvals:** the App approves the maintainer's pull requests when nothing blocks them. It never
  approves those of bots, such as Dependabot, or from forks: they get the comment, the check and,
  where something blocks, a request for changes, and the maintainer decides. A fork's pull request
  needs a `/review` from the maintainer for each commit.
- A push makes the approval outdated, and a pull request has to be up to date with `main`: update it
  once, right before the merge.

## Commit messages

All commits MUST be Conventional Commits 1.0.0 **with a scope**:
`<type>(<scope>)[!]: <description>`, optional blank-line body and footers. Enforced by the
`conventional-pre-commit` `commit-msg` hook (`--force-scope`) and by the `conventional-commits` CI
job. Types: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`, `ci`, `chore`, `style`,
`revert`. Breaking changes use `!` before `:` or a `BREAKING CHANGE:` footer. Release notes are not
built from these messages: `gh release create --generate-notes` lists the merged pull requests by
title. Examples: `fix(scheduler): skip a missed run after a clock jump`,
`feat(weather): add a wind overlay`.

Release versions are derived by `svu` from the commits since the last tag, so a wrong type ships a
wrong version:

| Release | Commit | Example |
| --- | --- | --- |
| major | any type with `!` before the colon, or a `BREAKING CHANGE:` footer | `feat(config)!: rename the energy_saving keys` |
| minor | `feat` | `feat(weather): add a wind overlay` |
| patch | `fix` | `fix(scheduler): skip a missed run after a clock jump` |
| none | everything else: `perf`, `refactor`, `build`, `ci`, `chore`, `docs`, `style`, `test`, `revert` | `perf(broker): ...` |

The highest bump among the commits wins; with only "none" commits since the last tag, a release with
no version fails with "nothing to bump".

**Pick the type by whether the change should ship, not by what kind of change it is.** Anything that
changes the shipped binary or image and that users should receive is `fix` (or `feat`), even when it
is a performance improvement, a refactor or a revert. Use `perf`, `refactor`, `style` and `revert`
only when the commit is deliberately not meant to trigger a release on its own. A `revert` of a
shipped `feat` or `fix` is itself a `fix`. `svu` matches `feat`/`fix` anywhere in the subject (e.g.
`prefix:` counts as `fix:`), so avoid a word ending in `feat` or `fix` directly before a colon in
other subjects. PRs land as merge commits, so every commit counts, not just the PR title. See
[`docs/release.md`](docs/release.md).
