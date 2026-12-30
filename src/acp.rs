//! Helpers mínimos do Agent Client Protocol (ACP) v1, no formato que o Zed fala
//! (JSON-RPC por linha sobre stdio). Só o que precisamos para responder comandos internos.

/// Versão do protocolo que declaramos no `initialize` quando respondemos no lugar do agente.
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

/// Result final de um `session/prompt` respondido pelo proxy (turno encerrado).
pub fn prompt_end_turn(id: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "stopReason": "end_turn" }
    })
}
