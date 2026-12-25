use std::collections::HashSet;

mod wire;
pub use wire::*;

pub const VERSION: &str = "1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    AgentInspect,
    OperationGet,
    SessionList,
    SessionCreate,
    SessionSubscribe,
    SessionHistory,
    SessionUnsubscribe,
    TurnStart,
    TurnStartImage,
    TurnContinueAfterUnknown,
    TurnStop,
    InteractionRespond,
    WorkbenchRead,
    WorkbenchSave,
}

impl Method {
    pub const ALL: &'static [Self] = &[
        Self::AgentInspect,
        Self::OperationGet,
        Self::SessionList,
        Self::SessionCreate,
        Self::SessionSubscribe,
        Self::SessionHistory,
        Self::SessionUnsubscribe,
        Self::TurnStart,
        Self::TurnStartImage,
        Self::TurnContinueAfterUnknown,
        Self::TurnStop,
        Self::InteractionRespond,
        Self::WorkbenchRead,
        Self::WorkbenchSave,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::AgentInspect => "Agent.inspect",
            Self::OperationGet => "Operation.get",
            Self::SessionList => "Session.list",
            Self::SessionCreate => "Session.create",
            Self::SessionSubscribe => "Session.subscribe",
            Self::SessionHistory => "Session.history",
            Self::SessionUnsubscribe => "Session.unsubscribe",
            Self::TurnStart => "Turn.start",
            Self::TurnStartImage => "Turn.startImage",
            Self::TurnContinueAfterUnknown => "Turn.continueAfterUnknown",
            Self::TurnStop => "Turn.stop",
            Self::InteractionRespond => "Interaction.respond",
            Self::WorkbenchRead => "Workbench.read",
            Self::WorkbenchSave => "Workbench.save",
        }
    }

    pub const fn requires_receipt_query(self) -> bool {
        matches!(
            self,
            Self::SessionCreate
                | Self::TurnStart
                | Self::TurnStartImage
                | Self::TurnContinueAfterUnknown
                | Self::TurnStop
                | Self::InteractionRespond
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NegotiationError {
    InvalidRequest,
    IncompatibleVersion,
}

pub fn negotiate_v1(
    offered_versions: &[&str],
    requested_methods: &[&str],
    implemented_methods: &[Method],
) -> Result<Vec<Method>, NegotiationError> {
    if offered_versions.is_empty()
        || !distinct_nonempty(offered_versions)
        || !distinct_nonempty(requested_methods)
    {
        return Err(NegotiationError::InvalidRequest);
    }
    if !offered_versions.contains(&VERSION) {
        return Err(NegotiationError::IncompatibleVersion);
    }

    let may_query = requested_methods.contains(&Method::OperationGet.name())
        && implemented_methods.contains(&Method::OperationGet);

    let mut negotiated = Vec::new();
    for name in requested_methods {
        if let Some(method) = implemented_methods.iter().copied().find(|method| {
            method.name() == *name && (!method.requires_receipt_query() || may_query)
        }) {
            negotiated.push(method);
        }
    }
    Ok(negotiated)
}

fn distinct_nonempty(values: &[&str]) -> bool {
    let mut seen = HashSet::new();
    values
        .iter()
        .all(|value| !value.is_empty() && seen.insert(*value))
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMPLEMENTED: [Method; 3] = [Method::SessionList, Method::TurnStop, Method::OperationGet];

    #[test]
    fn selects_only_requested_implemented_methods() {
        assert_eq!(
            negotiate_v1(
                &["2", VERSION],
                &["Turn.stop", "Operation.get", "Turn.start", "session.list"],
                &IMPLEMENTED,
            ),
            Ok(vec![Method::TurnStop, Method::OperationGet]),
        );
    }

    #[test]
    fn excludes_writes_when_receipt_query_is_not_negotiated() {
        assert_eq!(
            negotiate_v1(&[VERSION], &["Turn.stop", "Session.list"], &IMPLEMENTED),
            Ok(vec![Method::SessionList]),
        );
        assert_eq!(
            negotiate_v1(
                &[VERSION],
                &["Turn.stop", "Operation.get"],
                &[Method::TurnStop],
            ),
            Ok(vec![]),
        );
    }

    #[test]
    fn continue_after_unknown_requires_receipt_negotiation() {
        let implemented = [Method::TurnContinueAfterUnknown, Method::OperationGet];
        assert_eq!(
            negotiate_v1(&[VERSION], &["Turn.continueAfterUnknown"], &implemented),
            Ok(vec![]),
        );
        assert_eq!(
            negotiate_v1(
                &[VERSION],
                &["Turn.continueAfterUnknown", "Operation.get"],
                &implemented,
            ),
            Ok(implemented.to_vec()),
        );
    }

    #[test]
    fn rejects_missing_duplicate_and_incompatible_versions() {
        assert_eq!(
            negotiate_v1(&[], &[], &IMPLEMENTED),
            Err(NegotiationError::InvalidRequest),
        );
        assert_eq!(
            negotiate_v1(&[VERSION, VERSION], &[], &IMPLEMENTED),
            Err(NegotiationError::InvalidRequest),
        );
        assert_eq!(
            negotiate_v1(&["01", "2"], &[], &IMPLEMENTED),
            Err(NegotiationError::IncompatibleVersion),
        );
    }

    #[test]
    fn rejects_duplicate_requested_methods() {
        assert_eq!(
            negotiate_v1(
                &[VERSION],
                &["Operation.get", "Operation.get"],
                &IMPLEMENTED,
            ),
            Err(NegotiationError::InvalidRequest),
        );
    }

    #[test]
    fn empty_implementation_advertises_no_methods() {
        assert_eq!(
            negotiate_v1(&[VERSION], &["Operation.get"], &[]),
            Ok(vec![]),
        );
    }
}
