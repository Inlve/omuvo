use std::{env, time::Duration};

use crate::NativeError;

pub const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
pub const SESSION_MAX_ACTIVE: usize = 8;
pub const SESSION_MAX_PROCESSES: usize = 16;
pub const SESSION_MAX_TURNS_PER_PROCESS: usize = 32;
pub const SESSION_MAX_RESERVED: usize = 128;
pub const TURN_DISPATCH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug)]
pub struct TurnTimeouts {
    silence: Duration,
    approval: Duration,
    total: Option<Duration>,
}

impl Default for TurnTimeouts {
    fn default() -> Self {
        Self {
            silence: Duration::from_secs(300),
            approval: Duration::from_secs(900),
            total: None,
        }
    }
}

impl TurnTimeouts {
    pub fn from_environment() -> Result<Self, NativeError> {
        let total = match env::var("OMUVO_TURN_TOTAL_TIMEOUT_SECS") {
            Err(env::VarError::NotPresent) => None,
            Ok(value) => {
                let seconds = value
                    .parse::<u32>()
                    .map_err(|_| NativeError::InvalidRequest)?;
                (seconds != 0).then(|| Duration::from_secs(u64::from(seconds)))
            }
            Err(env::VarError::NotUnicode(_)) => return Err(NativeError::InvalidRequest),
        };
        Ok(Self {
            total,
            ..Self::default()
        })
    }

    pub fn watchdog(self) -> TurnWatchdog {
        TurnWatchdog {
            policy: self,
            deadline: self.silence,
            awaiting_approval: false,
        }
    }
}

#[derive(Debug)]
pub struct TurnWatchdog {
    policy: TurnTimeouts,
    deadline: Duration,
    awaiting_approval: bool,
}

impl TurnWatchdog {
    pub fn update(&mut self, elapsed: Duration, progress: bool, awaiting_approval: bool) {
        if elapsed >= self.deadline() {
            return;
        }
        if awaiting_approval != self.awaiting_approval {
            self.awaiting_approval = awaiting_approval;
            self.deadline = elapsed
                + if awaiting_approval {
                    self.policy.approval
                } else {
                    self.policy.silence
                };
        } else if progress && !awaiting_approval {
            self.deadline = elapsed + self.policy.silence;
        }
    }

    pub fn deadline(&self) -> Duration {
        self.policy
            .total
            .map_or(self.deadline, |total| total.min(self.deadline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(value: u64) -> Duration {
        Duration::from_secs(value)
    }

    #[test]
    fn native_progress_extends_silence_beyond_five_minutes() {
        let mut watchdog = TurnTimeouts::default().watchdog();
        assert_eq!(watchdog.deadline(), seconds(300));
        watchdog.update(seconds(299), true, false);
        watchdog.update(seconds(301), false, false);
        assert_eq!(watchdog.deadline(), seconds(599));
    }

    #[test]
    fn approval_has_fixed_budget_and_silence_resumes_after_decision() {
        let mut watchdog = TurnTimeouts::default().watchdog();
        watchdog.update(seconds(30), false, true);
        watchdog.update(seconds(901), true, true);
        assert_eq!(watchdog.deadline(), seconds(930));
        watchdog.update(seconds(920), false, false);
        assert_eq!(watchdog.deadline(), seconds(1220));
    }

    #[test]
    fn total_cap_includes_approval_and_does_not_slide() {
        let mut watchdog = TurnTimeouts {
            total: Some(seconds(600)),
            ..TurnTimeouts::default()
        }
        .watchdog();
        watchdog.update(seconds(291), true, false);
        assert_eq!(watchdog.deadline(), seconds(591));
        watchdog.update(seconds(581), false, true);
        assert_eq!(watchdog.deadline(), seconds(600));
    }

    #[test]
    fn a_late_progress_frame_cannot_revive_an_expired_turn() {
        let mut watchdog = TurnTimeouts::default().watchdog();
        watchdog.update(seconds(300), true, true);
        assert_eq!(watchdog.deadline(), seconds(300));
    }
}
