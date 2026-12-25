# Image, release and CI

Read this with [the skill](../SKILL.md) when a change touches the workflows, the image, the scripts,
the make files, a pin or gate configuration, the meta-tests or `docs/release.md`. Each point is an
invariant: breaking it is a finding.

## Image

- The image (`deployments/docker/Dockerfile`) pins every base by tag (not by digest: dhi.io
  republishes its tags with security fixes), pins the `# syntax` frontend by digest, carries the
  seven OCI labels `droast.toml` requires, and runs on `dhi.io/static`, relying on its non-root
  default user (there is no explicit `USER`). The build stage cross-compiles a static musl binary
  with cargo-zigbuild, and every download in it (zig, `rust-std`) is checked against a sha256.
  Adding root, a shell or a package manager to the base stage, a base on `latest` or with no tag, a
  digest pin on a dhi.io base (they are tag-only on purpose: dhi.io rebuilds too often), or an
  unchecked download, is a finding. `meta/tests/dockerfiles.rs` and `check-pinned-bases` guard the
  pins and the downloads, the image test's full tier the non-root user; nothing guards against a
  shell or a package manager. The `prebuilt` target must COPY the release asset unchanged, so the
  image binary stays byte-identical to it (`scripts/image-test.sh` checks the sha256).

## Release

- `docs/release.md` is the release contract: the `guard` job refuses any ref but `main`; the mode
  comes from fail-closed lookups (only "not found" reads as absent); the image is built once, from
  the binaries the `build` job built (or the published ones `release-mode` verified), smoke-tested
  and scanned by digest, copied with `skopeo copy --all --preserve-digests`, attested and signed
  before it is tagged `:<version>`. The release runs no test suite of its own: it gates on CI of the
  exact commit (`require-ci-green`), so a change that weakens CI's `image` or `rust` job weakens the
  release. The `audit` job runs alongside the build, and `require-job-success` waits for it before
  the last look at the remote's tags and the first step that publishes: a publishing step or the tag
  gate moved above that wait, or the wait made conditional, is a finding. Trivy exceptions live only
  in `.trivyignore.yaml`, with a statement and an `expired_at`.
- The binaries are compiled only in the release's `build` job, with `contents: read`, no `release`
  environment, no secret and no registry login, and a cache only that job writes. The `release` job
  compiles nothing (no cargo, zig, npm or make, no image target but `prebuilt`) and restores no
  Actions cache, since any job on `main` can write one: `setup-qemu-action` and
  `setup-buildx-action` restore one unless `cache-image` and `cache-binary` are `false`. Anything
  that gives the first access, or the second a build, is **critical** (`meta/tests/release.rs`).
- The `release` job takes a built binary only from a `build` that succeeded, by the attempt that
  built it and the sha256 it recorded, and only for a platform `release-mode` asks to rebuild: a
  published binary wins. Its condition names no result of `build`, so a recovery that rebuilds
  nothing survives a failed one. Every job after the skippable `dependabot` job writes out its
  condition, since the implicit `success()` is false on a dispatch.

## CI and permissions

- Only gh-composite-actions' `ci-changes` decides that a CI job may skip (`ci.yaml`'s `changes`
  job), from the merge commit the run checked out and the base's `.github/ci-changes.rules`, and it
  fails closed: a path no rule matches, a diff it cannot establish, a change of the rules
  themselves, or a missing or malformed decision runs everything. Its `ci-result` accepts a skip
  only on an explicit, lowercase `false`, and only with a result for every expected job. A push
  skips only the advisory `audit`, which the release's own `audit` job runs, and
  `conventional-commits`. A skip decided anywhere else, a condition that skips on a missing
  decision, or a path under a `none` rule that code, tests or the image read, is a finding.
- Every workflow starts at `permissions: contents: read`; actions are pinned to a full commit SHA.
  The one exception to the pin is `ai-review.yaml`: it calls ai-code-review's reusable workflows at
  `@v1` on `pull_request_target`, and its `resolve` job writes contents and pull requests outside
  the `release` environment. That covers only this file calling those two workflows, with no step
  that checks out or runs code of the pull request.
