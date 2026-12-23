use std::collections::BTreeSet;
use std::fs;

use super::{
  ConstantFileInput,
  DigestRequest,
  FilePairInput,
  RoadmapFileInput,
  evaluate_digest,
  run_digest_json,
};

const SAMPLE_ROADMAP: &str = "\
# Roadmap

## Phase 1 — Done
- [x] Shipped

## Phase 2 — Active
### Phase 2a — Done
- [x] Workspace
  detail
### Phase 2b — Active
- [ ] Split UI
";

#[test]
fn extracts_rust_and_ts_ast_signatures_imports_constants_governance_and_roadmaps() {
  let request = DigestRequest {
    file_pairs: vec![
      FilePairInput {
        path: "crates/app_state/src/wire.rs".to_owned(),
        role: "prod".to_owned(),
        base_text: "pub fn old_api() -> u32 { 1 }\n".to_owned(),
        target_text: "\
use app_core::Point;
#[expect(clippy::suboptimal_flops, reason = \"ok\")]
pub fn parse<'a>(&mut self, cb: impl FnMut(&'a Point) -> bool) -> bool { let _ = cb; true }
const FAKE: &str = \"#[expect(ignored_in_string_literal)]\";
"
        .to_owned(),
      },
      FilePairInput {
        path: "web-ui/src/api.ts".to_owned(),
        role: "prod".to_owned(),
        base_text: String::new(),
        target_text: "\
import { type Foo } from \"./foo.ts\";
export function send(x: Foo): void {}
// oxlint-disable-next-line typescript/no-unsafe-type-assertion -- narrow boundary
export const decode = (v: unknown): Foo => v as Foo;
"
        .to_owned(),
      },
      FilePairInput {
        path: ".cspell.json".to_owned(),
        role: "config".to_owned(),
        base_text: "{\n  \"version\": \"0.2\"\n}\n".to_owned(),
        target_text:
          "{\n  \"version\": \"0.2\",\n  \"ignorePaths\": [\".git\", \"Cargo.lock\"]\n}\n"
            .to_owned(),
      },
      FilePairInput {
        path: "tools/dictionaries/tooling-and-ci.txt".to_owned(),
        role: "config".to_owned(),
        base_text: "nextest\n".to_owned(),
        target_text: "nextest\ntombi\ntsx\n".to_owned(),
      },
    ],
    constant_files: vec![
      ConstantFileInput {
        path: "crates/app_state/src/wire.rs".to_owned(),
        text: "pub const MAX_COLOR_STEPS: u32 = 4096;\n".to_owned(),
      },
      ConstantFileInput {
        path: "web-ui/src/settings/color.settings.ts".to_owned(),
        text: "const MAX_COLOR_STEPS = 1000;\n".to_owned(),
      },
    ],
    roadmap_files: vec![RoadmapFileInput {
      heading_level: 2,
      heading_prefix: "Phase ".to_owned(),
      text: SAMPLE_ROADMAP.to_owned(),
    }],
    target_rev: String::new(),
    workspace_crates: BTreeSet::from(["app_core".to_owned()]),
  };

  let response = evaluate_digest(&request, &BTreeSet::new());
  assert_eq!(response.governance_delta.get("rust_expect"), Some(&1));
  assert_eq!(response.governance_delta.get("ts_boundary_suppressions"), Some(&1));
  assert_eq!(response.governance_delta.get("dictionary_entries"), Some(&2));
  assert!(
    response.signature_deltas.iter().any(|s| s.contains("[&mut self | lifetime | callback]"))
  );
  assert!(response.signature_deltas.iter().any(|s| s.contains("export function send")));
  assert!(response.added_imports.iter().any(|i| i.contains("use app_core::Point")));
  assert!(response.constants.iter().any(|c| c.rendered.contains("MAX_COLOR_STEPS = 4096")));
  assert!(response.constants.iter().any(|c| c.rendered.contains("MAX_COLOR_STEPS = 1000")));
  assert!(response.roadmap_horizon.contains("### Phase 2b — Active"));
  assert!(!response.roadmap_horizon.contains("Phase 2a"));
}

#[test]
fn extracts_python_ast_signatures_imports_constants_and_boundary_decoders() {
  let request = DigestRequest {
    file_pairs: vec![FilePairInput {
      path: "tools/ci/decoders.py".to_owned(),
      role: "prod".to_owned(),
      base_text: String::new(),
      target_text: "\
import json
def load_json(raw: str) -> object:
  return json.loads(raw)  # pyright: ignore[reportAny]
"
      .to_owned(),
    }],
    constant_files: vec![ConstantFileInput {
      path: "tools/ci/config.py".to_owned(),
      text: "MAX_JOB_TIMEOUT: int = 30\n".to_owned(),
    }],
    roadmap_files: Vec::new(),
    target_rev: String::new(),
    workspace_crates: BTreeSet::new(),
  };

  let allowed = BTreeSet::from([tarski_core::diagnostics::RepoPath::new("tools/ci/decoders.py")]);
  let response = evaluate_digest(&request, &allowed);
  assert_eq!(response.governance_delta.get("python_boundary_decoders"), Some(&1));
  assert!(
    response.signature_deltas.iter().any(|s| s.contains("def load_json(raw: str) -> object"))
  );
  assert!(response.added_imports.iter().any(|i| i.contains("import json")));
  assert!(response.constants.iter().any(|c| c.rendered.contains("MAX_JOB_TIMEOUT = 30")));
}

#[test]
fn surfaces_large_s1_prod_modules_in_digest_radar() {
  let temp = std::env::temp_dir().join(format!("tarski_digest_s1_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  fs::create_dir_all(temp.join("crates/app_state/src")).expect("mkdir");
  fs::create_dir_all(temp.join("tools/busy")).expect("mkdir tools");
  for i in 0..10 {
    fs::write(temp.join(format!("tools/busy/m_{i}.py")), "X = 1\n").expect("write mod");
  }
  fs::write(
    temp.join("project.toml"),
    "[topology]\nchecked_dir_roots = [\"tools\"]\n\n\
     [[targets]]\nid = \"state\"\nstratum = \"s1\"\npaths = [\"crates/app_state/**\"]\n\n\
     [[targets]]\nid = \"busy\"\nstratum = \"s0\"\npaths = [\"tools/**\"]\n",
  )
  .expect("write");
  let large_rust = "pub const A: u32 = 1;\n".repeat(504);
  let large_tool = "X = 1\n".repeat(605);
  let request_json = serde_json::json!({
    "file_pairs": [
      {
        "path": "crates/app_state/src/wire.rs",
        "role": "prod",
        "base_text": "",
        "target_text": large_rust,
      },
      {
        "path": "tools/busy/huge.py",
        "role": "prod",
        "base_text": "",
        "target_text": large_tool,
      }
    ]
  })
  .to_string();
  let raw_out = run_digest_json(&temp, &request_json, &BTreeSet::new()).expect("digest json");
  assert!(raw_out.contains("crates/app_state/src/wire.rs (504 lines)"), "{raw_out}");
  assert!(raw_out.contains("tools/busy/huge.py (605 lines)"), "{raw_out}");
  assert!(raw_out.contains("\"near_ceiling_dirs\":[\"tools/busy (11/12 stems)\"]"), "{raw_out}");

  let rev_repo = std::env::temp_dir().join(format!("tarski_digest_rev_{}", std::process::id()));
  drop(fs::remove_dir_all(&rev_repo));
  fs::create_dir_all(rev_repo.join("web-ui/src")).expect("mkdir rev");
  fs::write(
    rev_repo.join("project.toml"),
    "[[targets]]\nid = \"ui\"\nstratum = \"s1\"\npaths = [\"web-ui/**\"]\n",
  )
  .expect("write project.toml");
  let small_css = ".a { color: red; }\n".repeat(10);
  let large_css = ".a { color: red; }\n".repeat(505);
  fs::write(rev_repo.join("web-ui/src/style.css"), &large_css).expect("write commit css");
  for args in [
    vec!["init", "--template=", "-b", "main"],
    vec!["add", "."],
    vec!["-c", "user.name=T", "-c", "user.email=t@e.com", "commit", "--no-gpg-sign", "-m", "c1"],
  ] {
    drop(crate::repo_io::run_git_stdout(&rev_repo, &args).expect("git"));
  }
  let c1_sha = crate::repo_io::run_git_stdout(&rev_repo, &["rev-parse", "HEAD"])
    .expect("sha")
    .trim()
    .to_owned();
  fs::write(rev_repo.join("web-ui/src/style.css"), &small_css).expect("dirty worktree");
  let rev_request = serde_json::json!({ "target_rev": c1_sha }).to_string();
  let rev_out = run_digest_json(&rev_repo, &rev_request, &BTreeSet::new()).expect("rev digest");
  assert!(
    rev_out.contains("web-ui/src/style.css (505 lines)"),
    "target_rev digest must read committed revision rather than dirty worktree: {rev_out}"
  );
  let flag_request = serde_json::json!({ "target_rev": "--flag-injection" }).to_string();
  let flag_out = run_digest_json(&rev_repo, &flag_request, &BTreeSet::new()).expect("invalid rev");
  assert!(
    flag_out.contains("\"s1_large_prod_modules\":[]"),
    "flag-like target_rev must be rejected cleanly: {flag_out}"
  );
  drop(fs::remove_dir_all(&rev_repo));
  drop(fs::remove_dir_all(&temp));
}
