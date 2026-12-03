# Pipeline hardening: who can release, and where tokens reach

- RFC: 0049
- Status: done
- Milestone: none
- Spec: [`spec/security.md`](../spec/security.md), "Attackers", "Entry
  points and guards", "Accepted risks", "Findings"; `readme.md`,
  "Release"; builds on RFC 0020 (pipelines) and RFC 0037 (dependency
  advisories)

## Summary

A review of the pipelines and the dependency supply chain found two
medium and six low findings. The workflow files are sound, but the
repository settings around them are not: any `v*` tag on any commit
releases and publishes to crates.io without a review, and the crates.io
token reaches the build-time code of every dependency. This RFC moves the
publish step off compiled code, releases only commits of `main`, gives
secrets only to the step that needs them, adds a check script that keeps
the workflow files that way, and lists the repository settings that close
the rest, with a read-only script that checks them.

## Motivation

The review (2026-12-03) read `.github/workflows/`, `.gitlab-ci.yml`,
`ci/*.sh`, `Cargo.toml`, `Cargo.lock`, `deny.toml` and the GitHub
settings of `smolkov/codeagent` (read-only, through `gh api`).

| No. | Severity | Finding | Place |
|-----|----------|---------|-------|
| 1 | medium | Any `v*` tag on any commit releases: attested binaries, a GitHub release and, with `CRATES_IO=true` (set), a crates.io version. There are no rulesets (no tag protection), `main` has no branch protection, and the `crates-io` environment has no reviewer, no branch or tag rule, and lets admins bypass it. Whoever holds the owner's push credentials (the SSH key or the `gh` token of a development machine, a stolen token, a coding agent allowed `git push`) publishes unreviewed code. `gh release create --verify-tag` checks only that the tag exists. | `release.yml`; settings |
| 2 | medium | `cargo publish` builds the crate again before it uploads, with `CARGO_REGISTRY_TOKEN` in the environment. Build scripts and procedural macros see it: a `build.rs` of a throwaway crate read the token during `cargo package` (verified). About 62 dependencies have a build script and 26 are procedural macros. A malicious update of one could take the short-lived token and publish a `codeagent` version that matches no tag and no attestation: more than the accepted risk "build-time code runs in CI". | `release.yml`, job `publish` |
| 3 | low | The live tests' `ANTHROPIC_API_KEY` is in the job's environment while all dependencies compile, so their build-time code can read it. Dormant: no such secret is set yet. | `ci.yml` `live`; `.gitlab-ci.yml` `live` |
| 4 | low | The `live` environment does not exist; GitHub creates it on the first run without protection, and `workflow_dispatch` runs the job from any branch. | `ci.yml`; settings |
| 5 | low | The workflows pin every action by commit, but nothing enforces it: the repository allows all actions with `sha_pinning_required: false`, and no check fails on an unpinned `uses:`. | settings; `ci/` |
| 6 | low | `actions/checkout` keeps the job token in `.git/config`; in the release job that token can write the repository while the scripts of the tag run. | `release.yml` |
| 7 | low | GitLab release builds restore `target/` from the cache, which relies on GitLab keeping caches of protected refs apart; images are named by tag, and a GitLab release has no provenance. Only if the GitLab mirror is used. | `.gitlab-ci.yml` |
| 8 | low | Dependabot security alerts and security-update pull requests are off. The daily audit sees advisories; only the fix pull request is missing. | settings |

Checked and sound: `pull_request`, never `pull_request_target`; fork pull
requests get a read-only token and no secrets, and first-time contributors
need an approval; default workflow permissions `read`; no
attacker-controlled `${{ … }}` in `run:` (only static matrix values and a
boolean input; the tag name goes through the environment and
`ci/version.sh tag` checks it); actions pinned by commit and updated by
Dependabot; no cache in the release workflow, and pull request caches are
not restored on `main` or tags; the release waits for audit, check and
tests; artifacts move only within a run; Trusted Publishing, build
attestations, `cargo auditable`, reproducible archives; all 384 crates from
crates.io with checksums, no git or path dependencies, `deny.toml` refuses
other sources; `--locked` everywhere; no `build.rs` and no `.cargo/config`
in the project; toolchain, cargo tools and Zig pinned; `deb-test` runs in
throw-away containers and uploads nothing; secret scanning and push
protection on.

## Scope

In:

- The release and publish jobs of both pipelines, the live jobs, the
  checkout steps.
- A check of the workflow files in `ci/`, run by `ci/check.sh`.
- A read-only check of the GitHub settings, run by hand.
- The settings themselves, as a list in `readme.md`, "Release".
- `spec/security.md`.

Out:

- Vetting dependency updates (`cargo vet`): stays an accepted risk.
- Signing releases with a key of the maintainer: attestations are the
  provenance.
- Reproducible binaries.
- The code of `codeagent` itself.

## Design

### Publish without compiling

The `publish` job runs `cargo publish --locked --no-verify`. The packed
crate was already built and tested by `ci/crate.sh` in the `check` job of
the same release run (`cargo package --locked`, then `cargo test` in the
unpacked crate), so nothing is lost; while the token exists, no dependency
code runs. Finding 2.

### Release only commits of `main`

`ci/version.sh on-main COMMIT [BRANCH]` fails unless `COMMIT` is an
ancestor of `origin/BRANCH` (default `main`):
`git merge-base --is-ancestor`. The `version` job of `release.yml` checks
out with the history of `main` (`fetch-depth: 0`) and runs it with
`$GITHUB_SHA`; GitLab's `version` job runs it with `$CI_COMMIT_SHA` and
`$CI_DEFAULT_BRANCH`. Every later job needs `version`, so a tag elsewhere
builds and publishes nothing. Finding 1, the part the files can do; the
rest is settings (below).

### Secrets only in their step

The live jobs build first (`cargo test --locked --test live --no-run`)
without the key, then run the tests with the key set on that step only
(changed while building: see "Decisions"). Finding 3.

### Checkouts without the token

Every `actions/checkout` gets `persist-credentials: false`. No job pushes
with git; `gh release create` takes `GH_TOKEN` from its step. Finding 6.

### A check of the workflow files

`ci/workflows.sh` reads `.github/workflows/*.yml` and `.gitlab-ci.yml`
and fails, naming file and line, when:

- a `uses:` is not pinned by a 40-character commit (local `./` actions
  excepted);
- an `actions/checkout` step has no `persist-credentials: false`;
- `secrets.` appears in a job-level `env:` (only steps may carry them);
- `pull_request_target` or `workflow_run` appears;
- a `cargo publish` lacks `--no-verify`;
- a GitLab job that runs on tags (`.on_tags` or `$CI_COMMIT_TAG`) has a
  cache other than `cache: []`.

It is line-based POSIX `sh` and `awk`, like the other `ci/` scripts: the
workflow files are written in a fixed style, and the check is a guard
against a careless edit, not a YAML parser. `ci/check.sh` runs it, so the
pipelines and `AGENTS.md`'s checks before committing cover it. Findings 5,
6, 7 and the rules of 2 and 3.

### GitLab

The tag jobs (`build:x86_64` on tags, `build:aarch64`, `deb`) get
`cache: []`, so a release builds from scratch as on GitHub. The
`release-cli` and `rust` images are pinned by digest, with the tag in a
comment, and `ci/version.sh toolchain` checks the `rust` image's tag as
now **(proposal)**. If the mirror is no longer used, `.gitlab-ci.yml` is
removed instead (open question 3). Finding 7.

### Repository settings

Listed in `readme.md`, "Release", as a checklist, and checked by
`ci/settings.sh` (read-only `gh api` calls, run by hand; it needs a token
that can read the settings, which the pipeline's does not):

| Setting | Value | Finding |
|---------|-------|---------|
| Ruleset on tags `v*` | Only the maintainer may create, update or delete them. | 1 |
| Ruleset on `main` | No force pushes, no deletion; required checks `check`, `test`, `crate`, `audit` **(proposal: without required pull requests, so a single maintainer can still push)**. | 1 |
| Environment `crates-io` | Required reviewer: the maintainer; deployment rule: tags `v*`; admins cannot bypass. | 1 |
| Environment `live` | Created before the key; required reviewer; deployment rule: branch `main`. | 4 |
| Actions | SHA pinning required. | 5 |
| Dependabot | Security alerts and security updates on. | 8 |

A required reviewer is a step in the browser: neither a stolen push
credential nor a coding agent on the development machine can approve a
publish. `ci/settings.sh` prints one line per setting, `ok` or what
differs, and exits `1` if anything differs; it changes nothing.

### Threat model

`spec/security.md` gains the pipelines as an entry point: who may start a
release, which steps hold which token, and that no step compiles
dependency code while holding a publish token or a provider key. The
accepted risk "a crate update … its build-time code runs … in CI" gets the
condition "without secrets".

## Spec changes

- `spec/security.md`, "Entry points and guards": a row for the pipelines
  (tags, environments, tokens per step); the rows "Toolchain and CI
  tools" and "Released files" name `ci/workflows.sh` and the release from
  `main` only.
- `spec/security.md`, "Accepted risks": build-time code in CI runs without
  secrets.
- `spec/security.md`, "Findings": rows `0049` 1 to 8.
- `readme.md`, "Release": the settings checklist, `ci/settings.sh`, and
  that a tag must be on `main`.
- `readme.md`, the table of `ci/` scripts: `ci/workflows.sh`,
  `ci/settings.sh`.

## Implementation plan

1. **Publish without compiling, release only from `main`**
   - Status: done
   - Files: `.github/workflows/release.yml`, `.gitlab-ci.yml`,
     `ci/version.sh`, `tests/ci.sh`
   - Result: `cargo publish --no-verify`; a tag on a commit outside
     `main` fails the `version` job, and nothing is built. Findings 2, 1
     (files).
   - Tests: `tests/ci.sh` builds a throw-away git repository with `main`
     and a side branch: `ci/version.sh on-main` passes for a commit of
     `main` and fails for the side commit, with its message.

2. **Secrets in their step, checkouts without the token**
   - Status: done
   - Files: `.github/workflows/ci.yml`, `.github/workflows/release.yml`,
     `.gitlab-ci.yml`
   - Result: the live jobs compile without the key; every checkout has
     `persist-credentials: false`; GitLab tag jobs build without a cache.
     Findings 3, 6, 7.
   - Tests: the check of step 3 passes on the changed files.

3. **The check of the workflow files**
   - Status: done
   - Files: `ci/workflows.sh` (new), `ci/check.sh`, `tests/ci.sh`
   - Result: `ci/check.sh` fails on an unpinned action, a checkout that
     keeps the token, a secret in a job's environment,
     `pull_request_target`, a `cargo publish` that compiles, a cached tag
     job. Finding 5, and the rules of 2, 3, 6, 7 kept.
   - Tests: `tests/ci.sh` runs it on the real files (passes) and on one
     fixture per rule (each fails with file and line).

4. **Settings check and docs**
   - Status: done
   - Files: `ci/settings.sh` (new), `readme.md`, `spec/security.md`,
     `rfcs/readme.md`, `todo.md`, `CHANGELOG.md`
   - Result: the checklist in `readme.md`; `ci/settings.sh` reports what
     differs; the threat model and findings updated. The settings are
     changed by the maintainer (or, after a confirmation for each, through
     `gh api`). Findings 1, 4, 5, 8.
   - Tests: `tests/ci.sh` runs `ci/settings.sh` against recorded answers
     (`CODEAGENT_GH` points to a stub that prints them): all set → `ok`,
     exit `0`; tag ruleset missing → named, exit `1`. Then
     `ci/settings.sh` against the real repository, by hand, shows every
     line `ok`.

## Alternatives

- **Publish from a separate workflow started by hand.** A second trigger
  next to the tag; the required reviewer on `crates-io` gives the same
  human step with less to maintain.
- **A long-lived crates.io token in a secret.** Worse than Trusted
  Publishing: it outlives the run.
- **Build in one job, publish the `.crate` file in another.** `cargo
  publish` has no option to upload a given `.crate` file; `--no-verify`
  in a job that builds nothing gives the same separation.
- **Parse YAML in the check.** Would need a tool or a crate in CI;
  the files are small and written in one style, so lines are enough.
- **`cargo vet`.** Still more than one maintainer can keep up; see the
  accepted risk.

## Decisions

Built with the proposed answers (2026-12-03):

1. `crates-io` gets a required reviewer.
2. The ruleset on `main` requires the checks, blocks force pushes and
   deletion, and requires no pull requests.
3. The GitLab mirror stays, hardened.
4. The settings are changed by hand from the checklist in `readme.md`,
   "Release"; `ci/settings.sh` checks them. Findings 1 (the settings
   part), 4 and 8 stay open in `spec/security.md` until they are set.
5. The GitLab images keep their tags.

Changed while building:

- The live tests do not run `cargo test` a second time with the key: a
  build script may ask cargo to rerun when a variable changes
  (`rerun-if-env-changed`) and would then see the key. `ci/live.sh build`
  builds with the provider keys unset and records the test binary;
  `ci/live.sh run` runs that binary without cargo. The same script serves
  GitLab, so no renamed variable is needed there.
- GitLab's `build:x86_64` runs without a cache on every pipeline, not only
  on tags: GitLab cannot change a job's cache by its rules, and the check
  is simpler as "a job with artifacts has no cache".
- `ci/version.sh on-main` takes `CODEAGENT_REPO` for its tests, since the
  `ci/` scripts change into the project's root.
