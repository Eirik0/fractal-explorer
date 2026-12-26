//! Imperative-Shell `tarski lsp` host binding disk `RepoVfs` snapshots onto
//! `tarski_lsp::server::LspServer`.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use tarski_core::config::load_config_from_vfs;
use tarski_core::diagnostics::TarskiError;
use tarski_core::vfs::{IgnorePolicy, RepoVfs, scan_empty_dirs_on_disk};
use tarski_lsp::server::{LspServer, VfsLoader};

use crate::repo_io::{discover_repo_files, peek_ignore_policy_on_disk};

pub(crate) fn run_lsp_stdio(
  repo_root: &Path,
  reader: &mut dyn BufRead,
  writer: &mut dyn Write,
) -> Result<u8, TarskiError> {
  let mut server = LspServer::new(repo_root, Box::new(DiskVfsLoader));
  server.run_stdio(reader, writer).map_err(|error| TarskiError::Io {
    path: PathBuf::from("lsp-stdio"),
    source: std::io::Error::other(error.to_string()),
  })
}

struct DiskVfsLoader;

impl VfsLoader for DiskVfsLoader {
  fn load_vfs(&mut self, repo_root: &Path) -> Result<RepoVfs, TarskiError> {
    let ignore_policy = peek_ignore_policy_on_disk(repo_root);
    let files = discover_repo_files(repo_root, ignore_policy)?;
    let vfs = RepoVfs::from_disk_paths(repo_root, &files)?;
    let empty_dirs = match load_config_from_vfs(&vfs) {
      Ok(config) => scan_empty_dirs_on_disk(
        repo_root,
        &config.topology.checked_dir_roots,
        IgnorePolicy::from_use_gitignore(config.general.use_gitignore),
      )?,
      Err(TarskiError::Parse { .. }) => Vec::new(),
      Err(error) => return Err(error),
    };
    Ok(vfs.with_empty_dirs(empty_dirs))
  }
}

#[cfg(test)]
#[path = "lsp_host_test.rs"]
mod tests;
