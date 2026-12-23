//! Cross-OS PE/ELF/Mach-O and `wasm32` symbol auditor proving zero software `libm::fma` linkage.

use std::fs;
use std::path::{Path, PathBuf};

use object::read::archive::ArchiveFile;
use object::{Object, ObjectSymbol};
use tarski_core::diagnostics::{Diagnostic, RepoPath, TarskiError};
use wasmparser::{KnownCustom, Linking, Name, Parser, Payload, SymbolInfo};

const ARCHIVE_MAGIC: &[u8; 8] = b"!<arch>\n";
const WASM_MAGIC: &[u8; 4] = b"\0asm";

pub(crate) fn check_symbols(
  repo_root: &Path,
  artifact_paths: &[PathBuf],
) -> Result<Vec<Diagnostic>, TarskiError> {
  if artifact_paths.is_empty() {
    return Err(TarskiError::Config {
      message: "check-symbols requires at least one binary or .wasm path".to_owned(),
    });
  }
  let mut diagnostics = Vec::new();
  for artifact in artifact_paths {
    let raw_full = if artifact.is_absolute() { artifact.clone() } else { repo_root.join(artifact) };
    let full = resolve_artifact_path(raw_full);
    let bytes = fs::read(&full).map_err(|source| TarskiError::Io { path: full.clone(), source })?;
    let display = artifact_display_path(repo_root, &full);
    let forbidden = inspect_artifact_bytes(&display, &bytes)?;
    for symbol in forbidden {
      diagnostics.push(Diagnostic::error(
        &display,
        1,
        "forbidden-fma-symbol",
        format!("Forbidden software FMA symbol '{symbol}' linked in release artifact."),
      ));
    }
  }
  Ok(diagnostics)
}

fn artifact_display_path(repo_root: &Path, full: &Path) -> RepoPath {
  if let Ok(relative) = full.strip_prefix(repo_root)
    && let Ok(repo_path) = RepoPath::try_new(&relative.to_string_lossy())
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

fn inspect_artifact_bytes(label: &RepoPath, bytes: &[u8]) -> Result<Vec<String>, TarskiError> {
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

fn inspect_archive_symbols(label: &RepoPath, bytes: &[u8]) -> Result<Vec<String>, TarskiError> {
  let archive = ArchiveFile::parse(bytes).map_err(|error| TarskiError::Parse {
    path: label.clone(),
    message: format!("invalid archive: {error}"),
  })?;
  let mut hits = Vec::new();
  let mut inspected_members = 0usize;
  for member_result in archive.members() {
    let member = member_result.map_err(|error| TarskiError::Parse {
      path: label.clone(),
      message: format!("invalid archive member header: {error}"),
    })?;
    let name = String::from_utf8_lossy(member.name());
    if name.ends_with(".rmeta") || name == "/" || name == "//" || name == "__.SYMDEF" {
      continue;
    }
    let data = member.data(bytes).map_err(|error| TarskiError::Parse {
      path: label.clone(),
      message: format!("invalid archive member '{name}': {error}"),
    })?;
    if data.starts_with(WASM_MAGIC) {
      inspected_members += 1;
      hits.extend(inspect_wasm_symbols(label, data).map_err(|error| match error {
        TarskiError::Parse { path, message } => {
          TarskiError::Parse { path, message: format!("archive member '{name}': {message}") }
        }
        other => other,
      })?);
    } else if object::File::parse(data).is_ok() {
      inspected_members += 1;
      hits.extend(inspect_native_object_symbols(label, data).map_err(|error| match error {
        TarskiError::Parse { path, message } => {
          TarskiError::Parse { path, message: format!("archive member '{name}': {message}") }
        }
        other => other,
      })?);
    }
  }
  if inspected_members == 0 {
    return Err(TarskiError::Parse {
      path: label.clone(),
      message: "archive contains zero symbol-bearing object or wasm members".to_owned(),
    });
  }
  Ok(hits)
}

fn inspect_wasm_symbols(label: &RepoPath, bytes: &[u8]) -> Result<Vec<String>, TarskiError> {
  let mut hits = Vec::new();
  let mut code_body_count = 0u32;
  let mut saw_symbol_metadata = false;
  for payload in Parser::new(0).parse_all(bytes) {
    let payload = payload.map_err(|error| TarskiError::Parse {
      path: label.clone(),
      message: format!("invalid wasm binary: {error}"),
    })?;
    match payload {
      Payload::CodeSectionStart { count, .. } => {
        code_body_count = count;
      }
      Payload::ImportSection(reader) => {
        for import_result in reader.into_imports() {
          let import = import_result.map_err(|error| TarskiError::Parse {
            path: label.clone(),
            message: format!("invalid wasm import: {error}"),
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
          return Err(TarskiError::Parse {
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
    return Err(TarskiError::Parse {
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
) -> Result<bool, TarskiError> {
  let mut saw_function_symbols = false;
  for subsection_result in linking_reader.subsections() {
    let subsection = subsection_result.map_err(|error| TarskiError::Parse {
      path: label.clone(),
      message: format!("invalid wasm linking subsection: {error}"),
    })?;
    if let Linking::SymbolTable(map) = subsection {
      for symbol_result in map {
        let symbol = symbol_result.map_err(|error| TarskiError::Parse {
          path: label.clone(),
          message: format!("invalid wasm symbol table entry: {error}"),
        })?;
        if let SymbolInfo::Func { name: Some(name), .. } = symbol {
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

fn inspect_native_object_symbols(
  label: &RepoPath,
  bytes: &[u8],
) -> Result<Vec<String>, TarskiError> {
  let object_file = object::File::parse(bytes).map_err(|error| TarskiError::Parse {
    path: label.clone(),
    message: format!("unsupported binary object format: {error}"),
  })?;
  let mut hits = Vec::new();
  let mut total_entries = 0usize;
  if let Ok(imports) = object_file.imports() {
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
  for symbol in object_file.dynamic_symbols().chain(object_file.symbols()) {
    total_entries += 1;
    if let Ok(name) = symbol.name()
      && is_software_fma_symbol(name)
    {
      hits.push(name.to_owned());
    }
  }
  if total_entries == 0 {
    return Err(TarskiError::Parse {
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
  let without_version = raw.split('@').next().unwrap_or(raw);
  let without_import_prefix = without_version
    .strip_prefix("__imp_")
    .or_else(|| without_version.strip_prefix("_imp_"))
    .unwrap_or(without_version);
  if without_import_prefix.starts_with("_ZN") || without_import_prefix.starts_with("_RN") {
    return without_import_prefix;
  }
  without_import_prefix
    .strip_prefix("__")
    .or_else(|| without_import_prefix.strip_prefix('_'))
    .unwrap_or(without_import_prefix)
}

fn is_rust_software_fma_symbol(symbol: &str) -> bool {
  let has_soft_crate = symbol.contains("4libm")
    || symbol.contains("libm::")
    || symbol.contains("17compiler_builtins")
    || symbol.contains("compiler_builtins::");
  if !has_soft_crate {
    return false;
  }
  symbol.contains("3fma")
    || symbol.contains("4fmaf")
    || symbol.contains("::fma::")
    || symbol.ends_with("::fma")
    || symbol.contains("::fmaf::")
    || symbol.ends_with("::fmaf")
}

#[cfg(test)]
#[path = "symbols_test.rs"]
mod tests;
