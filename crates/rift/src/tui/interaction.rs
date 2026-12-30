//! Keyboard policy for a live solve. Replay has its own playback controls.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rift_core::state::SessionPhase;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Interaction {
    #[default]
    Running,
    Confirm,
    Stopping,
    Saving,
    Saved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Navigate,
    Stay,
    Cancel,
    Close,
}

impl Interaction {
    pub fn update(&mut self, phase: SessionPhase, cancelled: bool, saved: bool) -> bool {
        let previous = *self;
        *self = match phase {
            SessionPhase::Finished if saved => Self::Saved,
            SessionPhase::Finished | SessionPhase::Finalizing => Self::Saving,
            _ if cancelled => Self::Stopping,
            _ => previous,
        };
        *self != previous
    }

    pub fn key(&mut self, key: KeyEvent) -> Action {
        let interrupt = matches!(key.code, KeyCode::Char('c' | 'C'))
            && key.modifiers.contains(KeyModifiers::CONTROL);
        let quit = matches!(key.code, KeyCode::Char('q' | 'Q'));
        match *self {
            Self::Saved if interrupt || quit => Action::Close,
            Self::Stopping | Self::Saving if interrupt || quit => Action::Stay,
            Self::Running | Self::Confirm
                if interrupt || (*self == Self::Confirm && key.code == KeyCode::Enter) =>
            {
                *self = Self::Stopping;
                Action::Cancel
            }
            Self::Confirm => {
                if key.code == KeyCode::Esc {
                    *self = Self::Running;
                }
                Action::Stay
            }
            Self::Running if quit => {
                *self = Self::Confirm;
                Action::Stay
            }
            _ => Action::Navigate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: KeyEvent = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
    const STOP: KeyEvent = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    const ENTER: KeyEvent = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);

    #[test]
    fn only_explicit_confirmation_or_interrupt_can_stop_a_run() {
        let mut state = Interaction::Running;
        assert_eq!(state.key(Q), Action::Stay);
        assert_eq!(state.key(Q), Action::Stay);
        assert_eq!(state, Interaction::Confirm);
        assert_eq!(
            state.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Action::Stay
        );
        assert_eq!(state, Interaction::Running);
        assert_eq!(state.key(ENTER), Action::Navigate);
        assert_eq!(state.key(Q), Action::Stay);
        assert_eq!(state.key(ENTER), Action::Cancel);
        assert_eq!(state.key(Q), Action::Stay);
        assert_eq!(state.key(STOP), Action::Stay);
        assert_eq!(state, Interaction::Stopping);
        for mut phase in [Interaction::Running, Interaction::Confirm] {
            assert_eq!(phase.key(STOP), Action::Cancel);
            assert_eq!(phase, Interaction::Stopping);
        }
    }

    #[test]
    fn decision_clears_confirmation_but_only_a_committed_file_allows_exit() {
        let mut state = Interaction::Confirm;
        assert!(state.update(SessionPhase::Finalizing, false, false));
        assert_eq!(state, Interaction::Saving);
        assert_eq!(state.key(ENTER), Action::Navigate);
        assert_eq!(state.key(Q), Action::Stay);
        assert!(!state.update(SessionPhase::Finished, false, false));
        assert_eq!(state.key(STOP), Action::Stay);
        assert!(state.update(SessionPhase::Finished, false, true));
        assert_eq!(state.key(Q), Action::Close);
        assert_eq!(state.key(STOP), Action::Close);
    }
}
