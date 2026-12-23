use std::future::{Future, ready};

use omuvo_protocol::{AgentInspectResult, CatalogStatus, Id, ModelOption, ToolPolicy};

use crate::{NativeError, TurnInput};

pub trait AdapterCapabilities: Sync {
    fn supports_images(&self) -> bool {
        false
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Disabled
    }

    fn model_catalog(&self) -> impl Future<Output = (CatalogStatus, Vec<ModelOption>)> + Send {
        ready((CatalogStatus::Unsupported, Vec::new()))
    }

    fn inspect(&self, profile_id: Id) -> impl Future<Output = AgentInspectResult> + Send {
        async move {
            let policy = self.tool_policy();
            let (model_status, models) = self.model_catalog().await;
            AgentInspectResult {
                profile_id,
                tools: policy != ToolPolicy::Disabled,
                policy,
                mcp: false,
                skills: false,
                commands: Vec::new(),
                models,
                model_status,
            }
        }
    }

    fn validate_turn_options(
        &self,
        input: &TurnInput,
    ) -> impl Future<Output = Result<(), NativeError>> + Send {
        async move {
            if input.png_base64.is_some() && !self.supports_images() {
                return Err(NativeError::Unsupported);
            }
            if input.model.is_none() {
                return if input.effort.is_none() {
                    Ok(())
                } else {
                    Err(NativeError::InvalidRequest)
                };
            }
            let (status, models) = self.model_catalog().await;
            if status == CatalogStatus::Unavailable {
                return Err(NativeError::Unavailable);
            }
            if status == CatalogStatus::Unsupported
                || !models.iter().any(|option| input.matches_model(option))
            {
                return Err(NativeError::Unsupported);
            }
            Ok(())
        }
    }
}
