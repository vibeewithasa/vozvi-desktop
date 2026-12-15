//! Decides whether a finished intervention is a request for an answer.
//!
//! This is a rule engine over sentence structure and the last few interventions. It does not
//! understand meaning: no language model or embedding is involved, and `score` is an
//! uncalibrated evidence count, not a probability. Voice activity, the end of an intervention and
//! permission to send are decided elsewhere (`turns`, the consent switch); this module only
//! answers "is it asking for something", with the three outcomes in [`Decision`].

mod lexicon;

use lexicon::{
    ACK, ANNOUNCE, ANNOUNCE_PHRASES, AUX_EN, COPULA_END, ELLIPSIS, FILLER, FOLLOW_UP,
    FOLLOW_UP_PHRASES, GREETING, HALLUCINATION, HEAD_ADJECTIVES, HEADS, IMPERATIVE, INDIRECT,
    INTERJ, LEAD, LINKS, LOGISTIC_OBJECTS, LOGISTIC_VERBS, NOT_YESNO, OPEN_END, POLITE, RECALL,
    RECALL_OBJECT, RECALL_WEAK, REFERENT, RESOLUTION, RHETORICAL, SELF_ANSWER, SESSION, STOP,
    SUBJECT_EN, TAGS, THINKING, WH, WH_NEXT, WH_NEXT_ENDINGS, WH_PLAIN, YESNO_COPULA, YESNO_ES,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How readily an ambiguous intervention is answered.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Only clear requests.
    Strict,
    #[default]
    Balanced,
    /// Also ambiguous ones, with a higher risk of answering something that was not a request.
    Flexible,
}

impl Mode {
    /// Evidence needed to respond and to hold the intervention for a possible continuation.
    fn thresholds(self) -> (i32, i32) {
        match self {
            Self::Strict => (6, 3),
            Self::Balanced => (5, 3),
            Self::Flexible => (3, 2),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    DirectQuestion,
    ImplicitRequest,
    Instruction,
    FollowUp,
    SelfDirected,
    Rhetorical,
    ThinkingAloud,
    Filler,
    Acknowledgment,
    Statement,
    Ambiguous,
    Invalid,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    /// Send it to the provider (when automatic sending is on).
    Respond,
    /// Possibly a request: hold it briefly for a continuation, never send it by itself.
    Wait,
    Ignore,
}

/// General motive of the decision; the interface turns it into a sentence.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    ExplicitQuestion,
    Request,
    IndirectRequest,
    FollowUp,
    ByContext,
    NeedsContext,
    SelfDirected,
    Resolved,
    Rhetorical,
    Thinking,
    Filler,
    Acknowledgment,
    Announcement,
    Statement,
    Incomplete,
    NoSpeech,
    Joined,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub kind: Kind,
    pub decision: Decision,
    pub reason: Reason,
    /// Evidence count behind the decision. Not a probability.
    pub score: i32,
    /// What to send when the decision is `Respond`: the transcript without lead-ins, fillers and
    /// self-directed sentences.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// Spoken words that were set aside because they asked for nothing (greetings, "ok", "let me
    /// think with you"). The transcript itself is never changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<String>,
    /// The speaker asked for the answer in a language ("en inglés", "in Spanish").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer_language: Option<&'static str>,
    /// How many separate questions the request holds.
    #[serde(skip_serializing_if = "is_one_or_zero")]
    pub questions: u8,
    /// This intervention continued an earlier one that was waiting; `request` has both.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
    /// A later intervention absorbed this one (continued it or resolved it): it is no longer a candidate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<u64>,
    /// The intervention asks or announces a question; later ones read as part of a questioning session.
    #[serde(skip)]
    asking: bool,
}

fn is_one_or_zero(count: &u8) -> bool {
    *count <= 1
}

/// What the recent interventions say about the situation.
#[derive(Clone, Debug, Default)]
pub struct Context {
    questioning: bool,
    topic: Vec<String>,
}

// ---------------------------------------------------------------- text helpers

struct Token {
    word: String,
    /// The original letters carried an accent mark.
    accent: bool,
}

fn fold(c: char) -> (char, bool) {
    match c {
        'á' => ('a', true),
        'é' => ('e', true),
        'í' => ('i', true),
        'ó' => ('o', true),
        'ú' | 'ü' => ('u', true),
        'ñ' => ('n', false),
        other => (other, false),
    }
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut current: Option<Token> = None;
    for raw in text.chars() {
        let raw = if raw == '’' { '\'' } else { raw };
        if raw.is_alphanumeric() || (raw == '\'' && current.is_some()) {
            let lower = raw.to_lowercase().next().unwrap_or(raw);
            let (letter, accent) = fold(lower);
            match current.as_mut() {
                Some(token) => {
                    token.word.push(letter);
                    token.accent |= accent;
                }
                None => {
                    current = Some(Token {
                        word: letter.to_string(),
                        accent,
                    });
                }
            }
        } else if let Some(mut token) = current.take() {
            token.word = token.word.trim_end_matches('\'').to_owned();
            out.push(token);
        }
    }
    if let Some(mut token) = current {
        token.word = token.word.trim_end_matches('\'').to_owned();
        out.push(token);
    }
    out
}

fn words(tokens: &[Token]) -> Vec<&str> {
    tokens.iter().map(|token| token.word.as_str()).collect()
}

fn seq(words: &[&str], phrase: &str) -> bool {
    let parts: Vec<&str> = phrase.split(' ').collect();
    words.windows(parts.len()).any(|window| window == parts)
}

fn any_seq(words: &[&str], phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| seq(words, phrase))
}

fn starts_seq(words: &[&str], phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        let parts: Vec<&str> = phrase.split(' ').collect();
        words.starts_with(&parts)
    })
}

/// Splits at sentence ends, at an opening "¿"/"¡" in the middle of a sentence, and after a colon.
fn sentences(text: &str) -> Vec<&str> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut start = 0;
    let mut index = 0;
    fn push<'t>(text: &'t str, from: usize, to: usize, out: &mut Vec<&'t str>) {
        let piece = text[from..to].trim();
        if !piece.is_empty() {
            out.push(piece);
        }
    }
    while index < chars.len() {
        let (position, character) = chars[index];
        if ".!?…".contains(character) {
            let mut end = index;
            let mut strong = false;
            while end < chars.len() && ".!?…".contains(chars[end].1) {
                strong |= matches!(chars[end].1, '?' | '!');
                end += 1;
            }
            if end == chars.len() || chars[end].1.is_whitespace() {
                let next = chars[end..]
                    .iter()
                    .map(|(_, c)| *c)
                    .find(|c| !c.is_whitespace());
                let split = strong || next.is_none_or(|c| c.is_uppercase() || c == '¿' || c == '¡');
                if split {
                    let to = chars.get(end).map_or(text.len(), |(p, _)| *p);
                    push(text, start, to, &mut out);
                    start = to;
                }
            }
            index = end;
            continue;
        }
        if (character == '¿' || character == '¡')
            && text[start..position].chars().any(char::is_alphanumeric)
        {
            push(text, start, position, &mut out);
            start = position;
        } else if character == ':' && chars.get(index + 1).is_some_and(|(_, c)| c.is_whitespace()) {
            let to = position + 1;
            push(text, start, to, &mut out);
            start = to;
        }
        index += 1;
    }
    push(text, start, text.len(), &mut out);
    out
}

/// Drops leading clauses made only of lead-in words ("Perfecto, voy contigo. Primera pregunta:").
/// The flag says that one of them announced a question.
fn strip_lead(sentence: &str) -> (&str, bool) {
    let mut rest = sentence.trim();
    let mut announced = false;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || ",;:-".contains(c));
        if rest.starts_with(['¿', '¡']) {
            break;
        }
        let Some(end) = rest.find([',', ';', ':', '.', '!', '?', '¿', '¡']) else {
            break;
        };
        let tokens = tokenize(&rest[..end]);
        let clause = words(&tokens);
        if clause.is_empty() || !clause.iter().all(|word| LEAD.contains(word)) {
            break;
        }
        let delimiter = rest[end..].chars().next().map_or(0, char::len_utf8);
        let after = if rest[end..].starts_with(['¿', '¡']) {
            &rest[end..]
        } else {
            &rest[end + delimiter..]
        };
        if !after.chars().any(char::is_alphanumeric) {
            break;
        }
        announced |= clause.iter().any(|word| ANNOUNCE.contains(word));
        rest = after;
    }
    (rest.trim(), announced)
}

/// "quería usar", "iba a decir": an own past intention, whatever the verb.
fn intends(words: &[&str]) -> bool {
    let infinitive =
        |word: &&str| word.len() >= 4 && ["ar", "er", "ir"].iter().any(|end| word.ends_with(end));
    words
        .windows(2)
        .any(|pair| matches!(pair[0], "queria" | "quise") && infinitive(&pair[1]))
        || words
            .windows(3)
            .any(|trio| trio[0] == "iba" && trio[1] == "a" && infinitive(&trio[2]))
}

fn content_words(words: &[&str]) -> usize {
    words
        .iter()
        .filter(|word| !STOP.contains(word) && word.chars().count() > 1)
        .count()
}

fn next_allows_wh(next: Option<&&str>) -> bool {
    next.is_some_and(|word| {
        WH_NEXT.contains(word)
            || (word.len() >= 5 && WH_NEXT_ENDINGS.iter().any(|ending| word.ends_with(ending)))
    })
}

/// A wh-word opens the sentence at `index`. Unaccented Spanish ones need a question mark or a
/// verb right after them, because "que" and "como" are also conjunctions.
fn wh_at(words: &[&str], tokens: &[Token], index: usize, marked: bool) -> bool {
    let Some(word) = words.get(index) else {
        return false;
    };
    if WH_PLAIN.contains(word) {
        return true;
    }
    if WH.contains(word) {
        return tokens[index].accent || marked || next_allows_wh(words.get(index + 1));
    }
    false
}

fn wh_start(words: &[&str], tokens: &[Token], marked: bool) -> bool {
    if wh_at(words, tokens, 0, marked) {
        return true;
    }
    // "por qué", "para qué", "en qué consiste", "de qué trata".
    matches!(
        words.first(),
        Some(&"por" | &"para" | &"en" | &"de" | &"con" | &"a" | &"sobre" | &"desde" | &"hasta")
    ) && words.len() >= if marked { 2 } else { 3 }
        && wh_at(words, tokens, 1, marked || tokens[1].accent)
        && (marked || tokens[1].accent)
}

fn repeated(word: &str) -> bool {
    let chars: Vec<char> = word.chars().collect();
    let mut distinct = chars.clone();
    distinct.sort_unstable();
    distinct.dedup();
    (chars.len() >= 4 && distinct.len() == 1) || (chars.len() >= 8 && distinct.len() <= 2)
}

/// Whether a word belongs to the lexicons, so that a lone word before a comma can be a name.
fn known_word(word: &str) -> bool {
    [
        LEAD, FILLER, ACK, INTERJ, WH, WH_PLAIN, FOLLOW_UP, STOP, IMPERATIVE,
    ]
    .iter()
    .any(|list| list.contains(&word))
}

/// "María, ¿me puedes mandar la factura?": it asks someone to hand something over or to do
/// something in the call, never for an answer. Needs a handing-over word, or a name before a comma.
fn logistic(text: &str, words: &[&str]) -> bool {
    let object = words.iter().any(|word| LOGISTIC_OBJECTS.contains(word));
    let verb = words.iter().any(|word| LOGISTIC_VERBS.contains(word));
    let name = text.split_once(',').is_some_and(|(name, _)| {
        let tokens = tokenize(name);
        tokens.len() == 1 && !known_word(&tokens[0].word)
    });
    object && (verb || name)
}

/// The answer to the question that came before it, given by the same speaker.
fn self_answer(text: &str) -> bool {
    let tokens = tokenize(text);
    starts_seq(&words(&tokens), SELF_ANSWER)
}

/// "en inglés", "in Spanish", "cambiando a inglés": the language the speaker wants the answer in.
fn language_preference(words: &[&str]) -> Option<&'static str> {
    let language = |word: &str| match word {
        "ingles" | "english" => Some("en"),
        "espanol" | "spanish" | "castellano" => Some("es"),
        _ => None,
    };
    words.windows(2).rev().find_map(|pair| {
        matches!(pair[0], "en" | "in" | "a" | "to" | "al" | "into")
            .then(|| language(pair[1]))
            .flatten()
    })
}

/// The part of `raw` that comes before `text`, which is a slice of it.
fn before<'a>(raw: &'a str, text: &str) -> &'a str {
    let start = (text.as_ptr() as usize).saturating_sub(raw.as_ptr() as usize);
    raw.get(..start).unwrap_or_default().trim()
}

fn marked_ellipsis(raw: &str) -> bool {
    raw.contains("...") || raw.contains('…')
}

fn no_speech(text: &str, words: &[&str]) -> bool {
    let text = text.trim();
    text.chars().filter(|c| c.is_alphabetic()).count() < 2
        || (text.starts_with('[') && text.ends_with(']'))
        || (text.starts_with('(') && text.ends_with(')'))
        || text.contains('♪')
        || (words.len() == 1 && repeated(words[0]))
        || any_seq(words, HALLUCINATION)
}

// ---------------------------------------------------------------- one sentence

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Invalid,
    Filler,
    Ack,
    Announce,
    Resolution,
    SelfDirected,
    Rhetorical,
    Thinking,
    Statement,
    Request,
}

struct Analysis<'a> {
    class: Class,
    /// The sentence as heard, lead-ins included.
    raw: &'a str,
    /// The sentence without lead-in clauses.
    text: &'a str,
    decision: Decision,
    kind: Kind,
    reason: Reason,
    score: i32,
    announced: bool,
    /// The sentence stops where more words must follow.
    open: bool,
}

struct Scored {
    kind: Kind,
    reason: Reason,
    score: i32,
    needs_context: bool,
    nominal: bool,
}

/// Evidence that `words` ask for something, before the context is considered.
fn score(
    words: &[&str],
    tokens: &[Token],
    marked: bool,
    inverted: bool,
    lead_conj: bool,
) -> Scored {
    let count = words.len();
    let mut best = 0;
    let mut kind = Kind::DirectQuestion;
    let mut reason = Reason::ExplicitQuestion;
    let mut nominal = false;
    let wh = wh_start(words, tokens, marked);
    let first = words.first().copied().unwrap_or_default();
    if wh {
        best = if count >= 3 { 6 } else { 2 };
    }
    if AUX_EN.contains(&first)
        && words.get(1).is_some_and(|word| SUBJECT_EN.contains(word))
        && count >= 3
    {
        best = best.max(if words[1] == "you" { 6 } else { 4 });
    }
    let talk_about =
        matches!(first, "habla" | "hablame") && matches!(words.get(1), Some(&"de" | &"sobre"));
    if (IMPERATIVE.contains(&first) || talk_about) && count >= 2 {
        best = best.max(6);
        kind = Kind::Instruction;
        reason = Reason::Request;
    }
    let head = &words[..count.min(8)];
    let polite = count >= 5 && any_seq(words, POLITE);
    if count >= 4 && (any_seq(head, INDIRECT) || polite) {
        best = best.max(6);
        let direct = starts_seq(
            head,
            &[
                "could you",
                "can you",
                "would you",
                "will you",
                "puedes",
                "podrias",
                "me puedes",
                "me podrias",
                "tell me",
                "would you mind",
            ],
        );
        kind = if direct {
            Kind::Instruction
        } else {
            Kind::ImplicitRequest
        };
        reason = if direct {
            Reason::Request
        } else {
            Reason::IndirectRequest
        };
    }
    let asked_of_you = (YESNO_ES.contains(&first) && !starts_seq(words, NOT_YESNO) && count >= 3)
        || (count >= 3 && first.len() >= 6 && (first.ends_with("aste") || first.ends_with("iste")))
        || (count >= 3
            && first.len() >= 7
            && ["arias", "erias", "irias"]
                .iter()
                .any(|end| first.ends_with(end)));
    if asked_of_you {
        best = best.max(5);
    }
    if marked && count >= 3 && YESNO_COPULA.contains(&first) {
        best = best.max(3);
    }
    let after_adjective = usize::from(HEAD_ADJECTIVES.contains(&first));
    if count >= 3
        && words
            .get(after_adjective)
            .is_some_and(|word| HEADS.contains(word))
        && words[after_adjective + 1..count.min(7)]
            .iter()
            .any(|word| LINKS.contains(word))
    {
        best = best.max(3);
        kind = Kind::ImplicitRequest;
        reason = Reason::ByContext;
        nominal = true;
    }
    if marked || inverted {
        let mut marks = 0;
        if marked {
            marks += match count {
                0..=2 => 1,
                3 => 3,
                _ => 4,
            };
        }
        if inverted {
            marks += 1;
        }
        if best > 0 || count >= 3 || lead_conj {
            best += marks;
        }
    }
    let content = content_words(words);
    let needs_context = (lead_conj && content <= 2)
        || (starts_seq(words, FOLLOW_UP_PHRASES) && content <= 2)
        || (content <= 1 && words.iter().any(|word| ELLIPSIS.contains(word)))
        || (wh && count <= 2);
    if needs_context && (marked || lead_conj) {
        best += 2;
    }
    if needs_context && !nominal {
        kind = Kind::FollowUp;
        reason = Reason::FollowUp;
    }
    Scored {
        kind,
        reason,
        score: best,
        needs_context,
        nominal,
    }
}

fn analyze<'a>(raw: &'a str, context: &Context, questioning: bool, mode: Mode) -> Analysis<'a> {
    let raw = raw.trim();
    let (text, announced) = strip_lead(raw);
    let all_tokens = tokenize(raw);
    let all = words(&all_tokens);
    let result =
        |class: Class, decision: Decision, kind: Kind, reason: Reason, score: i32| Analysis {
            class,
            raw,
            text,
            decision,
            kind,
            reason,
            score,
            announced,
            open: false,
        };
    let ignored = |class, kind, reason| result(class, Decision::Ignore, kind, reason, 0);
    if no_speech(raw, &all) {
        return ignored(Class::Invalid, Kind::Invalid, Reason::NoSpeech);
    }
    let marked = raw.contains('?');
    let inverted = raw.contains('¿');
    if all.len() <= 8 && any_seq(&all, RESOLUTION) {
        return ignored(Class::Resolution, Kind::Acknowledgment, Reason::Resolved);
    }
    // "what was that... oh right, zod": answered by the speaker a moment later.
    if marked_ellipsis(raw)
        && all
            .iter()
            .position(|word| matches!(*word, "ah" | "oh"))
            .is_some_and(|at| at >= 3 && all.len() - at <= 6)
    {
        return ignored(Class::Resolution, Kind::Acknowledgment, Reason::Resolved);
    }
    // "ah, a las cuatro, listo": a short exclamation that closes a question the speaker asked themself.
    if !raw.contains('?')
        && all.len() <= 5
        && matches!(all.first(), Some(&"ah" | &"oh" | &"aha"))
        && all.get(1).is_none_or(|word| !IMPERATIVE.contains(word))
    {
        return ignored(Class::Resolution, Kind::Acknowledgment, Reason::Resolved);
    }
    if all.len() <= 5 && any_seq(&all, GREETING) {
        return ignored(Class::Ack, Kind::Acknowledgment, Reason::Acknowledgment);
    }
    if marked && all.iter().all(|word| TAGS.contains(word)) {
        return ignored(Class::Rhetorical, Kind::Rhetorical, Reason::Rhetorical);
    }
    if !marked {
        if all.iter().all(|word| FILLER.contains(word)) {
            return ignored(Class::Filler, Kind::Filler, Reason::Filler);
        }
        if all.iter().all(|word| ACK.contains(word)) {
            return ignored(Class::Ack, Kind::Acknowledgment, Reason::Acknowledgment);
        }
    }
    if text.is_empty() || !text.chars().any(char::is_alphanumeric) {
        return if announced {
            ignored(Class::Announce, Kind::Statement, Reason::Announcement)
        } else {
            ignored(Class::Ack, Kind::Acknowledgment, Reason::Acknowledgment)
        };
    }
    let tokens = tokenize(text);
    let w = words(&tokens);
    if logistic(text, &w) {
        return ignored(Class::Statement, Kind::Statement, Reason::Statement);
    }
    let skip = w
        .iter()
        .take_while(|word| INTERJ.contains(word))
        .count()
        .min(w.len() - 1);
    let lead_conj = w.len() > skip + 1 && FOLLOW_UP.contains(&w[skip]);
    let base = skip + usize::from(lead_conj);
    let v = &w[base..];
    let wh = wh_start(v, &tokens[base..], marked);
    let interrogative = marked || wh;
    let indirect = any_seq(&w[..w.len().min(8)], INDIRECT);

    if !indirect {
        let decisive = any_seq(&w, RECALL);
        let weak = (any_seq(&w, RECALL_WEAK) || intends(&w))
            && !w.iter().any(|word| REFERENT.contains(word));
        if any_seq(&w, RECALL_OBJECT) && interrogative {
            return ignored(
                Class::SelfDirected,
                Kind::SelfDirected,
                Reason::SelfDirected,
            );
        }
        if decisive || weak {
            return if interrogative {
                result(
                    Class::SelfDirected,
                    Decision::Wait,
                    Kind::SelfDirected,
                    Reason::SelfDirected,
                    0,
                )
            } else {
                ignored(Class::Thinking, Kind::ThinkingAloud, Reason::Thinking)
            };
        }
    }
    if interrogative {
        let rhetorical_phrase = starts_seq(&w, RHETORICAL);
        let tag = marked && {
            let tail = text.rsplit(',').next().unwrap_or_default();
            let tail_tokens = tokenize(tail);
            let tail_words = words(&tail_tokens);
            text.contains(',')
                && w.len() >= 4
                && !tail_words.is_empty()
                && tail_words.len() <= 3
                && (tail_words.iter().all(|word| TAGS.contains(word)) || any_seq(&tail_words, TAGS))
        };
        if rhetorical_phrase || tag {
            return ignored(Class::Rhetorical, Kind::Rhetorical, Reason::Rhetorical);
        }
    }

    let (respond, wait) = mode.thresholds();
    let mut scored = score(v, &tokens[base..], marked, inverted, lead_conj);
    // "Cambiando a inglés, explícame cómo funciona…": the request can follow a clause of its own.
    if scored.score < respond {
        for (at, _) in text.match_indices(',') {
            let suffix = text[at + 1..].trim();
            let suffix_tokens = tokenize(suffix);
            let suffix_words = words(&suffix_tokens);
            let from = suffix_words
                .iter()
                .take_while(|word| {
                    matches!(
                        **word,
                        "ahora"
                            | "now"
                            | "entonces"
                            | "then"
                            | "bueno"
                            | "well"
                            | "so"
                            | "pues"
                            | "y"
                            | "and"
                            | "pero"
                            | "but"
                            | "ok"
                            | "okay"
                            | "vale"
                    )
                })
                .count();
            if suffix_words.len() < from + 3 {
                continue;
            }
            let alternative = score(
                &suffix_words[from..],
                &suffix_tokens[from..],
                marked,
                suffix.contains('¿'),
                false,
            );
            if alternative.score > scored.score && !alternative.needs_context {
                scored = alternative;
            }
        }
    }
    let mut evidence = scored.score;
    let mut reason = scored.reason;
    let mut kind = scored.kind;
    if scored.nominal {
        if questioning {
            evidence += 2;
        }
        let overlap = content_overlap(v, &context.topic);
        if overlap {
            evidence += 1;
        }
    }
    if scored.needs_context {
        // A follow-up refers back to what was just said, a question or not; Strict wants a question.
        let anchored = questioning || (mode != Mode::Strict && !context.topic.is_empty());
        if anchored {
            evidence = evidence.max(respond);
            reason = Reason::ByContext;
        } else if mode == Mode::Flexible && !context.topic.is_empty() {
            evidence = evidence.max(respond);
        } else {
            evidence = evidence.min(respond - 1);
            reason = Reason::NeedsContext;
        }
    }
    let decision = if evidence >= respond {
        Decision::Respond
    } else if evidence >= wait && scored.score > 0 {
        Decision::Wait
    } else {
        Decision::Ignore
    };
    if decision == Decision::Wait {
        kind = Kind::Ambiguous;
        if !scored.needs_context {
            reason = Reason::NeedsContext;
        }
    }
    let unfinished_words = !marked
        && w.last().is_some_and(|word| {
            OPEN_END.contains(word)
                || (COPULA_END.contains(word) && !w.iter().any(|item| WH.contains(item)))
        });
    let open = crate::turns::unfinished(text) || unfinished_words;
    if decision != Decision::Ignore {
        return Analysis {
            class: Class::Request,
            raw,
            text,
            decision,
            kind,
            reason,
            score: evidence,
            announced,
            open,
        };
    }
    // Nothing asks for anything.
    let announcement = !marked
        && !wh
        && (any_seq(&w, ANNOUNCE_PHRASES)
            // "Voy a seguir tu frase", "let me rephrase": what the speaker is about to do, not a fact.
            || (w.len() <= 9
                && !w.iter().any(|word| matches!(*word, "think" | "pensar" | "pensarlo" | "see" | "ver" | "remember" | "recordar"))
                && starts_seq(
                    &w,
                    &["voy a", "vamos a", "i'm going to", "i am going to", "i'll", "let me", "dejame", "permiteme"],
                ))
            || w.iter().any(|word| {
                matches!(
                    *word,
                    "pregunta" | "preguntas" | "question" | "questions" | "duda" | "dudas"
                ) || SESSION.contains(word)
            }));
    if announcement {
        // "…the next question is about": the announcement stops where the question must follow.
        let trailing = w.last().is_some_and(|word| {
            matches!(
                *word,
                "sobre"
                    | "about"
                    | "de"
                    | "del"
                    | "on"
                    | "con"
                    | "with"
                    | "for"
                    | "en"
                    | "in"
                    | "to"
                    | "que"
                    | "seria"
                    | "es"
                    | "is"
                    | "touch"
                    | "ask"
            )
        });
        return Analysis {
            class: Class::Announce,
            raw,
            text,
            decision,
            kind: Kind::Statement,
            reason: Reason::Announcement,
            score: 0,
            announced: true,
            open: open || trailing,
        };
    }
    let first_four = &w[..w.len().min(4)];
    if !interrogative && any_seq(first_four, THINKING) {
        return ignored(Class::Thinking, Kind::ThinkingAloud, Reason::Thinking);
    }
    Analysis {
        class: Class::Statement,
        raw,
        text,
        decision,
        kind: Kind::Statement,
        reason: Reason::Statement,
        score: 0,
        announced,
        open: open && w.len() >= 4,
    }
}

fn content_overlap(words: &[&str], topic: &[String]) -> bool {
    words.iter().any(|word| {
        word.len() >= 5 && !STOP.contains(word) && topic.iter().any(|known| known == word)
    })
}

fn topic_of(text: &str) -> Vec<String> {
    let tokens = tokenize(text);
    let mut found: Vec<String> = Vec::new();
    for token in &tokens {
        let word = token.word.as_str();
        if word.chars().count() >= 5
            && !STOP.contains(&word)
            && !found.iter().any(|known| known == word)
        {
            found.push(token.word.clone());
        }
    }
    found.truncate(12);
    found
}

// ---------------------------------------------------------------- one intervention

/// Classifies one finished intervention given what was heard just before it.
pub fn classify(text: &str, context: &Context, mode: Mode) -> Verdict {
    let pieces = sentences(text);
    let mut analyses: Vec<Analysis> = Vec::with_capacity(pieces.len());
    let mut questioning = context.questioning;
    for piece in pieces {
        let analysis = analyze(piece, context, questioning, mode);
        if analysis.announced || analysis.decision == Decision::Respond {
            questioning = true;
        }
        analyses.push(analysis);
    }
    if analyses.is_empty() {
        return verdict(Kind::Invalid, Decision::Ignore, Reason::NoSpeech, 0, false);
    }
    // A question the speaker answers themself ("…? ah, got it", "…? pues porque…") is over.
    for index in 0..analyses.len() {
        if !matches!(analyses[index].class, Class::SelfDirected | Class::Request) {
            continue;
        }
        let later = &analyses[index + 1..];
        if later.iter().any(|item| item.class == Class::Resolution) {
            analyses[index].decision = Decision::Ignore;
            analyses[index].reason = Reason::Resolved;
        } else if later.iter().any(|item| self_answer(item.text)) {
            analyses[index].decision = Decision::Ignore;
            analyses[index].reason = Reason::Rhetorical;
            analyses[index].kind = Kind::Rhetorical;
        }
    }
    let asking = analyses
        .iter()
        .any(|a| a.announced || a.class == Class::Announce);
    let last = analyses.len() - 1;
    if let Some(index) = analyses
        .iter()
        .position(|a| a.decision == Decision::Respond)
    {
        let chosen = &analyses[index];
        if index == last && chosen.open {
            return verdict(
                Kind::Ambiguous,
                Decision::Wait,
                Reason::Incomplete,
                chosen.score,
                true,
            );
        }
        let request = analyses
            .iter()
            .filter(|a| matches!(a.class, Class::Request | Class::Statement | Class::Thinking))
            .map(|a| a.text)
            .collect::<Vec<_>>()
            .join(" ");
        let mut result = verdict(
            chosen.kind,
            Decision::Respond,
            chosen.reason,
            chosen.score,
            true,
        );
        // Introductions and fillers are set aside; the transcript is untouched, and a stated
        // answer language is never lost with them.
        let spoken: Vec<&str> = analyses.iter().map(|a| a.raw).collect();
        let tokens = tokenize(&spoken.join(" "));
        result.answer_language = language_preference(&words(&tokens));
        let mut request = request;
        if result.answer_language.is_some()
            && language_preference(&words(&tokenize(&request))).is_none()
            && let Some(stated) = analyses
                .iter()
                .find(|a| language_preference(&words(&tokenize(a.raw))).is_some())
        {
            request = format!("{} {request}", stated.raw);
        }
        let aside: Vec<&str> = analyses
            .iter()
            .flat_map(|a| {
                let dropped =
                    if matches!(a.class, Class::Request | Class::Statement | Class::Thinking) {
                        before(a.raw, a.text)
                    } else {
                        a.raw
                    };
                (!dropped.is_empty() && !request.contains(dropped)).then_some(dropped)
            })
            .collect();
        result.set_aside = (!aside.is_empty()).then(|| aside.join(" "));
        result.questions = u8::try_from(
            analyses
                .iter()
                .filter(|a| a.class == Class::Request && a.decision == Decision::Respond)
                .count(),
        )
        .unwrap_or(u8::MAX);
        result.request = Some(request);
        return result;
    }
    if let Some(waiting) = analyses.iter().find(|a| a.decision == Decision::Wait) {
        let incomplete = waiting.open && waiting.class == Class::Request;
        let reason = if incomplete {
            Reason::Incomplete
        } else {
            waiting.reason
        };
        return verdict(waiting.kind, Decision::Wait, reason, waiting.score, asking);
    }
    let tail = &analyses[last];
    if matches!(tail.class, Class::Statement | Class::Announce) && tail.open {
        return verdict(
            Kind::Ambiguous,
            Decision::Wait,
            Reason::Incomplete,
            0,
            asking,
        );
    }
    let dominant = [
        Class::SelfDirected,
        Class::Rhetorical,
        Class::Thinking,
        Class::Announce,
        Class::Statement,
        Class::Resolution,
        Class::Filler,
        Class::Ack,
        Class::Invalid,
    ]
    .into_iter()
    .find_map(|class| analyses.iter().find(|a| a.class == class))
    .unwrap_or(tail);
    let (kind, reason) = if dominant.class == Class::SelfDirected {
        (Kind::SelfDirected, Reason::Resolved)
    } else {
        (dominant.kind, dominant.reason)
    };
    verdict(kind, Decision::Ignore, reason, 0, asking)
}

fn verdict(kind: Kind, decision: Decision, reason: Reason, score: i32, asking: bool) -> Verdict {
    Verdict {
        kind,
        decision,
        reason,
        score,
        request: None,
        set_aside: None,
        answer_language: None,
        questions: 0,
        joined: false,
        superseded_by: None,
        asking: asking || decision == Decision::Respond,
    }
}

// ---------------------------------------------------------------- the session's interventions

/// Interventions older than this say nothing about what is being asked now.
const CONTEXT_AGE: Duration = Duration::from_secs(120);
const CONTEXT_LEN: usize = 8;
/// An intervention on hold takes the next words as its continuation within this time.
const JOIN_WINDOW: Duration = Duration::from_secs(10);

struct Entry {
    at: Instant,
    asking: bool,
    topic: Vec<String>,
}

struct Held {
    id: u64,
    text: String,
    at: Instant,
    self_directed: bool,
}

/// Remembers the last interventions of one session, in memory only, to classify the next one.
pub struct Tracker {
    mode: Mode,
    entries: VecDeque<Entry>,
    held: Option<Held>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new(Mode::default())
    }
}

impl Tracker {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            entries: VecDeque::new(),
            held: None,
        }
    }

    /// Audio was interrupted (pause and resume, device change): a held fragment and what comes
    /// after the gap are not one utterance. The questioning context stays, bounded by its age.
    pub fn gap(&mut self) {
        self.held = None;
    }

    fn context(&self, now: Instant) -> Context {
        let mut context = Context::default();
        for entry in self
            .entries
            .iter()
            .filter(|entry| now.saturating_duration_since(entry.at) <= CONTEXT_AGE)
        {
            context.questioning |= entry.asking;
            for word in &entry.topic {
                if !context.topic.contains(word) {
                    context.topic.push(word.clone());
                }
            }
        }
        context
    }

    /// Classifies intervention `id`; the second value is an earlier waiting intervention that this
    /// one continued or resolved.
    pub fn observe(&mut self, id: u64, text: &str, now: Instant) -> (Verdict, Option<u64>) {
        let context = self.context(now);
        let mut result = classify(text, &context, self.mode);
        let mut absorbed = None;
        if let Some(held) = self
            .held
            .take_if(|held| now.saturating_duration_since(held.at) <= JOIN_WINDOW)
        {
            if result.decision != Decision::Respond {
                let combined = format!("{} {}", held.text, text);
                let joined = classify(&combined, &context, self.mode);
                if joined.decision == Decision::Respond {
                    result = Verdict {
                        joined: true,
                        reason: Reason::Joined,
                        ..joined
                    };
                    absorbed = Some(held.id);
                }
            }
            if absorbed.is_none() && held.self_directed && result.reason == Reason::Resolved {
                absorbed = Some(held.id);
            }
        }
        if result.decision == Decision::Wait {
            self.held = Some(Held {
                id,
                text: text.to_owned(),
                at: now,
                self_directed: result.kind == Kind::SelfDirected,
            });
        }
        if self.entries.len() == CONTEXT_LEN {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            at: now,
            asking: result.asking,
            topic: topic_of(text),
        });
        (result, absorbed)
    }
}

#[cfg(test)]
mod tests;
