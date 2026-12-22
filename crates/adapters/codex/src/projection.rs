use std::collections::{BTreeMap, HashSet};

use omuvo_protocol::{
    ApprovalDecision, ChoiceOption, Id, Interaction, Question, SafeInteger, TextStatus,
    TimelineItem,
};
use serde_json::Value;

pub const MAX_ITEM_TEXT_BYTES: usize = 16 * 1024;
const MAX_INTERACTION_BYTES: usize = 16 * 1024;

pub fn project_item(item: &Value, turn_id: &str) -> Option<TimelineItem> {
    project_item_with_status(item, turn_id, TextStatus::Completed)
}

pub fn project_item_with_status(
    item: &Value,
    turn_id: &str,
    fallback: TextStatus,
) -> Option<TimelineItem> {
    let item_id = id(item, "id")?;
    let turn_id = Id::new(turn_id).ok()?;
    let item_type = item.get("type")?.as_str()?;
    let status = match item.get("status").and_then(Value::as_str) {
        Some("inProgress" | "running" | "pending") => TextStatus::Streaming,
        Some("completed" | "success") => TextStatus::Completed,
        Some("failed" | "error" | "declined") => TextStatus::Failed,
        Some("cancelled" | "canceled" | "interrupted") => TextStatus::Cancelled,
        Some(_) => TextStatus::Unknown,
        None => fallback,
    };

    let item = match item_type {
        "userMessage" => {
            let content = array(item, "content");
            if !content.is_empty() && content.iter().all(|part| part["type"] != "text") {
                return Some(TimelineItem::Attachment {
                    item_id,
                    turn_id,
                    status,
                    truncated: false,
                    label: "Attachment".into(),
                    media_type: None,
                });
            }
            let content = content
                .iter()
                .map(|part| {
                    if part["type"] == "text" {
                        string(part, "text")
                    } else {
                        "[Attachment]"
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let (text, truncated) = bounded_text(&content);
            TimelineItem::User {
                item_id,
                turn_id,
                status,
                truncated,
                text,
            }
        }
        "agentMessage" => {
            let (text, truncated) = bounded_text(string(item, "text"));
            TimelineItem::Assistant {
                item_id,
                turn_id,
                status,
                truncated,
                text,
            }
        }
        "reasoning" => {
            let summary = array(item, "summary")
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n\n");
            let (text, truncated) = bounded_text(&summary);
            TimelineItem::ReasoningSummary {
                item_id,
                turn_id,
                status,
                truncated,
                text,
            }
        }
        "plan" => {
            let (text, truncated) = bounded_text(string(item, "text"));
            TimelineItem::Plan {
                item_id,
                turn_id,
                status,
                truncated,
                text,
                steps: None,
            }
        }
        "fileChange" => {
            let changes = array(item, "changes");
            let body = changes
                .iter()
                .filter_map(|change| change.get("diff")?.as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            let (text, truncated) = bounded_text(&body);
            let (path_label, path_truncated) = match changes {
                [change] => {
                    change
                        .get("path")
                        .and_then(Value::as_str)
                        .map_or((None, false), |path| {
                            let (path, truncated) = bounded_text(path);
                            (Some(path), truncated)
                        })
                }
                _ => (None, false),
            };
            TimelineItem::Diff {
                item_id,
                turn_id,
                status,
                truncated: truncated || path_truncated,
                text,
                path_label,
            }
        }
        "imageView" | "imageGeneration" => TimelineItem::Attachment {
            item_id,
            turn_id,
            status,
            truncated: false,
            label: "Image".into(),
            media_type: None,
        },
        "commandExecution" | "mcpToolCall" | "dynamicToolCall" | "webSearch"
        | "contextCompaction" => {
            let (title, body, exit_code) = tool_parts(item, item_type);
            let (title, title_truncated) = bounded_text(&title);
            let (text, body_truncated) = bounded_text(&body);
            TimelineItem::Tool {
                item_id,
                turn_id,
                status,
                truncated: title_truncated || body_truncated,
                title,
                tool_kind: match item_type {
                    "commandExecution" => "command",
                    "mcpToolCall" => "mcp",
                    "dynamicToolCall" => "dynamic",
                    "webSearch" => "web_search",
                    _ => "context_compaction",
                }
                .into(),
                text: Some(text),
                exit_code,
            }
        }
        _ => TimelineItem::Unknown {
            item_id,
            turn_id,
            status,
            truncated: false,
            label: None,
        },
    };

    Some(item)
}

fn tool_parts(item: &Value, item_type: &str) -> (String, String, Option<SafeInteger>) {
    match item_type {
        "commandExecution" => (
            string(item, "command").into(),
            string(item, "aggregatedOutput").into(),
            item.get("exitCode")
                .and_then(Value::as_i64)
                .and_then(SafeInteger::new),
        ),
        "mcpToolCall" => (
            [string(item, "server"), string(item, "tool")].join(" / "),
            array(&item["result"], "content")
                .iter()
                .filter(|content| content["type"] == "text")
                .map(|content| string(content, "text"))
                .chain(item["error"].get("message").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            None,
        ),
        "dynamicToolCall" => (
            string(item, "tool").into(),
            array(item, "contentItems")
                .iter()
                .filter(|content| content["type"] == "inputText")
                .map(|content| string(content, "text"))
                .collect::<Vec<_>>()
                .join("\n"),
            None,
        ),
        "webSearch" => ("Web search".into(), string(item, "query").into(), None),
        _ => ("Context compaction".into(), String::new(), None),
    }
}

pub fn project_interaction(method: &str, params: &Value, public_id: &str) -> Option<Interaction> {
    let interaction_id = Id::new(public_id).ok()?;
    let turn_id = id(params, "turnId")?;
    id(params, "threadId")?;
    id(params, "itemId")?;
    let projection = match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            let allowed_decisions = approval_decisions(method, params)?;
            let reason = optional_string(params, "reason")?.map(str::to_owned);
            let title = if method == "item/commandExecution/requestApproval" {
                let command = params.get("command")?.as_str()?;
                if command.trim().is_empty() {
                    return None;
                }
                command.to_owned()
            } else {
                "File change".into()
            };
            Interaction::Approval {
                interaction_id,
                turn_id,
                title,
                reason,
                expires_at: None,
                allowed_decisions,
            }
        }
        "item/tool/requestUserInput" => Interaction::Input {
            interaction_id,
            turn_id,
            title: "Codex requests input".into(),
            reason: None,
            expires_at: None,
            questions: questions(params)?,
        },
        _ => return None,
    };
    (serde_json::to_vec(&projection).ok()?.len() <= MAX_INTERACTION_BYTES).then_some(projection)
}

fn approval_decisions(method: &str, params: &Value) -> Option<Vec<ApprovalDecision>> {
    let known_fields: &[&str] = if method == "item/commandExecution/requestApproval" {
        if optional_string(params, "kind")?.is_some_and(|kind| kind != "command")
            || [
                "networkApprovalContext",
                "proposedExecpolicyAmendment",
                "proposedNetworkPolicyAmendments",
            ]
            .iter()
            .any(|key| !params[*key].is_null())
        {
            return None;
        }
        &[
            "approvalId",
            "availableDecisions",
            "command",
            "commandActions",
            "cwd",
            "environmentId",
            "itemId",
            "kind",
            "networkApprovalContext",
            "proposedExecpolicyAmendment",
            "proposedNetworkPolicyAmendments",
            "reason",
            "startedAtMs",
            "threadId",
            "turnId",
        ]
    } else {
        if !params["grantRoot"].is_null() {
            return None;
        }
        &[
            "availableDecisions",
            "grantRoot",
            "itemId",
            "reason",
            "startedAtMs",
            "threadId",
            "turnId",
        ]
    };

    if params
        .as_object()?
        .keys()
        .any(|key| !known_fields.contains(&key.as_str()))
    {
        return None;
    }

    let known_decisions = [
        ("accept", ApprovalDecision::AcceptOnce),
        ("decline", ApprovalDecision::Decline),
        ("cancel", ApprovalDecision::Cancel),
    ];
    let offered = match &params["availableDecisions"] {
        Value::Null => None,
        Value::Array(offered) => Some(offered),
        _ => return None,
    };
    let decisions = known_decisions
        .into_iter()
        .filter(|(native, _)| {
            offered.is_none_or(|values| values.iter().any(|value| value == *native))
        })
        .map(|(_, decision)| decision)
        .collect::<Vec<_>>();
    (!decisions.is_empty()).then_some(decisions)
}

fn questions(params: &Value) -> Option<Vec<Question>> {
    let mut seen = HashSet::new();
    let questions = params
        .get("questions")?
        .as_array()?
        .iter()
        .map(|question| {
            if !matches!(&question["isSecret"], Value::Null | Value::Bool(false)) {
                return None;
            }
            let question_id = id(question, "id")?;
            if !seen.insert(question_id.clone()) {
                return None;
            }
            let prompt = question.get("question")?.as_str()?.to_owned();
            match &question["options"] {
                Value::Null => Some(Question::FreeText {
                    question_id,
                    prompt,
                }),
                Value::Array(options) if options.is_empty() => Some(Question::FreeText {
                    question_id,
                    prompt,
                }),
                Value::Array(options) => {
                    let mut seen_options = HashSet::new();
                    let options = options
                        .iter()
                        .map(|option| {
                            let value = id(option, "label")?;
                            if !seen_options.insert(value.clone()) {
                                return None;
                            }
                            Some(ChoiceOption {
                                label: value.as_str().to_owned(),
                                value,
                                description: optional_string(option, "description")?
                                    .map(str::to_owned),
                            })
                        })
                        .collect::<Option<Vec<_>>>()?;
                    Some(Question::SingleChoice {
                        question_id,
                        prompt,
                        options,
                    })
                }
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()?;
    (!questions.is_empty()).then_some(questions)
}

pub(crate) fn valid_answers(
    questions: &[Question],
    answers: &BTreeMap<String, Vec<String>>,
) -> bool {
    questions.len() == answers.len() && questions.iter().all(|question| match question {
        Question::FreeText { question_id, .. } => {
            matches!(answers.get(question_id.as_str()).map(Vec::as_slice), Some([value]) if !value.trim().is_empty())
        }
        Question::SingleChoice { question_id, options, .. } => {
            matches!(answers.get(question_id.as_str()).map(Vec::as_slice), Some([value]) if options.iter().any(|option| option.value.as_str() == value))
        }
        Question::MultipleChoice { .. } => false,
    })
}

fn optional_string<'a>(value: &'a Value, key: &str) -> Option<Option<&'a str>> {
    match &value[key] {
        Value::Null => Some(None),
        Value::String(value) => Some(Some(value)),
        _ => None,
    }
}

fn id(value: &Value, key: &str) -> Option<Id> {
    Id::new(value.get(key)?.as_str()?).ok()
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn bounded_text(value: &str) -> (String, bool) {
    let end = value.floor_char_boundary(MAX_ITEM_TEXT_BYTES);
    (value[..end].to_owned(), end < value.len())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn projects_only_reasoning_summary_and_truncates_at_utf8_boundary() {
        let visible = "界".repeat(MAX_ITEM_TEXT_BYTES.div_ceil(3) + 1);
        let item = json!({
            "id": "item", "type": "reasoning", "summary": [visible],
            "content": ["private reasoning"], "encryptedContent": "opaque payload"
        });
        let Some(TimelineItem::ReasoningSummary {
            text,
            status,
            truncated,
            ..
        }) = project_item_with_status(&item, "turn", TextStatus::Streaming)
        else {
            panic!("expected public reasoning summary");
        };
        assert!(truncated);
        assert_eq!(status, TextStatus::Streaming);
        assert_eq!(text, "界".repeat(MAX_ITEM_TEXT_BYTES / 3));
    }

    #[test]
    fn projects_once_only_approval_and_rejects_extended_scopes() {
        let native = json!({
            "threadId": "thread", "turnId": "turn", "itemId": "item", "command": "printf hello",
            "availableDecisions": ["acceptForSession", "accept", "decline"]
        });
        let method = "item/commandExecution/requestApproval";
        let Some(Interaction::Approval {
            allowed_decisions, ..
        }) = project_interaction(method, &native, "public")
        else {
            panic!("expected one-time approval");
        };
        assert_eq!(
            allowed_decisions,
            [ApprovalDecision::AcceptOnce, ApprovalDecision::Decline]
        );
        for field in [
            "networkApprovalContext",
            "proposedExecpolicyAmendment",
            "extraPermission",
        ] {
            let mut request = native.clone();
            request[field] = json!({});
            assert!(project_interaction(method, &request, "public").is_none());
        }
    }

    #[test]
    fn prevents_secret_questions_and_validates_selected_labels() {
        let mut native = json!({
            "threadId": "thread", "turnId": "turn", "itemId": "item",
            "questions": [{ "id": "choice", "question": "Select editor", "options": [{"label": "vim"}] }]
        });
        let method = "item/tool/requestUserInput";
        let Some(Interaction::Input { questions, .. }) =
            project_interaction(method, &native, "public")
        else {
            panic!("expected input question");
        };
        assert!(valid_answers(
            &questions,
            &[("choice".into(), vec!["vim".into()])].into()
        ));
        assert!(!valid_answers(
            &questions,
            &[("choice".into(), vec!["other".into()])].into()
        ));
        native["questions"][0]["isSecret"] = json!(true);
        assert!(project_interaction(method, &native, "public").is_none());
    }
}
