//! Reconhecimento dos comandos internos, digitados como prompt no painel do agente do Zed.
//! Nunca chegam ao modelo — o proxy responde na hora, de graça.

/// Tipos de comando suportados.
pub enum CommandKind {
    /// `/usage` — consumo de tokens/custo (`/usage 30`, `/usage all`).
    Usage(Option<u32>),
    /// `/sessions` — menu visual de sessões (`/sessions rm` = modo apagar).
    Sessions(SessionsAction),
    /// `/mode` — troca o modo/agent da sessão atual (`/mode plan`, `/mode build`).
    Mode(String),
    /// `/oc-help` — ajuda.
    Help,
}

/// Modo do menu de sessões.
pub enum SessionsAction {
    /// Abrir/marcar (padrão).
    Pick,
    /// Apagar sessões.
    Delete,
}

/// Comandos internos anunciados no menu "/" do editor do Zed
/// (schema ACP v1 `AvailableCommand`, com dica de argumento opcional).
pub fn internal_commands() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "name": "usage",
            "description": "Consumo de tokens e custo (7 dias) — ex.: /usage 30, /usage all",
            "input": { "hint": "dias (ex.: 30) ou \"all\"" }
        }),
        serde_json::json!({
            "name": "sessions",
            "description": "Menu visual das sessões deste projeto — escolha, apague (/sessions rm)",
            "input": { "hint": "\"rm\" para modo apagar (padrão: escolher)" }
        }),
        serde_json::json!({
            "name": "mode",
            "description": "Troca o modo da sessão atual — ex.: /mode plan, /mode build",
            "input": { "hint": "modo (ex.: plan, build)" }
        }),
        serde_json::json!({
            "name": "oc-help",
            "description": "Ajuda dos comandos internos do OpenCode Manager"
        }),
    ]
}

/// Extrai `(id, sessionId, texto)` de um request `session/prompt` (ACP v1:
/// o texto vem em `params.prompt`, array de blocos de conteúdo).
pub fn parse_prompt(msg: &serde_json::Value) -> Option<(serde_json::Value, String, String)> {
    if msg.get("method")?.as_str()? != "session/prompt" {
        return None;
    }
    let id = msg.get("id")?.clone();
    let params = msg.get("params")?;
    let session_id = params
        .get("sessionId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let text = params
        .get("prompt")
        .or_else(|| params.get("content")) // compat: clientes que usam "content"
        .and_then(content_text)
        .unwrap_or_default();
    Some((id, session_id, text))
}

/// Mapeia o texto do prompt para um comando interno, se for o caso.
pub fn command_kind(text: &str) -> Option<CommandKind> {
    let mut parts = text.split_whitespace();
    match parts.next()?.to_lowercase().as_str() {
        "/usage" | "/cost" | "/consumo" => Some(CommandKind::Usage(parse_days(parts.next()))),
        "/sessions" | "/sessoes" | "/sessões" => {
            let action = match parts.next().map(|a| a.to_lowercase()) {
                Some(v) if v == "rm" || v == "del" || v == "delete" || v == "apagar" => {
                    SessionsAction::Delete
                }
                _ => SessionsAction::Pick,
            };
            Some(CommandKind::Sessions(action))
        }
        "/mode" | "/modo" | "/agent" => {
            Some(CommandKind::Mode(parts.next().unwrap_or("").to_lowercase()))
        }
        "/oc-help" | "/ajuda" => Some(CommandKind::Help),
        _ => None,
    }
}

/// Argumento de `/usage`: número de dias, `hoje`/`today`/0 (0 dias = hoje),
/// `all`/`tudo` (None), vazio = 7; inválido cai no padrão de 7.
fn parse_days(arg: Option<&str>) -> Option<u32> {
    match arg.map(|a| a.trim().to_lowercase()) {
        None => Some(7),
        Some(v) if v == "all" || v == "tudo" => None,
        Some(v) if v == "hoje" || v == "today" => Some(0),
        Some(v) => v.parse().ok().filter(|&d| d <= 90).or(Some(7)),
    }
}

/// Extrai o texto de blocos de conteúdo ACP (string, {type:"text",text}, ou listas).
fn content_text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(items) => {
            let mut out = String::new();
            for item in items {
                if let Some(t) = content_text(item) {
                    out.push_str(&t);
                    out.push(' ');
                }
            }
            Some(out.trim_end().to_string())
        }
        serde_json::Value::Object(map) => {
            if map.get("type")?.as_str()? == "text" {
                map.get("text")?.as_str().map(String::from)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_prompt_field_v1() {
        let msg = json!({
            "jsonrpc": "2.0", "id": 7, "method": "session/prompt",
            "params": {"sessionId": "ses_1",
                       "prompt": [{"type": "text", "text": "/usage"}]}
        });
        let (id, sid, text) = parse_prompt(&msg).unwrap();
        assert_eq!(id, json!(7));
        assert_eq!(sid, "ses_1");
        assert_eq!(text, "/usage");
        assert!(command_kind(&text).is_some());
    }

    #[test]
    fn parses_content_field_legacy() {
        let msg = json!({
            "jsonrpc": "2.0", "id": 7, "method": "session/prompt",
            "params": {"sessionId": "ses_1",
                       "content": [{"type": "text", "text": "/sessions"}]}
        });
        let (_, _, text) = parse_prompt(&msg).unwrap();
        assert_eq!(text, "/sessions");
    }

    #[test]
    fn ignores_non_commands() {
        assert!(command_kind("explique esse código").is_none());
        assert!(command_kind("").is_none());
    }

    #[test]
    fn ignores_other_methods() {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
        assert!(parse_prompt(&msg).is_none());
    }

    #[test]
    fn aliases_work() {
        assert!(command_kind("/consumo").is_some());
        assert!(command_kind("/sessoes").is_some());
        assert!(command_kind("/ajuda").is_some());
    }

    #[test]
    fn mode_command() {
        assert!(matches!(
            command_kind("/mode plan"),
            Some(CommandKind::Mode(m)) if m == "plan"
        ));
        assert!(matches!(
            command_kind("/modo build"),
            Some(CommandKind::Mode(m)) if m == "build"
        ));
        // sem argumento: o handler mostra os modos disponíveis
        assert!(matches!(command_kind("/mode"), Some(CommandKind::Mode(m)) if m.is_empty()));
        // desconhecido vira erro amigável no handler (não Some de outro tipo)
        assert!(matches!(
            command_kind("/mode xyz"),
            Some(CommandKind::Mode(m)) if m == "xyz"
        ));
    }

    #[test]
    fn usage_arguments() {
        assert!(matches!(command_kind("/usage"), Some(CommandKind::Usage(Some(7)))));
        assert!(matches!(command_kind("/usage 30"), Some(CommandKind::Usage(Some(30)))));
        assert!(matches!(command_kind("/usage all"), Some(CommandKind::Usage(None))));
        assert!(matches!(command_kind("/usage tudo"), Some(CommandKind::Usage(None))));
        // inválido cai no padrão de 7 dias
        assert!(matches!(command_kind("/usage abc"), Some(CommandKind::Usage(Some(7)))));
        // 0 e "hoje"/"today" = hoje; valores excessivos também caem no padrão
        assert!(matches!(command_kind("/usage 0"), Some(CommandKind::Usage(Some(0)))));
        assert!(matches!(command_kind("/usage hoje"), Some(CommandKind::Usage(Some(0)))));
        assert!(matches!(command_kind("/usage today"), Some(CommandKind::Usage(Some(0)))));
        assert!(matches!(command_kind("/usage 99999"), Some(CommandKind::Usage(Some(7)))));
    }

    #[test]
    fn sessions_arguments() {
        use super::SessionsAction;
        assert!(matches!(
            command_kind("/sessions"),
            Some(CommandKind::Sessions(SessionsAction::Pick))
        ));
        assert!(matches!(
            command_kind("/sessions rm"),
            Some(CommandKind::Sessions(SessionsAction::Delete))
        ));
        assert!(matches!(
            command_kind("/sessions apagar"),
            Some(CommandKind::Sessions(SessionsAction::Delete))
        ));
        // argumento desconhecido cai no modo escolher
        assert!(matches!(
            command_kind("/sessions 500"),
            Some(CommandKind::Sessions(SessionsAction::Pick))
        ));
    }

    #[test]
    fn internal_commands_are_well_formed() {
        let cmds = internal_commands();
        assert_eq!(cmds.len(), 4);
        for c in &cmds {
            assert!(c.get("name").and_then(|n| n.as_str()).unwrap_or("").starts_with(|c: char| c.is_ascii_alphanumeric()));
            assert!(c.get("description").and_then(|d| d.as_str()).is_some_and(|d| !d.is_empty()));
        }
    }
}
