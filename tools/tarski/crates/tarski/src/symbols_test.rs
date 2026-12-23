use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use tarski_core::diagnostics::RepoPath;

use super::{check_symbols, inspect_artifact_bytes, is_software_fma_symbol};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[test]
fn check_symbols_resolves_bare_binary_path_to_windows_exe_artifact() {
  let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("tarski-sym-{}-{id}", std::process::id()));
  fs::create_dir_all(&dir).unwrap();
  let clean_wasm: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x04, 0x01, 0x60, 0x00, 0x00, 0x02, 0x10,
    0x01, 0x03, b'e', b'n', b'v', 0x08, b'a', b'v', b'x', b'2', b'_', b'f', b'm', b'a', 0x00, 0x00,
  ];
  fs::write(dir.join("server_bin.exe"), clean_wasm).unwrap();

  let diagnostics = check_symbols(&dir, &[PathBuf::from("server_bin")]).unwrap();
  drop(fs::remove_dir_all(&dir));
  assert_eq!(diagnostics, []);
}

#[test]
fn matches_exact_c_libm_and_compiler_builtins_fma_without_flagging_simd_kernels() {
  for forbidden in [
    "fma",
    "fmaf",
    "_fma",
    "__fmaf",
    "__imp_fma",
    "fma@GLIBC_2.2.5",
    "_ZN4libm3fma17h0123456789abcdefE",
    "_ZN17compiler_builtins4math4libm4fmaf17h0123456789abcdefE",
    "compiler_builtins::math::libm::fma",
  ] {
    assert!(is_software_fma_symbol(forbidden), "expected forbidden: {forbidden}");
  }

  for allowed in [
    "mandelbrot_fma",
    "iterate_fma",
    "avx2_fma",
    "_ZN14compute_engine7kernels4simd8avx2_fma12mandelbrot_417h1234E",
    "format",
    "fma_kernel_dispatch",
  ] {
    assert!(!is_software_fma_symbol(allowed), "unexpected false positive: {allowed}");
  }
}

#[test]
fn inspects_wasm_imports_and_name_sections_for_software_fma() {
  // Minimal Wasm module with Type section `() -> ()` and Import section `env.fma` + `env.avx2_fma`.
  let wasm_with_fma: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, // magic `\0asm`
    0x01, 0x00, 0x00, 0x00, // version 1
    0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type section: 1 func type () -> ()
    0x02, 0x1a, 0x02, // import section: 2 imports
    0x03, b'e', b'n', b'v', 0x03, b'f', b'm', b'a', 0x00, 0x00, // env.fma
    0x03, b'e', b'n', b'v', 0x08, b'a', b'v', b'x', b'2', b'_', b'f', b'm', b'a', 0x00, 0x00,
  ];
  let hits =
    inspect_artifact_bytes(&RepoPath::new("test.wasm"), wasm_with_fma).expect("valid wasm");
  assert_eq!(hits, vec!["env::fma".to_owned()]);

  let clean_wasm: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x04, 0x01, 0x60, 0x00, 0x00, 0x02, 0x10,
    0x01, 0x03, b'e', b'n', b'v', 0x08, b'a', b'v', b'x', b'2', b'_', b'f', b'm', b'a', 0x00, 0x00,
  ];
  let clean_hits =
    inspect_artifact_bytes(&RepoPath::new("clean.wasm"), clean_wasm).expect("valid clean wasm");
  assert_eq!(clean_hits, Vec::<String>::new());

  let mut rlib_archive = b"!<arch>\n".to_vec();
  let header = format!(
    "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
    "chunk.o/",
    "0",
    "0",
    "0",
    "100644",
    wasm_with_fma.len()
  );
  rlib_archive.extend_from_slice(header.as_bytes());
  rlib_archive.extend_from_slice(wasm_with_fma);
  if rlib_archive.len() % 2 == 1 {
    rlib_archive.push(b'\n');
  }
  let rlib_hits = inspect_artifact_bytes(&RepoPath::new("lib_compute_engine.rlib"), &rlib_archive)
    .expect("valid wasm rlib");
  assert_eq!(rlib_hits, vec!["env::fma".to_owned()]);

  // Stripped Wasm module with 1 defined function body (Code section) and no `name` section fails.
  let stripped_wasm: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version
    0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type section: () -> ()
    0x03, 0x02, 0x01, 0x00, // function section: 1 func of type 0
    0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b, // code section: 1 empty body
  ];
  let error = inspect_artifact_bytes(&RepoPath::new("stripped.wasm"), stripped_wasm)
    .expect_err("must reject strip");
  assert!(error.to_string().contains("stripped wasm binary"));

  // Relocatable Wasm object with Code section and `linking` WASM_SYMBOL_TABLE defining `fma`
  // (no ImportSection and no `name` section) must detect the software-FMA function symbol.
  let mut linking_with_fma = stripped_wasm.to_vec();
  linking_with_fma.extend_from_slice(&[
    0x00, 0x13, // custom section, payload len = 19
    0x07, b'l', b'i', b'n', b'k', b'i', b'n', b'g', // section name "linking"
    0x02, // linking metadata version 2
    0x08, 0x08, // WASM_SYMBOL_TABLE (8), payload len = 8
    0x01, // 1 symbol entry
    0x00, 0x00, 0x00, // SYMTAB_FUNCTION (0), flags = 0, index = 0
    0x03, b'f', b'm', b'a', // function symbol name "fma"
  ]);
  let linking_hits = inspect_artifact_bytes(&RepoPath::new("linking_fma.o"), &linking_with_fma)
    .expect("valid linking symbol table");
  assert_eq!(linking_hits, vec!["fma".to_owned()]);

  // Empty `linking` section (0 function symbols) with Code bodies must fail closed.
  let mut empty_linking = stripped_wasm.to_vec();
  empty_linking.extend_from_slice(&[
    0x00, 0x09, // custom section, payload len = 9
    0x07, b'l', b'i', b'n', b'k', b'i', b'n', b'g', // section name "linking"
    0x02, // linking metadata version 2, 0 subsections
  ]);
  let empty_error = inspect_artifact_bytes(&RepoPath::new("empty_linking.o"), &empty_linking)
    .expect_err("must reject empty table");
  assert!(empty_error.to_string().contains("stripped wasm binary"));

  // Malformed `linking` custom section (missing version / truncated subsection) must fail closed.
  let mut malformed_linking = stripped_wasm.to_vec();
  malformed_linking.extend_from_slice(&[
    0x00, 0x08, // custom section, payload len = 8
    0x07, b'l', b'i', b'n', b'k', b'i', b'n', b'g', // section name "linking", missing version
  ]);
  inspect_artifact_bytes(&RepoPath::new("malformed_linking.o"), &malformed_linking).unwrap_err();
}
