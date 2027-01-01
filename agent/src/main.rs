//! Proxy ACP do OpenCode para o Zed (extensão OpenCode Manager).
//!
//! Zed inicia este processo como "agent server" (via extension.toml). Ele:
//!   1. Descobre o binário `opencode` (env OPENCODE_MANAGER_BIN, ~/.opencode/bin, PATH).
//!   2. Inicia `opencode acp` como subprocesso e repassa ACP (stdin/stdout) bidirecionalmente.
//!   3. Interpreta o prompt do usuário; se for um comando interno (/usage, /sessions, /oc-help),
//!      responde direto (sem gastar tokens) e não repassa ao OpenCode.
//!   4. Anuncia os comandos internos no menu "/" do editor (`available_commands_update`) e
//!      mostra um card de resumo ao abrir uma thread nova.

mod acp;
mod commands;
mod discover;
mod opencode;
mod report;
mod tokens;

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Context;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::opencode as oc;

/// Contador para ids de elicitation injetados pelo proxy.
static NEXT_ELICITATION_ID: AtomicU64 = AtomicU64::new(1);

/// Estado compartilhado entre os dois sentidos do pipe.
#[derive(Default)]
struct State {
    /// `session/new`|`session/load` em voo: request id → cwd anunciado pelo Zed.
    pending: HashMap<String, PendingSession>,
    /// cwd confirmado por sessionId (usado pelos comandos internos).
    cwd_by_session: HashMap<String, PathBuf>,
    /// sessionId → o opencode já anunciou `available_commands_update` nativo?
    /// (evita que nosso anúncio substitua a lista nativa no Zed.)
    native_commands: HashMap<String, bool>,
    /// sessões vistas no último `/sessions` (índice do form → id ACP),
    /// para resolver a escolha do usuário no elicitation form.
    listed_sessions: Vec<String>,
    /// Elicitations nossos em voo: id do request → sessionId que o pediu.
    pending_elicitation: HashMap<String, String>,
}

struct PendingSession {
    cwd: Option<PathBuf>,
    is_new: bool,
}

/// Quanto tempo esperamos a notificação nativa `available_commands_update` do
/// opencode antes de anunciar nossos comandos sozinhos (evita o menu "/" piscar).
const COMMAND_ANNOUNCE_DELAY: std::time::Duration = std::time::Duration::from_millis(750);

/// Sessão pronta: resposta de `session/new`|`session/load` repassada ao Zed.
struct SessionReady {
    session_id: String,
    is_new: bool,
    cwd: PathBuf,
}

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

    let state = Arc::new(Mutex::new(State::default()));

    // opencode → Zed: repassa tudo, mesclando nossos comandos em
    // `available_commands_update` e disparando o card de resumo quando uma
    // thread nova fica pronta.
    let fwd_state = state.clone();
    let forward_task = tokio::spawn(async move {
        let mut reader = BufReader::new(child_out);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            // Linha vazia do filho (ex.: "\n\n") não é JSON-RPC: se repassada,
            // o cliente interpreta como "Parse error" e o ACP degrada.
            if buf.iter().all(|&b| b == b'\n' || b == b'\r') {
                continue;
            }
            // Normaliza o terminador: o write_stdout adiciona o '\n'; sem isso,
            // um buffer que já termina em '\n' gera "\n\n" (linha vazia) no cliente.
            while buf.last() == Some(&b'\n') || buf.last() == Some(&b'\r') {
                buf.pop();
            }
            let mut out = buf.clone();
            let mut ready = None;
            if let Ok(mut msg) = serde_json::from_slice::<serde_json::Value>(&buf) {
                let (changed, r) = process_from_agent(&mut msg, &fwd_state);
                if changed {
                    if let Ok(v) = serde_json::to_vec(&msg) {
                        out = v;
                    }
                }
                ready = r;
            }
            if tokio::task::block_in_place(|| write_stdout(&out)).is_err() {
                break;
            }
            if let Some(r) = ready {
                tokio::spawn(announce_session(r, fwd_state.clone()));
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
        // Linha vazia do cliente (ex.: "\r\n") não é JSON-RPC: descarta em vez
        // de repassar lixo ao opencode.
        if buf.iter().all(|&b| b == b'\n' || b == b'\r') {
            continue;
        }
        if let Ok(msg) = serde_json::from_slice::<serde_json::Value>(&buf) {
            track_session_setup(&msg, &state);

            // Resposta a um elicitation injetado por nós (menu /sessions).
            if let Some(reply) = handle_elicitation_response(&msg, &state).await {
                if let Some((elicit_sid, out)) = reply {
                    let chunk = acp::agent_message_chunk(&elicit_sid, &out);
                    write_stdout(&serde_json::to_vec(&chunk)?)?;
                }
                continue;
            }

            if let Some((id, session_id, text)) = commands::parse_prompt(&msg) {
                if let Some(kind) = commands::command_kind(&text) {
                    let cwd = resolve_cwd(&state, &session_id, &msg);
                    let sid = session_id.clone();

                    // `/sessions` injeta um elicitation form (menu clicável no
                    // painel); o turno do prompt encerra na hora e a escolha
                    // do usuário volta como resposta do request injetado.
                    if let commands::CommandKind::Sessions(action) = &kind {
                        let listed =
                            tokio::task::spawn_blocking(|| oc::fetch_sessions_menu())
                                .await
                                .unwrap_or_default();
                        if listed.is_empty() {
                            let chunk = acp::agent_message_chunk(
                                &session_id,
                                "_Nenhuma sessão registrada neste projeto._",
                            );
                            write_stdout(&serde_json::to_vec(&chunk)?)?;
                            let done = acp::prompt_end_turn(&id);
                            write_stdout(&serde_json::to_vec(&done)?)?;
                            continue;
                        }
                        let (message, title, current_id) = match action {
                            commands::SessionsAction::Delete => (
                                "🗑 **Apagar sessão** — escolha a que será removida (a conversa é apagada de vez):",
                                "Sessão a apagar",
                                String::new(),
                            ),
                            commands::SessionsAction::Pick => (
                                "**Sessões recentes** — escolha uma; para retomá-la use o seletor de threads (`ctrl+tab`) ou a sidebar (`ctrl+alt+j`):",
                                "Sessão",
                                sid.clone(),
                            ),
                        };
                        let options: Vec<(String, String)> = listed
                            .iter()
                            .take(15)
                            .map(|s| {
                                let mark = if s.id == current_id {
                                    " ← atual"
                                } else {
                                    ""
                                };
                                (s.id.clone(), format!("{} — {}{}", s.title, s.rel_time(), mark))
                            })
                            .collect();
                        let elicit_id = 9_000_000
                            + (NEXT_ELICITATION_ID.fetch_add(1, Ordering::Relaxed) % 100_000)
                                as i64;
                        {
                            let mut st = state.lock().unwrap();
                            st.pending_elicitation
                                .insert(elicit_id.to_string(), sid.clone());
                            if matches!(action, commands::SessionsAction::Delete) {
                                st.pending_elicitation
                                    .insert(format!("{}:action", elicit_id), "delete".into());
                            }
                            st.listed_sessions =
                                listed.iter().take(15).map(|s| s.id.clone()).collect();
                        }
                        let form = acp::elicitation_form(
                            elicit_id,
                            &session_id,
                            message,
                            title,
                            "Escolha entre as sessões recentes deste projeto",
                            &options,
                        );
                        write_stdout(&serde_json::to_vec(&form)?)?;
                        let done = acp::prompt_end_turn(&id);
                        write_stdout(&serde_json::to_vec(&done)?)?;
                        continue;
                    }

                    let (reply, new_mode) = tokio::task::spawn_blocking(move || match kind {
                        commands::CommandKind::Usage(days) => {
                            (report::render_usage(days, &cwd), None)
                        }
                        commands::CommandKind::Mode(mode) => {
                            let reply = report::set_mode(&cwd, &sid, &mode);
                            // confirma o modo no serviço; se mudou, o Zed
                            // é avisado com current_mode_update logo abaixo
                            let confirmed = oc::current_mode(&sid).unwrap_or_default();
                            let changed = if confirmed.is_empty() {
                                None
                            } else {
                                Some(confirmed)
                            };
                            (reply, changed)
                        }
                        commands::CommandKind::Help => (report::help_text(), None),
                        commands::CommandKind::Sessions(_) => unreachable!(),
                    })
                    .await
                    .unwrap_or_else(|_| {
                        ("**Erro interno ao executar comando**".to_string(), None)
                    });
                    let chunk = acp::agent_message_chunk(&session_id, &reply);
                    write_stdout(&serde_json::to_vec(&chunk)?)?;
                    if let Some(mode_id) = new_mode {
                        // sincroniza o dropdown de modos do Zed (o opencode 2.7
                        // não emite current_mode_update por si só)
                        let upd = acp::current_mode_update(&session_id, &mode_id);
                        write_stdout(&serde_json::to_vec(&upd)?)?;
                    }
                    let done = acp::prompt_end_turn(&id);
                    write_stdout(&serde_json::to_vec(&done)?)?;
                    continue;
                }
            }
        }

        // Normaliza o terminador: o filho espera uma linha '\n' exata; sem isso
        // um buffer que já termina em '\n' geraria linhas vazias intercaladas.
        while buf.last() == Some(&b'\n') || buf.last() == Some(&b'\r') {
            buf.pop();
        }
        buf.push(b'\n');

        child_in.write_all(&buf).await?;
        child_in.flush().await?;
    }

    drop(child_in);
    let _ = child.wait().await;
    let _ = forward_task.await;
    Ok::<(), anyhow::Error>(())
}

/// Resposta a um elicitation injetado pelo proxy (menus de /sessions).
/// Devolve `Some((session_id, mensagem))` quando consumiu a mensagem;
/// `Some((sid, None))` quando o usuário cancelou; `None` quando não é nosso.
async fn handle_elicitation_response(
    msg: &serde_json::Value,
    state: &Arc<Mutex<State>>,
) -> Option<Option<(String, String)>> {
    // Só respostas a requests (com id); nossas notificações não têm id de elicitation.
    if msg.get("method").is_some() {
        return None;
    }
    let id_str = id_string(msg.get("id"));
    let Ok(elicit_id) = id_str.parse::<i64>() else {
        return None;
    };
    if !(9_000_000..10_000_000).contains(&elicit_id) {
        return None;
    }
    let (sid, action) = {
        let mut st = state.lock().unwrap();
        let Some(sid) = st.pending_elicitation.remove(&id_str) else {
            return None;
        };
        let action = st
            .pending_elicitation
            .remove(&format!("{}:action", id_str));
        (sid, action)
    };
    let is_delete = action.is_some();

    // result.content: [{type:"text", text:"<id escolhido>"}] ou cancel (erro).
    let choice = msg
        .pointer("/result/content")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|b| b.get("text"))
        .and_then(|t| t.as_str())
        .map(String::from);
    let Some(choice) = choice else {
        return Some(Some((
            sid,
            "_Menu fechado — nenhuma sessão escolhida._".to_string(),
        )));
    };

    if is_delete {
        // Apaga de verdade via serviço/CLI (session/delete do OpenCode).
        let victim = choice.clone();
        let out = tokio::task::spawn_blocking(move || oc::delete_session(&victim))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("falha interna")));
        let text = match out {
            Ok(()) => format!("🗑 Sessão `{}` apagada.", choice),
            Err(e) => format!("**Não consegui apagar:** {}", e),
        };
        return Some(Some((sid, text)));
    }

    // Escolha informativa: o ACP não deixa o agente trocar a thread do Zed;
    // mostramos o que fazer com o picker nativo.
    let picked = choice.clone();
    let title = tokio::task::spawn_blocking(move || oc::session_title_of(&picked))
        .await
        .unwrap_or_default();
    let text = format!(
        "**{}** (`{}`)\n\nPara retomá-la: `ctrl+tab` (seletor de threads) ou `ctrl+alt+j` (sidebar). No Thread History (`ctrl+g`) é possível restaurar, arquivar e apagar.",
        if title.is_empty() { "Sessão escolhida".to_string() } else { title },
        choice
    );
    Some(Some((sid, text)))
}

/// Registra `session/new`/`session/load` enviados pelo Zed: guarda o cwd por
/// request id e se a sessão é nova (para o card de resumo).
fn track_session_setup(msg: &serde_json::Value, state: &Arc<Mutex<State>>) {
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    if !matches!(method, "session/new" | "session/load") {
        return;
    }
    let id = id_string(msg.get("id"));
    if id.is_empty() {
        return;
    }
    let cwd = msg
        .pointer("/params/cwd")
        .and_then(|c| c.as_str())
        .map(PathBuf::from);
    state.lock().unwrap().pending.insert(
        id,
        PendingSession {
            cwd,
            is_new: method == "session/new",
        },
    );
}

/// Ajusta mensagens do opencode antes de irem ao Zed.
/// Devolve `(mensagem alterada?, sessão pronta?)`.
fn process_from_agent(
    msg: &mut serde_json::Value,
    state: &Arc<Mutex<State>>,
) -> (bool, Option<SessionReady>) {
    // Resposta (a session/new|load interessa; erro só limpa o registro).
    if msg.get("result").is_some() || msg.get("error").is_some() {
        let id = id_string(msg.get("id"));
        let pending = state.lock().unwrap().pending.remove(&id);
        let Some(result) = msg.get("result") else {
            return (false, None);
        };
        let Some(session_id) = result
            .get("sessionId")
            .and_then(|v| v.as_str())
            .map(String::from)
        else {
            return (false, None);
        };
        let Some(p) = pending else {
            return (false, None);
        };
        let cwd = p
            .cwd
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        state
            .lock()
            .unwrap()
            .cwd_by_session
            .insert(session_id.clone(), cwd.clone());
        return (
            false,
            Some(SessionReady {
                session_id,
                is_new: p.is_new,
                cwd,
            }),
        );
    }

    // `available_commands_update` do opencode: marca a sessão como "anunciada"
    // e garante nossos comandos na lista (a notificação substitui a lista inteira
    // no Zed, então mesclamos em vez de deixar passar).
    if msg.get("method").and_then(|m| m.as_str()) == Some("session/update")
        && msg.pointer("/params/update/sessionUpdate").and_then(|s| s.as_str())
            == Some("available_commands_update")
    {
        let session_id = msg
            .pointer("/params/sessionId")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        state
            .lock()
            .unwrap()
            .native_commands
            .insert(session_id, true);
        if let Some(arr) = msg
            .pointer_mut("/params/update/availableCommands")
            .and_then(|v| v.as_array_mut())
        {
            let mut changed = false;
            for cmd in commands::internal_commands() {
                let name = cmd.get("name").and_then(|n| n.as_str()).unwrap_or("");
                if !arr
                    .iter()
                    .any(|c| c.get("name").and_then(|n| n.as_str()) == Some(name))
                {
                    arr.push(cmd);
                    changed = true;
                }
            }
            return (changed, None);
        }
    }

    (false, None)
}

/// Anuncia os comandos internos e, em threads novas, envia o card de resumo.
/// O anúncio espera um instante: se o opencode anunciar seus comandos nativos
/// nesse meio-tempo (o normal), a notificação nativa — que o `process_from_agent`
/// já mescla com os nossos — chega primeiro e nós não enviamos nada, evitando
/// o menu "/" piscar (lista de 3 → 73 itens ao abrir a thread).
async fn announce_session(ready: SessionReady, state: Arc<Mutex<State>>) {
    tokio::time::sleep(COMMAND_ANNOUNCE_DELAY).await;
    if !state
        .lock()
        .unwrap()
        .native_commands
        .contains_key(&ready.session_id)
    {
        let cmds = acp::available_commands_update(&ready.session_id, commands::internal_commands());
        let _ = write_stdout(&serde_json::to_vec(&cmds).unwrap_or_default());
    }

    if !ready.is_new {
        return;
    }
    let cwd = ready.cwd;
    let sid = ready.session_id;
    let card = tokio::task::spawn_blocking(move || report::welcome_card(&cwd))
        .await
        .unwrap_or_default();
    if !card.is_empty() {
        let msg = acp::agent_message_chunk(&sid, &card);
        let _ = write_stdout(&serde_json::to_vec(&msg).unwrap_or_default());
    }
}

/// cwd da sessão para os comandos internos: o registrado no `session/new`,
/// ou o fallback do ambiente.
fn resolve_cwd(state: &Arc<Mutex<State>>, session_id: &str, msg: &serde_json::Value) -> PathBuf {
    if let Some(p) = state.lock().unwrap().cwd_by_session.get(session_id) {
        return p.clone();
    }
    discover::cwd_of(msg.get("params").unwrap_or(&serde_json::Value::Null))
}

fn id_string(v: Option<&serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn write_stdout(bytes: &[u8]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(bytes)?;
    out.write_all(b"\n")?;
    out.flush()
}
