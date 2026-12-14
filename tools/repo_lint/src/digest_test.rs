use std::collections::BTreeSet;

use super::{ConstantFileInput, DigestRequest, FilePairInput, RoadmapFileInput, evaluate_digest};

#[test]
fn extracts_rust_and_ts_ast_signatures_imports_constants_governance_and_roadmaps() {
  let req = DigestRequest {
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
      text: "\
# Roadmap

## Phase 1 — Done
- [x] Shipped

## Phase 2 — Active
### Phase 2a — Done
- [x] Workspace
  detail
### Phase 2b — Active
- [ ] Split UI
"
      .to_owned(),
    }],
    workspace_crates: BTreeSet::from(["app_core".to_owned()]),
  };

  let resp = evaluate_digest(&req);
  assert_eq!(resp.governance_delta.get("rust_expect"), Some(&1));
  assert_eq!(resp.governance_delta.get("ts_boundary_suppressions"), Some(&1));
  assert!(resp.signature_deltas.iter().any(|s| s.contains("[&mut self | lifetime | callback]")));
  assert!(resp.signature_deltas.iter().any(|s| s.contains("export function send")));
  assert!(resp.added_imports.iter().any(|i| i.contains("use app_core::Point")));
  assert!(resp.constants.iter().any(|c| c.rendered.contains("MAX_COLOR_STEPS = 4096")));
  assert!(resp.constants.iter().any(|c| c.rendered.contains("MAX_COLOR_STEPS = 1000")));
  assert!(resp.roadmap_horizon.contains("### Phase 2b — Active"));
  assert!(!resp.roadmap_horizon.contains("Phase 2a"));
}
