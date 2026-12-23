use omuvo_protocol::{Id, TextStatus, TimelineItem};

use crate::{ItemKey, NativeItem};

const MAX_TOOLS: usize = 16;

#[derive(Default)]
pub struct ToolHistory(Vec<(Id, &'static str, TextStatus)>);

impl ToolHistory {
    pub fn started(&mut self, id: &str, name: &str) {
        if self.0.len() >= MAX_TOOLS || self.0.iter().any(|(key, _, _)| key.as_str() == id) {
            return;
        }
        if id.len() > 128 || id.trim().is_empty() || id.chars().any(char::is_control) {
            return;
        }
        let Ok(key) = Id::new(id) else { return };
        let kind = match name {
            "Read" | "read" => "read",
            "Bash" | "bash" => "shell",
            "Edit" | "edit" => "edit",
            "Write" | "write" => "write",
            "Glob" | "glob" | "find" | "ls" => "list",
            "Grep" | "grep" => "search",
            _ => "tool",
        };
        self.0.push((key, kind, TextStatus::Unknown));
    }

    pub fn finished(&mut self, id: &str, failed: bool) {
        if let Some((_, _, status)) = self.0.iter_mut().find(|(key, _, _)| key.as_str() == id) {
            *status = if failed {
                TextStatus::Failed
            } else {
                TextStatus::Completed
            };
        }
    }

    pub fn items(self, domain: &'static str, turn: &Id) -> impl Iterator<Item = NativeItem> {
        self.0
            .into_iter()
            .map(move |(id, kind, status)| NativeItem {
                key: ItemKey {
                    domain,
                    value: format!("{}:{id}", turn.as_str(), id = id.as_str()),
                },
                projection: TimelineItem::Tool {
                    item_id: turn.clone(),
                    turn_id: turn.clone(),
                    title: match kind {
                        "read" => "Read",
                        "shell" => "Shell",
                        "edit" => "Edit",
                        "write" => "Write",
                        "list" => "List",
                        "search" => "Search",
                        _ => "Tool",
                    }
                    .into(),
                    tool_kind: kind.into(),
                    status,
                    truncated: false,
                    text: None,
                    exit_code: None,
                },
            })
    }
}
