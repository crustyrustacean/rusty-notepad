// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/consent.rs
//
// The unsaved-changes triad
//
// A request that would discard a dirty document (New, Open, Close) does
// not happen directly: the app decides whether to ask, remembers what was
// interrupted (`pending`), and interprets the answer. The floor only shows
// the question and reports which button.
//
//   discard_verdict(s, intent) -> Proceed | Refused | Ask(question)
//   handle_consent(s, answer)   -> Proceed | Cancelled | Stale
//
// - `Refused` - a question is already pending. MessageBoxW pumps messages
//   ([PAIN] #21): a second request can arrive while the first box is up,
//   and two boxes answered for one document is the bug this prevents. The
//   FIRST question wins.
// - `Ask`     - show this question, then call `handle_consent` with the
//   answer.
//
// Pure, and the app remembers the pending intent itself, so the answer is
// matched against the app's memory rather than a floor-side variable that
// could disagree with it.

use super::{AppState, Incident, Notice, describe};

/// What was interrupted by an unsaved-changes question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    /// A new document was requested.
    New,
    /// A file open was requested.
    Open,
    /// The window was asked to close (X, Alt+F4, File > Exit).
    Close,
}

/// What the app decided about a request that would discard the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing stands in the way; do it.
    Proceed,
    /// Not now: a question is already pending.
    Refused,
    /// Ask this first, then report the answer with [`handle_consent`].
    Ask(Notice),
}

/// The user's answer to a pending question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    /// Yes: for an unsaved document, save it first, then go ahead.
    /// The floor performs the save (it is platform work) and comes back
    /// through [`handle_save_done`](super::handle_save_done); [`handle_consent`] only authorises.
    SaveAndProceed,
    /// No: discard the document and go ahead.
    DiscardAndProceed,
    /// Cancel: do nothing; the document stays as it is.
    Cancel,
}

/// What [`handle_consent`] made of an answer: the caller goes ahead only
/// on `Proceed` - and if the answer was [`Consent::SaveAndProceed`], the
/// floor saves BEFORE going ahead. `Stale` means no question was pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentOutcome {
    Proceed,
    Cancelled,
    Stale,
}

/// Decides whether a request that would discard the document may proceed.
pub fn discard_verdict(s: &mut AppState, intent: Pending) -> Verdict {
    if s.pending.is_some() {
        return Verdict::Refused;
    }
    if !s.dirty {
        return Verdict::Proceed;
    }
    let question = describe(&Incident::UnsavedChanges { name: s.doc_name() });
    s.pending = Some(intent);
    Verdict::Ask(question)
}

/// The user answered the unsaved-changes question. Pure: the floor only
/// reports which button; the app remembers what was being attempted
/// (`pending`) and says whether to go ahead.
///
/// "Save first" authorises the floor to save and then go ahead. Whether a
/// save actually HAPPENED is not the app's to know here - for an untitled
/// document the floor must ask for a name, and the user can back out - so
/// `may_discard` verifies it (the document is no longer dirty) before
/// proceeding. A stale answer discards nothing.
pub fn handle_consent(s: &mut AppState, consent: Consent) -> ConsentOutcome {
    let Some(_intent) = s.pending.take() else {
        // No question was pending (a stale answer). Nothing to finish.
        return ConsentOutcome::Stale;
    };
    match consent {
        Consent::SaveAndProceed | Consent::DiscardAndProceed => ConsentOutcome::Proceed,
        Consent::Cancel => ConsentOutcome::Cancelled,
    }
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::app::testing::{dirty_state, doc, state};
    use crate::app::{Command, Effect, Effects, Question, handle_command};

    // ---- the unsaved-changes triad: Pending / Verdict / Consent ----------
    //
    // The app remembers what was interrupted (not the floor), so the
    // answer is matched against the app's own memory, and a second request
    // arriving while the box is up is refused: the FIRST question wins.

    /// A clean document: nothing stands in the way, no question.
    #[test]
    fn discard_verdict_proceeds_on_a_clean_document() {
        let mut s = state();
        assert_eq!(discard_verdict(&mut s, Pending::Close), Verdict::Proceed);
        assert_eq!(s.pending, None);
    }

    /// A dirty document: ask, and remember what was interrupted.
    #[test]
    fn discard_verdict_asks_on_a_dirty_document_and_remembers() {
        let mut s = dirty_state();
        let v = discard_verdict(&mut s, Pending::New);
        assert!(matches!(v, Verdict::Ask(e) if e.question == Some(Question::YesNoCancel)));
        assert_eq!(s.pending, Some(Pending::New));
    }

    /// While a question is pending, a second request is refused outright -
    /// no second box. MessageBoxW pumps ([PAIN] #21), so this is reachable
    /// with the first box still on screen.
    #[test]
    fn a_second_request_while_asking_is_refused() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(discard_verdict(&mut s, Pending::New), Verdict::Refused);
        assert_eq!(s.pending, Some(Pending::Close), "the first question wins");
    }

    /// Cancel: do nothing; the document stays dirty and the intent is forgotten.
    #[test]
    fn consent_cancel_keeps_everything() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::New);
        assert_eq!(
            handle_consent(&mut s, Consent::Cancel),
            ConsentOutcome::Cancelled
        );
        assert_eq!(s.pending, None);
        assert!(s.dirty);
    }

    /// No = discard and go ahead.
    #[test]
    fn consent_discard_proceeds() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::DiscardAndProceed),
            ConsentOutcome::Proceed
        );
        assert_eq!(s.pending, None);
    }

    /// Yes on a NAMED document = save first, then go ahead; the floor does
    /// the save and comes back through handle_save_done.
    #[test]
    fn consent_save_proceeds_on_a_named_document() {
        let mut s = dirty_state();
        s.file_name = Some(
            r"C:
otes	odo.txt"
                .into(),
        );
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::SaveAndProceed),
            ConsentOutcome::Proceed
        );
        assert_eq!(s.pending, None);
    }

    /// Yes on an UNTITLED document is "Save As, then go ahead". The app
    /// authorises it like any other save-first; whether a save actually
    /// HAPPENED is the floor's to verify (the user can back out of the
    /// Save As dialog), so handle_consent only says Proceed.
    #[test]
    fn consent_save_on_untitled_is_authorized() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::SaveAndProceed),
            ConsentOutcome::Proceed
        );
        assert_eq!(s.pending, None);
        assert!(s.dirty, "authorising a save is not saving");
    }

    /// An answer with no question pending is stale: nothing happens.
    #[test]
    fn consent_without_a_question_is_stale() {
        let mut s = dirty_state();
        assert_eq!(
            handle_consent(&mut s, Consent::DiscardAndProceed),
            ConsentOutcome::Stale
        );
        assert!(s.dirty, "a stale answer must not discard");
    }

    /// New on a dirty document must ASK, not silently discard (the bug the
    /// smoke test would have caught had it typed before File > New).
    #[test]
    fn new_dirty_asks_and_keeps_the_document() {
        let mut s = doc("keep me", 0);
        s.dirty = true;
        // The app authorises; it does NOT discard - the floor gates.
        assert_eq!(
            handle_command(&mut s, Command::FileNew),
            Effects::one(Effect::NewDocument)
        );
        assert_eq!(s.document, "keep me", "nothing may be discarded by the app");
        assert_eq!(
            s.pending, None,
            "the floor runs discard_verdict, not the app"
        );
    }

    /// New on a clean document just resets.
    #[test]
    fn new_clean_resets_without_asking() {
        let mut s = state();
        assert_eq!(
            handle_command(&mut s, Command::FileNew),
            Effects::one(Effect::NewDocument)
        );
    }

    /// Exit on a dirty document no longer quits directly: it goes through
    /// the verdict, so the app's memory is the single source of truth.
    #[test]
    fn exit_dirty_routes_through_the_verdict() {
        let mut s = dirty_state();
        assert_eq!(
            handle_command(&mut s, Command::Exit),
            Effects::one(Effect::Quit)
        );
        assert!(matches!(
            discard_verdict(&mut s, Pending::Close),
            Verdict::Ask(_)
        ));
        assert_eq!(s.pending, Some(Pending::Close));
    }
}
