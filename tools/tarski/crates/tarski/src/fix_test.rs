use std::collections::BTreeSet;
use std::fs;

use tarski_core::CheckDomain;
use tarski_core::diagnostics::RepoPath;

use super::run_fix_domains;
use crate::run_check_domains;

const POLICY_TOML: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_directory_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"
";

#[test]
fn dry_run_leaves_disk_untouched_while_live_fix_converges_crlf_and_lf_idempotently() {
  let root = std::env::temp_dir().join(format!("tarski_fix_cli_test_{}", std::process::id()));
  drop(fs::remove_dir_all(&root));
  fs::create_dir_all(root.join("src")).expect("create src");
  fs::create_dir_all(root.join("ui")).expect("create ui");

  fs::write(root.join("tarski.toml"), POLICY_TOML).expect("write policy");
  let rust_crlf = concat!(
    "#[must_use]\r\n",
    "#[derive(Serialize, Clone)]\r\n",
    "/// Doc header.\r\n",
    "pub struct Packet;\r\n",
    "pub fn run() -> u32 {\r\n",
    "  1\r\n",
    "}\r\n",
  );
  fs::write(root.join("src/packet.rs"), rust_crlf).expect("write packet.rs");
  fs::write(root.join("src/packet_test.rs"), "#[test]\nfn ok() {\n  assert_eq!(1, 1);\n}\n")
    .expect("write packet_test.rs");

  let css_lf = ".box {\n  /* Token */\n  color: white;\n  display: flex\n}\n";
  fs::write(root.join("ui/app.css"), css_lf).expect("write app.css");

  let all_domains = CheckDomain::all_set();
  let dry_paths = run_fix_domains(&root, &all_domains, true).expect("dry run");
  assert_eq!(dry_paths, vec![RepoPath::new("src/packet.rs"), RepoPath::new("ui/app.css")]);
  assert_eq!(fs::read_to_string(root.join("src/packet.rs")).unwrap(), rust_crlf);
  assert_eq!(fs::read_to_string(root.join("ui/app.css")).unwrap(), css_lf);

  let css_only = BTreeSet::from([CheckDomain::Css]);
  let css_paths = run_fix_domains(&root, &css_only, false).expect("css domain fix");
  assert_eq!(css_paths, vec![RepoPath::new("ui/app.css")]);
  assert_eq!(fs::read_to_string(root.join("src/packet.rs")).unwrap(), rust_crlf);
  assert_eq!(
    fs::read_to_string(root.join("ui/app.css")).unwrap(),
    ".box {\n  display: flex;\n  /* Token */\n  color: white;\n}\n"
  );

  let full_paths = run_fix_domains(&root, &all_domains, false).expect("full fix");
  assert_eq!(full_paths, vec![RepoPath::new("src/packet.rs")]);
  assert_eq!(run_check_domains(&root, &all_domains).unwrap(), Vec::new());

  let fixed_rust = fs::read_to_string(root.join("src/packet.rs")).unwrap();
  assert!(fixed_rust.contains("\r\n"), "CRLF line endings must be preserved");
  assert_eq!(
    fixed_rust,
    "/// Doc header.\r\n#[derive(Clone, Serialize)]\r\n#[must_use]\r\npub struct Packet;\r\n\r\npub fn run() -> u32 {\r\n  1\r\n}\r\n"
  );

  let idempotent = run_fix_domains(&root, &all_domains, false).expect("second fix");
  assert_eq!(idempotent, Vec::<RepoPath>::new());

  drop(fs::remove_dir_all(&root));
}
