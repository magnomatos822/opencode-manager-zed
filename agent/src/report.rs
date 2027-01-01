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
    out.push_str(&format!("## 📊 Consumo OpenCode — {}\n\n", period_label(days)));    out.push_str(&format!(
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

    if !stats.activity.is_empty() {
        out.push_str(&activity_line(&stats.activity, stats.active_days, stats.streak));
    }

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

/// Versão com a thread atual marcada: o id da sessão ACP em uso é o mesmo
/// id que o OpenCode lista em `session list`, então dá para destacar.
pub fn help_text() -> String {
    r#"## Comandos disponíveis (não consomem tokens)

- `/usage` — consumo dos últimos 7 dias (tokens, custo, por modelo)
- `/usage hoje` — só hoje · `/usage 30` — últimos 30 dias · `/usage all` — tudo
- `/sessions` — menu visual das sessões (escolha clicável)
- `/sessions rm` — menu para apagar uma sessão
- `/mode plan` — troca o modo da sessão atual · `/mode build` — volta ao modo normal
  - `/mode` sem argumento mostra os modos disponíveis
- `/oc-help` — esta ajuda

Os comandos também aparecem no menu "/" do editor. Qualquer outra mensagem é enviada normalmente ao OpenCode."#
        .to_string()
}

/// Resposta do `/mode` sem argumento: modos disponíveis e o corrente.
pub fn render_modes(cwd: &std::path::Path, session_id: &str) -> String {
    let mut out = String::from("## 🔀 Modos disponíveis\n\n");
    let listed = match opencode::fetch_agents(cwd) {
        Ok(agents) if !agents.is_empty() => {
            for a in &agents {
                out.push_str(&format!("- `/mode {}`\n", a));
            }
            true
        }
        _ => false,
    };
    if !listed {
        out.push_str("- `/mode build`\n- `/mode plan`\n");
    }
    match opencode::current_mode(session_id) {
        Ok(cur) if !cur.is_empty() => {
            out.push_str(&format!("\nModo atual: **{}**\n", cur));
        }
        _ => {}
    }
    out
}

/// Resposta do `/mode <modo>`: troca o modo da sessão atual.
/// Devolve a mensagem para o usuário (erro amigável quando não der).
pub fn set_mode(cwd: &std::path::Path, session_id: &str, mode: &str) -> String {
    if mode.is_empty() {
        return render_modes(cwd, session_id);
    }
    // valida contra os agents primários do projeto (quando conhecidos)
    if let Ok(agents) = opencode::fetch_agents(cwd) {
        if !agents.is_empty() && !agents.iter().any(|a| a.eq_ignore_ascii_case(mode)) {
            return format!(
                "**Modo `{}` não existe neste projeto.** Disponíveis: {}\n\nDica: `/mode` sem argumento lista os modos.",
                mode,
                agents.join(", ")
            );
        }
    }
    match opencode::set_mode(session_id, mode, cwd) {
        Ok(confirmed) => {
            let mut out = format!("✅ Modo alterado para **{}**.\n", confirmed);
            if confirmed == "plan" {
                out.push_str("\n_No modo plan o agente só explora e planeja — nada é editado. Use `/mode build` para voltar._\n");
            } else if confirmed == "build" {
                out.push_str("\n_De volta ao modo build: o agente pode editar e executar normalmente._\n");
            }
            out
        }
        Err(e) => format!(
            "**Não consegui trocar o modo:** {}\n\nDica: verifique se o nome está certo (`/mode` lista os disponíveis).",
            e
        ),
    }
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

/// Linha de atividade diária: dias ativos, streak e mini-barras de steps por dia.
/// Ex.: `Atividade (3 de 7 dias): ▇▇ ▂ · sequência: 3 dias`
fn activity_line(activity: &[opencode::ActivityDay], active_days: i64, streak: i64) -> String {
    let total = activity.len();
    if total == 0 {
        return String::new();
    }
    let max = activity.iter().map(|d| d.steps).max().unwrap_or(0);
    // Até 14 barras: se houver mais dias, agrega os mais recentes em baldes.
    const MAX_BARS: usize = 14;
    let bars: Vec<i64> = if total <= MAX_BARS {
        activity.iter().map(|d| d.steps).collect()
    } else {
        let bucket = total.div_ceil(MAX_BARS);
        activity
            .chunks(bucket)
            .map(|chunk| chunk.iter().map(|d| d.steps).sum())
            .collect()
    };
    let mut out = String::from("**Atividade**");
    if active_days > 0 {
        out.push_str(&format!(
            " — {} de {} {} ativo{} · sequência de {} dia{}",
            active_days,
            total,
            if total == 1 { "dia" } else { "dias" },
            if active_days == 1 { "" } else { "s" },
            streak,
            if streak == 1 { "" } else { "s" }
        ));
    }
    out.push_str("\n\n");
    out.push_str(&render_bars(&bars, max));
    out.push_str("\n\n");
    out
}

/// Barras Unicode proporcionadas ao máximo do período; dia sem uso vira espaço.
fn render_bars(steps: &[i64], max: i64) -> String {
    // Alturas: ▁ ▂ ▃ ▄ ▅ ▆ ▇ (índice 0 = quase nada, 6 = máximo)
    const LEVELS: [char; 7] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇'];
    let mut out = String::from("`");
    for &s in steps {
        if s <= 0 {
            out.push(' '); // dia sem atividade
        } else if max <= 0 {
            out.push(LEVELS[0]);
        } else {
            let idx = (((s * 6) as f64 / max as f64).round() as usize).min(6);
            out.push(LEVELS[idx]);
        }
    }
    out.push('`');
    out
}

fn period_label(days: Option<u32>) -> String {
    match days {
        Some(0) => "hoje".into(),
        Some(1) => "últimas 24h".into(),
        Some(d) => format!("últimos {} dias", d),
        None => "todo o histórico".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opencode::rel_time_for_test;
    use crate::opencode::date_time_for_test;

    #[test]
    fn rel_time_units() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert_eq!(rel_time_for_test(now - 30_000), "agora");
        assert_eq!(rel_time_for_test(now - 120_000), "há 2 min");
        assert_eq!(rel_time_for_test(now - 7_200_000), "há 2 h");
        assert_eq!(rel_time_for_test(now - 172_800_000), "há 2 d");
    }

    #[test]
    fn date_time_converts_epoch_ms() {
        // Valores fixos com offset explícito: 2026-12-30 15:00 UTC
        // = 12:00 em UTC-3 (São Paulo), = 20:30 em UTC+5:30 (Índia).
        let ms = 1_798_642_800_000_i64;
        assert_eq!(date_time_for_test(ms, -3 * 3600), "2026-12-30 12:00");
        assert_eq!(date_time_for_test(ms, 5 * 3600 + 1800), "2026-12-30 20:30");
        assert_eq!(date_time_for_test(ms, 0), "2026-12-30 15:00");
        // virada de dia: 2026-12-31 01:00 em UTC+10
        assert_eq!(date_time_for_test(ms, 10 * 3600), "2026-12-31 01:00");
    }

    #[test]
    fn activity_line_bars_proportional() {
        let activity = vec![
            day("2026-12-28", 0),
            day("2026-12-29", 100),
            day("2026-12-30", 50),
        ];
        let line = activity_line(&activity, 2, 2);
        assert!(line.contains("2 de 3 dias ativos"));
        assert!(line.contains("sequência de 2 dias"));
        // barra cheia, meia, e espaço para o dia vazio
        assert!(line.contains('▇'));
        assert!(line.contains('▄'));
        assert!(line.contains(' '));
    }

    #[test]
    fn activity_line_buckets_when_long() {
        // 21 dias viram no máximo 14 barras (baldes de 2)
        let activity: Vec<_> = (0..21)
            .map(|i| day(&format!("2026-12-{:02}", (i % 28) + 1), i + 1))
            .collect();
        let line = activity_line(&activity, 21, 5);
        let bars = line.lines().last().unwrap_or_default();
        let count = bars.chars().filter(|c| !c.is_whitespace() && *c != '`').count();
        assert!(count <= 14, "veio {}", count);
    }

    #[test]
    fn activity_line_empty_when_no_days() {
        assert_eq!(activity_line(&[], 0, 0), "");
    }

    fn day(date: &str, steps: i64) -> opencode::ActivityDay {
        opencode::ActivityDay {
            date: date.into(),
            steps,
        }
    }

    #[test]
    fn welcome_card_mentions_commands() {
        // Sem CLI disponível vazio; com CLI, cita os comandos.
        let card = welcome_card(std::path::Path::new("."));
        assert!(card.is_empty() || card.contains("/usage"));
    }
}
