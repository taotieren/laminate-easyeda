use laminate_core::{backend::EdaBackend, command::{CommandEnvelope, CommandResult}, error::EdaError};

pub struct EasyedaCliBackend;

impl EdaBackend for EasyedaCliBackend {
    fn id(&self) -> &'static str { "cli" }
    fn health(&self) -> Result<(), EdaError> { Ok(()) }
    fn execute(&self, req: &CommandEnvelope) -> Result<CommandResult, EdaError> {
        Err(EdaError::Unsupported(format!(
            "lceda-pro/easyeda-pro CLI adapter is not implemented yet: {:?}",
            req.command
        )))
    }
}
