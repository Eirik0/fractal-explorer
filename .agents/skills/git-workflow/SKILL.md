---
name: git-workflow
description: >-
  Upstream origin/main branch sync, branch-per-PR creation, atomic make-check-green commit decomposition, pivot discipline, and
  local --fixup/--autosquash commit hygiene. Use before starting code edits, when splitting multi-step work into commits, or
  when folding end-of-branch review fixes into owning commits.
---

# Git Branching & Atomic Commit Workflow

This skill defines local Git hygiene for `fractal-explorer` so every PR is an easy-to-review chain of small, `make check`-green
commits synced cleanly against upstream `origin/main` (including post-merge CI version-bump commits).

## 1. Sync `main` & Branch Before Editing Code

- Never commit directly on `main` (enforced by `review-loop` static checks and GitHub branch protection).

- Before editing files, inspect local state:

  ```powershell
  git status -sb; git fetch --prune origin; git branch -vv
  ```

- **On `main` or an already-merged branch with a clean tree** (`git merge-base --is-ancestor HEAD origin/main` or
  `[origin/<branch>: gone]` after a squash-merged PR):

  ```powershell
  git switch main
  if ($LastExitCode -eq 0) { git merge --ff-only origin/main }
  if ($LastExitCode -eq 0) { git switch -c <kebab-slug> }
  ```

- **On an active unmerged feature branch:** Continue on it only when the request continues that branch's topic. If starting a
  new topic, if the working tree has uncommitted edits, or if `git fetch` / `--ff-only` fails, stop and ask the user first.

- **Version & PR boundaries:** Never bump manifest `version` fields manually (CI owns post-merge version bumps). Push and open
  PRs only when explicitly asked.

## 2. Decompose Multi-Step Work Along Valid Atomic Seams

Every commit in a branch must independently pass `make fix` and `make check`. Because `fractal_explorer` is a single binary
crate under `-D warnings`, never commit uncalled `dead_code` scaffolding or half-wired Rust/TS protocol changes.

Split multi-step projects strictly along three valid seams:

1. **Behavior-preserving preparatory refactor:** Extract, move, or reorganize live code with existing callers before adding the
   new feature.
2. **Self-contained tooling/linter/CI slice:** Rule/script + config wiring + codebase compliance + unit tests in one commit.
3. **Minimal end-to-end vertical slice first:** Wire contract + backend + minimal UI/worker handling + tests in one commit,
   layering secondary capabilities or UX polish in follow-up commits.

### Interactive Pivot Discipline

- Iterate freely in the working tree while refining a **single** concern (avoid committing rejected UX experiments).
- Seal verified working-tree work into a commit **before** modifying files for any new distinct step or refactor.

## 3. Sealing Local End-of-Branch Review Fixes

When holistic branch review (`base="origin/main..."`) finds valid fixes on a local-only branch:

- **Tip-commit files only:** Run `git commit --amend --no-edit` after `make fix` and `make check`.

- **Earlier commit(s):** Stage fixes per owning commit and fold them in cleanly without leaving trailing cleanup commits:

  ```powershell
  git commit --fixup=<target-sha>
  $env:GIT_SEQUENCE_EDITOR = "true"; git rebase -i --autosquash origin/main; Remove-Item Env:GIT_SEQUENCE_EDITOR
  ```

  Re-run `make check` after rebasing to verify the final tree (and verify rewritten commits when fixes span code dependencies).
