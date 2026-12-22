//! Imperative-Shell `tarski lsp` host binding disk `RepoVfs` snapshots onto
//! `tarski_lsp::server::LspServer`.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use tarski_core::config::load_config_from_vfs;
use tarski_core::diagnostics::LintError;
use tarski_core::vfs::{RepoVfs, scan_empty_dirs_on_disk};
use tarski_lsp::server::{LspServer, VfsLoader};

use crate::repo_io::discover_repo_files;

pub(crate) fn run_lsp_stdio(
  repo_root: &Path,
  reader: &mut dyn BufRead,
  writer: &mut dyn Write,
) -> Result<u8, LintError> {
  let mut server = LspServer::new(repo_root, Box::new(DiskVfsLoader));
  server.run_stdio(reader, writer).map_err(|err| LintError::Io {
    path: PathBuf::from("lsp-stdio"),
    source: std::io::Error::other(err.to_string()),
  })
}

struct DiskVfsLoader;

impl VfsLoader for DiskVfsLoader {
  fn load_vfs(&mut self, repo_root: &Path) -> Result<RepoVfs, LintError> {
    let files = discover_repo_files(repo_root)?;
    let vfs = RepoVfs::from_disk_paths(repo_root, &files)?;
    let empty_dirs = match load_config_from_vfs(&vfs) {
      Ok(cfg) => scan_empty_dirs_on_disk(repo_root, &cfg.topology.checked_dir_roots)?,
      Err(LintError::Parse { .. }) => Vec::new(),
      Err(err) => return Err(err),
    };
    Ok(vfs.with_empty_dirs(empty_dirs))
  }
}

#[cfg(test)]
#[path = "lsp_host_test.rs"]
mod tests;
