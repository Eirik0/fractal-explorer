"""Deterministic zero-dependency Python 3.15 .vsix packager and archive verifier."""

import dataclasses
import html
import json
import subprocess
import sys
import uuid
import zipfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import TextIO, cast

from tools.ci.config import REPO_ROOT
from tools.ci.decoders import load_json_object, load_toml_object
from tools.ci.git_cli import resolve_executable


DEFAULT_EXTENSION_PATH = "tools/vscode-tarski"
DEFAULT_DIST_PATH = "target/vscode-tarski/dist"
DEFAULT_OUTPUT_DIR_PATH = "target/vscode-tarski"
TARSKI_CARGO_PATH = "tools/tarski/Cargo.toml"
DETERMINISTIC_ZIP_TIMESTAMP = (2026, 1, 1, 0, 0, 0)
ZIP_REGULAR_FILE_EXTERNAL_ATTRIBUTE = 0o100644 << 16
SEMVER_PART_COUNT = 3
FORBIDDEN_ARCHIVE_SUBSTRINGS = (
  "_test.",
  "_test/",
  "/testing/",
  "/tests/",
  ".tsbuildinfo",
  "/node_modules/",
)
EDITOR_CLI_CANDIDATES = ("code", "agy", "antigravity-ide", "code-insiders", "codium")
INSTALL_TIMEOUT_SECONDS = 120.0
USAGE = (
  "Usage: python -m tools.tasks.package_vsix [--root <dir>] "
  "[--dist <dir>] [--output <file>] [--verify] [--install] [--editor <cli>]"
)


@dataclasses.dataclass(frozen=True)
class ExtensionMetadata:
  """Validated VS Code extension manifest metadata required for .vsix packaging."""

  name: str
  publisher: str
  version: str
  display_name: str
  description: str
  vscode_engine: str
  categories: tuple[str, ...]
  packaged_manifest_json: str


@dataclasses.dataclass(frozen=True)
class _CliOptions:
  repo_root: Path
  dist_dir: Path | None
  output_path: Path | None
  verify: bool
  install: bool = False
  editor_cli: str | None = None


def main() -> None:
  """CLI entrypoint for python -m tools.tasks.package_vsix."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path = REPO_ROOT,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Build (and optionally verify) .vsix archive; return 0 on success, 1 on error, 2 on usage."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  options = _parse_cli_args(sys.argv[1:] if argv is None else argv, default_root=repo_root)
  if options is None:
    stderr.write(f"{USAGE}\n")
    return 2

  try:
    vsix_path = package_vsix(
      options.repo_root,
      dist_dir=options.dist_dir,
      output_path=options.output_path,
      verify=options.verify or options.install,
    )
    stdout.write(f"VSIX packaged: {vsix_path.as_posix()}\n")
    if options.install:
      used_cli = install_vsix_archive(vsix_path, editor_cli=options.editor_cli)
      stdout.write(f"VSIX installed via {used_cli}: {vsix_path.as_posix()}\n")
  except (
    OSError,
    RuntimeError,
    subprocess.SubprocessError,
    ValueError,
    zipfile.BadZipFile,
  ) as error:
    stderr.write(f"package_vsix error: {error}\n")
    return 1

  return 0


def package_vsix(
  repo_root: Path = REPO_ROOT,
  *,
  extension_dir: Path | None = None,
  dist_dir: Path | None = None,
  output_path: Path | None = None,
  verify: bool = False,
) -> Path:
  """Assemble a deterministic .vsix ZIP archive from extension sources and compiled dist output."""
  extension_root = (repo_root / DEFAULT_EXTENSION_PATH) if extension_dir is None else extension_dir
  compiled_dist = (repo_root / DEFAULT_DIST_PATH) if dist_dir is None else dist_dir
  metadata = load_extension_metadata(repo_root, extension_dir=extension_root)

  target_vsix = (
    (repo_root / DEFAULT_OUTPUT_DIR_PATH / f"{metadata.name}-{metadata.version}.vsix")
    if output_path is None
    else output_path
  )
  readme_path = extension_root / "README.md"
  license_path = repo_root / "LICENSE"
  if not readme_path.is_file():
    message = f"Missing extension README at {readme_path}"
    raise ValueError(message)
  if not license_path.is_file():
    message = f"Missing repository LICENSE at {license_path}"
    raise ValueError(message)

  dist_entries = _collect_dist_assets(compiled_dist)
  (compiled_dist / "package.json").write_text('{\n  "type": "commonjs"\n}\n', encoding="utf-8")
  archive_entries: list[tuple[str, bytes]] = [
    ("[Content_Types].xml", render_content_types_xml().encode("utf-8")),
    ("extension.vsixmanifest", render_vsix_manifest(metadata).encode("utf-8")),
    ("extension/LICENSE", _normalize_lf_bytes(license_path.read_bytes())),
    ("extension/README.md", _normalize_lf_bytes(readme_path.read_bytes())),
    ("extension/package.json", metadata.packaged_manifest_json.encode("utf-8")),
    *dist_entries,
  ]
  archive_entries.sort(key=lambda pair: pair[0])

  target_vsix.parent.mkdir(parents=True, exist_ok=True)
  staging_path = target_vsix.parent / f".{target_vsix.name}.tmp.{uuid.uuid4().hex}"
  try:
    with zipfile.ZipFile(staging_path, mode="w", compression=zipfile.ZIP_DEFLATED) as archive:
      for archive_path, payload in archive_entries:
        _write_deterministic_zip_entry(archive, archive_path, payload)
    staging_path.replace(target_vsix)
  except BaseException:
    staging_path.unlink(missing_ok=True)
    raise

  if verify:
    verify_vsix_archive(target_vsix, expected_metadata=metadata, repo_root=repo_root)
  return target_vsix


def verify_vsix_archive(
  vsix_path: Path,
  *,
  expected_metadata: ExtensionMetadata | None = None,
  repo_root: Path = REPO_ROOT,
) -> None:
  """Validate .vsix ZIP integrity, OPC manifests, entry hygiene, and project portability."""
  metadata = load_extension_metadata(repo_root) if expected_metadata is None else expected_metadata
  if not vsix_path.is_file():
    message = f"VSIX archive does not exist: {vsix_path}"
    raise ValueError(message)

  banned_words = _load_banned_project_identifiers(repo_root)
  with zipfile.ZipFile(vsix_path, mode="r") as archive:
    corrupt_entry = archive.testzip()
    if corrupt_entry is not None:
      message = f"Corrupt ZIP entry '{corrupt_entry}' inside {vsix_path}"
      raise ValueError(message)

    names = archive.namelist()
    if len(names) != len(set(names)):
      message = f"Duplicate archive paths inside {vsix_path}"
      raise ValueError(message)

    required = {
      "[Content_Types].xml",
      "extension.vsixmanifest",
      "extension/LICENSE",
      "extension/README.md",
      "extension/package.json",
      "extension/dist/extension.js",
    }
    missing = sorted(required - set(names))
    if missing:
      message = f"Missing required VSIX entries: {', '.join(missing)}"
      raise ValueError(message)

    _verify_archive_entries(archive, banned_words)
    if archive.read("[Content_Types].xml").decode("utf-8") != render_content_types_xml():
      message = "[Content_Types].xml inside VSIX drifted from canonical OPC schema"
      raise ValueError(message)
    if archive.read("extension.vsixmanifest").decode("utf-8") != render_vsix_manifest(metadata):
      message = "extension.vsixmanifest inside VSIX drifted from extension metadata"
      raise ValueError(message)
    package_in_zip = load_json_object(archive.read("extension/package.json").decode("utf-8"))
    if package_in_zip.get("main") != "./dist/extension.js":
      message = "Packaged extension/package.json must point main to './dist/extension.js'"
      raise ValueError(message)
    if (
      package_in_zip.get("type") != "commonjs" or package_in_zip.get("version") != metadata.version
    ):
      message = (
        "Packaged extension/package.json must declare CommonJS runtime type and exact version"
      )
      raise ValueError(message)


def install_vsix_archive(vsix_path: Path, *, editor_cli: str | None = None) -> str:
  """Install a verified .vsix archive using a PATH-resolved VS Code-compatible editor CLI."""
  resolved_bin = _resolve_editor_cli(editor_cli)
  completed = subprocess.run(
    [str(resolved_bin), "--install-extension", str(vsix_path), "--force"],
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=INSTALL_TIMEOUT_SECONDS,
  )
  if completed.returncode != 0:
    detail = (completed.stderr or completed.stdout).strip()
    suffix = f": {detail}" if detail else ""
    message = (
      f"{resolved_bin.name} --install-extension failed with exit code "
      f"{completed.returncode}{suffix}"
    )
    raise RuntimeError(message)
  return resolved_bin.name


def load_extension_metadata(
  repo_root: Path = REPO_ROOT,
  *,
  extension_dir: Path | None = None,
) -> ExtensionMetadata:
  """Decode and validate tools/vscode-tarski/package.json against S0 zero-dep laws."""
  extension_root = (repo_root / DEFAULT_EXTENSION_PATH) if extension_dir is None else extension_dir
  package_path = extension_root / "package.json"
  if not package_path.is_file():
    message = f"Extension package.json not found at {package_path}"
    raise ValueError(message)

  raw = load_json_object(package_path.read_text(encoding="utf-8"))
  for forbidden_dep_key in ("dependencies", "devDependencies", "optionalDependencies"):
    dep_table = raw.get(forbidden_dep_key)
    if dep_table:
      message = f"Extension package.json must remain zero-dependency (found '{forbidden_dep_key}')"
      raise ValueError(message)

  name = _require_non_empty_str(raw, "name")
  publisher = _require_non_empty_str(raw, "publisher")
  version = _require_non_empty_str(raw, "version")
  if not _is_exact_semver(version):
    message = f"Extension version '{version}' must be exact X.Y.Z semver"
    raise ValueError(message)

  expected_version = _read_tarski_version(repo_root)
  if expected_version is not None and version != expected_version:
    message = (
      f"Extension version '{version}' in {package_path} must match "
      f"{TARSKI_CARGO_PATH} version '{expected_version}'"
    )
    raise ValueError(message)

  raw_main = raw.get("main")
  if raw_main not in {
    "./dist/extension.js",
    "../../target/vscode-tarski/dist/extension.js",
  }:
    message = "Extension package.json 'main' must target compiled 'dist/extension.js'"
    raise ValueError(message)

  engines = raw.get("engines")
  vscode_engine = (
    str(cast("Mapping[str, object]", engines).get("vscode", "")).strip()
    if isinstance(engines, Mapping)
    else ""
  )
  if not vscode_engine:
    message = "Extension package.json must declare engines.vscode"
    raise ValueError(message)

  raw_cats = raw.get("categories", ())
  categories = (
    tuple(str(c) for c in cast("Sequence[object]", raw_cats) if str(c).strip())
    if isinstance(raw_cats, Sequence) and not isinstance(raw_cats, (str, bytes))
    else ("Linters",)
  )

  packaged_object = dict(raw)
  packaged_object["main"] = "./dist/extension.js"
  packaged_object["type"] = "commonjs"
  packaged_json = json.dumps(packaged_object, indent=2) + "\n"

  return ExtensionMetadata(
    name=name,
    publisher=publisher,
    version=version,
    display_name=_require_non_empty_str(raw, "displayName"),
    description=_require_non_empty_str(raw, "description"),
    vscode_engine=vscode_engine,
    categories=categories,
    packaged_manifest_json=packaged_json,
  )


def render_content_types_xml() -> str:
  """Render the Open Packaging Conventions [Content_Types].xml document for a .vsix archive."""
  return (
    '<?xml version="1.0" encoding="utf-8"?>\n'
    '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">\n'
    '  <Default Extension=".d.ts" ContentType="text/plain" />\n'
    '  <Default Extension=".js" ContentType="application/javascript" />\n'
    '  <Default Extension=".json" ContentType="application/json" />\n'
    '  <Default Extension=".md" ContentType="text/markdown" />\n'
    '  <Default Extension=".vsixmanifest" ContentType="text/xml" />\n'
    '  <Override PartName="/extension/LICENSE" ContentType="text/plain" />\n'
    "</Types>\n"
  )


def render_vsix_manifest(metadata: ExtensionMetadata) -> str:
  """Render a deterministic Visual Studio Code 2.0.0 extension.vsixmanifest XML payload."""
  escaped_id = html.escape(metadata.name, quote=True)
  escaped_version = html.escape(metadata.version, quote=True)
  escaped_publisher = html.escape(metadata.publisher, quote=True)
  escaped_title = html.escape(metadata.display_name, quote=True)
  escaped_description = html.escape(metadata.description, quote=True)
  escaped_engine = html.escape(metadata.vscode_engine, quote=True)
  escaped_categories = html.escape(",".join(metadata.categories), quote=True)

  return (
    '<?xml version="1.0" encoding="utf-8"?>\n'
    '<PackageManifest Version="2.0.0" '
    'xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011" '
    'xmlns:d="http://schemas.microsoft.com/developer/vsx-schema-design/2011">\n'
    "  <Metadata>\n"
    f'    <Identity Language="en-US" Id="{escaped_id}" Version="{escaped_version}" '
    f'Publisher="{escaped_publisher}" />\n'
    f"    <DisplayName>{escaped_title}</DisplayName>\n"
    f'    <Description xml:space="preserve">{escaped_description}</Description>\n'
    "    <Tags>linter,lsp,static-analysis</Tags>\n"
    f"    <Categories>{escaped_categories}</Categories>\n"
    "    <Properties>\n"
    f'      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="{escaped_engine}" />\n'
    '      <Property Id="Microsoft.VisualStudio.Code.ExtensionDependencies" Value="" />\n'
    '      <Property Id="Microsoft.VisualStudio.Code.ExtensionPack" Value="" />\n'
    '      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value="workspace" />\n'
    "    </Properties>\n"
    "    <License>extension/LICENSE</License>\n"
    "  </Metadata>\n"
    "  <Installation>\n"
    '    <InstallationTarget Id="Microsoft.VisualStudio.Code" />\n'
    "  </Installation>\n"
    "  <Dependencies />\n"
    "  <Assets>\n"
    '    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" '
    'Addressable="true" />\n'
    '    <Asset Type="Microsoft.VisualStudio.Services.Content.Details" '
    'Path="extension/README.md" Addressable="true" />\n'
    '    <Asset Type="Microsoft.VisualStudio.Services.Content.License" '
    'Path="extension/LICENSE" Addressable="true" />\n'
    "  </Assets>\n"
    "</PackageManifest>\n"
  )


def _parse_cli_args(raw_args: Sequence[str], *, default_root: Path) -> _CliOptions | None:
  repo_root = default_root
  dist_dir: Path | None = None
  output_path: Path | None = None
  verify = False
  install = False
  editor_cli: str | None = None

  i = 0
  while i < len(raw_args):
    arg = raw_args[i]
    if arg == "--verify":
      verify = True
      i += 1
    elif arg == "--install":
      install = True
      i += 1
    elif arg in {"--root", "--dist", "--output", "--editor"}:
      if i + 1 >= len(raw_args) or not raw_args[i + 1]:
        return None
      raw_value = raw_args[i + 1]
      if arg == "--editor":
        editor_cli = raw_value
      elif arg == "--root":
        repo_root = Path(raw_value)
      elif arg == "--dist":
        dist_dir = Path(raw_value)
      else:
        output_path = Path(raw_value)
      i += 2
    else:
      return None

  return _CliOptions(
    repo_root=repo_root,
    dist_dir=dist_dir,
    output_path=output_path,
    verify=verify,
    install=install,
    editor_cli=editor_cli,
  )


def _resolve_editor_cli(editor_cli: str | None) -> Path:
  if editor_cli is not None:
    explicit = Path(editor_cli)
    if explicit.is_absolute():
      if explicit.is_file():
        return explicit
      message = f"Explicit editor binary not found: {explicit}"
      raise FileNotFoundError(message)
    if explicit.name != editor_cli:
      message = (
        f"Relative --editor path '{editor_cli}' is forbidden; pass a PATH basename or absolute path"
      )
      raise ValueError(message)
    return Path(resolve_executable(editor_cli))

  for candidate in EDITOR_CLI_CANDIDATES:
    try:
      return Path(resolve_executable(candidate))
    except FileNotFoundError:
      continue
  wanted = ", ".join(EDITOR_CLI_CANDIDATES)
  message = f"No VS Code-compatible editor CLI ({wanted}) found in absolute PATH directories"
  raise FileNotFoundError(message)


def _collect_dist_assets(compiled_dist: Path) -> list[tuple[str, bytes]]:
  if not compiled_dist.is_dir():
    message = (
      f"Compiled extension output directory not found at {compiled_dist}; "
      "run 'npx tsc -b tools/vscode-tarski/tsconfig.json' first"
    )
    raise ValueError(message)

  entries: list[tuple[str, bytes]] = []
  has_entry_js = False
  for file_path in sorted(compiled_dist.rglob("*")):
    if not file_path.is_file():
      continue
    relative_posix = file_path.relative_to(compiled_dist).as_posix()
    archive_path = f"extension/dist/{relative_posix}"
    if any(bad in f"/{archive_path}" for bad in FORBIDDEN_ARCHIVE_SUBSTRINGS):
      continue
    if not relative_posix.endswith(".js"):
      continue
    if relative_posix == "extension.js":
      has_entry_js = True
    entries.append((archive_path, _normalize_lf_bytes(file_path.read_bytes())))

  if not has_entry_js:
    message = f"Compiled entrypoint 'extension.js' missing from {compiled_dist}"
    raise ValueError(message)
  return entries


def _write_deterministic_zip_entry(
  archive: zipfile.ZipFile,
  archive_path: str,
  payload: bytes,
) -> None:
  info = zipfile.ZipInfo(filename=archive_path, date_time=DETERMINISTIC_ZIP_TIMESTAMP)
  info.compress_type = zipfile.ZIP_DEFLATED
  info.create_system = 3
  info.external_attr = ZIP_REGULAR_FILE_EXTERNAL_ATTRIBUTE
  archive.writestr(info, payload)


def _normalize_lf_bytes(raw: bytes) -> bytes:
  return raw.replace(b"\r\n", b"\n").replace(b"\r", b"\n")


def _require_non_empty_str(document: Mapping[str, object], key: str) -> str:
  raw = document.get(key)
  if not isinstance(raw, str) or not raw.strip():
    message = f"Missing or empty string field '{key}' in extension package.json"
    raise ValueError(message)
  return raw.strip()


def _is_exact_semver(version: str) -> bool:
  parts = version.split(".")
  return len(parts) == SEMVER_PART_COUNT and all(p.isascii() and p.isdigit() for p in parts)


def _read_tarski_version(repo_root: Path) -> str | None:
  cargo_path = repo_root / TARSKI_CARGO_PATH
  if not cargo_path.is_file():
    return None
  document = load_toml_object(cargo_path.read_text(encoding="utf-8"))
  workspace = document.get("workspace")
  if isinstance(workspace, Mapping):
    package = cast("Mapping[str, object]", workspace).get("package")
    if isinstance(package, Mapping):
      version = cast("Mapping[str, object]", package).get("version")
      if isinstance(version, str):
        return version
  return None


def _verify_archive_entries(archive: zipfile.ZipFile, banned_words: tuple[str, ...]) -> None:
  for entry_name in archive.namelist():
    if any(bad in f"/{entry_name}" for bad in FORBIDDEN_ARCHIVE_SUBSTRINGS):
      message = f"Forbidden test or build artifact '{entry_name}' leaked into VSIX"
      raise ValueError(message)
    lowered = archive.read(entry_name).decode("utf-8").lower()
    for banned in banned_words:
      if banned in lowered:
        message = f"Banned project identifier '{banned}' leaked into VSIX entry '{entry_name}'"
        raise ValueError(message)


def _load_banned_project_identifiers(repo_root: Path) -> tuple[str, ...]:
  project_path = repo_root / "project.toml"
  if not project_path.is_file():
    return ()
  document = load_toml_object(project_path.read_text(encoding="utf-8"))
  project = document.get("project")
  if not isinstance(project, Mapping):
    return ()
  raw_banned = cast("Mapping[str, object]", project).get("banned_project_identifiers", ())
  if not isinstance(raw_banned, Sequence) or isinstance(raw_banned, (str, bytes)):
    return ()
  return tuple(
    str(item).strip().lower() for item in cast("Sequence[object]", raw_banned) if str(item).strip()
  )


if __name__ == "__main__":
  main()
