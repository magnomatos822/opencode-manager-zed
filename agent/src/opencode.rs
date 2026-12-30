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

/// Sessão recente no formato de `opencode session list --format json`.
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    #[allow(dead_code)] // mantido para uso futuro (filtro por diretório/projeto)
    pub directory: String,
    #[allow(dead_code)]
    pub created_ms: i64,
    pub updated_ms: i64,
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

/// Lista as sessões mais recentes do projeto atual.
pub fn fetch_sessions(cwd: &std::path::Path, max: u32) -> Result<Vec<SessionInfo>> {
    let raw = run_cli(
        &["session", "list", "--format", "json", "--max-count", &max.to_string()],
        cwd,
    )?;
    let arr: serde_json::Value = serde_json::from_str(&raw)?;
    let mut out = Vec::new();
    if let Some(items) = arr.as_array() {
        for it in items {
            out.push(SessionInfo {
                id: it.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
                title: it
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .into(),
                directory: it
                    .get("directory")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .into(),
                created_ms: it.get("created").and_then(|v| v.as_i64()).unwrap_or(0),
                updated_ms: it.get("updated").and_then(|v| v.as_i64()).unwrap_or(0),
            });
        }
    }
    Ok(out)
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
}
