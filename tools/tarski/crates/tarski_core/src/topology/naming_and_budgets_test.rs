use std::collections::BTreeSet;

use crate::config::{GeneralConfig, TarskiConfig, TopologyConfig, collect_dir_stems};
use crate::diagnostics::RepoPath;
use crate::vfs::RepoVfs;
use crate::{CheckDomain, check_file, check_vfs_domains, check_vfs_raw};

#[test]
fn exempts_binary_assets_from_file_budget_with_cli_and_lsp_parity() {
  let oversized_text = "export const VALUE = 1;\n".repeat(15);
  let oversized_binary = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A].repeat(64);
  let mut vfs = RepoVfs::from_utf8_memory([
    ("ui/src/media/oversized.ts", oversized_text.as_str()),
    ("ui/src/media/oversized_test.ts", "export const OK = 1;\n"),
    ("ui/src/media/oversized_vector.svg", oversized_text.as_str()),
    ("ui/src/media/utf8_asset.png", oversized_text.as_str()),
  ]);
  for asset in [
    "ui/src/media/banner.webp",
    "ui/src/media/favicon.ico",
    "ui/src/media/font.woff2",
    "ui/src/media/HERO.PNG",
  ] {
    vfs = vfs.with_overlay(&RepoPath::new(asset), oversized_binary.clone());
  }

  let config = binary_asset_config(12);
  let batch = check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Topology])).unwrap();
  let full_batch = check_vfs_raw(&vfs, &config).unwrap();

  let budget_files: BTreeSet<&str> =
    batch.iter().filter(|d| d.rule == "file-budget").map(|d| d.file.as_str()).collect();
  assert_eq!(
    budget_files,
    BTreeSet::from(["ui/src/media/oversized.ts", "ui/src/media/oversized_vector.svg"]),
    "only non-exempt oversized files must trigger file-budget: {batch:?}"
  );

  for exempt_path in [
    "ui/src/media/banner.webp",
    "ui/src/media/favicon.ico",
    "ui/src/media/font.woff2",
    "ui/src/media/HERO.PNG",
    "ui/src/media/utf8_asset.png",
  ] {
    let repo_path = RepoPath::new(exempt_path);
    let single = check_file(&vfs, &config, &repo_path).unwrap();
    let expected: Vec<_> = full_batch.iter().filter(|d| d.file == repo_path).cloned().collect();
    assert_eq!(single, expected, "check_file parity mismatch for {exempt_path}");
    assert!(
      !single.iter().any(|d| d.rule == "file-budget"),
      "exempt binary asset {exempt_path} triggered file-budget in check_file: {single:?}"
    );
  }

  for enforced_path in ["ui/src/media/oversized.ts", "ui/src/media/oversized_vector.svg"] {
    let repo_path = RepoPath::new(enforced_path);
    let single = check_file(&vfs, &config, &repo_path).unwrap();
    let mut expected: Vec<_> = full_batch.iter().filter(|d| d.file == repo_path).cloned().collect();
    expected.sort();
    expected.dedup();
    assert_eq!(single, expected, "check_file parity mismatch for {enforced_path}");
    assert_eq!(
      single.iter().filter(|d| d.rule == "file-budget").count(),
      2,
      "enforced oversized text file {enforced_path} must emit byte and line budget errors: {single:?}"
    );
  }
}

#[test]
fn exempts_binary_assets_from_dir_stems_while_enforcing_non_exempt_files() {
  let binary_bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
  let mut vfs = RepoVfs::from_utf8_memory([
    ("ui/src/media/gallery.ts", "export const GALLERY = 1;\n"),
    ("ui/src/media/gallery_test.ts", "export const OK = 1;\n"),
    ("ui/src/media/caption.txt", "caption\n"),
    ("ui/src/crowded_code/alpha.ts", "export const A = 1;\n"),
    ("ui/src/crowded_code/beta.ts", "export const B = 2;\n"),
    ("ui/src/crowded_code/gamma.ts", "export const C = 3;\n"),
  ]);
  for index in 0..15 {
    let pure_asset = format!("ui/src/presets/item_{index:02}.png");
    vfs = vfs.with_overlay(&RepoPath::new(&pure_asset), binary_bytes.clone());
    let mixed_asset = format!("ui/src/media/thumb_{index:02}.webp");
    vfs = vfs.with_overlay(&RepoPath::new(&mixed_asset), binary_bytes.clone());
  }

  let cap_three = binary_asset_config(3);
  let stems = collect_dir_stems(vfs.files(), &cap_three);
  assert!(
    !stems.contains_key("ui/src/presets"),
    "pure binary asset directory must contribute zero logical stems: {stems:?}"
  );
  assert_eq!(
    stems.get("ui/src/media"),
    Some(&BTreeSet::from(["caption".to_owned(), "gallery".to_owned()])),
    "binary assets must not inflate mixed directory stem counts"
  );

  let batch =
    check_vfs_domains(&vfs, &cap_three, &BTreeSet::from([CheckDomain::Topology])).unwrap();
  assert!(
    !batch.iter().any(|d| d.rule == "dir-stems"),
    "<= 3 non-binary stems must stay under cap even with 15+ binary assets: {batch:?}"
  );

  let cap_two = binary_asset_config(2);
  let strict_batch =
    check_vfs_domains(&vfs, &cap_two, &BTreeSet::from([CheckDomain::Topology])).unwrap();
  let strict_stem_dirs: BTreeSet<&str> =
    strict_batch.iter().filter(|d| d.rule == "dir-stems").map(|d| d.file.as_str()).collect();
  assert_eq!(
    strict_stem_dirs,
    BTreeSet::from(["ui/src/crowded_code"]),
    "non-exempt text/code stems above max_dir_stems must still trigger dir-stems: {strict_batch:?}"
  );
  assert!(!strict_stem_dirs.contains("ui/src/presets"));
  assert!(!strict_stem_dirs.contains("ui/src/media"));
}

fn binary_asset_config(max_dir_stems: usize) -> TarskiConfig {
  TarskiConfig {
    general: GeneralConfig {
      binary_asset_extensions: vec![
        ".ico".to_owned(),
        ".png".to_owned(),
        ".webp".to_owned(),
        ".woff2".to_owned(),
      ],
      max_dir_stems,
      max_file_bytes: Some(180),
      max_file_lines: Some(10),
      ..GeneralConfig::default()
    },
    topology: TopologyConfig {
      checked_dir_roots: BTreeSet::from([RepoPath::new("ui/src")]),
      ..TopologyConfig::default()
    },
    ..TarskiConfig::default()
  }
}
