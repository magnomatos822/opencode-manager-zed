//! Descoberta do binário do OpenCode.
//!
//! Ordem: variável de ambiente `OPENCODE_MANAGER_BIN` → `~/.opencode/bin/opencode` → `opencode` no PATH.
//! Funciona em qualquer usuário/máquina: nada é fixo, o `home` e o `PATH` são os do usuário.

use std::path::PathBuf;

use anyhow::Result;

/// Nomes candidatos para o executável do OpenCode.
#[cfg(windows)]
const BIN_NAMES: [&str; 2] = ["opencode.exe", "opencode"];
#[cfg(not(windows))]
const BIN_NAMES: [&str; 1] = ["opencode"];

pub fn find_opencode() -> Result<PathBuf> {
    // 1. Override explícito (definido pelo Zed ou pelo usuário).
    if let Ok(path) = std::env::var("OPENCODE_MANAGER_BIN") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Ok(p);
        }
    }

    // 2. Instalação padrão do instalador oficial do OpenCode: ~/.opencode/bin.
    if let Some(home) = dirs_home() {
        let bin_dir = home.join(".opencode").join("bin");
        for name in BIN_NAMES {
            let p = bin_dir.join(name);
            if p.is_file() {
                return Ok(p);
            }
        }
    }

    // 3. Qualquer lugar no PATH do usuário.
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in BIN_NAMES {
                let p = dir.join(name);
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }

    anyhow::bail!(
        "binário `opencode` não encontrado — instale o OpenCode (https://opencode.ai/docs) \
         ou defina OPENCODE_MANAGER_BIN com o caminho do executável"
    )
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
    // Unix: $HOME · Windows: %USERPROFILE% (funciona para qualquer usuário logado)
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_detects_unix_or_windows_var() {
        // Em qualquer plataforma, uma das duas variáveis existe num ambiente de usuário.
        assert!(dirs_home().is_some());
    }

    #[test]
    fn cwd_falls_back_to_dot() {
        let p = cwd_of(&serde_json::json!({}));
        assert!(!p.as_os_str().is_empty());
    }
}
