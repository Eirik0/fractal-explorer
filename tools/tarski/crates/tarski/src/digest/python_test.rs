use super::{analyze_python_surface, extract_python_constants};

#[test]
fn extracts_python_public_signatures_imports_constants_and_suppression_governance() {
  let specimen = "\
\"\"\"Docstring example with fake pragma: run()  # noqa: S603\"\"\"
import pathlib
from ..core import Alpha as A, Beta
CHECKLIST_PATH: str = \".agents/skills/checklist.md\"  # trailing comment
MIN_RETRY_OFFSET = -5
ENABLED = True
class PublicModel(BaseModel):
  def __init__(self) -> None:
    pass
  def build(
    self,
    count: int = 1,  # inline note
    *,
    strict: bool = False,
  ) -> str:
    return str(count)
class _PrivateHelper:
  def hidden(self) -> None:
    return None
async def fetch_item(url: str, /) -> bytes:
  return url.encode()  # noqa: S603
";

  let prod = analyze_python_surface(specimen, "prod", false);
  assert!(prod.signatures.contains("class PublicModel(BaseModel)"), "{:?}", prod.signatures);
  assert!(
    prod
      .signatures
      .contains("def PublicModel.build(self, count: int = 1, *, strict: bool = False) -> str"),
    "{:?}",
    prod.signatures
  );
  assert!(
    prod.signatures.contains("async def fetch_item(url: str, /) -> bytes"),
    "{:?}",
    prod.signatures
  );
  assert!(!prod.signatures.iter().any(|s| s.contains("__init__") || s.contains("hidden")));
  assert!(prod.imports.contains("import pathlib"));
  assert!(prod.imports.contains("from ..core import Alpha, Beta"));
  assert_eq!(prod.governance.get("python_boundary_decoders"), Some(&0));
  assert_eq!(prod.governance.get("python_suppressions"), Some(&1));

  let decoder_source = "import json\ndef load(raw: str) -> object:\n  return json.loads(raw)  # pyright: ignore[reportAny]\n";
  let decoder_prod = analyze_python_surface(decoder_source, "prod", true);
  assert_eq!(decoder_prod.governance.get("python_boundary_decoders"), Some(&1));
  assert_eq!(decoder_prod.governance.get("python_suppressions"), Some(&0));

  let decoder_test = analyze_python_surface(decoder_source, "test", true);
  assert_eq!(decoder_test.signatures.len(), 0);
  assert_eq!(decoder_test.governance.get("python_boundary_decoders"), None);
  assert_eq!(decoder_test.governance.get("python_suppressions"), Some(&0));

  let broken_with_noqa = "def broken(:\n  pass  # noqa: E999\n";
  let broken = analyze_python_surface(broken_with_noqa, "prod", false);
  assert_eq!(broken.signatures.len(), 0);
  assert_eq!(broken.governance.get("python_suppressions"), Some(&1));

  let constants = extract_python_constants("tools/api.py", specimen);
  let rendered: Vec<&str> = constants.iter().map(|c| c.rendered.as_str()).collect();
  assert_eq!(
    rendered,
    vec![
      "tools/api.py: CHECKLIST_PATH = '.agents/skills/checklist.md'",
      "tools/api.py: MIN_RETRY_OFFSET = -5",
    ]
  );
}
