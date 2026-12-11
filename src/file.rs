use laminate_core::{backend::EdaBackend, command::{CommandEnvelope, CommandResult}, error::EdaError};

pub struct EasyedaFileBackend;

impl EdaBackend for EasyedaFileBackend {
    fn id(&self) -> &'static str { "file" }
    fn health(&self) -> Result<(), EdaError> { Ok(()) }
    fn execute(&self, req: &CommandEnvelope) -> Result<CommandResult, EdaError> {
        Err(EdaError::Unsupported(format!(
            ".eprj3 file adapter is not implemented yet: {:?}",
            req.command
        )))
    }
}
