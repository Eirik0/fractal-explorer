"""Unit tests for review_loop.decoders."""

from pathlib import Path

from review_loop import decoders


def test_json_and_project_review_decoders_parse_full_embedded_and_toml_payloads(
  tmp_path: Path,
) -> None:
  assert decoders.load_json_value('{"status": "clean"}') == {"status": "clean"}
  val, idx = decoders.raw_decode_json_value('prefix {"k": 1} suffix', 7)
  assert val == {"k": 1}
  assert idx == 15

  fallback = decoders.load_project_review_config(tmp_path)
  assert fallback.project_name == ""
  assert fallback.constant_buckets == ("crates/", "src/")

  (tmp_path / "project.toml").write_text(
    '[project]\nname = "demo-app"\n\n'
    '[[targets]]\nid = "core"\nstratum = "s1"\ncargo_manifest = "crates/app-core/Cargo.toml"\n'
    'paths = ["crates/app-core/**"]\n\n'
    '[[targets]]\nid = "server"\nstratum = "s1"\ncargo_package = "app-server"\n'
    'cargo_manifest = "crates/server/Cargo.toml"\n'
    'deps = ["core"]\npaths = ["crates/server/**"]\n\n'
    '[[targets]]\nid = "ui"\nstratum = "s1"\npaths = ["web-ui/**"]\n\n'
    "[review]\n"
    'constant_buckets = ["crates/", "web-ui/"]\n'
    'overlay_path = ".agents/review_overlay.md"\n'
    'peer_constant_dirs = ["crates/server/", "web-ui/src/settings/"]\n'
    'reading_sub_paths = ["web-ui/src/worker/"]\n'
    'structural_triggers = ["project.toml"]\n\n'
    '[[review.specialists]]\nid = "ui-layout-css-a11y"\npatterns = ["web-ui/src/**"]\n'
    'exclude_patterns = ["web-ui/src/worker/**"]\n\n'
    '[[contracts]]\noutput = "web-ui/src/protocol_api.ts"\n'
    'sources = ["crates/server/src/wire.rs"]\n',
    encoding="utf-8",
  )
  loaded = decoders.load_project_review_config(tmp_path)
  assert loaded.project_name == "demo-app"
  assert loaded.overlay_path == ".agents/review_overlay.md"
  assert loaded.workspace_crates == ("app_core", "app_server")
  assert loaded.reading_order_prefixes[:4] == (
    ("crates/app-core/", 0),
    ("crates/server/", 1),
    ("web-ui/src/worker/", 2),
    ("web-ui/", 3),
  )
  assert "ui-layout-css-a11y" in loaded.specialists
  assert loaded.contracts[0].output == "web-ui/src/protocol_api.ts"
