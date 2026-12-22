//! Cross-OS PE/ELF/Mach-O and `wasm32` symbol auditor proving zero software `libm::fma` linkage.

use std::fs;
use std::path::{Path, PathBuf};

use object::read::archive::ArchiveFile;
use object::{Object, ObjectSymbol};
use tarski_core::diagnostics::{Diagnostic, LintError, RepoPath};
use wasmparser::{KnownCustom, Linking, Name, Parser, Payload, SymbolInfo};

const ARCHIVE_MAGIC: &[u8; 8] = b"!<arch>\n";
const WASM_MAGIC: &[u8; 4] = b"\0asm";

pub(crate) fn check_symbols(
  repo_root: &Path,
  artifact_paths: &[PathBuf],
) -> Result<Vec<Diagnostic>, LintError> {
  if artifact_paths.is_empty() {
    return Err(LintError::Config {
      message: "check-symbols requires at least one binary or .wasm path".to_owned(),
    });
  }
  let mut diags = Vec::new();
  for artifact in artifact_paths {
    let raw_full = if artifact.is_absolute() { artifact.clone() } else { repo_root.join(artifact) };
    let full = resolve_artifact_path(raw_full);
    let bytes = fs::read(&full).map_err(|source| LintError::Io { path: full.clone(), source })?;
    let display = artifact_display_path(repo_root, &full);
    let forbidden = inspect_artifact_bytes(&display, &bytes)?;
    for sym in forbidden {
      diags.push(Diagnostic::error(
        &display,
        1,
        "forbidden-fma-symbol",
        format!("Forbidden software FMA symbol '{sym}' linked in release artifact."),
      ));
    }
  }
  Ok(diags)
}

fn artifact_display_path(repo_root: &Path, full: &Path) -> RepoPath {
  if let Ok(rel) = full.strip_prefix(repo_root)
    && let Ok(repo_path) = RepoPath::try_new(&rel.to_string_lossy())
  {
    return repo_path;
  }
  full
    .file_name()
    .and_then(|name| name.to_str())
    .and_then(|name| RepoPath::try_new(name).ok())
    .unwrap_or_else(|| RepoPath::new("artifact"))
}

fn resolve_artifact_path(path: PathBuf) -> PathBuf {
  if !path.is_file() && path.extension().is_none() {
    let exe_candidate = path.with_extension("exe");
    if exe_candidate.is_file() {
      return exe_candidate;
    }
  }
  path
}

fn inspect_artifact_bytes(label: &RepoPath, bytes: &[u8]) -> Result<Vec<String>, LintError> {
  let mut hits = if bytes.starts_with(WASM_MAGIC) {
    inspect_wasm_symbols(label, bytes)?
  } else if bytes.starts_with(ARCHIVE_MAGIC) {
    inspect_archive_symbols(label, bytes)?
  } else {
    inspect_native_object_symbols(label, bytes)?
  };
  hits.sort();
  hits.dedup();
  Ok(hits)
}

fn inspect_archive_symbols(label: &RepoPath, bytes: &[u8]) -> Result<Vec<String>, LintError> {
  let archive = ArchiveFile::parse(bytes).map_err(|err| LintError::Parse {
    path: label.clone(),
    message: format!("invalid archive: {err}"),
  })?;
  let mut hits = Vec::new();
  let mut inspected_members = 0usize;
  for member_res in archive.members() {
    let member = member_res.map_err(|err| LintError::Parse {
      path: label.clone(),
      message: format!("invalid archive member header: {err}"),
    })?;
    let name = String::from_utf8_lossy(member.name());
    if name.ends_with(".rmeta") || name == "/" || name == "//" || name == "__.SYMDEF" {
      continue;
    }
    let data = member.data(bytes).map_err(|err| LintError::Parse {
      path: label.clone(),
      message: format!("invalid archive member '{name}': {err}"),
    })?;
    if data.starts_with(WASM_MAGIC) {
      inspected_members += 1;
      hits.extend(inspect_wasm_symbols(label, data).map_err(|err| match err {
        LintError::Parse { path, message } => {
          LintError::Parse { path, message: format!("archive member '{name}': {message}") }
        }
        other => other,
      })?);
    } else if object::File::parse(data).is_ok() {
      inspected_members += 1;
      hits.extend(inspect_native_object_symbols(label, data).map_err(|err| match err {
        LintError::Parse { path, message } => {
          LintError::Parse { path, message: format!("archive member '{name}': {message}") }
        }
        other => other,
      })?);
    }
  }
  if inspected_members == 0 {
    return Err(LintError::Parse {
      path: label.clone(),
      message: "archive contains zero symbol-bearing object or wasm members".to_owned(),
    });
  }
  Ok(hits)
}

fn inspect_wasm_symbols(label: &RepoPath, bytes: &[u8]) -> Result<Vec<String>, LintError> {
  let mut hits = Vec::new();
  let mut code_body_count = 0u32;
  let mut saw_symbol_metadata = false;
  for payload in Parser::new(0).parse_all(bytes) {
    let payload = payload.map_err(|err| LintError::Parse {
      path: label.clone(),
      message: format!("invalid wasm binary: {err}"),
    })?;
    match payload {
      Payload::CodeSectionStart { count, .. } => {
        code_body_count = count;
      }
      Payload::ImportSection(reader) => {
        for import_res in reader.into_imports() {
          let import = import_res.map_err(|err| LintError::Parse {
            path: label.clone(),
            message: format!("invalid wasm import: {err}"),
          })?;
          if is_software_fma_symbol(import.name) {
            hits.push(format!("{}::{}", import.module, import.name));
          }
        }
      }
      Payload::CustomSection(reader) => match reader.as_known() {
        KnownCustom::Linking(linking_reader) => {
          if collect_wasm_linking_symbols(label, &linking_reader, &mut hits)? {
            saw_symbol_metadata = true;
          }
        }
        KnownCustom::Name(name_reader) => {
          if collect_wasm_function_names(name_reader, &mut hits) {
            saw_symbol_metadata = true;
          }
        }
        _ if reader.name() == "linking" => {
          return Err(LintError::Parse {
            path: label.clone(),
            message: "malformed wasm `linking` custom section".to_owned(),
          });
        }
        _ => {}
      },
      _ => {}
    }
  }
  if code_body_count > 0 && !saw_symbol_metadata {
    return Err(LintError::Parse {
      path: label.clone(),
      message: "stripped wasm binary lacks `name` or `linking` symbol sections".to_owned(),
    });
  }
  Ok(hits)
}

fn collect_wasm_linking_symbols(
  label: &RepoPath,
  linking_reader: &wasmparser::LinkingSectionReader<'_>,
  hits: &mut Vec<String>,
) -> Result<bool, LintError> {
  let mut saw_function_symbols = false;
  for subsection_res in linking_reader.subsections() {
    let subsection = subsection_res.map_err(|err| LintError::Parse {
      path: label.clone(),
      message: format!("invalid wasm linking subsection: {err}"),
    })?;
    if let Linking::SymbolTable(map) = subsection {
      for sym_res in map {
        let sym = sym_res.map_err(|err| LintError::Parse {
          path: label.clone(),
          message: format!("invalid wasm symbol table entry: {err}"),
        })?;
        if let SymbolInfo::Func { name: Some(name), .. } = sym {
          saw_function_symbols = true;
          if is_software_fma_symbol(name) {
            hits.push(name.to_owned());
          }
        }
      }
    }
  }
  Ok(saw_function_symbols)
}

fn collect_wasm_function_names(
  name_reader: wasmparser::NameSectionReader<'_>,
  hits: &mut Vec<String>,
) -> bool {
  let mut saw_function_names = false;
  for subsection in name_reader.into_iter().flatten() {
    if let Name::Function(map) = subsection {
      for naming in map.into_iter().flatten() {
        saw_function_names = true;
        if is_software_fma_symbol(naming.name) {
          hits.push(naming.name.to_owned());
        }
      }
    }
  }
  saw_function_names
}

fn inspect_native_object_symbols(label: &RepoPath, bytes: &[u8]) -> Result<Vec<String>, LintError> {
  let obj = object::File::parse(bytes).map_err(|err| LintError::Parse {
    path: label.clone(),
    message: format!("unsupported binary object format: {err}"),
  })?;
  let mut hits = Vec::new();
  let mut total_entries = 0usize;
  if let Ok(imports) = obj.imports() {
    for import in imports.flatten() {
      total_entries += 1;
      if let object::read::NameOrOrdinal::Name(raw_name) = import.name() {
        let name = String::from_utf8_lossy(raw_name);
        if is_software_fma_symbol(&name) {
          let lib = String::from_utf8_lossy(import.library());
          hits.push(format!("{lib}:{name}"));
        }
      }
    }
  }
  for sym in obj.dynamic_symbols().chain(obj.symbols()) {
    total_entries += 1;
    if let Ok(name) = sym.name()
      && is_software_fma_symbol(name)
    {
      hits.push(name.to_owned());
    }
  }
  if total_entries == 0 {
    return Err(LintError::Parse {
      path: label.clone(),
      message: "stripped binary object has zero symbol or import entries".to_owned(),
    });
  }
  Ok(hits)
}

#[must_use]
fn is_software_fma_symbol(raw_name: &str) -> bool {
  let trimmed = strip_platform_wrappers(raw_name);
  if matches!(trimmed, "fma" | "fmaf" | "fmal") {
    return true;
  }
  is_rust_software_fma_symbol(trimmed)
}

fn strip_platform_wrappers(raw: &str) -> &str {
  let without_ver = raw.split('@').next().unwrap_or(raw);
  let without_imp = without_ver
    .strip_prefix("__imp_")
    .or_else(|| without_ver.strip_prefix("_imp_"))
    .unwrap_or(without_ver);
  if without_imp.starts_with("_ZN") || without_imp.starts_with("_RN") {
    return without_imp;
  }
  without_imp.strip_prefix("__").or_else(|| without_imp.strip_prefix('_')).unwrap_or(without_imp)
}

fn is_rust_software_fma_symbol(sym: &str) -> bool {
  let has_soft_crate = sym.contains("4libm")
    || sym.contains("libm::")
    || sym.contains("17compiler_builtins")
    || sym.contains("compiler_builtins::");
  if !has_soft_crate {
    return false;
  }
  sym.contains("3fma")
    || sym.contains("4fmaf")
    || sym.contains("::fma::")
    || sym.ends_with("::fma")
    || sym.contains("::fmaf::")
    || sym.ends_with("::fmaf")
}

#[cfg(test)]
#[path = "symbols_test.rs"]
mod tests;
