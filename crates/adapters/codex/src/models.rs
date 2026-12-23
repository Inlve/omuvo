use std::collections::HashMap;

use omuvo_agent_core::AdapterCapabilities;
use omuvo_protocol::{
    CatalogStatus, Id, MAX_AGENT_MODELS, MAX_AGENT_OPTION_BYTES, ModelOption, ToolPolicy,
};
use serde_json::{Value, json};

use crate::CodexAdapter;

impl AdapterCapabilities for CodexAdapter {
    fn supports_images(&self) -> bool {
        self.features.inline_images
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::ReadOnly
    }

    async fn model_catalog(&self) -> (CatalogStatus, Vec<ModelOption>) {
        if !self.features.model_overrides {
            return (CatalogStatus::Unsupported, Vec::new());
        }
        let Ok(result) = self
            .request(
                "model/list",
                json!({ "limit": MAX_AGENT_MODELS, "includeHidden": false }),
            )
            .await
        else {
            return (CatalogStatus::Unavailable, Vec::new());
        };
        project(&result)
    }
}

fn project(result: &Value) -> (CatalogStatus, Vec<ModelOption>) {
    let Some(data) = result["data"]
        .as_array()
        .filter(|data| data.len() <= MAX_AGENT_MODELS)
    else {
        return (CatalogStatus::Unavailable, Vec::new());
    };
    let mut counts = HashMap::new();
    for entry in data {
        if let Some(model) = entry["model"].as_str() {
            *counts.entry(model).or_insert(0) += 1;
        }
    }
    let mut models = Vec::new();
    let mut partial = !result["nextCursor"].is_null();
    for entry in data {
        if entry["hidden"] == true {
            continue;
        }
        if let Some(model) = option(entry, &counts) {
            models.push(model);
        } else {
            partial = true;
        }
    }
    let status = if partial {
        CatalogStatus::Partial
    } else {
        CatalogStatus::Available
    };
    (status, models)
}

fn option(entry: &Value, counts: &HashMap<&str, usize>) -> Option<ModelOption> {
    let native = entry["model"]
        .as_str()
        .filter(|model| counts.get(model) == Some(&1))?;
    if entry["hidden"] != false {
        return None;
    }
    let modalities = entry["inputModalities"].as_array()?;
    if !modalities.iter().any(|value| value == "text") {
        return None;
    }
    let available = entry["supportedReasoningEfforts"].as_array()?;
    let efforts = ["none", "minimal", "low", "medium", "high", "xhigh"]
        .into_iter()
        .filter(|effort| {
            available
                .iter()
                .any(|value| value["reasoningEffort"] == *effort)
        })
        .filter_map(|effort| Id::new(effort).ok())
        .collect();
    Some(ModelOption {
        model: Id::new(bounded(native)?).ok()?,
        label: bounded(entry["displayName"].as_str()?)?.to_owned(),
        efforts,
        image: modalities.iter().any(|value| value == "image"),
    })
}

fn bounded(value: &str) -> Option<&str> {
    (value.len() <= MAX_AGENT_OPTION_BYTES
        && !value.trim().is_empty()
        && !value.chars().any(char::is_control))
    .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NativeFeatures;

    #[test]
    fn enables_native_features_only_for_the_exact_verified_handshake() {
        let known = NativeFeatures::from_handshake(&json!({"userAgent":"omuvo/0.172.0 fixture"}));
        assert!(known.inline_images);
        assert!(known.model_overrides);
        for report in [
            json!({}),
            json!({"userAgent":"omuvo/0.172.0-dev"}),
            json!({"userAgent":"omuvo/0.171.0 fixture"}),
        ] {
            let unknown = NativeFeatures::from_handshake(&report);
            assert!(!unknown.inline_images);
            assert!(!unknown.model_overrides);
        }
    }

    #[test]
    fn rejects_oversized_pages_and_ambiguous_models() {
        let model = json!({
            "model": "test",
            "hidden": false,
            "displayName": "Test",
            "supportedReasoningEfforts": [],
            "inputModalities": ["text", "image"],
        });
        let (status, projected) = project(&json!({"data": vec![model.clone(); 33]}));
        assert_eq!(status, CatalogStatus::Unavailable);
        assert!(projected.is_empty());
        let (status, projected) = project(&json!({"data":[model, model], "nextCursor": "next"}));
        assert_eq!(status, CatalogStatus::Partial);
        assert!(projected.is_empty());
        let (status, projected) = project(&json!({"data":[model], "nextCursor": "next"}));
        assert_eq!(status, CatalogStatus::Partial);
        assert!(projected[0].image);
    }
}
