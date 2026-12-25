---
name: git-workflow
description: >-
  Upstream origin/main branch sync, branch-per-PR creation, upfront 5-point seam and roadmap check,
  atomic just-check-green commit decomposition, PreToolUse git-hygiene guardrails, local
  --fixup/--autosquash commit hygiene, review_map handoff briefing, and repo-agnostic PR creation.
  Use before starting code edits, when splitting multi-step work into commits, when folding review
  fixes, or when pushing and opening a PR.
---

# Git Branching, Atomic Commits, & Pull Request Workflow

This skill defines OS- and repository-agnostic Git hygiene so every PR is an easy-to-review chain of
small, `just check`-green commits synced cleanly against upstream `origin/main`.

## 1. Sync `main` & Branch Before Editing Code

- Never commit directly on `main` (GitHub branch protection blocks direct pushes, and
  `.agents/hooks.json` runs `.agents/skills/git-workflow/scripts/git_guard.py` to hard-block
  `git commit` on symbolic `main` and dirty `git switch -c` / `git checkout -b`).

- Before editing files, inspect local and remote state (run commands sequentially and stop on any
  non-zero exit):

  ```sh
  git status -sb
  git fetch --prune origin
  git branch -vv
  ```

- **On `main` or an already-merged branch with a clean tree**—recognized by
  `[origin/<branch>: gone]` in `git branch -vv` (including multi-commit squash merges once GitHub
  deletes the head branch), `git merge-base --is-ancestor HEAD origin/main` (merge/fast-forward), or
  `git cherry origin/main HEAD` having zero `+` lines (rebased or single-commit squash-merged
  branch):

  ```sh
  git switch main
  git merge --ff-only origin/main
  git switch -c <kebab-slug>
  ```

- **On an active unmerged feature branch:** Continue on it only when the request continues that
  branch's topic. If starting a new topic with local-only commits, if the working tree has
  uncommitted edits, or if `git fetch` / `--ff-only` fails, stop and ask the user first.

- **Version & push boundaries:** Root `Cargo.toml` `[workspace.package].version` tracks the active
  `docs/plans/roadmap.md` phase (`"0.N.0"`): bump it to `"0.N.0"` (refreshing `Cargo.lock`) on the
  **first PR of `Phase N`**, and leave it unchanged across subsequent PRs within that phase so CI
  stamps `v0.N.0`, `v0.N.1`, `v0.N.2`, … only when files matching `project.toml` `[release]`
  `trigger_targets`/`trigger_paths` changed (skipping `S0`/`S2`-only merges). Independent
  `[[release.subprojects]]` manifests (such as `tools/tarski/Cargo.toml`) likewise keep `PATCH == 0`
  so `release.yaml`'s `tag-subprojects` job stamps `<tag_prefix>X.Y.Z` Git tags without creating a
  GitHub Release; never bump `PATCH` manually or add `"version"` to root/workspace UI `package.json`
  files. **Never run `git push` or open a PR unless explicitly asked in the current turn**—prior
  pushes, upstream tracking, or an already-open PR never grant standing permission to push
  subsequent commits.

## 2. Decompose Multi-Step Work Along Valid Atomic Seams

Every commit in a branch must independently pass `just fix` and `just check` across the entire Cargo
workspace (`crates/**`) and frontend (plus `just check-deep` before committing changes touching
atomics, `unsafe` SIMD/FFI dispatch, or numerical kernels, and mandatory local Tier-3 diff-scoped
`just check-mutants` (or `just check-mutants-tarski` for `tools/tarski/`-only changes) **before**
Round-1 `review-loop` on branches modifying non-trivial numerical, concurrency, kernel,
wire-validation, or verifier logic under `crates/` or `tools/tarski/crates/`). Write self-contained
commit subjects and bodies explaining what changed and why in standalone technical terms for
`git log` and `git blame`—never reference ephemeral roadmap phases (`Phase 1`, `Phase 2a`),
checklist step IDs, or temporary planning artifacts. Under `-D warnings`, never commit uncalled
`dead_code` scaffolding or half-wired Rust/TS protocol changes.

Split multi-step projects strictly along three valid seams:

1. **Behavior-preserving preparatory refactor:** Extract, move, or reorganize live code with
   existing callers before adding the new feature.
2. **Self-contained tooling/linter/CI slice:** Rule/script + config wiring + codebase compliance +
   unit tests in one commit.
3. **Minimal end-to-end vertical slice first:** Wire contract + backend + minimal UI/worker
   handling + tests in one commit, layering secondary capabilities or UX polish in follow-up
   commits.

### Upfront 5-Point Seam & Trajectory Gate (Multi-Commit / Cross-Boundary Work)

Before aligning on upfront design choices (following `.agents/skills/socratic-qa/SKILL.md`,
including its gated 1-agent **Blind Challenger** on structurally significant plans or forks) or
editing code on multi-commit or cross-boundary work, verify these five checks:

1. **Cohesion & production-module PR cap:** Propose splitting into stacked PRs whenever a plan
   exceeds `~20–25` non-generated production modules (excluding co-located `*_test.*` siblings and
   generated contract/CI files), spans multiple unrelated architectural subsystems, or mixes bulk
   codebase sweeps with new runtime logic.
2. **Pure move / rename Commit 1:** Isolate `>= 5` file moves or renames into a dedicated
   `0`-behavior-delta Commit 1 (`just check`-green) before mutating moved modules.
3. **Two-phase roadmap & workflow check:** Read both the active `Phase N` and the next `Phase N+1`
   of `docs/plans/roadmap.md` (keeping runtime-agnostic orchestration out of host crates needed by
   `Phase N+1`) and inspect all `.github/workflows/*.yaml` triggers when modifying CI or release
   pipelines.
4. **Preview external CLI generators:** Inspect or dry-run external generators
   (`gh release create --generate-notes`, templates, bundlers) before layering custom wrappers
   around them.
5. **Monotonic decision ledger:** Record explicit user alignment choices (settled in Phase 1
   dialogue or Phase 2 `ask_question` per `.agents/skills/socratic-qa/SKILL.md`) as
   `"Chosen: X (Rejected: Y — do not re-propose Y)"` for `review-loop` `approved_decisions`.

### Interactive Pivot Discipline

- Iterate freely in the working tree while refining a **single** concern (avoid committing rejected
  UX experiments).
- Seal verified working-tree work into a commit **before** modifying files for any new distinct step
  or refactor.

## 3. Folding Review & User Feedback Into Commits

After `just fix`, `just check`, and `review-loop` (when triggered) pass, seal verified changes into
local atomic commits and **stop locally** (never auto-pushing) so the user can inspect the commit
chain and give feedback first.

- **Local-only commits:**
  - **Tip-commit files only:** Run `git commit --amend` (`--no-edit` unless updating the message)
    after `just fix` and `just check`.

  - **Earlier commit(s):** Stage fixes per owning commit and fold them in via Git's portable `-c`
    flag (works identically across Windows, macOS, and Linux without mutating shell environment
    variables):

    ```sh
    git commit --fixup=<target-sha>
    git -c sequence.editor=true rebase -i --autosquash origin/main
    ```

    Re-run `just check` after rebasing to verify the final tree (and verify rewritten commits when
    fixes span code dependencies).
- **Branch with already-pushed commits / an open PR:** Keep edits local (never auto-push). When
  incorporating feedback, ask whether the user prefers **folding into the owning commit(s)** (pushed
  later via `git push --force-with-lease` once asked to push) or **appending a separate follow-up
  commit**.
- **Compounding routing & 2-stage roadmap pruning (before local stop):** Route reusable lessons
  deterministically per `.agents/skills/socratic-qa/SKILL.md` (drop if already test/`S0`-enforced;
  inline `S1` invariants and `S1`-coupled domain skills / `.agents/review_overlay.md` in the active
  PR; auto-queue `S0` and portable `S2` items into `## Next S0 / S2 Maintenance PR` above active
  `## Phase N` in `docs/plans/roadmap.md`, strictly omitted when empty). Keep
  `docs/plans/roadmap.md` compact via 2-stage pruning: collapse each completed sub-PR to `1` `[x]`
  line (relocating deferrals to their target phase), and merge all sub-phases of a completed integer
  `Phase N` into `1` `[x]` line under `## Completed Phases`.
- **Human `review_map` handoff briefing:** When stopping locally after `review-loop`, present a
  concise architectural handoff summary in chat from `"review_map"` (`reading_order`,
  `commit_seam_ledger`, `parity_and_governance`, `architectural_notes`); write a standalone
  `pr_<slug>_diff_walkthrough.md` artifact only when explicitly requested by the user.

## 4. Pushing & Opening Pull Requests

- **Explicit per-turn push gate:** Run `git push` or `open_pr.py` **only** when the user explicitly
  asks to push in that turn.
- **Updating an already-open PR (when asked to push):** Run `git push` (or
  `git push --force-with-lease` when commits were amended or rebased per user preference)—never open
  a duplicate PR.
- **Merge-commit model & PR titles:** Pull requests merge into `main` via **GitHub Merge Commits**
  (preserving atomic per-commit history for `tools/ci/release/cli.py` `[#PR]` release notes and
  `.git-blame-ignore-revs`). Write concise, user-facing release-note PR titles describing the change
  itself (keep roadmap or plan labels in the branch slug or PR body).
- **PR description structure:** Write a high-signal Markdown description for the PR body (avoiding
  file-by-file narration of `git diff`, and keeping `## Summary` / `## Verification` Markdown
  headings in the PR description rather than inside Git commit bodies):
  - `## Summary`: 1–4 bullets stating **why** the change exists (problem/goal), key architectural or
    invariant choices, and any deliberate trade-offs.
  - `## Verification`: Concrete evidence (`just check`, `just check-deep`, specific new/updated unit
    or regression tests, `just check-embed` / release builds, or manual UI verification when
    relevant).
- **Opening a new PR (OS- and repo-agnostic):**
  1. Push the branch with upstream tracking first:

     ```sh
     git push -u origin HEAD
     ```

  2. Write the Markdown description to a temporary UTF-8 file outside the repository (e.g.,
     `<scratch>/pr_body.md` via `write_file`) so backticks, quotes, and Unicode never pass through
     shell pipes or OS-specific quoting.

  3. Run `.agents/skills/git-workflow/scripts/open_pr.py` via `uv run --locked`:

     ```sh
     uv run --locked python .agents/skills/git-workflow/scripts/open_pr.py \
       --title "<concise title>" \
       --body-file "<path/to/pr_body.md>"
     ```

     Pass `--base <branch>` when targeting a non-default base branch. `open_pr.py` verifies `HEAD`
     matches `origin/<branch>`, derives `<host>/<owner>/<repo>` and `<base>` dynamically from Git
     metadata, creates the PR via `gh` when authenticated (or reports any existing same-repository
     open PR idempotently), and otherwise emits a short `?expand=1&title=...` compare URL (never
     encoding `body=` into the query string). Whenever `open_pr.py` falls back to a compare URL,
     present the clickable short URL, PR title, and the full Markdown PR description in a fenced
     code block in chat for easy copy-paste.
