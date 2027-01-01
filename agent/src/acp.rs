//! Helpers mínimos do Agent Client Protocol (ACP) v1, no formato que o Zed fala
//! (JSON-RPC por linha sobre stdio). Só o que precisamos para responder comandos internos.

/// Versão do protocolo declarada no `initialize` quando respondemos no lugar do agente.
/// O proxy repassa o `initialize` real do opencode; mantido para referência/documentação.
#[allow(dead_code)]
pub const PROTOCOL_VERSION: i64 = 1;

/// Notificação `session/update` com um chunk de texto do agente
/// (enviada antes do result do `session/prompt` para transmitir a resposta).
pub fn agent_message_chunk(session_id: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": text }
            }
        }
    })
}

/// Notificação `session/update` anunciando comandos no menu "/" do editor
/// (spec ACP v1: `available_commands_update`, enviada após criar a sessão).
pub fn available_commands_update(session_id: &str, commands: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "available_commands_update",
                "availableCommands": commands
            }
        }
    })
}

/// Result final de um `session/prompt` respondido pelo proxy (turno encerrado).
pub fn prompt_end_turn(id: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "stopReason": "end_turn" }
    })
}

/// Notificação `session/update` informando o modo corrente da sessão
/// (spec ACP: variante `current_mode_update`; o Zed sincroniza o dropdown de modos).
pub fn current_mode_update(session_id: &str, mode_id: &str) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "current_mode_update",
                "currentModeId": mode_id
            }
        }
    })
}

/// Request `elicitation/create` (agent → client): form nativo do painel do Zed.
/// O schema é um JSON Schema com um campo enum (oneOf de const) — as opções
/// aparecem como botões/lista clicável.
pub fn elicitation_form(
    id: i64,
    session_id: &str,
    message: &str,
    field_title: &str,
    field_description: &str,
    options: &[(String, String)], // (valor, rótulo)
) -> serde_json::Value {
    let one_of: Vec<serde_json::Value> = options
        .iter()
        .map(|(value, label)| serde_json::json!({ "const": value, "title": label }))
        .collect();
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "elicitation/create",
        "params": {
            "sessionId": session_id,
            "mode": "form",
            "message": message,
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "choice": {
                        "type": "string",
                        "title": field_title,
                        "description": field_description,
                        "oneOf": one_of
                    }
                },
                "required": ["choice"]
            }
        }
    })
}
