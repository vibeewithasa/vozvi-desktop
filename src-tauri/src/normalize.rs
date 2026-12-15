//! Conservative clean-up of a transcript: the spelling of known technical terms, spacing and
//! punctuation. It never changes which words were heard, so "exploración" stays "exploración".
//! The original text is kept by the caller.

/// Terms whose spelling is unambiguous. Ordinary words (`rest`, `react`, `go`) are left alone;
/// `API REST` is only matched as a pair.
const KNOWN_TERMS: &[&str] = &[
    "API",
    "API REST",
    "AWS",
    "CLI",
    "CRUD",
    "CSS",
    "DNS",
    "GraphQL",
    "HTML",
    "HTTP",
    "HTTPS",
    "JavaScript",
    "JSON",
    "JWKS",
    "JWT",
    "MongoDB",
    "MySQL",
    "NestJS",
    "Next.js",
    "Node.js",
    "OAuth",
    "OpenID Connect",
    "PostgreSQL",
    "SDK",
    "SQL",
    "SSO",
    "TypeScript",
    "UI",
    "URL",
    "UX",
    "WebSocket",
    "WebSockets",
    "Full Stack",
];
/// Words joined to the term by whitespace or a dot are matched up to this many at a time.
const MAX_WORDS: usize = 3;

pub struct Normalizer {
    /// `(letters and digits only, lowercase)` and the preferred spelling.
    terms: Vec<(String, String)>,
}

fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A spelling worth restoring: it has capitals after the first letter, a dot, `#`/`+`, or is an
/// acronym, or is several words. Plain words such as "Docker" are never touched.
fn distinctive(term: &str) -> bool {
    let letters = term.chars().filter(|c| c.is_alphabetic()).count();
    term.contains(' ')
        || term.contains(['.', '#', '+'])
        || (letters >= 2 && !term.chars().any(char::is_lowercase))
        || term.chars().skip(1).any(char::is_uppercase)
}

impl Normalizer {
    /// `vocabulary` is the comma-separated hint list of the session.
    pub fn new(vocabulary: &str) -> Self {
        let mut terms: Vec<(String, String)> = Vec::new();
        for term in vocabulary
            .split(',')
            .map(str::trim)
            .chain(KNOWN_TERMS.iter().copied())
        {
            let key = squash(term);
            if !key.is_empty() && distinctive(term) && terms.iter().all(|(known, _)| *known != key)
            {
                terms.push((key, term.to_owned()));
            }
        }
        Self { terms }
    }

    pub fn apply(&self, text: &str) -> String {
        // (word, separator that followed it), split on whitespace only.
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut out: Vec<String> = Vec::with_capacity(words.len());
        let mut index = 0;
        'next: while index < words.len() {
            for span in (1..=MAX_WORDS.min(words.len() - index)).rev() {
                let window = &words[index..index + span];
                // Words are only joined within one clause: "API. Rest assured" stays as written.
                if window[..span - 1]
                    .iter()
                    .any(|word| word.ends_with(['.', '!', '?', ',', ';', ':']))
                {
                    continue;
                }
                let tail = window[span - 1];
                // Punctuation around the window stays where it is.
                let head: String = window[0]
                    .chars()
                    .take_while(|c| !c.is_alphanumeric())
                    .collect();
                let end: String = tail
                    .chars()
                    .rev()
                    .take_while(|c| !c.is_alphanumeric() && *c != '#' && *c != '+')
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let key = squash(&window.join(" "));
                if let Some((_, term)) = self.terms.iter().find(|(known, _)| *known == key) {
                    out.push(format!("{head}{term}{end}"));
                    index += span;
                    continue 'next;
                }
            }
            out.push(words[index].to_owned());
            index += 1;
        }
        tidy(&out.join(" "))
    }
}

/// Spacing before punctuation, doubled commas and a lowercase start.
fn tidy(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (index, &c) in chars.iter().enumerate() {
        let after = chars.get(index + 1).copied();
        let before = out.chars().last();
        let closes = matches!(c, ',' | '.' | ';' | ':' | '?' | '!');
        if closes && after.is_none_or(|next| next.is_whitespace() || closes_too(next)) {
            while out.ends_with(' ') {
                out.pop();
            }
            if matches!(c, ',' | ';' | ':') && before == Some(c) {
                continue;
            }
        }
        if c == ' ' && before == Some('¿') {
            continue;
        }
        out.push(c);
    }
    let out = out.trim();
    let mut chars = out.chars();
    match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => out.to_owned(),
    }
}

fn closes_too(c: char) -> bool {
    matches!(c, ',' | '.' | ';' | ':' | '?' | '!')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(vocabulary: &str, text: &str) -> String {
        Normalizer::new(vocabulary).apply(text)
    }

    #[test]
    fn restores_the_spelling_of_known_terms_without_touching_other_words() {
        assert_eq!(
            clean(
                "",
                "cómo las implementarías en una API rest con nestJS y jwt?"
            ),
            "Cómo las implementarías en una API REST con NestJS y JWT?"
        );
        assert_eq!(
            clean("", "usando Node js y type script"),
            "Usando Node.js y TypeScript"
        );
        assert_eq!(clean("", "como Fullstack"), "Como Full Stack");
        assert_eq!(
            clean("", "Web Sockets, Open ID Connect."),
            "WebSockets, OpenID Connect."
        );
    }

    #[test]
    fn leaves_ambiguous_words_and_unknown_garbage_alone() {
        for text in [
            "We react to the rest of the request.",
            "Una apierrest con la exploración y renovación",
            "Go to the next page",
            "Qué ranienta sus harías?",
        ] {
            assert_eq!(clean("", text), text, "{text}");
        }
        // Plain words in the vocabulary are hints, not rewrites.
        assert_eq!(
            clean("Docker, Redis", "y docker y redis"),
            "Y docker y redis"
        );
    }

    #[test]
    fn session_vocabulary_adds_its_own_spellings() {
        assert_eq!(clean("SAP, FluxQL", "el sap y flux ql"), "El SAP y FluxQL");
        assert_eq!(
            clean("", "Use the API. Rest assured."),
            "Use the API. Rest assured."
        );
    }

    #[test]
    fn tidies_spacing_and_punctuation_only() {
        assert_eq!(
            clean(
                "",
                "perfecto ,  voy contigo .primera pregunta ,, ¿ qué es JWT ?"
            ),
            "Perfecto, voy contigo .primera pregunta, ¿qué es JWT?"
        );
    }
}
