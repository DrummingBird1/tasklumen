//! The approval of an administrator for one connection.

use crate::os::Failure;
use std::sync::atomic::{AtomicU8, Ordering};
use tasklumen_ipc::msg::GrantState;
use tasklumen_ipc::win::sid::Sid;

/// Holds the rights of the administrator. The only way to them leads through [`Grant::with`], so
/// nobody can forget to ask whether the approval still holds.
///
/// Work that has begun keeps it alive. So it can end at any moment, and the work notices before its
/// next step.
pub(crate) struct Grant<R> {
    rights: R,
    /// Who has approved. Not always the user of the client.
    pub(crate) approver: Sid,
    state: AtomicU8,
}

const PAUSED: u8 = 0;
const ACTIVE: u8 = 1;
const ENDED: u8 = 2;

impl<R> Grant<R> {
    /// Paused, until it is known that the user can see his session.
    pub(crate) fn new(rights: R, approver: Sid) -> Self {
        Self {
            rights,
            approver,
            state: AtomicU8::new(PAUSED),
        }
    }

    pub(crate) fn state(&self) -> GrantState {
        match self.state.load(Ordering::SeqCst) {
            ACTIVE => GrantState::Active,
            PAUSED => GrantState::PausedLocked,
            _ => GrantState::None,
        }
    }

    /// Returns whether this is a change. The end is final.
    pub(crate) fn set_active(&self, active: bool) -> bool {
        let (from, to) = if active {
            (PAUSED, ACTIVE)
        } else {
            (ACTIVE, PAUSED)
        };
        self.state
            .compare_exchange(from, to, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub(crate) fn end(&self) {
        self.state.store(ENDED, Ordering::SeqCst);
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.state() == GrantState::None
    }

    /// Does one step with the rights of the administrator, if the approval holds at this moment. If
    /// Windows does not accept the rights any more, the approval ends.
    pub(crate) fn with<T>(
        &self,
        step: impl FnOnce(&R) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        if self.state() != GrantState::Active {
            return Err(Failure::NoRights);
        }
        let result = step(&self.rights);
        if let Err(Failure::NoRights) = result {
            self.end();
        }
        result
    }

    /// Only to start again what was stopped a moment ago with the same approval. It must not stay
    /// half done because the approval ended in between.
    pub(crate) fn put_back<T>(
        &self,
        step: impl FnOnce(&R) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        step(&self.rights)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::msg::Refusal;

    #[test]
    fn nothing_is_done_unless_the_approval_holds() {
        let grant = Grant::new(7, Sid::SYSTEM);
        let step = |rights: &i32| Ok(*rights);
        assert_eq!(grant.with(step), Err(Failure::NoRights));
        assert!(grant.set_active(true));
        assert_eq!(grant.with(step), Ok(7));
        assert!(grant.set_active(false));
        assert!(!grant.set_active(false));
        assert_eq!(grant.with(step), Err(Failure::NoRights));
        grant.end();
        assert!(!grant.set_active(true));
        assert_eq!(grant.with(step), Err(Failure::NoRights));
        assert!(grant.has_ended());
    }

    #[test]
    fn rights_that_windows_refuses_end_the_approval_and_other_errors_do_not() {
        let grant = Grant::new((), Sid::SYSTEM);
        grant.set_active(true);
        let refused = Failure::Refused(Refusal::Critical);
        assert_eq!(grant.with(|()| Err::<(), _>(refused)), Err(refused));
        assert_eq!(grant.state(), GrantState::Active);
        let gone = grant.with(|()| Err::<(), _>(Failure::NoRights));
        assert_eq!(gone, Err(Failure::NoRights));
        assert!(grant.has_ended());
    }
}
