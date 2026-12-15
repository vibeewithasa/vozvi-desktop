//! The visible conversation of one session: every question asked and its answer, in order.
//!
//! This is the single source of truth for what the windows show. It is separate from the
//! generative memory (`prompt_builder::History`), which is a small, bounded summary of what is
//! sent to the provider. Nothing here is written to disk.
//!
//! Rules kept by this module:
//! * a new question is always appended, never written over an earlier exchange;
//! * updates are addressed by exchange id and request number, so a late event of an obsolete
//!   request or of an earlier session can not touch another exchange;
//! * a revision changes its own exchange only, and a failed or stopped revision restores the
//!   answer it started from.

use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

/// More than this is refused with an explicit error; nothing is dropped silently.
pub const MAX_EXCHANGES: usize = 300;
/// Longest transcript text kept next to the question that was sent.
const MAX_HEARD: usize = 8000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    /// The single answer of the connection test, which belongs to no session.
    Test,
    Exchange(u64),
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exchange {
    pub id: u64,
    pub session_id: Option<u64>,
    /// Position in the conversation, starting at 1.
    pub number: u32,
    /// The intervention (transcript entry) this question came from.
    pub question_id: String,
    pub asked_at_ms: u64,
    /// The intervention as cleaned up by the transcriber, when it differs from the question.
    pub heard: Option<String>,
    /// The intervention exactly as the recognizer produced it.
    pub original: Option<String>,
    /// The question that was sent to the provider.
    pub question: String,
    pub text: String,
    pub running: bool,
    pub error: Option<&'static str>,
    pub request_id: u64,
    /// How many revisions of the answer completed.
    pub revision: u32,
    /// The revision being made or last applied: `regenerate`, `shorter` or `expand`.
    pub variation: Option<&'static str>,
    /// Why the last revision did not replace the answer; the earlier answer was kept.
    pub revision_error: Option<&'static str>,
    pub provider: &'static str,
    pub model: String,
    pub first_token_ms: Option<u128>,
    pub duration_ms: Option<u128>,
    pub can_revise: bool,
    /// Value of the conversation counter when this exchange last changed.
    pub rev: u64,
    #[serde(skip)]
    kept: Option<(String, Option<&'static str>)>,
}

pub struct Draft {
    pub session_id: Option<u64>,
    pub question_id: String,
    pub question: String,
    pub heard: Option<String>,
    pub original: Option<String>,
    pub provider: &'static str,
    pub model: String,
    pub request_id: u64,
}

/// What a finished request leaves for the generative memory.
pub struct Completed {
    pub question_id: String,
    pub question: String,
    pub text: String,
    /// This answer comes from a revision of an exchange asked earlier: it replaces what the
    /// generative memory holds for it, if anything, and is never added as the newest turn.
    pub revised: bool,
}

#[derive(Default)]
pub struct Conversation {
    session: Option<u64>,
    ended: bool,
    epoch: u64,
    rev: u64,
    next_id: u64,
    exchanges: Vec<Exchange>,
    test: Option<Exchange>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    session_id: Option<u64>,
    /// Changes when the conversation is replaced or discarded; readers start over.
    epoch: u64,
    rev: u64,
    ended: bool,
    total: usize,
    /// Exchanges that changed after the reader's last `rev`, oldest first.
    changed: Vec<Exchange>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn bounded(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty()).map(|mut text| {
        text.truncate(text.floor_char_boundary(MAX_HEARD));
        text
    })
}

impl Conversation {
    /// A new session starts with an independent, empty conversation.
    pub fn begin(&mut self, session: u64) {
        self.session = Some(session);
        self.ended = false;
        self.epoch += 1;
        self.exchanges.clear();
        self.test = None;
        self.rev += 1;
    }

    /// The session is over; its conversation stays readable until it is discarded or replaced.
    pub fn end(&mut self, session: Option<u64>) {
        if session.is_some() && self.session == session {
            self.ended = true;
            self.forbid_revisions();
        }
    }

    /// Empties the conversation, which the user asked for explicitly.
    pub fn discard(&mut self) {
        self.exchanges.clear();
        self.epoch += 1;
        self.rev += 1;
    }

    pub fn discard_test(&mut self) {
        self.test = None;
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.exchanges.len()
    }

    pub fn test(&self) -> Option<&Exchange> {
        self.test.as_ref()
    }

    /// The exchange of an identical question that is still being answered, if any.
    pub fn in_flight(&self, session: u64, question_id: &str, question: &str) -> Option<&Exchange> {
        self.exchanges.last().filter(|last| {
            last.running
                && last.session_id == Some(session)
                && last.question_id == question_id
                && last.question == question
        })
    }

    fn find(&mut self, slot: Slot) -> Option<&mut Exchange> {
        match slot {
            Slot::Test => self.test.as_mut(),
            Slot::Exchange(id) => self.exchanges.iter_mut().find(|item| item.id == id),
        }
    }

    /// The exchange, if this request still owns it and is still running.
    fn live(&mut self, slot: Slot, request_id: u64) -> Option<&mut Exchange> {
        self.find(slot)
            .filter(|item| item.request_id == request_id && item.running)
    }

    pub fn is_running(&mut self, slot: Slot, request_id: u64) -> bool {
        self.live(slot, request_id).is_some()
    }

    pub fn exchange(&self, id: u64) -> Option<&Exchange> {
        self.exchanges.iter().find(|item| item.id == id)
    }

    fn touch(&mut self, slot: Slot) {
        self.rev += 1;
        let rev = self.rev;
        if let Some(item) = self.find(slot) {
            item.rev = rev;
        }
    }

    /// Adds a question at the end of the conversation (or replaces the connection test answer).
    pub fn open(&mut self, draft: Draft) -> Result<Slot, &'static str> {
        let slot = if let Some(session) = draft.session_id {
            if self.session != Some(session) || self.ended {
                return Err("staleAnswer");
            }
            if self.exchanges.len() >= MAX_EXCHANGES {
                return Err("historyFull");
            }
            self.next_id += 1;
            Slot::Exchange(self.next_id)
        } else {
            Slot::Test
        };
        let id = match slot {
            Slot::Exchange(id) => id,
            Slot::Test => 0,
        };
        let exchange = Exchange {
            id,
            session_id: draft.session_id,
            number: self.exchanges.len() as u32 + 1,
            question_id: draft.question_id,
            asked_at_ms: now_ms(),
            heard: bounded(draft.heard).filter(|heard| *heard != draft.question),
            original: bounded(draft.original),
            question: draft.question,
            text: String::new(),
            running: true,
            error: None,
            request_id: draft.request_id,
            revision: 0,
            variation: None,
            revision_error: None,
            provider: draft.provider,
            model: draft.model,
            first_token_ms: None,
            duration_ms: None,
            can_revise: draft.session_id.is_some(),
            rev: 0,
            kept: None,
        };
        match slot {
            Slot::Test => self.test = Some(exchange),
            Slot::Exchange(_) => self.exchanges.push(exchange),
        }
        self.touch(slot);
        Ok(slot)
    }

    /// Starts another version of an existing answer. The earlier text is kept until the new one
    /// succeeds, so a failure never leaves the exchange without its answer.
    pub fn restart(
        &mut self,
        id: u64,
        request_id: u64,
        seen: u64,
        variation: &'static str,
    ) -> Result<(), &'static str> {
        let slot = Slot::Exchange(id);
        let item = self.find(slot).ok_or("staleAnswer")?;
        if item.request_id != seen || item.running || !item.can_revise {
            return Err("staleAnswer");
        }
        if item.error.is_none() && !item.text.is_empty() {
            item.kept = Some((std::mem::take(&mut item.text), item.variation));
        } else {
            item.text.clear();
        }
        item.running = true;
        item.error = None;
        item.revision_error = None;
        item.request_id = request_id;
        item.variation = Some(variation);
        item.first_token_ms = None;
        item.duration_ms = None;
        self.touch(slot);
        Ok(())
    }

    /// Adds streamed text. False when the request no longer owns the exchange.
    pub fn append(&mut self, slot: Slot, request_id: u64, delta: &str, elapsed_ms: u128) -> bool {
        let Some(item) = self.live(slot, request_id) else {
            return false;
        };
        item.first_token_ms.get_or_insert(elapsed_ms);
        item.text.push_str(delta);
        self.touch(slot);
        true
    }

    /// Records the end of a request. Returns what the generative memory may keep, which is only
    /// ever a complete, successful answer.
    pub fn finish(
        &mut self,
        slot: Slot,
        request_id: u64,
        error: Option<&'static str>,
        elapsed_ms: u128,
    ) -> Option<Completed> {
        let item = self.live(slot, request_id)?;
        item.running = false;
        item.duration_ms = Some(elapsed_ms);
        let mut completed = settle(item, error);
        // The newest exchange is remembered normally, which also replaces an earlier version.
        if let (Some(done), Slot::Exchange(id)) = (completed.as_mut(), slot) {
            done.revised &= self.exchanges.last().is_some_and(|last| last.id != id);
        }
        self.touch(slot);
        completed
    }

    /// Stops a running request, keeping what was already written.
    pub fn stop(&mut self, slot: Slot, request_id: u64) {
        if let Some(item) = self.live(slot, request_id) {
            item.running = false;
            settle(item, Some("cancelled"));
            self.touch(slot);
        }
    }

    /// Lets no exchange be revised again: the context it was built from is gone.
    pub fn forbid_revisions(&mut self) {
        self.rev += 1;
        let rev = self.rev;
        for item in self.exchanges.iter_mut().filter(|item| item.can_revise) {
            item.can_revise = false;
            item.rev = rev;
        }
    }

    pub fn forbid(&mut self, id: u64) {
        self.rev += 1;
        let rev = self.rev;
        if let Some(item) = self.find(Slot::Exchange(id)).filter(|item| item.can_revise) {
            item.can_revise = false;
            item.rev = rev;
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn is_session(&self, session: u64) -> bool {
        self.session == Some(session)
    }

    pub fn view(&self, epoch: Option<u64>, since: Option<u64>) -> View {
        let since = if epoch == Some(self.epoch) && since.is_none_or(|since| since <= self.rev) {
            since.unwrap_or(0)
        } else {
            0
        };
        View {
            session_id: self.session,
            epoch: self.epoch,
            rev: self.rev,
            ended: self.ended,
            total: self.exchanges.len(),
            changed: self
                .exchanges
                .iter()
                .filter(|item| item.rev > since)
                .cloned()
                .collect(),
        }
    }
}

/// Applies the outcome of a request to its exchange.
fn settle(item: &mut Exchange, error: Option<&'static str>) -> Option<Completed> {
    let kept = item.kept.take();
    // A request that ended without any text is not an answer.
    let error = error.or_else(|| item.text.trim().is_empty().then_some("response"));
    match (error, kept) {
        (None, _) => {
            if item.variation.is_some() {
                item.revision += 1;
            }
            item.error = None;
            Some(Completed {
                question_id: item.question_id.clone(),
                question: item.question.clone(),
                text: item.text.clone(),
                revised: item.variation.is_some(),
            })
        }
        (Some(code), Some((previous, variation))) => {
            // The revision failed: the answer the user already had stays, with its own label.
            item.text = previous;
            item.variation = variation;
            item.revision_error = Some(code);
            item.error = None;
            None
        }
        (Some(code), None) => {
            item.error = Some(code);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(session: u64, id: &str, question: &str, request: u64) -> Draft {
        Draft {
            session_id: Some(session),
            question_id: id.into(),
            question: question.into(),
            heard: Some(format!("Perfecto. {question}")),
            original: Some(question.to_lowercase()),
            provider: "api",
            model: "mock".into(),
            request_id: request,
        }
    }

    fn ask(conversation: &mut Conversation, session: u64, n: u64, text: &str) -> u64 {
        let slot = conversation
            .open(draft(
                session,
                &format!("q{n}"),
                &format!("Question {n}?"),
                n,
            ))
            .unwrap();
        let Slot::Exchange(id) = slot else { panic!() };
        assert!(conversation.append(slot, n, text, 5));
        assert!(
            conversation
                .finish(slot, n, None, 20)
                .is_some_and(|done| done.text == text)
        );
        id
    }

    #[test]
    fn questions_are_appended_in_order_and_never_replace_earlier_ones() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        for n in 1..=10 {
            ask(&mut conversation, 1, n, &format!("Answer {n}"));
        }
        let view = conversation.view(None, None);
        assert_eq!(view.total, 10);
        for (index, item) in view.changed.iter().enumerate() {
            assert_eq!(item.number as usize, index + 1);
            assert_eq!(item.question, format!("Question {}?", index + 1));
            assert_eq!(item.text, format!("Answer {}", index + 1));
            assert!(!item.running && item.error.is_none());
        }
    }

    #[test]
    fn a_long_session_keeps_every_exchange_and_refuses_past_the_limit() {
        let mut conversation = Conversation::default();
        conversation.begin(4);
        for n in 1..=MAX_EXCHANGES as u64 {
            ask(&mut conversation, 4, n, "A");
        }
        assert_eq!(conversation.len(), MAX_EXCHANGES);
        assert_eq!(
            conversation.open(draft(4, "late", "One more?", 999)).err(),
            Some("historyFull")
        );
        assert_eq!(
            conversation.view(None, None).changed[0].question,
            "Question 1?"
        );
    }

    #[test]
    fn streaming_reaches_only_the_exchange_that_owns_the_request() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let first = conversation.open(draft(1, "a", "First?", 1)).unwrap();
        let second = conversation.open(draft(1, "b", "Second?", 2)).unwrap();
        assert!(
            !conversation.append(first, 2, "crossed", 1),
            "wrong request number"
        );
        assert!(conversation.append(second, 2, "two", 1));
        assert!(conversation.append(first, 1, "one", 1));
        let view = conversation.view(None, None);
        assert_eq!(view.changed[0].text, "one");
        assert_eq!(view.changed[1].text, "two");
        assert!(
            !conversation.append(Slot::Exchange(99), 1, "x", 1),
            "unknown exchange"
        );
    }

    #[test]
    fn a_stopped_exchange_keeps_its_partial_text_and_ignores_late_events() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let slot = conversation.open(draft(1, "a", "First?", 1)).unwrap();
        conversation.append(slot, 1, "partial", 1);
        conversation.stop(slot, 1);
        assert!(!conversation.append(slot, 1, " late", 1));
        assert!(conversation.finish(slot, 1, None, 9).is_none());
        let item = &conversation.view(None, None).changed[0];
        assert_eq!(
            (item.text.as_str(), item.error, item.running),
            ("partial", Some("cancelled"), false)
        );
    }

    #[test]
    fn provider_errors_and_empty_answers_are_not_remembered() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let slot = conversation.open(draft(1, "a", "First?", 1)).unwrap();
        assert!(conversation.finish(slot, 1, Some("network"), 4).is_none());
        let empty = conversation.open(draft(1, "b", "Second?", 2)).unwrap();
        assert!(conversation.finish(empty, 2, None, 4).is_none());
        let view = conversation.view(None, None);
        assert_eq!(view.changed[0].error, Some("network"));
        assert_eq!(view.changed[1].error, Some("response"));
    }

    #[test]
    fn an_answer_regenerated_after_a_failure_is_still_a_revision_not_the_newest_turn() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let slot = conversation.open(draft(1, "1", "First", 1)).unwrap();
        let first = match slot {
            Slot::Exchange(id) => id,
            Slot::Test => unreachable!(),
        };
        conversation.finish(slot, 1, Some("network"), 5);
        ask(&mut conversation, 1, 2, "Second");
        conversation.restart(first, 10, 1, "regenerate").unwrap();
        let slot = Slot::Exchange(first);
        assert!(conversation.append(slot, 10, "Now it works", 3));
        let done = conversation.finish(slot, 10, None, 8).unwrap();
        assert!(
            done.revised,
            "an older exchange must not enter memory as the newest turn"
        );
    }

    #[test]
    fn the_newest_exchange_is_remembered_even_when_its_first_attempt_failed() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let slot = conversation.open(draft(1, "1", "First", 1)).unwrap();
        let Slot::Exchange(first) = slot else {
            panic!()
        };
        conversation.finish(slot, 1, Some("network"), 5);
        conversation.restart(first, 10, 1, "regenerate").unwrap();
        assert!(conversation.append(slot, 10, "Now it works", 3));
        let done = conversation.finish(slot, 10, None, 8).unwrap();
        assert!(!done.revised);
    }

    #[test]
    fn a_revision_changes_only_its_exchange_and_later_questions_stay() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let first = ask(&mut conversation, 1, 1, "Long answer");
        ask(&mut conversation, 1, 2, "Second");
        ask(&mut conversation, 1, 3, "Third");
        conversation.restart(first, 10, 1, "shorter").unwrap();
        let slot = Slot::Exchange(first);
        assert!(conversation.append(slot, 10, "Short", 3));
        let done = conversation.finish(slot, 10, None, 8).unwrap();
        assert!(done.revised && done.text == "Short");
        let view = conversation.view(None, None);
        assert_eq!(view.total, 3, "no duplicate exchange");
        assert_eq!(view.changed[0].text, "Short");
        assert_eq!(view.changed[0].revision, 1);
        assert_eq!(view.changed[0].variation, Some("shorter"));
        assert_eq!(view.changed[1].text, "Second");
        assert_eq!(view.changed[2].text, "Third");
    }

    #[test]
    fn a_failed_or_stopped_revision_restores_the_previous_answer() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let id = ask(&mut conversation, 1, 1, "Good answer");
        conversation.restart(id, 7, 1, "regenerate").unwrap();
        conversation.append(Slot::Exchange(id), 7, "half of a new", 1);
        assert!(
            conversation
                .finish(Slot::Exchange(id), 7, Some("network"), 4)
                .is_none()
        );
        let item = conversation.view(None, None).changed.remove(0);
        assert_eq!(item.text, "Good answer");
        assert_eq!(
            (item.error, item.revision_error, item.revision),
            (None, Some("network"), 0)
        );

        conversation.restart(id, 8, 7, "expand").unwrap();
        conversation.append(Slot::Exchange(id), 8, "partial", 1);
        conversation.stop(Slot::Exchange(id), 8);
        let item = conversation.view(None, None).changed.remove(0);
        assert_eq!(
            (item.text.as_str(), item.revision_error),
            ("Good answer", Some("cancelled"))
        );
    }

    #[test]
    fn a_failed_revision_of_a_revised_answer_keeps_that_answers_label() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let id = ask(&mut conversation, 1, 1, "Long answer");
        conversation.restart(id, 2, 1, "shorter").unwrap();
        conversation.append(Slot::Exchange(id), 2, "Short", 1);
        conversation.finish(Slot::Exchange(id), 2, None, 3);
        conversation.restart(id, 3, 2, "expand").unwrap();
        conversation.stop(Slot::Exchange(id), 3);
        let item = conversation.view(None, None).changed.remove(0);
        assert_eq!(
            (item.text.as_str(), item.variation, item.revision),
            ("Short", Some("shorter"), 1)
        );
    }

    #[test]
    fn a_reader_ahead_of_the_server_receives_everything() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        ask(&mut conversation, 1, 1, "One");
        let ahead = conversation.view(None, None).rev + 50;
        let view = conversation.view(Some(conversation.epoch()), Some(ahead));
        assert_eq!(view.changed.len(), 1);
    }

    #[test]
    fn a_revision_needs_the_request_the_reader_saw_and_an_idle_exchange() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let id = ask(&mut conversation, 1, 1, "Answer");
        assert_eq!(
            conversation.restart(id, 9, 55, "shorter"),
            Err("staleAnswer")
        );
        conversation.restart(id, 9, 1, "shorter").unwrap();
        assert_eq!(
            conversation.restart(id, 10, 9, "expand"),
            Err("staleAnswer"),
            "still running"
        );
        assert_eq!(
            conversation.restart(404, 10, 1, "expand"),
            Err("staleAnswer")
        );
        conversation.forbid(id);
        conversation.stop(Slot::Exchange(id), 9);
        assert_eq!(
            conversation.restart(id, 11, 9, "expand"),
            Err("staleAnswer"),
            "revoked"
        );
    }

    #[test]
    fn readers_following_changes_learn_that_an_answer_can_no_longer_be_revised() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let first = ask(&mut conversation, 1, 1, "One");
        let second = ask(&mut conversation, 1, 2, "Two");
        let seen = conversation.view(Some(conversation.epoch), None);
        assert!(seen.changed.iter().all(|item| item.can_revise));
        conversation.forbid(first);
        let delta = conversation.view(Some(conversation.epoch), Some(seen.rev));
        assert_eq!(delta.changed.len(), 1);
        assert!(!delta.changed[0].can_revise && delta.changed[0].id == first);
        conversation.end(Some(1));
        let ended = conversation.view(Some(conversation.epoch), Some(delta.rev));
        assert_eq!(
            ended.changed.len(),
            1,
            "only the answer that could still change"
        );
        assert_eq!(ended.changed[0].id, second);
        assert!(ended.ended);
    }

    #[test]
    fn a_new_session_starts_empty_and_late_events_of_the_old_one_are_ignored() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let old = conversation.open(draft(1, "a", "Old?", 1)).unwrap();
        conversation.begin(2);
        assert_eq!(conversation.view(None, None).total, 0);
        assert!(!conversation.append(old, 1, "late", 1));
        assert!(conversation.finish(old, 1, None, 1).is_none());
        assert_eq!(
            conversation.open(draft(1, "b", "Stale?", 3)).err(),
            Some("staleAnswer")
        );
        let fresh = conversation.open(draft(2, "c", "New?", 4)).unwrap();
        assert_ne!(old, fresh, "ids are never reused");
        assert_eq!(conversation.view(None, None).changed[0].number, 1);
    }

    #[test]
    fn a_finished_session_stays_readable_but_accepts_nothing_new() {
        let mut conversation = Conversation::default();
        conversation.begin(3);
        let id = ask(&mut conversation, 3, 1, "Answer");
        conversation.end(Some(3));
        let view = conversation.view(None, None);
        assert!(view.ended && view.total == 1 && !view.changed[0].can_revise);
        assert_eq!(
            conversation.open(draft(3, "x", "More?", 8)).err(),
            Some("staleAnswer")
        );
        assert_eq!(
            conversation.restart(id, 9, 1, "shorter"),
            Err("staleAnswer")
        );
        conversation.end(Some(99));
        assert!(conversation.view(None, None).ended);
    }

    #[test]
    fn readers_receive_only_what_changed_since_their_last_view() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        for n in 1..=5 {
            ask(&mut conversation, 1, n, "A");
        }
        let seen = conversation.view(None, None);
        assert_eq!(seen.changed.len(), 5);
        let quiet = conversation.view(Some(seen.epoch), Some(seen.rev));
        assert!(quiet.changed.is_empty());
        let slot = conversation.open(draft(1, "n", "Next?", 6)).unwrap();
        conversation.append(slot, 6, "streaming", 1);
        let delta = conversation.view(Some(seen.epoch), Some(seen.rev));
        assert_eq!(delta.changed.len(), 1);
        assert_eq!(delta.changed[0].text, "streaming");
        conversation.discard();
        let again = conversation.view(Some(seen.epoch), Some(seen.rev));
        assert!(again.epoch != seen.epoch && again.total == 0);
        let other_epoch = conversation.view(Some(0), Some(u64::MAX));
        assert_eq!(other_epoch.total, 0);
    }

    #[test]
    fn the_connection_test_answer_lives_apart_from_the_conversation() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        ask(&mut conversation, 1, 1, "Answer");
        let mut test = draft(1, "t", "Hello?", 5);
        test.session_id = None;
        let slot = conversation.open(test).unwrap();
        assert_eq!(slot, Slot::Test);
        assert_eq!(conversation.view(None, None).total, 1);
        conversation.append(slot, 5, "ok", 1);
        assert_eq!(
            conversation.test().map(|item| item.text.as_str()),
            Some("ok")
        );
    }

    #[test]
    fn an_identical_question_in_flight_is_recognized() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        conversation.open(draft(1, "a", "Same?", 1)).unwrap();
        assert!(conversation.in_flight(1, "a", "Same?").is_some());
        assert!(conversation.in_flight(1, "a", "Other?").is_none());
        assert!(conversation.in_flight(2, "a", "Same?").is_none());
    }

    #[test]
    fn transcript_text_is_bounded_and_empty_copies_are_dropped() {
        let mut conversation = Conversation::default();
        conversation.begin(1);
        let mut long = draft(1, "a", "Q?", 1);
        long.heard = Some("ñ".repeat(MAX_HEARD));
        long.original = Some("  ".into());
        conversation.open(long).unwrap();
        let item = &conversation.view(None, None).changed[0];
        assert!(item.heard.as_ref().unwrap().len() <= MAX_HEARD);
        assert!(item.original.is_none());
    }
}
