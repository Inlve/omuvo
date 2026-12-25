use std::time::{Duration, Instant};

use omuvo_protocol::{Change, Id, TurnStatus};

use crate::{Runtime, new_id, state::Session};

const LEASE_IDLE: Duration = Duration::from_secs(60);
const LEASE_RECHECK: Duration = Duration::from_secs(2);
const MAX_LEASE_CHECKS: u8 = 6;
const MAX_IDLE_LEASES: usize = 8;

impl Runtime {
    pub(crate) fn reap_leases(&self) {
        let releases = {
            let mut state = self.state();
            let detached = state
                .sessions
                .iter()
                .filter_map(|(id, session)| {
                    (session.fresh
                        && !session.loaded
                        && !session.preparing
                        && session.active.is_none()
                        && session
                            .last_write
                            .is_some_and(|last| last.elapsed() >= LEASE_IDLE)
                        && !state.has_subscriber(id))
                    .then_some(id.clone())
                })
                .collect::<Vec<_>>();
            for id in detached {
                state.remove_session(&id);
            }
            let mut idle: Vec<_> = state
                .sessions
                .iter()
                .filter_map(|(id, session)| {
                    (session.loaded
                        && (!session.fresh || !state.has_subscriber(id))
                        && session.active.is_none()
                        && !session.lease_releasing
                        && !session.preparing
                        && !session
                            .snapshot
                            .turn
                            .as_ref()
                            .is_some_and(|turn| turn.status == TurnStatus::Unknown))
                    .then_some(
                        session
                            .last_write
                            .map(|last| (last, id.clone(), session.fresh)),
                    )
                    .flatten()
                })
                .collect();
            idle.sort_unstable_by_key(|(last, _, _)| *last);
            let mut excess = idle
                .iter()
                .filter(|(_, _, fresh)| !fresh)
                .count()
                .saturating_sub(MAX_IDLE_LEASES);
            let mut releases = idle
                .into_iter()
                .filter_map(|(last, id, fresh)| {
                    let over_budget = !fresh && excess > 0;
                    if !over_budget && last.elapsed() < LEASE_IDLE {
                        return None;
                    }
                    if over_budget {
                        excess -= 1;
                    }
                    let session = state.sessions.get_mut(&id)?;
                    let release = new_id();
                    session.lease_releasing = true;
                    session.lease_release_id = Some(release.clone());
                    session.lease_checking = true;
                    session.lease_checks = 1;
                    Some((
                        id,
                        self.agent(session.snapshot.session.profile_id.as_str())
                            .and_then(|agent| agent.binding().ok()),
                        session.native.clone(),
                        release,
                        true,
                    ))
                })
                .collect::<Vec<_>>();
            releases.extend(state.sessions.iter_mut().filter_map(|(id, session)| {
                if !session.can_check_release() {
                    return None;
                }
                let release = session.lease_release_id.clone()?;
                session.lease_checking = true;
                session.lease_checks += 1;
                Some((
                    id.clone(),
                    self.agent(session.snapshot.session.profile_id.as_str())
                        .and_then(|agent| agent.binding().ok()),
                    session.native.clone(),
                    release,
                    false,
                ))
            }));
            releases
        };
        for (id, binding, native, release, unsubscribe) in releases {
            let runtime = self.clone();
            tokio::spawn(async move {
                let Some(binding) = binding else {
                    runtime.apply_release_outcome(&id, &release, false);
                    return;
                };
                let released = binding.backend.released(&native, unsubscribe).await;
                runtime.apply_release_outcome(&id, &release, released);
            });
        }
    }

    pub(crate) fn apply_release_outcome(&self, id: &Id, release: &Id, released: bool) {
        let mut state = self.state();
        if let Some(session) = state
            .sessions
            .get_mut(id)
            .filter(|session| session.lease_release_id.as_ref() == Some(release))
        {
            if released {
                if session.fresh {
                    state.remove_session(id);
                    return;
                }
                let change = finish_release(session);
                session.last_write = Some(Instant::now());
                if let Some(change) = change {
                    state.commit(id, vec![change], None);
                }
                return;
            }
            session.lease_checking = false;
            session.last_write = Some(Instant::now());
        }
    }
}

impl Session {
    pub(crate) fn retry_release_check(&mut self) {
        if self.lease_releasing && self.lease_checks == MAX_LEASE_CHECKS {
            self.lease_checks -= 1;
        }
    }

    fn can_check_release(&self) -> bool {
        self.lease_releasing
            && !self.lease_checking
            && self.lease_checks < MAX_LEASE_CHECKS
            && self
                .last_write
                .is_none_or(|last| last.elapsed() >= LEASE_RECHECK)
    }
}

pub(crate) fn finish_release(session: &mut Session) -> Option<Change> {
    session.loaded = false;
    session.native_history_stale = false;
    session.lease_releasing = false;
    session.lease_release_id = None;
    session.lease_checking = false;
    session.lease_checks = 0;
    session.set_configured_model(None)
}
