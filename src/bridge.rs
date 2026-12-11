use std::{
    env,
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

use laminate_core::{
    backend::EdaBackend,
    command::{Command, CommandEnvelope, CommandResult},
    error::EdaError,
};
use serde_json::{json, Value};

const HOST: &str = "127.0.0.1";
const PORT_START: u16 = 49620;
const PORT_END: u16 = 49629;
const ENV_PORT: &str = "LAMINATE_EASYEDA_BRIDGE_PORT";

/// Adapter for the easyeda-api skill's local WebSocket bridge server. It talks
/// only to loopback on the documented fixed port range and executes fixed code
/// templates; user input is never interpolated into JavaScript.
#[derive(Debug, Default)]
pub struct EasyedaBridgeBackend {
    port: Option<u16>,
}

impl EasyedaBridgeBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_port(port: u16) -> Self {
        Self { port: Some(port) }
    }

    fn resolve_port(&self) -> Result<u16, EdaError> {
        if let Some(port) = self.port {
            return Ok(port);
        }
        if let Ok(raw) = env::var(ENV_PORT) {
            if let Ok(port) = raw.parse::<u16>() {
                if (PORT_START..=PORT_END).contains(&port) && health_check(port).is_ok() {
                    return Ok(port);
                }
            }
        }
        (PORT_START..=PORT_END)
            .find(|port| health_check(*port).is_ok())
            .ok_or_else(|| EdaError::Backend("EasyEDA bridge is not reachable".into()))
    }

    fn request(&self, method: &str, path: &str, body: Option<&str>) -> Result<Value, EdaError> {
        let port = self.resolve_port()?;
        let mut stream = TcpStream::connect((HOST, port))
            .map_err(|err| EdaError::Backend(format!("bridge connect failed: {err}")))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|err| EdaError::Backend(err.to_string()))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|err| EdaError::Backend(err.to_string()))?;

        let body = body.unwrap_or("");
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {HOST}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|err| EdaError::Backend(err.to_string()))?;

        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .map_err(|err| EdaError::Backend(err.to_string()))?;
        let status = response
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        if !status.contains(" 200 ") {
            return Err(EdaError::Backend(format!("bridge HTTP error: {status}")));
        }
        let body_start = response
            .find("\r\n\r\n")
            .ok_or_else(|| EdaError::Backend("malformed bridge response".into()))?;
        serde_json::from_str(response[body_start + 4..].trim())
            .map_err(|err| EdaError::Backend(format!("bridge JSON error: {err}")))
    }

    fn execute_code(&self, code: &'static str) -> Result<Value, EdaError> {
        let body = json!({ "code": code }).to_string();
        let response = self.request("POST", "/execute", Some(&body))?;
        if response.get("success") != Some(&Value::Bool(true)) {
            return Err(EdaError::Backend(
                response
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("bridge execution failed")
                    .to_string(),
            ));
        }
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }
}

fn health_check(port: u16) -> Result<(), EdaError> {
    let mut stream = TcpStream::connect((HOST, port))
        .map_err(|err| EdaError::Backend(err.to_string()))?;
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|err| EdaError::Backend(err.to_string()))?;
    let request = format!(
        "GET /health HTTP/1.1\r\nHost: {HOST}:{port}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|err| EdaError::Backend(err.to_string()))?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|err| EdaError::Backend(err.to_string()))?;
    let body_start = response
        .find("\r\n\r\n")
        .ok_or_else(|| EdaError::Backend("malformed health response".into()))?;
    let payload: Value = serde_json::from_str(response[body_start + 4..].trim())
        .map_err(|err| EdaError::Backend(err.to_string()))?;
    if payload.get("service").and_then(Value::as_str) != Some("easyeda-bridge") {
        return Err(EdaError::Backend("unexpected bridge service".into()));
    }
    Ok(())
}

impl EdaBackend for EasyedaBridgeBackend {
    fn id(&self) -> &'static str {
        "bridge"
    }

    fn health(&self) -> Result<(), EdaError> {
        health_check(self.resolve_port()?)
    }

    fn execute(&self, req: &CommandEnvelope) -> Result<CommandResult, EdaError> {
        match &req.command {
            Command::Health => {
                self.health()?;
                Ok(CommandResult {
                    data: json!({ "status": "ok" }),
                })
            }
            Command::ProjectInfo { .. } => {
                let project = self.execute_code("return await eda.dmt_Project.getCurrentProjectInfo();")?;
                Ok(CommandResult {
                    data: json!({ "kind": "live-project", "project": project }),
                })
            }
            Command::NetlistExport { .. } => {
                let raw = self.execute_code("return await eda.sch_Netlist.getNetlist();")?;
                let data = match raw {
                    Value::String(text) => serde_json::from_str(&text)
                        .unwrap_or_else(|_| json!({ "raw": text })),
                    other => other,
                };
                Ok(CommandResult { data })
            }
            Command::PcbNetlistExport { .. } => {
                let raw = self.execute_code("return await eda.pcb_Net.getNetlist();")?;
                let data = match raw {
                    Value::String(text) => serde_json::from_str(&text)
                        .unwrap_or_else(|_| json!({ "raw": text })),
                    other => other,
                };
                Ok(CommandResult { data })
            }
            other => Err(EdaError::Unsupported(format!(
                "bridge adapter does not support {other:?}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use laminate_core::command::Command;
    use std::{net::TcpListener, thread};

    fn mock_bridge(responses: Vec<&'static str>) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind((HOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            for body in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer).unwrap();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        (port, handle)
    }

    fn envelope(command: Command) -> CommandEnvelope {
        CommandEnvelope {
            schema_version: laminate_core::SCHEMA_VERSION.to_string(),
            id: "test".into(),
            command,
            params: json!({}),
            dry_run: false,
        }
    }

    #[test]
    fn health_checks_bridge_service() {
        let payload = r#"{"service":"easyeda-bridge","edaConnected":true}"#;
        let (port, handle) = mock_bridge(vec![payload, payload]);
        let backend = EasyedaBridgeBackend::with_port(port);
        assert!(backend.health().is_ok());
        let result = backend.execute(&envelope(Command::Health)).unwrap();
        assert_eq!(result.data["status"], "ok");
        handle.join().unwrap();
    }

    #[test]
    fn project_info_reads_live_project() {
        let (port, handle) = mock_bridge(vec![
            r#"{"success":true,"result":{"uuid":"p1"}}"#,
        ]);
        let backend = EasyedaBridgeBackend::with_port(port);
        let result = backend
            .execute(&envelope(Command::ProjectInfo {
                path: "ignored".into(),
            }))
            .unwrap();
        assert_eq!(result.data["project"]["uuid"], "p1");
        handle.join().unwrap();
    }

    #[test]
    fn netlist_export_parses_json_result() {
        let (port, handle) = mock_bridge(vec![
            r#"{"success":true,"result":"{\"components\":[]}"}"#,
        ]);
        let backend = EasyedaBridgeBackend::with_port(port);
        let result = backend
            .execute(&envelope(Command::NetlistExport {
                path: "ignored".into(),
            }))
            .unwrap();
        assert!(result.data["components"].is_array());
        handle.join().unwrap();
    }

    #[test]
    fn bridge_rejects_unsupported_commands() {
        let backend = EasyedaBridgeBackend::with_port(1);
        assert!(matches!(
            backend.execute(&envelope(Command::NetlistDiff {
                schematic: "a".into(),
                pcb: "b".into(),
            })),
            Err(EdaError::Unsupported(_))
        ));
    }
}
