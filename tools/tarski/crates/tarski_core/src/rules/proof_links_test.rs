use crate::config::TarskiConfig;
use crate::resolve_proof_links_in_file;
use crate::testing::txtar::parse_txtar;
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
  let config = TarskiConfig::default();

  let rs_path = crate::diagnostics::RepoPath::new("crates/core/src/lib.rs");
  let rs_source = vfs.read_utf8(&rs_path).unwrap();
  let rs_links = resolve_proof_links_in_file(&vfs, &config, &rs_path).unwrap();
  assert_eq!(rs_links.len(), 2);
  assert_eq!(&rs_source[rs_links[0].span.start()..rs_links[0].span.end()], "math_01#first-theorem");
  assert_eq!(rs_links[0].target_file.as_str(), "docs/proofs/math_01_bounds.md");
  assert_eq!(rs_links[0].target_line, 3);
  assert_eq!(rs_links[0].target_title, "First Theorem");
  assert_eq!(
    &rs_source[rs_links[1].span.start()..rs_links[1].span.end()],
    "math_01#exponential-zoom-invariance"
  );
  assert_eq!(rs_links[1].target_line, 9);

  let ts_path = crate::diagnostics::RepoPath::new("web-ui/src/viewport.ts");
  let ts_source = vfs.read_utf8(&ts_path).unwrap();
  let ts_links = resolve_proof_links_in_file(&vfs, &config, &ts_path).unwrap();
  assert_eq!(ts_links.len(), 2);
  assert_eq!(
    &ts_source[ts_links[0].span.start()..ts_links[0].span.end()],
    "math_01#exponential-zoom-invariance"
  );
  assert_eq!(&ts_source[ts_links[1].span.start()..ts_links[1].span.end()], "math_01#first-theorem");

  let py_path = crate::diagnostics::RepoPath::new("tools/helper.py");
  let py_source = vfs.read_utf8(&py_path).unwrap();
  let py_links = resolve_proof_links_in_file(&vfs, &config, &py_path).unwrap();
  assert_eq!(py_links.len(), 1);
  assert_eq!(
    &py_source[py_links[0].span.start()..py_links[0].span.end()],
    "math_01#exponential-zoom-invariance"
  );
  assert_eq!(py_links[0].target_line, 9);

  let md_path = crate::diagnostics::RepoPath::new("docs/architecture.md");
  let md_source = vfs.read_utf8(&md_path).unwrap();
  let md_links = resolve_proof_links_in_file(&vfs, &config, &md_path).unwrap();
  assert_eq!(md_links.len(), 1);
  assert_eq!(
    &md_source[md_links[0].span.start()..md_links[0].span.end()],
    "math_01#exponential-zoom-invariance"
  );
}
