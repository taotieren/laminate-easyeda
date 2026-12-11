use std::path::Path;

use laminate_core::{
    backend::EdaBackend,
    command::{Command, CommandEnvelope, CommandResult},
    error::EdaError,
};
use serde_json::json;

pub struct EasyedaFileBackend;

impl EdaBackend for EasyedaFileBackend {
    fn id(&self) -> &'static str {
        "file"
    }

    fn health(&self) -> Result<(), EdaError> {
        Ok(())
    }

    fn execute(&self, req: &CommandEnvelope) -> Result<CommandResult, EdaError> {
        match &req.command {
            Command::Health => Ok(CommandResult {
                data: json!({ "status": "ok" }),
            }),
            Command::ProjectInfo { path } => {
                let path_ref = Path::new(path);
                let meta = std::fs::metadata(path_ref)
                    .map_err(|err| EdaError::Backend(err.to_string()))?;
                let kind = if meta.is_dir() { "dir" } else { "file" };
                Ok(CommandResult {
                    data: json!({
                        "path": path,
                        "kind": kind,
                        "size": meta.len(),
                        "eprj3_hint": meta.is_dir() || path.ends_with(".eprj3"),
                    }),
                })
            }
            Command::NetlistExport { path } => {
                let netlist = crate::parser::parse_eprj3_netlist(path)?;
                let data = serde_json::to_value(netlist)
                    .map_err(|err| EdaError::Backend(err.to_string()))?;
                Ok(CommandResult { data })
            }
            Command::PcbNetlistExport { path } => {
                let netlist = crate::parser::parse_epcb2_netlist(path)?;
                let data = serde_json::to_value(netlist)
                    .map_err(|err| EdaError::Backend(err.to_string()))?;
                Ok(CommandResult { data })
            }
        }
    }
}
