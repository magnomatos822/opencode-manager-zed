//! Reconhecimento dos comandos internos, digitados como prompt no painel do agente do Zed.
//! Nunca chegam ao modelo — o proxy responde na hora, de graça.

/// Tipos de comando suportados.
pub enum CommandKind {
    /// `/usage` — consumo de tokens/custo.
    Usage,
    /// `/sessions` — sessões recentes.
    Sessions,
    /// `/oc-help` — ajuda.
    Help,
}

/// Extrai `(id, sessionId, texto)` de um request `session/prompt` (ACP v1).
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
        .get("content")
        .and_then(content_text)
        .unwrap_or_default();
    Some((id, session_id, text))
}

/// Mapeia o texto do prompt para um comando interno, se for o caso.
pub fn command_kind(text: &str) -> Option<CommandKind> {
    let mut parts = text.trim().split_whitespace();
    match parts.next()?.to_lowercase().as_str() {
        "/usage" | "/cost" | "/consumo" => Some(CommandKind::Usage),
        "/sessions" | "/sessoes" | "/sessões" => Some(CommandKind::Sessions),
        "/oc-help" | "/ajuda" => Some(CommandKind::Help),
        _ => None,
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
    fn parses_text_block_prompt() {
        let msg = json!({
            "jsonrpc": "2.0", "id": 7, "method": "session/prompt",
            "params": {"sessionId": "ses_1",
                       "content": [{"type": "text", "text": "/usage"}]}
        });
        let (id, sid, text) = parse_prompt(&msg).unwrap();
        assert_eq!(id, json!(7));
        assert_eq!(sid, "ses_1");
        assert_eq!(text, "/usage");
        assert!(command_kind(&text).is_some());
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
}
