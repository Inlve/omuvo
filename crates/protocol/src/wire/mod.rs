mod decode;
mod scalars;
mod types;
mod validate;

pub use decode::*;
pub use scalars::*;
pub use types::*;

pub const MAX_CONTROL_MESSAGE_BYTES: usize = 65_536;
pub const MAX_CONTROL_DEPTH: usize = 32;
pub const MAX_HISTORY_PAGE_ITEMS: usize = 32;
pub const MAX_HISTORY_PAGE_BYTES: usize = 28 * 1024;
pub const MAX_PROMPT_BYTES: usize = 8192;
pub const MAX_IMAGE_BYTES: usize = 32 * 1024;
pub const MAX_IMAGE_DIMENSION: usize = 2048;
pub const MAX_AGENT_MODELS: usize = 32;
pub const MAX_AGENT_EFFORTS: usize = 8;
pub const MAX_AGENT_COMMANDS: usize = 32;
pub const MAX_AGENT_OPTION_BYTES: usize = 128;
pub const MAX_WORKBENCH_STATE_BYTES: usize = 32 * 1024;
pub const MAX_SAVED_WORKSPACES: usize = 32;
pub const MAX_SAVED_PROJECTS: usize = 128;
pub const MAX_SAVED_ASSIGNMENTS: usize = 256;
pub const MAX_SAVED_POSITIONS: usize = 64;
pub const MAX_SAVED_DRAFTS: usize = 16;
pub const MAX_SAVED_OFFSET: i64 = 1_000_000;
pub const MAX_SAVED_LABEL_BYTES: usize = 128;
pub(super) const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
