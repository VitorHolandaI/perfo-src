# Workflows

What runs in CI for `perfo-src`, and what each one protects.

## On every push and pull request

- `ci.yml` — `test-lint`: `cargo fmt --check`, `cargo clippy -D warnings` and
  the full test suite. Required to merge into `main`.
- `quality.yml` — `analyze`: runs `rustqual` twice. Once comparing against
  `.github/rustqual-baseline.json` to refuse a score regression, once to refuse
  orphan `qual:allow` markers. An orphan both strands itself and silently
  unprotects the function it used to sit above, so it is a hard failure rather
  than a warning. Required to merge into `main`.
- `security.yml` — `audit`: `cargo audit` for RustSec advisories and
  `cargo deny check` for licences and bans. Required to merge into `main`.
- `dependencies.yml` — the dependency inventory, plus `dependency-review` on
  pull requests only.

## On a schedule

`security.yml` on Mondays at 06:00 UTC and `dependencies.yml` at 04:17. These
catch what changes outside the code: a new advisory, a yanked crate, an action
that moved.

A scheduled run has no pull request to show a red check on. Both call
`scheduled-failure-issue.yml` on failure, which opens an issue, or comments on
the existing one so a weekly cron does not file the same issue every Monday.
Without it the failure sits in the Actions tab unread: `RUSTSEC-2026-0649` was
reported by the Monday run on 2026-12-07, again on 2026-12-15, and was only
acted on nine days later when an unrelated pull request showed the same
failure.

## On a release

`release.yml` runs on a push to `main` that touches `src/**`, `Cargo.toml`,
`Cargo.lock`, `*.qml`, `manifest.json` or a workflow. It builds the static
musl binary, generates `bundle.json` from the published file set, verifies the
runtime tree against those digests before anything is tagged, then commits and
tags the tree in `VitorHolandaI/perfo` and publishes the GitHub release with a
build attestation. The version comes from `Cargo.toml`; the run fails early if
that tag already exists downstream.

`verify-release.yml` is manual: it re-checks a published version against its
attestation.
