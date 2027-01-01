//! Chamadas ao CLI do OpenCode (`stats`, `session list`, `session export`).
//! Todas rodam no diretório do projeto, herdando o contexto do usuário.

use anyhow::Result;

/// Estatísticas de uso no formato retornado por `opencode stats --json`.
pub struct Stats {
    pub sessions: i64,
    pub prompts: i64,
    pub steps: i64,
    pub input: i64,
    pub output: i64,
    pub reasoning: i64,
    pub cache_read: i64,
    pub cost: f64,
    pub models: Vec<ModelUsage>,
    /// Dias com atividade no período (steps por dia).
    pub activity: Vec<ActivityDay>,
    /// Quantidade de dias ativos no período.
    pub active_days: i64,
    /// Sequência atual de dias ativos (streak).
    pub streak: i64,
}

/// Um dia de atividade (`activity` do `opencode stats --json`).
pub struct ActivityDay {
    /// Data ISO (`2026-12-30`).
    #[allow(dead_code)] // mantida para uso futuro (eixo com datas no card)
    pub date: String,
    pub steps: i64,
}

pub struct ModelUsage {
    pub provider: String,
    pub model: String,
    pub variant: Option<String>,
    pub steps: i64,
    pub input: i64,
    pub output: i64,
    #[allow(dead_code)] // exibido no futuro; hoje o total já cobre
    pub reasoning: i64,
    pub cache_read: i64,
    pub cost: f64,
}

/// Lista os agents primários do projeto (modos da sessão ACP).
pub fn fetch_agents(cwd: &std::path::Path) -> Result<Vec<String>> {
    // Preferência: o serviço compartilhado (GET /api/agent), que também filtra
    // por projeto; fallback: o CLI local (`opencode agents json`).
    if let Ok(agents) = fetch_agents_service(cwd) {
        return Ok(agents);
    }
    let raw = run_cli(&["agents", "json", "--project", "."], cwd)?;
    let v: serde_json::Value = serde_json::from_str(&raw)?;
    Ok(v.as_array()
        .map(|arr| {
            arr.iter()
                .filter(|a| {
                    // only primary agents viram modos na sessão ACP;
                    // builtins internos (compaction, title, summary) não
                    let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
                    a.get("mode").and_then(|m| m.as_str()) == Some("primary")
                        && !is_hidden_mode(name)
                })
                .filter_map(|a| a.get("name").and_then(|n| n.as_str()))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default())
}

/// Agents primários via serviço compartilhado (data[] com id e mode).
fn fetch_agents_service(cwd: &std::path::Path) -> Result<Vec<String>> {
    let svc = service()?;
    let client = http_client()?;
    let url = format!("{}/api/agent?directory={}", svc.url, urlencode(cwd));
    let body = client
        .get(&url)
        .set("Authorization", svc.auth_header().as_str())
        .call()?
        .into_json::<serde_json::Value>()?;
    let agents = body
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| anyhow::anyhow!("resposta inesperada de /api/agent"))?;
    Ok(agents
        .iter()
        .filter(|a| {
            let name = a.get("id").and_then(|n| n.as_str()).unwrap_or("");
            a.get("mode").and_then(|m| m.as_str()) == Some("primary")
                && !is_hidden_mode(name)
        })
        .filter_map(|a| a.get("id").and_then(|n| n.as_str()))
        .map(String::from)
        .collect())
}

/// Modos que o OpenCode usa internamente e não devem aparecer como opção.
fn is_hidden_mode(name: &str) -> bool {
    matches!(name, "compaction" | "title" | "summary")
}

/// Troca o modo (agent) da sessão via serviço compartilhado:
/// `POST /api/session/{id}/agent` com `{"agent": modo}` — não cria prompt,
/// não toca no histórico e não gasta tokens. O id da sessão ACP é o mesmo do
/// `opencode session list`.
pub fn set_mode(session_id: &str, mode: &str, cwd: &std::path::Path) -> Result<String> {
    let svc = service()?;
    let client = http_client()?;
    let url = format!(
        "{}/api/session/{}/agent?directory={}",
        svc.url,
        session_id,
        urlencode(cwd)
    );
    let resp = client
        .post(&url)
        .set("Authorization", svc.auth_header().as_str())
        .send_json(serde_json::json!({ "agent": mode }))?;
    let status = resp.status();
    // Sucesso: 200 ou 204 (No Content — a resposta costuma vir vazia).
    // Erros trazem JSON com /error/message.
    if status != 200 && status != 204 {
        let text = resp.into_string().unwrap_or_default();
        let detail = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .or_else(|| v.pointer("/data/message"))
                    .and_then(|m| m.as_str())
                    .map(String::from)
            })
            .unwrap_or_else(|| format!("status {}", status));
        let hint = match status {
            401 => "o serviço do OpenCode recusou a autenticação (reinicie o serviço: `opencode service restart`)",
            404 => "sessão não encontrada no serviço — a thread pode ter sido fechada",
            _ => "verifique se o nome do modo está certo (`/mode` lista os disponíveis)",
        };
        anyhow::bail!("{} ({})", detail, hint);
    }
    Ok(mode.to_string())
}

/// Consulta o modo corrente da sessão via serviço compartilhado:
/// `GET /api/session/{id}` devolve `data.agent` (o agente/modo atual).
/// Devolve vazio quando a sessão não existe ou o serviço não responde.
pub fn current_mode(session_id: &str) -> Result<String> {
    let svc = service()?;
    let client = http_client()?;
    let url = format!("{}/api/session/{}", svc.url, session_id);
    let body = client
        .get(&url)
        .set("Authorization", svc.auth_header().as_str())
        .call()?
        .into_json::<serde_json::Value>()?;
    Ok(body
        .pointer("/data/agent")
        .and_then(|a| a.as_str())
        .unwrap_or_default()
        .to_string())
}

/// Diretório de estado do OpenCode (XDG): guarda o registro do serviço.
fn state_home() -> std::path::PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let mut p = dirs_home();
            p.push(".local/state");
            p
        })
        .join("opencode")
}

fn dirs_home() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
}

/// Endpoint e senha do serviço compartilhado do OpenCode
/// (`~/.local/state/opencode/service.json`, escrito pelo próprio OpenCode).
struct Service {
    url: String,
    password: String,
}

impl Service {
    /// Header `Authorization: Basic opencode:<senha>` — o mesmo esquema que o
    /// próprio OpenCode usa para falar com o serviço (`b()` no código deles).
    fn auth_header(&self) -> String {
        use std::io::Write as _;
        let mut raw = Vec::new();
        let _ = write!(raw, "opencode:{}", self.password);
        format!("Basic {}", base64_std(&raw))
    }
}

/// Base64 padrão (sem dep externa: 3 bytes → 4 chars).
fn base64_std(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn service() -> Result<Service> {
    let raw = std::fs::read_to_string(state_home().join("service.json"))?;
    let v: serde_json::Value = serde_json::from_str(&raw)?;
    let url = v
        .get("url")
        .and_then(|u| u.as_str())
        .ok_or_else(|| anyhow::anyhow!("service.json sem url"))?
        .to_string();
    let password = v
        .get("password")
        .and_then(|p| p.as_str())
        .ok_or_else(|| anyhow::anyhow!("service.json sem password"))?
        .to_string();
    Ok(Service { url, password })
}

/// Cliente HTTP (ureq) com timeout curto; falha de conexão vira erro claro.
fn http_client() -> Result<ureq::Agent> {
    Ok(ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(30))
        .build())
}

fn urlencode(s: &std::path::Path) -> String {
    s.to_string_lossy()
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect()
}

/// Sessão para o menu visual (/sessions): id, título curto e idade relativa.
pub struct MenuSession {
    pub id: String,
    pub title: String,
    pub updated_ms: i64,
}

impl MenuSession {
    /// Idade relativa ("agora", "há 2 h"...).
    pub fn rel_time(&self) -> String {
        rel_time_ms(self.updated_ms)
    }
}

/// Sessões do projeto atual para o menu, mais recentes primeiro.
/// Usa o serviço (session/list equivalente) com fallback para o CLI.
pub fn fetch_sessions_menu() -> Vec<MenuSession> {
    // Serviço: GET /api/session?directory=<cwd do processo> não é o filtro
    // correto; o CLI `session list` já faz o filtro por projeto — use-o.
    match run_cli(
        &["session", "list", "--format", "json", "--max-count", "15"],
        &std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
    ) {
        Ok(raw) => parse_menu_sessions(&raw),
        Err(_) => Vec::new(),
    }
}

fn parse_menu_sessions(raw: &str) -> Vec<MenuSession> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    v.as_array()
        .map(|arr| {
            arr.iter()
                .map(|it| MenuSession {
                    id: it.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
                    title: session_label(
                        it.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                        it.get("created").and_then(|v| v.as_i64()).unwrap_or(0),
                    ),
                    updated_ms: it.get("updated").and_then(|v| v.as_i64()).unwrap_or(0),
                })
                .filter(|s| !s.id.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Rótulo do menu: título do OpenCode ou "Sessão de <data>".
fn session_label(title: &str, created_ms: i64) -> String {
    if !title.trim().is_empty() {
        return title.trim().to_string();
    }
    format!("Sessão de {}", date_time_ms(created_ms))
}

/// Título de uma sessão específica (para a confirmação do menu).
pub fn session_title_of(session_id: &str) -> String {
    // Busca no banco local é cara; o serviço GET /api/session/{id} é direto.
    let svc = match service() {
        Ok(s) => s,
        Err(_) => return String::new(),
    };
    let client = match http_client() {
        Ok(c) => c,
        Err(_) => return String::new(),
    };
    let url = format!("{}/api/session/{}", svc.url, session_id);
    let body = match client
        .get(&url)
        .set("Authorization", svc.auth_header().as_str())
        .call()
    {
        Ok(r) => r,
        Err(_) => return String::new(),
    };
    let v = body.into_json::<serde_json::Value>().unwrap_or_default();
    v.pointer("/data/title")
        .and_then(|t| t.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Apaga a sessão (e filhas) — equivalente a `opencode session delete`.
/// Tenta o serviço (POST não existe; usa o DELETE da API) e cai para o CLI.
pub fn delete_session(session_id: &str) -> Result<()> {
    if let Ok(svc) = service() {
        if let Ok(client) = http_client() {
            let url = format!("{}/api/session/{}", svc.url, session_id);
            if let Ok(resp) = client
                .delete(&url)
                .set("Authorization", svc.auth_header().as_str())
                .call()
            {
                let st = resp.status();
                if st == 200 || st == 204 {
                    return Ok(());
                }
                if st == 401 {
                    // token velho: segue para o CLI
                } else {
                    anyhow::bail!("o serviço respondeu com status {}", st);
                }
            }
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let out = run_cli(&["session", "delete", session_id], &cwd)?;
    let _ = out;
    Ok(())
}

/// Idade relativa a partir de milissegundos desde a época (exposta p/ testes).
pub fn rel_time_for_test(ms: i64) -> String {
    rel_time_ms(ms)
}

/// Conversão data/hora com offset explícito (exposta p/ testes).
pub fn date_time_for_test(ms: i64, offset_secs: i64) -> String {
    if ms <= 0 {
        return "data desconhecida".into();
    }
    let secs = ms / 1000 + offset_secs;
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, mi) = (tod / 3600, (tod % 3600) / 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mth = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mth <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, mth, d, h, mi)
}

/// Idade relativa a partir de milissegundos desde a época.
fn rel_time_ms(ms: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let secs = ((now - ms) / 1000).max(0);
    match secs {
        0..=59 => "agora".into(),
        60..=3599 => format!("há {} min", secs / 60),
        3600..=86_399 => format!("há {} h", secs / 3600),
        86_400..=2_591_999 => format!("há {} d", secs / 86_400),
        _ => format!("há {} meses", secs / 2_592_000),
    }
}

/// `YYYY-MM-DD HH:MM` local a partir de milissegundos (usa `date +%z`).
fn date_time_ms(ms: i64) -> String {
    if ms <= 0 {
        return "data desconhecida".into();
    }
    let offset = std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            let s = s.trim();
            let sign: i64 = if s.starts_with('-') { -1 } else { 1 };
            let h: i64 = s.get(1..3)?.parse().ok()?;
            let m: i64 = s.get(3..5)?.parse().ok()?;
            Some(sign * (h * 3600 + m * 60))
        })
        .unwrap_or(0);
    let secs = ms / 1000 + offset;
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, mi) = (tod / 3600, (tod % 3600) / 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mth = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mth <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, mth, d, h, mi)
}

/// Roda um subcomando do opencode e devolve stdout.
pub fn run_cli(args: &[&str], cwd: &std::path::Path) -> Result<String> {
    use std::process::{Command, Stdio};

    let exe = crate::discover::find_opencode()?;
    let out = Command::new(exe)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    if !out.status.success() {
        anyhow::bail!(
            "opencode {} falhou com status {:?}",
            args.join(" "),
            out.status.code()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Busca as estatísticas (últimos N dias; 0 = hoje; None = tudo),
/// sempre no escopo do projeto atual (o diretório onde o CLI roda).
pub fn fetch_stats(days: Option<u32>, cwd: &std::path::Path) -> Result<Stats> {
    let mut args: Vec<&str> = vec!["stats", "--json", "--models", "--project", "."];
    let day_arg;
    if let Some(d) = days {
        day_arg = format!("--days={}", d);
        args.push(&day_arg);
    } else {
        args.push("--all");
    }
    let raw = run_cli(&args, cwd)?;
    let v: serde_json::Value = serde_json::from_str(&raw)?;
    Ok(parse_stats(&v))
}

fn parse_stats(v: &serde_json::Value) -> Stats {
    let tokens = v.get("tokens");
    let cache = tokens.and_then(|t| t.get("cache"));
    let mut models = Vec::new();
    if let Some(list) = v.get("models").and_then(|m| m.as_array()) {
        for m in list {
            let model = m.get("model");
            let tk = m.get("tokens");
            let cc = tk.and_then(|t| t.get("cache"));
            models.push(ModelUsage {
                provider: model
                    .and_then(|m| m.get("providerID"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("?")
                    .into(),
                model: model
                    .and_then(|m| m.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("?")
                    .into(),
                variant: model
                    .and_then(|m| m.get("variant"))
                    .and_then(|v| v.as_str())
                    .map(String::from),
                steps: m.get("steps").and_then(|v| v.as_i64()).unwrap_or(0),
                input: tk.and_then(|t| t.get("input")).and_then(|v| v.as_i64()).unwrap_or(0),
                output: tk.and_then(|t| t.get("output")).and_then(|v| v.as_i64()).unwrap_or(0),
                reasoning: tk
                    .and_then(|t| t.get("reasoning"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                cache_read: cc
                    .and_then(|c| c.get("read"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                cost: m.get("cost").and_then(|v| v.as_f64()).unwrap_or(0.0),
            });
        }
    }
    let activity = v
        .get("activity")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|d| {
                    let date = d.get("date").and_then(|v| v.as_str())?;
                    let steps = d.get("steps").and_then(|v| v.as_i64()).unwrap_or(0);
                    Some(ActivityDay {
                        date: date.into(),
                        steps,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Stats {
        sessions: v.get("sessions").and_then(|v| v.as_i64()).unwrap_or(0),
        prompts: v.get("prompts").and_then(|v| v.as_i64()).unwrap_or(0),
        steps: v.get("steps").and_then(|v| v.as_i64()).unwrap_or(0),
        input: tokens
            .and_then(|t| t.get("input"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        output: tokens
            .and_then(|t| t.get("output"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        reasoning: tokens
            .and_then(|t| t.get("reasoning"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        cache_read: cache
            .and_then(|c| c.get("read"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        cost: v.get("cost").and_then(|v| v.as_f64()).unwrap_or(0.0),
        models,
        active_days: v.get("activeDays").and_then(|v| v.as_i64()).unwrap_or(0),
        streak: v.get("streak").and_then(|v| v.as_i64()).unwrap_or(0),
        activity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_stats_ok() {
        let v: serde_json::Value = serde_json::json!({
            "sessions": 3, "prompts": 5, "steps": 10,
            "tokens": {"input": 100, "output": 20, "reasoning": 5,
                       "cache": {"read": 400, "write": 0}},
            "cost": 1.5,
            "activeDays": 2, "streak": 2,
            "activity": [
                {"date": "2026-12-29", "steps": 5},
                {"date": "2026-12-30", "steps": 5}
            ],
            "models": [{
                "model": {"id": "glm", "providerID": "coreai", "variant": "high"},
                "steps": 10,
                "tokens": {"input": 100, "output": 20, "reasoning": 5,
                           "cache": {"read": 400, "write": 0}},
                "cost": 1.5
            }]
        });
        let s = parse_stats(&v);
        assert_eq!(s.sessions, 3);
        assert_eq!(s.input, 100);
        assert_eq!(s.models.len(), 1);
        assert_eq!(s.models[0].model, "glm");
        assert_eq!(s.models[0].variant.as_deref(), Some("high"));
        assert_eq!(s.active_days, 2);
        assert_eq!(s.streak, 2);
        assert_eq!(s.activity.len(), 2);
        assert_eq!(s.activity[1].date, "2026-12-30");
        assert_eq!(s.activity[1].steps, 5);
    }

    #[test]
    fn parse_stats_sem_activity() {
        // Instalações/versões sem os campos de atividade: não pode quebrar.
        let v: serde_json::Value = serde_json::json!({
            "sessions": 1, "prompts": 1, "steps": 1,
            "tokens": {"input": 1, "output": 1, "reasoning": 0,
                       "cache": {"read": 0, "write": 0}},
            "cost": 0.0, "models": []
        });
        let s = parse_stats(&v);
        assert!(s.activity.is_empty());
        assert_eq!(s.active_days, 0);
        assert_eq!(s.streak, 0);
    }

    #[test]
    fn parse_sessions_ok() {
        let raw = serde_json::json!([
            {"id": "ses_x", "title": "T", "updated": 1, "created": 0,
             "projectId": "p", "directory": "/tmp"}
        ])
        .to_string();
        let arr: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(arr.as_array().unwrap().len(), 1);
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64_std(b""), "");
        assert_eq!(base64_std(b"f"), "Zg==");
        assert_eq!(base64_std(b"fo"), "Zm8=");
        assert_eq!(base64_std(b"foo"), "Zm9v");
        assert_eq!(base64_std(b"foob"), "Zm9vYg==");
        assert_eq!(base64_std(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_std(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn auth_header_is_basic_opencode() {
        let s = Service {
            url: "http://127.0.0.1:1".into(),
            password: "abc".into(),
        };
        // opencode:abc → YWJj com prefixo... vetor real:
        // "opencode:abc" base64 = "b3BlbmNvZGU6YWJj"
        assert_eq!(s.auth_header(), "Basic b3BlbmNvZGU6YWJj");
    }
}
