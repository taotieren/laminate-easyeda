use laminate_core::{backend::EdaBackend, command::{CommandEnvelope, CommandResult}, error::EdaError};

pub struct EasyedaBridgeBackend;

impl EdaBackend for EasyedaBridgeBackend {
    fn id(&self) -> &'static str { "bridge" }
    fn health(&self) -> Result<(), EdaError> { Ok(()) }
    fn execute(&self, req: &CommandEnvelope) -> Result<CommandResult, EdaError> {
        Err(EdaError::Unsupported(format!(
            "Node bridge adapter is not implemented yet: {:?}",
            req.command
        )))
    }
}
