use super::resolve_proof_links_in_file;
use crate::config::RepoLintConfig;
use crate::test_support::parse_txtar;
use crate::vfs::RepoVfs;

const LINKS_ARCHIVE: &str = r##"
-- docs/proofs/math_01_bounds.md --
# Math Proofs

## First Theorem

**Symbols:** `alpha` in `crates/core/src/lib.rs`.

Proof body.

## Exponential Zoom Invariance

**Symbols:** `zoom` in `crates/core/src/lib.rs`;
`Viewport::applyZoom` in `web-ui/src/viewport.ts`.

Proof body.
-- crates/core/src/lib.rs --
/// First function.
///
/// `proof-ref: math_01#first-theorem`
pub fn alpha() {}

pub fn zoom() {
  // proof-ref: math_01#exponential-zoom-invariance
  // proof-ref: math_01#unknown-slug
}
-- web-ui/src/viewport.ts --
export class Viewport {
  /**
   * Zooms viewport.
   *
   * `proof-ref: math_01#exponential-zoom-invariance`
   */
  applyZoom(): void {
    // proof-ref: math_01#first-theorem
  }
}
-- tools/helper.py --
RAW_DIR = r"C:\tools\\"
NESTED_TEXT = f"{str("# proof-ref: math_01#first-theorem")}"

def compute() -> int:
  # proof-ref: math_01#exponential-zoom-invariance
  return 1
-- docs/architecture.md --
 invariants cite `proof-ref: math_01#exponential-zoom-invariance` and ignore `proof-ref:` meta tokens.
"##;

#[test]
fn resolves_exact_byte_spans_and_heading_lines_across_rust_ts_python_and_markdown() {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(LINKS_ARCHIVE));
  let cfg = RepoLintConfig::default();

  let rs_src = vfs.read_utf8("crates/core/src/lib.rs").unwrap();
  let rs_links = resolve_proof_links_in_file(&vfs, &cfg, "crates/core/src/lib.rs").unwrap();
  assert_eq!(rs_links.len(), 2);
  assert_eq!(&rs_src[rs_links[0].span.start()..rs_links[0].span.end()], "math_01#first-theorem");
  assert_eq!(rs_links[0].target_file, "docs/proofs/math_01_bounds.md");
  assert_eq!(rs_links[0].target_line, 3);
  assert_eq!(rs_links[0].target_title, "First Theorem");
  assert_eq!(
    &rs_src[rs_links[1].span.start()..rs_links[1].span.end()],
    "math_01#exponential-zoom-invariance"
  );
  assert_eq!(rs_links[1].target_line, 9);

  let ts_src = vfs.read_utf8("web-ui/src/viewport.ts").unwrap();
  let ts_links = resolve_proof_links_in_file(&vfs, &cfg, "web-ui/src/viewport.ts").unwrap();
  assert_eq!(ts_links.len(), 2);
  assert_eq!(
    &ts_src[ts_links[0].span.start()..ts_links[0].span.end()],
    "math_01#exponential-zoom-invariance"
  );
  assert_eq!(&ts_src[ts_links[1].span.start()..ts_links[1].span.end()], "math_01#first-theorem");

  let py_src = vfs.read_utf8("tools/helper.py").unwrap();
  let py_links = resolve_proof_links_in_file(&vfs, &cfg, "tools/helper.py").unwrap();
  assert_eq!(py_links.len(), 1);
  assert_eq!(
    &py_src[py_links[0].span.start()..py_links[0].span.end()],
    "math_01#exponential-zoom-invariance"
  );
  assert_eq!(py_links[0].target_line, 9);

  let md_src = vfs.read_utf8("docs/architecture.md").unwrap();
  let md_links = resolve_proof_links_in_file(&vfs, &cfg, "docs/architecture.md").unwrap();
  assert_eq!(md_links.len(), 1);
  assert_eq!(
    &md_src[md_links[0].span.start()..md_links[0].span.end()],
    "math_01#exponential-zoom-invariance"
  );
}
