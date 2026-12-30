// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! Host-owned folder permission flow. No paths or storage-provider details enter UI rules.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Ready,
    Opening,
    Saved,
    Cancelled,
    Denied,
    Failed,
    Revoked,
}

#[derive(Debug, Default)]
pub struct Model {
    pub state: State,
    pub saved: u32,
    /// Folders the user gave back that the host's count still held.
    given_back: u32,
    revision: u64,
}

impl Model {
    pub fn begin(&mut self) -> bool {
        if self.state == State::Opening {
            return false;
        }
        self.state = State::Opening;
        true
    }

    /// The user gave a folder back, so the count dropping by it is not a
    /// loss, whenever it does: a snapshot from before may still be coming.
    pub fn removed(&mut self) {
        self.given_back += 1;
        self.state = State::Ready;
    }

    /// The host listed its folders after every removal so far: a drop from
    /// here on is a loss.
    pub fn settled(&mut self) {
        self.given_back = 0;
    }

    /// Host snapshots are ordered within one window generation.
    pub fn update(&mut self, revision: u64, state: State, saved: u32) -> bool {
        if revision <= self.revision {
            return false;
        }
        self.revision = revision;
        // A revocation stays actionable until access comes back or the user acts. Hosts repeat
        // unchanged snapshots on every resume, which must not erase the notice.
        let still_revoked = self.state == State::Revoked && saved <= self.saved;
        let gone = self.saved.saturating_sub(saved);
        let lost = gone > self.given_back;
        self.given_back = self.given_back.saturating_sub(gone);
        self.state = if state == State::Ready && (lost || still_revoked) {
            State::Revoked
        } else {
            state
        };
        self.saved = saved;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revoked_grants_become_an_actionable_state() {
        let mut model = Model::default();
        assert!(model.update(1, State::Ready, 2));
        assert!(model.update(2, State::Ready, 1));
        assert_eq!(model.state, State::Revoked);
        assert_eq!(model.saved, 1);
        assert!(model.update(3, State::Ready, 1));
        assert_eq!(
            model.state,
            State::Revoked,
            "a repeated snapshot keeps the notice"
        );
        assert!(model.update(4, State::Ready, 2));
        assert_eq!(model.state, State::Ready, "restored access clears it");
        assert!(model.update(5, State::Ready, 1));
        assert!(model.begin());
        assert!(model.update(6, State::Saved, 2));
        assert_eq!(model.state, State::Saved, "acting on it clears it");
    }

    #[test]
    fn a_folder_the_user_removed_is_not_reported_lost() {
        let mut model = Model::default();
        assert!(model.update(1, State::Ready, 2));
        model.removed();
        assert!(model.update(2, State::Ready, 1));
        assert_eq!(model.state, State::Ready);
        assert!(model.update(3, State::Ready, 0));
        assert_eq!(
            model.state,
            State::Revoked,
            "the next one was not asked for"
        );
    }

    #[test]
    fn a_snapshot_from_before_a_removal_does_not_make_it_a_loss() {
        let mut model = Model::default();
        assert!(model.update(1, State::Saved, 2));
        model.removed();
        assert!(model.update(2, State::Saved, 2), "taken before the removal");
        assert!(model.update(3, State::Ready, 1));
        assert_eq!(model.state, State::Ready);
    }

    #[test]
    fn a_removal_does_not_excuse_a_later_loss() {
        let mut model = Model::default();
        assert!(model.update(1, State::Ready, 2));
        model.removed();
        // Another was added before the host's lower count came.
        assert!(model.update(2, State::Saved, 2));
        model.settled();
        assert!(model.update(3, State::Ready, 1));
        assert_eq!(model.state, State::Revoked);
    }

    #[test]
    fn overlapping_requests_and_stale_snapshots_are_rejected() {
        let mut model = Model::default();
        assert!(model.begin());
        assert!(!model.begin());
        assert!(model.update(2, State::Saved, 1));
        assert!(!model.update(1, State::Ready, 0));
        assert!(!model.update(2, State::Failed, 0));
        assert_eq!(model.state, State::Saved);
        assert_eq!(model.saved, 1);
        assert!(model.begin());
        assert!(model.update(3, State::Cancelled, 1));
        assert_eq!(model.saved, 1);
        assert!(model.begin());
        assert!(model.update(4, State::Denied, 0));
        assert_eq!(model.saved, 0);
    }
}
