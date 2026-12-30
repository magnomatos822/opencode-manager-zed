//! Proxy ACP do OpenCode para o Zed (extensão OpenCode Manager).
//!
//! Zed inicia este processo como "agent server" (via extension.toml). Ele:
//!   1. Descobre o binário `opencode` (env OPENCODE_MANAGER_BIN, ~/.opencode/bin, PATH).
//!   2. Inicia `opencode acp` como subprocesso e repassa ACP (stdin/stdout) bidirecionalmente.
//!   3. Interpreta o prompt do usuário; se for um comando interno (/usage, /sessions, /oc-help),
//!      responde direto (sem gastar tokens) e não repassa ao OpenCode.

mod acp;
mod commands;
mod discover;
mod opencode;
mod report;
mod tokens;

use std::io::Write;
use std::process::Stdio;

use anyhow::Context;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use acp::PROTOCOL_VERSION;

fn main() -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(async_main())
}

async fn async_main() -> anyhow::Result<()> {
    let exe = discover::find_opencode()?;
    let mut child = Command::new(&exe)
        .arg("acp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let child_out = child.stdout.take().context("sem stdout do opencode")?;
    let mut child_in = child.stdin.take().context("sem stdin do opencode")?;

    // Reencaminha tudo que o opencode manda para o stdout do proxy (logo, para o Zed).
    let forward_task = tokio::spawn(async move {
        let mut reader = BufReader::new(child_out);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if buf.last() != Some(&b'\n') {
                buf.push(b'\n');
            }
            let copy = buf.clone();
            if tokio::task::block_in_place(|| {
                std::io::stdout()
                    .write_all(&copy)
                    .and_then(|_| std::io::stdout().flush())
            })
            .is_err()
            {
                break;
            }
        }
    });

    // Loop principal: lê linhas ACP do Zed (stdin), repassa ao opencode,
    // interceptando prompts que sejam comandos internos.
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf).await?;
        if n == 0 {
            break; // stdin fechou: encerra o subprocesso via kill_on_drop
        }
        if buf.last() != Some(&b'\n') {
            buf.push(b'\n');
        }
        let parsed = serde_json::from_slice::<serde_json::Value>(&buf).ok();

        if let Some((id, session_id, text)) = parsed.as_ref().and_then(commands::parse_prompt) {
            if let Some(kind) = commands::command_kind(&text) {
                let cwd = discover::cwd_of(parsed.as_ref().unwrap());
                let reply = tokio::task::spawn_blocking(move || match kind {
                    commands::CommandKind::Usage => report::render_usage(Some(7), &cwd),
                    commands::CommandKind::Sessions => report::render_sessions(&cwd, 10),
                    commands::CommandKind::Help => report::help_text(),
                });
                let text_reply = reply
                    .await
                    .unwrap_or_else(|_| "**Erro interno ao executar comando**".to_string());
                let chunk = acp::agent_message_chunk(&session_id, &text_reply);
                write_stdout(&serde_json::to_vec(&chunk)?)?;
                let done = acp::prompt_end_turn(&id);
                write_stdout(&serde_json::to_vec(&done)?)?;
                continue;
            }
        }

        child_in.write_all(&buf).await?;
        child_in.flush().await?;
    }

    drop(child_in);
    let _ = child.wait().await;
    let _ = forward_task.await;
    Ok::<(), anyhow::Error>(())
}

fn write_stdout(bytes: &[u8]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(bytes)?;
    out.write_all(b"\n")?;
    out.flush()
}

// Referencia o const para não warnings em builds futuros.
const _: i64 = PROTOCOL_VERSION;
