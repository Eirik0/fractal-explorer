"""Unit tests for `tools.ci.permissions` least-privilege workflow auditing."""

from pathlib import Path

from tools.ci import permissions


def test_audit_workflow_permissions_enforces_least_privilege_and_blocks_bypasses(
  tmp_path: Path,
) -> None:
  bad_cases = (
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      contents: read\n"
        "    steps:\n      - uses: actions/configure-pages@deadbeef\n"
      ),
      "configure-pages",
    ),
    (
      (
        "permissions: {}\njobs:\n  d:\n    permissions:\n      pages: write\n"
        "    steps:\n      - uses: actions/deploy-pages@deadbeef\n"
      ),
      "deploy-pages",
    ),
    (
      "permissions: {}\njobs:\n  b:\n    permissions: write-all\n    steps:\n      - run: echo\n",
      "write-all",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions: { contents: write }\n"
        "    steps:\n      - run: echo\n"
      ),
      "non-block permissions",
    ),
    (
      ("permissions:\n  contents: write # sneaky\njobs:\n  b:\n    steps:\n      - run: echo\n"),
      "top-level: unexpected contents: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      contents: write # sneaky\n"
        "    steps:\n      - run: echo\n"
      ),
      "unexpected contents: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      attestations: write\n"
        "    steps:\n      - run: echo\n"
      ),
      "unexpected attestations: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      packages: write\n"
        "    steps:\n      - run: echo\n"
      ),
      "unexpected packages: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  # Section:\n  ok:\n    permissions:\n      contents: read\n"
        "    steps:\n      - run: echo\n  bad: # notify\n    permissions: write-all\n"
        "    steps:\n      - run: echo\n"
      ),
      "bad: disallowed or non-block permissions value 'write-all'",
    ),
  )
  for sample, expected in bad_cases:
    errors = permissions.audit_workflow_permissions(sample)
    assert any(expected in error for error in errors), (expected, errors)

  workflows_dir = tmp_path / ".github" / "workflows"
  workflows_dir.mkdir(parents=True)
  (workflows_dir / "deploy.yml").write_text(
    "permissions: {}\njobs:\n  d:\n    permissions: write-all\n    steps:\n      - run: echo\n",
    encoding="utf-8",
  )
  error = permissions.audit_repo_workflows(tmp_path)
  assert error is not None
  assert "deploy.yml" in error
  assert "write-all" in error
