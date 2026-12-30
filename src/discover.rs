//! Descoberta do binário do OpenCode.
//!
//! Ordem: variável de ambiente `OPENCODE_MANAGER_BIN` → `~/.opencode/bin/opencode` → `opencode` no PATH.

use std::path::PathBuf;

use anyhow::Result;

pub fn find_opencode() -> Result<PathBuf> {
    if let Ok(path) = std::env::var("OPENCODE_MANAGER_BIN") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Ok(p);
        }
    }

    if let Some(home) = dirs_home() {
        let p = home.join(".opencode/bin/opencode");
        if p.is_file() {
            return Ok(p);
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("opencode");
            if p.is_file() {
                return Ok(p);
            }
        }
    }

    anyhow::bail!("binário `opencode` não encontrado (tente OPENCODE_MANAGER_BIN=/caminho/opencode)")
}

/// Diretório de trabalho enviado pelo Zed no `session/new`; cai para o cwd do processo.
pub fn cwd_of(msg: &serde_json::Value) -> PathBuf {
    msg.get("cwd")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}
