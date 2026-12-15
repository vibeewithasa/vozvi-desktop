//! Imported documents. Only extracted text and metadata are kept, encrypted with DPAPI:
//! original files and their paths never reach native code.

use crate::local_settings::{read_encrypted, write_encrypted, write_without_backup};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

pub const MAX_DOCUMENTS: usize = 40;
pub const MAX_TEXT: usize = 256 * 1024;
pub const MAX_LIBRARY: usize = 4 * 1024 * 1024;
const MAX_NAME: usize = 200;
/// Target upper size of one fragment of document text.
const FRAGMENT: usize = 800;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Profile,
    Job,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Pdf,
    Docx,
    Txt,
    Md,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Extraction {
    Complete,
    Partial,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: Uuid,
    pub name: String,
    pub format: Format,
    pub size: u64,
    pub category: Category,
    pub status: Extraction,
    pub enabled: bool,
    pub text: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewDocument {
    pub name: String,
    pub format: Format,
    pub size: u64,
    pub category: Category,
    pub status: Extraction,
    pub text: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub enabled: Option<bool>,
    pub category: Option<Category>,
    pub text: Option<String>,
}

/// What the WebView lists: everything except the text, which is requested one document at a time.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentView {
    id: Uuid,
    name: String,
    format: Format,
    size: u64,
    category: Category,
    status: Extraction,
    enabled: bool,
    characters: usize,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Library {
    pub documents: Vec<Document>,
}

fn same_text(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

fn usable(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        Err("documentEmpty")
    } else if text.len() > MAX_TEXT {
        Err("documentTooLarge")
    } else {
        Ok(())
    }
}

impl Library {
    pub fn load(file: &Path) -> Result<Self, &'static str> {
        read_encrypted(file).map_err(|_| "documents")
    }

    pub fn save(&self, file: &Path, discard_backup: bool) -> Result<(), &'static str> {
        if discard_backup {
            write_without_backup(file, self)
        } else {
            write_encrypted(file, self)
        }
        .map_err(|_| "documents")
    }

    pub fn views(&self) -> Vec<DocumentView> {
        self.documents
            .iter()
            .map(|document| DocumentView {
                id: document.id,
                name: document.name.clone(),
                format: document.format,
                size: document.size,
                category: document.category,
                status: document.status,
                enabled: document.enabled,
                characters: document.text.chars().count(),
            })
            .collect()
    }

    fn bounded(&self) -> Result<(), &'static str> {
        let total: usize = self.documents.iter().map(|entry| entry.text.len()).sum();
        if self.documents.len() > MAX_DOCUMENTS || total > MAX_LIBRARY {
            Err("libraryFull")
        } else {
            Ok(())
        }
    }

    pub fn add(&mut self, new: NewDocument) -> Result<(), &'static str> {
        usable(&new.text)?;
        // Keep a file name, never a path.
        let name = new.name.rsplit(['/', '\\']).next().unwrap_or_default();
        let name: String = name
            .chars()
            .filter(|character| !character.is_control())
            .take(MAX_NAME)
            .collect();
        if name.trim().is_empty() {
            return Err("documentEmpty");
        }
        if self
            .documents
            .iter()
            .any(|entry| entry.category == new.category && same_text(&entry.text, &new.text))
        {
            return Err("documentDuplicate");
        }
        self.documents.push(Document {
            id: Uuid::new_v4(),
            name,
            format: new.format,
            size: new.size,
            category: new.category,
            status: new.status,
            enabled: true,
            text: new.text,
        });
        self.bounded()
    }

    pub fn change(&mut self, id: Uuid, change: Change) -> Result<(), &'static str> {
        let document = self
            .documents
            .iter_mut()
            .find(|entry| entry.id == id)
            .ok_or("documentMissing")?;
        if let Some(text) = change.text {
            usable(&text)?;
            document.text = text;
        }
        if let Some(enabled) = change.enabled {
            document.enabled = enabled;
        }
        if let Some(category) = change.category {
            document.category = category;
        }
        self.bounded()
    }

    pub fn remove(&mut self, id: Uuid) -> Result<(), &'static str> {
        let before = self.documents.len();
        self.documents.retain(|entry| entry.id != id);
        if self.documents.len() == before {
            Err("documentMissing")
        } else {
            Ok(())
        }
    }
}

#[derive(Clone)]
struct Fragment {
    section: String,
    text: String,
}

fn heading(line: &str) -> Option<&str> {
    if line.starts_with('#') {
        return Some(line.trim_start_matches('#').trim());
    }
    let letters = line.chars().filter(|c| c.is_alphabetic()).count();
    let short = line.chars().count() <= 60;
    let capitals = letters >= 3 && !line.chars().any(char::is_lowercase);
    (short && (capitals || (letters >= 3 && line.ends_with(':'))))
        .then(|| line.trim_end_matches(':'))
}

/// Splits a long line at a sentence or word boundary no further than `FRAGMENT` bytes.
fn split_line(mut line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    while line.len() > FRAGMENT {
        let head = &line[..line.floor_char_boundary(FRAGMENT)];
        let cut = head
            .rfind(['.', '!', '?', ';'])
            .map(|index| index + 1)
            .filter(|index| *index > FRAGMENT / 3)
            .or_else(|| head.rfind(' ').filter(|index| *index > 0))
            .unwrap_or(head.len());
        parts.push(line[..cut].trim());
        line = line[cut..].trim_start();
    }
    parts.push(line);
    parts
}

fn fragments(text: &str) -> Vec<Fragment> {
    let mut result = Vec::new();
    let (mut section, mut page, mut buffer) = (String::new(), String::new(), String::new());
    let flush = |buffer: &mut String, section: &str, page: &str, result: &mut Vec<Fragment>| {
        if !buffer.trim().is_empty() {
            let label = [section, page]
                .iter()
                .filter(|part| !part.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" · ");
            result.push(Fragment {
                section: label,
                text: buffer.trim().to_owned(),
            });
        }
        buffer.clear();
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            if buffer.len() >= FRAGMENT / 4 {
                flush(&mut buffer, &section, &page, &mut result);
            }
        } else if let Some(number) = line
            .strip_prefix("[Page ")
            .and_then(|rest| rest.strip_suffix(']'))
        {
            flush(&mut buffer, &section, &page, &mut result);
            page = format!("p. {number}");
        } else if let Some(title) = heading(line) {
            flush(&mut buffer, &section, &page, &mut result);
            section = title.chars().take(80).collect();
            buffer.push_str(line);
            buffer.push('\n');
        } else {
            for part in split_line(line) {
                if buffer.len() + part.len() > FRAGMENT {
                    flush(&mut buffer, &section, &page, &mut result);
                }
                buffer.push_str(part);
                buffer.push('\n');
            }
        }
    }
    flush(&mut buffer, &section, &page, &mut result);
    result
}

const STOPWORDS: &str = "the a an and or of to in on for with is are was were be do does did you your \
how what why when where which who can could would tell me about explain describe give have has had \
this that it its as at by from we our they them not more \
el la los las un una unos unas y o de del al en con por para es son fue era ser que como cuando donde \
cual quien puede puedes podrias dime cuentame explica describe sobre tu tus su sus se lo le les mi me \
no mas este esta eso esa";

/// Words that mean the same in Spanish and English but do not share a prefix ("security" /
/// "seguridad"). Each row maps to its first word, so a question in one language finds the other.
/// Words that already share their first six letters ("optimization" / "optimización") need no row.
/// This is a plain translation list: it never links a technology to a project.
const BILINGUAL: &[&[&str]] = &[
    &["security", "seguridad", "seguro", "seguros", "secure"],
    &["performance", "rendimiento", "desempeno"],
    &["testing", "tests", "test", "pruebas", "prueba"],
    &[
        "deployment",
        "deploy",
        "despliegue",
        "desplegar",
        "deployments",
    ],
    &[
        "challenge",
        "challenges",
        "desafio",
        "desafios",
        "reto",
        "retos",
    ],
    &["team", "teams", "equipo", "equipos"],
    &["design", "designed", "diseno", "disenar", "disenos"],
    &["skills", "skill", "habilidades", "habilidad"],
    &["strengths", "strength", "fortaleza", "fortalezas"],
    &["weaknesses", "weakness", "debilidad", "debilidades"],
    &["tools", "tool", "herramienta", "herramientas"],
    &["bug", "bugs", "fallo", "fallos", "defecto", "defectos"],
    &["release", "releases", "lanzamiento", "lanzamientos"],
    &["feature", "features", "funcionalidad", "funcionalidades"],
    &["code", "codigo"],
    &["queue", "queues", "cola", "colas"],
    &["logging", "logs", "registro", "registros"],
    &["monitoring", "monitoreo", "observability"],
    &["leadership", "liderazgo", "lead", "lider"],
    &[
        "responsibilities",
        "responsibility",
        "responsabilidad",
        "responsabilidades",
    ],
    &["requirements", "requirement", "requisito", "requisitos"],
    &["solution", "solutions", "solucion", "soluciones"],
    &["project", "projects", "proyecto", "proyectos"],
    &["mistake", "mistakes", "error", "errors", "errores"],
    &["improvement", "improvements", "mejora", "mejoras"],
    &["documentation", "documentacion"],
    &["scalability", "escalabilidad", "scaling", "escalar"],
    &["availability", "disponibilidad"],
    &[
        "language",
        "languages",
        "lenguaje",
        "lenguajes",
        "idioma",
        "idiomas",
    ],
    &["years", "year", "anos", "ano"],
    &["education", "educacion", "estudios", "degree", "titulo"],
    &["authentication", "autenticacion"],
    &["authorization", "autorizacion"],
    &["cache", "caching", "cacheo"],
    &["encryption", "cifrado", "encriptacion"],
];

fn canonical(word: &str) -> &str {
    BILINGUAL
        .iter()
        .find(|group| group.contains(&word))
        .map_or(word, |group| group[0])
}

/// Lowercase words without accents, trimmed to a common prefix so plurals and inflections match.
fn terms(text: &str) -> Vec<String> {
    let folded: String = text
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect();
    folded
        .split(|c: char| !(c.is_alphanumeric() || c == '+' || c == '#'))
        .filter(|word| word.len() > 1 && !STOPWORDS.split_whitespace().any(|stop| stop == *word))
        .map(|word| canonical(word).chars().take(6).collect())
        .collect()
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentUsage {
    pub name: String,
    pub enabled: bool,
    pub used_fragments: usize,
    pub total_fragments: usize,
    pub sections: Vec<String>,
}

pub struct Selection {
    /// JSON for the prompt; `None` when nothing is shared.
    pub value: Option<Value>,
    pub bytes: usize,
    pub usage: Vec<DocumentUsage>,
}

/// Deterministic selection of the fragments of one category within `budget` bytes of JSON.
/// Everything is kept when it fits. Otherwise each document keeps its opening fragment, then the
/// fragments that share the most words with the question, then the rest in reading order.
pub fn select(
    documents: &[Document],
    category: Category,
    question: &str,
    earlier: &[&str],
    budget: usize,
) -> Selection {
    let category_documents: Vec<&Document> = documents
        .iter()
        .filter(|entry| entry.category == category)
        .collect();
    let split: Vec<Vec<Fragment>> = category_documents
        .iter()
        .map(|entry| {
            if entry.enabled {
                fragments(&entry.text)
            } else {
                Vec::new()
            }
        })
        .collect();
    let all: Vec<(usize, usize)> = split
        .iter()
        .enumerate()
        .flat_map(|(document, list)| (0..list.len()).map(move |index| (document, index)))
        .collect();
    let encoded = |document: usize, index: usize| {
        let fragment = &split[document][index];
        json!({ "section": fragment.section, "text": fragment.text })
    };
    // Per entry: its JSON, a comma and a share of the surrounding document object.
    let cost = |document: usize, index: usize| encoded(document, index).to_string().len() + 20;

    let words: HashMap<(usize, usize), Vec<String>> = all
        .iter()
        .map(|&(document, index)| {
            let fragment = &split[document][index];
            (
                (document, index),
                terms(&format!("{} {}", fragment.section, fragment.text)),
            )
        })
        .collect();
    let mut weights: Vec<(String, f64)> = terms(question)
        .into_iter()
        .map(|term| (term, 1.0))
        .collect();
    // Follow-ups such as "can you give an example?" rely on the recent questions.
    weights.extend(
        earlier
            .iter()
            .flat_map(|text| terms(text))
            .map(|term| (term, 0.25)),
    );
    let mut seen = HashSet::new();
    weights.retain(|(term, _)| seen.insert(term.clone()));
    let mut score: HashMap<(usize, usize), f64> = HashMap::new();
    for (term, weight) in &weights {
        let hits: Vec<((usize, usize), usize)> = all
            .iter()
            .filter_map(|key| {
                let count = words[key].iter().filter(|word| *word == term).count();
                (count > 0).then_some((*key, count))
            })
            .collect();
        let rarity = (1.0 + all.len() as f64 / hits.len().max(1) as f64).ln();
        for (key, count) in hits {
            *score.entry(key).or_default() += weight * rarity * count as f64 / (count as f64 + 1.0);
        }
    }

    let mut ranked = all.clone();
    ranked.sort_by(|a, b| {
        let (a_first, b_first) = (a.1 == 0, b.1 == 0);
        let a_score = score.get(a).copied().unwrap_or_default();
        let b_score = score.get(b).copied().unwrap_or_default();
        b_first
            .cmp(&a_first)
            .then(b_score.total_cmp(&a_score))
            .then(a.cmp(b))
    });
    let mut chosen = BTreeSet::new();
    let mut spent = 2;
    // The same passage in two files (a résumé as DOCX and as Markdown) is sent once.
    let mut sent = HashSet::new();
    for key in ranked {
        let size = cost(key.0, key.1);
        if spent + size <= budget && sent.insert(words[&key].join(" ")) {
            spent += size;
            chosen.insert(key);
        }
    }

    let mut output = Vec::new();
    let mut usage = Vec::new();
    for (position, document) in category_documents.iter().enumerate() {
        let used: Vec<usize> = chosen
            .iter()
            .filter(|(owner, _)| *owner == position)
            .map(|(_, index)| *index)
            .collect();
        let total = split[position].len();
        let mut sections: Vec<String> = used
            .iter()
            .map(|&index| split[position][index].section.clone())
            .filter(|section| !section.is_empty())
            .collect();
        sections.dedup();
        usage.push(DocumentUsage {
            name: document.name.clone(),
            enabled: document.enabled,
            used_fragments: used.len(),
            total_fragments: total,
            sections,
        });
        if !used.is_empty() {
            let excerpts: Vec<Value> = used.iter().map(|&index| encoded(position, index)).collect();
            output.push(json!({ "complete": used.len() == total, "excerpts": excerpts }));
        }
    }
    let value = (!output.is_empty()).then_some(Value::Array(output));
    Selection {
        bytes: value.as_ref().map_or(0, |value| value.to_string().len()),
        value,
        usage,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(name: &str, category: Category, text: &str) -> NewDocument {
        NewDocument {
            name: name.into(),
            format: Format::Txt,
            size: text.len() as u64,
            category,
            status: Extraction::Complete,
            text: text.into(),
        }
    }

    fn long_resume() -> String {
        let mut text = String::from("SUMMARY\nAda Synthetic, backend engineer.\n\n");
        for index in 0..60 {
            text.push_str(&format!(
                "## Project {index}\nMaintained an internal inventory screen with forms and exports for team {index}. Wrote documentation and attended planning.\n\n"
            ));
        }
        text.push_str("## Message queues\nMigrated billing events to Kafka consumers with idempotent retries and dead letter topics. MARKER_KAFKA\n");
        text
    }

    #[test]
    fn rejects_duplicates_paths_empty_and_oversized_text() {
        let mut library = Library::default();
        library
            .add(new(
                "C:\\Users\\someone\\cv.txt",
                Category::Profile,
                "Rust developer",
            ))
            .unwrap();
        assert_eq!(library.documents[0].name, "cv.txt");
        assert_eq!(
            library.add(new("copy.txt", Category::Profile, "Rust   developer\n")),
            Err("documentDuplicate")
        );
        library
            .add(new("offer.txt", Category::Job, "Rust developer"))
            .unwrap();
        assert_eq!(
            library.add(new("blank.txt", Category::Job, " \n ")),
            Err("documentEmpty")
        );
        assert_eq!(
            library.add(new("huge.txt", Category::Job, &"a".repeat(MAX_TEXT + 1))),
            Err("documentTooLarge")
        );
        let id = library.documents[0].id;
        library.remove(id).unwrap();
        assert_eq!(library.remove(id), Err("documentMissing"));
        assert_eq!(library.documents.len(), 1);
    }

    #[test]
    fn keeps_short_documents_whole_and_picks_relevant_fragments_from_long_ones() {
        let mut library = Library::default();
        library
            .add(new(
                "short.txt",
                Category::Profile,
                "First line.\n\nSecond line.",
            ))
            .unwrap();
        let short = select(
            &library.documents,
            Category::Profile,
            "Anything?",
            &[],
            4096,
        );
        let sent = short.value.unwrap().to_string();
        assert!(sent.contains("First line.") && sent.contains("Second line."));
        assert!(short.usage[0].used_fragments == short.usage[0].total_fragments);

        let mut library = Library::default();
        library
            .add(new("long.md", Category::Profile, &long_resume()))
            .unwrap();
        let question = "How did you handle retries in Kafka?";
        let selection = select(&library.documents, Category::Profile, question, &[], 3000);
        let sent = selection.value.as_ref().unwrap().to_string();
        assert!(selection.bytes <= 3000, "{}", selection.bytes);
        assert!(sent.contains("MARKER_KAFKA"));
        assert!(sent.contains("Ada Synthetic"));
        assert!(sent.contains("\"complete\":false"));
        assert!(selection.usage[0].used_fragments < selection.usage[0].total_fragments);
        let again = select(&library.documents, Category::Profile, question, &[], 3000);
        assert_eq!(again.value.unwrap().to_string(), sent);
        let follow_up = select(
            &library.documents,
            Category::Profile,
            "Give an example.",
            &[question],
            3000,
        );
        assert!(
            follow_up
                .value
                .unwrap()
                .to_string()
                .contains("MARKER_KAFKA")
        );
    }

    fn filler(sections: usize, language: &str) -> String {
        let mut text = String::new();
        for index in 0..sections {
            text.push_str(&format!(
                "## {language} filler {index}\nMaintained an internal inventory screen with forms and exports for group {index}. Wrote notes and attended planning.\n\n"
            ));
        }
        text
    }

    #[test]
    fn a_question_in_one_language_finds_the_passage_written_in_the_other() {
        let spanish = format!(
            "{}## Seguridad\nImplementé autenticación con JWT y cifrado de datos en reposo. MARKER_SEGURIDAD\n\n## Rendimiento\nReduje la latencia de las consultas con índices. MARKER_RENDIMIENTO\n",
            filler(60, "Proyecto")
        );
        let mut library = Library::default();
        library
            .add(new("cv-es.md", Category::Profile, &spanish))
            .unwrap();
        for (question, marker) in [
            (
                "How did you handle security in your last project?",
                "MARKER_SEGURIDAD",
            ),
            (
                "Tell me about performance work you did",
                "MARKER_RENDIMIENTO",
            ),
        ] {
            let sent = select(&library.documents, Category::Profile, question, &[], 3000)
                .value
                .unwrap()
                .to_string();
            assert!(sent.contains(marker), "{question}");
        }
        let english = format!(
            "{}## Security\nDesigned token rotation and audit logging. MARKER_SECURITY\n",
            filler(60, "Project")
        );
        let mut library = Library::default();
        library
            .add(new("cv-en.md", Category::Profile, &english))
            .unwrap();
        let sent = select(
            &library.documents,
            Category::Profile,
            "¿Cómo manejaste la seguridad?",
            &[],
            3000,
        )
        .value
        .unwrap()
        .to_string();
        assert!(sent.contains("MARKER_SECURITY"));
        // Without the shared concept nothing is pulled in by accident.
        let sent = select(
            &library.documents,
            Category::Profile,
            "¿Qué hiciste con Kubernetes?",
            &[],
            3000,
        )
        .value
        .unwrap()
        .to_string();
        assert!(!sent.contains("MARKER_SECURITY"));
    }

    #[test]
    fn several_relevant_examples_from_different_projects_are_all_kept() {
        let text = format!(
            "{}## Project Alpha\nBuilt the payments API with NestJS. MARKER_ALPHA\n\n## Project Beta\nBuilt the reporting API with NestJS. MARKER_BETA\n",
            filler(60, "Project")
        );
        let mut library = Library::default();
        library.add(new("cv.md", Category::Profile, &text)).unwrap();
        let sent = select(
            &library.documents,
            Category::Profile,
            "What did you build with NestJS?",
            &[],
            3000,
        )
        .value
        .unwrap()
        .to_string();
        assert!(sent.contains("MARKER_ALPHA") && sent.contains("MARKER_BETA"));
    }

    #[test]
    fn disabled_documents_and_other_categories_send_nothing() {
        let mut library = Library::default();
        library
            .add(new("a.txt", Category::Profile, "PROFILE_ONLY"))
            .unwrap();
        let id = library.documents[0].id;
        assert!(
            select(&library.documents, Category::Job, "q", &[], 4096)
                .value
                .is_none()
        );
        library
            .change(
                id,
                Change {
                    enabled: Some(false),
                    ..Change::default()
                },
            )
            .unwrap();
        let selection = select(&library.documents, Category::Profile, "q", &[], 4096);
        assert!(selection.value.is_none());
        assert_eq!(selection.usage[0].used_fragments, 0);
        assert_eq!(library.documents.len(), 1);
    }

    #[test]
    fn long_unbroken_text_is_split_on_character_boundaries() {
        let parts = fragments(&"é".repeat(3000));
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|part| part.text.len() <= FRAGMENT));
        assert_eq!(
            parts
                .iter()
                .map(|part| part.text.chars().count())
                .sum::<usize>(),
            3000
        );
    }

    #[cfg(windows)]
    #[test]
    fn library_is_encrypted_on_disk_and_survives_a_reload() {
        let directory = std::env::temp_dir().join(format!("vozvi-library-{}", Uuid::new_v4()));
        let file = directory.join("documents.bin");
        assert!(Library::load(&file).unwrap().documents.is_empty());
        let mut library = Library::default();
        library
            .add(new("cv.txt", Category::Profile, "SECRET_PROFILE_MARKER"))
            .unwrap();
        library.save(&file, false).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert!(
            !bytes
                .windows(21)
                .any(|part| part == b"SECRET_PROFILE_MARKER")
        );
        assert_eq!(
            Library::load(&file).unwrap().documents[0].text,
            "SECRET_PROFILE_MARKER"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// The encrypted save of the largest library takes a few hundred milliseconds. `change_library`
    /// keeps it outside the generation lock the windows poll twice a second; this pins its cost so
    /// a change that makes the save slower is noticed, and that the save stays the only slow step.
    #[test]
    fn the_largest_library_saves_in_under_a_second_and_only_the_save_is_slow() {
        let mut library = Library::default();
        for index in 0..MAX_DOCUMENTS {
            let text = format!(
                "Project {index}: {}",
                "synthetic experience with queues and caches. ".repeat(2_300)
            );
            library
                .add(new(&format!("doc-{index}.txt"), Category::Profile, &text))
                .unwrap();
        }
        let directory = std::env::temp_dir().join(format!("vozvi-library-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("library.bin");
        let started = std::time::Instant::now();
        let mut copy = Library::clone(&library);
        copy.documents[0].enabled = false;
        let cloned = started.elapsed();
        copy.save(&file, false).unwrap();
        let saved = started.elapsed();
        let views = copy.views();
        let rest = started.elapsed() - saved;
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(views.len(), MAX_DOCUMENTS);
        // Only the save is slow; the clone and the views are cheap whatever the lock covers.
        assert!(
            cloned + rest < std::time::Duration::from_millis(50),
            "{cloned:?} {rest:?}"
        );
        assert!(
            saved < std::time::Duration::from_secs(1),
            "save took {saved:?}"
        );
    }
}
