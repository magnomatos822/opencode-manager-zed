//! Relatórios em Markdown para os comandos internos (/usage, /sessions, /oc-help).

use crate::opencode;
use crate::tokens::fmt_int;

/// Relatório de consumo dos últimos `days` dias (None = tudo).
pub fn render_usage(days: Option<u32>, cwd: &std::path::Path) -> String {
    let stats = match opencode::fetch_stats(days, cwd) {
        Ok(s) => s,
        Err(e) => return format!("**Erro ao consultar consumo:** {}", e),
    };

    let mut out = String::new();
    out.push_str(&format!("## 📊 Consumo OpenCode — {}\n\n", period_label(days)));
    out.push_str(&format!(
        "| | sessões | prompts | steps |\n|---|---|---|---|\n| **Totais** | {} | {} | {} |\n\n",
        stats.sessions, stats.prompts, stats.steps
    ));
    out.push_str(&format!(
        "**Tokens** — entrada: {} · saída: {} · raciocínio: {} · cache lido: {}\n\n",
        fmt_int(stats.input),
        fmt_int(stats.output),
        fmt_int(stats.reasoning),
        fmt_int(stats.cache_read),
    ));
    out.push_str(&format!("**Custo acumulado:** ${:.2}\n\n", stats.cost));

    if !stats.models.is_empty() {
        out.push_str("### Por modelo\n\n");
        out.push_str("| modelo | steps | in | out | cache read | custo |\n");
        out.push_str("|---|---|---|---|---|---|\n");
        for m in &stats.models {
            let name = match &m.variant {
                Some(v) => format!("{}/{} ({})", m.provider, m.model, v),
                None => format!("{}/{}", m.provider, m.model),
            };
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | ${:.2} |\n",
                name,
                m.steps,
                fmt_int(m.input),
                fmt_int(m.output),
                fmt_int(m.cache_read),
                m.cost
            ));
        }
        out.push('\n');
    }

    out.push_str("_Dica: `/usage 30` para últimos 30 dias · `/usage all` para tudo._");
    out
}

pub fn render_sessions(cwd: &std::path::Path, max: u32) -> String {
    match opencode::fetch_sessions(cwd, max) {
        Ok(sessions) if sessions.is_empty() => {
            "_Nenhuma sessão registrada neste projeto._".to_string()
        }
        Ok(sessions) => {
            let mut out = String::from("## 🗂️ Sessões recentes\n\n");
            for s in &sessions {
                out.push_str(&format!(
                    "- **{}** — `{}` · {}\n",
                    s.title,
                    s.id,
                    rel_time(s.updated_ms)
                ));
            }
            out
        }
        Err(e) => format!("**Erro ao listar sessões:** {}", e),
    }
}

pub fn help_text() -> String {
    r#"## Comandos disponíveis (não consomem tokens)

- `/usage` — consumo dos últimos 7 dias (tokens, custo, por modelo)
- `/usage 30` — últimos 30 dias · `/usage all` — tudo
- `/sessions` — sessões recentes deste projeto
- `/oc-help` — esta ajuda

Os comandos também aparecem no menu "/" do editor. Qualquer outra mensagem é enviada normalmente ao OpenCode."#
        .to_string()
}

/// Card de resumo exibido quando uma thread nova é aberta no Zed.
/// Consulta o CLI local; qualquer falha devolve texto vazio (sem card).
pub fn welcome_card(cwd: &std::path::Path) -> String {
    let stats = match opencode::fetch_stats(Some(7), cwd) {
        Ok(s) => s,
        Err(_) => return String::new(),
    };
    format!(
        "### 👋 OpenCode Manager\n\nÚltimos 7 dias neste projeto: **{}** sessões · **{}** prompts · **{}** tokens de entrada · **{}** de saída · custo **US$ {:.2}**\n\nDigite `/` para ver os comandos — `/usage`, `/sessions` e `/oc-help` respondem na hora, sem gastar tokens.",
        fmt_int(stats.sessions),
        fmt_int(stats.prompts),
        fmt_int(stats.input),
        fmt_int(stats.output),
        stats.cost
    )
}

fn period_label(days: Option<u32>) -> String {
    match days {
        Some(0) => "hoje".into(),
        Some(d) => format!("últimos {} dias", d),
        None => "todo o histórico".into(),
    }
}

fn rel_time(ms: i64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_time_units() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert_eq!(rel_time(now - 30_000), "agora");
        assert_eq!(rel_time(now - 120_000), "há 2 min");
        assert_eq!(rel_time(now - 7_200_000), "há 2 h");
        assert_eq!(rel_time(now - 172_800_000), "há 2 d");
    }

    #[test]
    fn welcome_card_mentions_commands() {
        // Sem CLI disponível vazio; com CLI, cita os comandos.
        let card = welcome_card(std::path::Path::new("."));
        assert!(card.is_empty() || card.contains("/usage"));
    }
}
