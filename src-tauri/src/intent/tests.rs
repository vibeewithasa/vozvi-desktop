use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    id: String,
    #[serde(default)]
    context: Vec<String>,
    text: String,
    kind: Kind,
    expect: Decision,
}

const DEV: &str = include_str!("corpus_dev.json");
const EVAL: &str = include_str!("corpus_eval.json");

fn cases(source: &str) -> Vec<Case> {
    serde_json::from_str(source).expect("corpus parses")
}

/// Plays the context as earlier interventions (spaced beyond the join window), then `text`.
fn run(context: &[&str], text: &str, mode: Mode) -> Verdict {
    let mut tracker = Tracker::new(mode);
    let start = Instant::now();
    let mut now = start;
    for (index, line) in context.iter().enumerate() {
        now = start + Duration::from_secs(15 * index as u64);
        tracker.observe(index as u64, line, now);
    }
    tracker.observe(99, text, now + Duration::from_secs(15)).0
}

fn run_case(case: &Case, mode: Mode) -> Verdict {
    let context: Vec<&str> = case.context.iter().map(String::as_str).collect();
    run(&context, &case.text, mode)
}

fn index(decision: Decision) -> usize {
    match decision {
        Decision::Respond => 0,
        Decision::Wait => 1,
        Decision::Ignore => 2,
    }
}

struct Report {
    matrix: [[u32; 3]; 3],
    wrong: Vec<String>,
    kinds: (u32, u32),
}

impl Report {
    fn new(source: &str, mode: Mode) -> Self {
        let mut matrix = [[0; 3]; 3];
        let mut wrong = Vec::new();
        let mut kinds = (0, 0);
        for case in cases(source) {
            let got = run_case(&case, mode);
            matrix[index(case.expect)][index(got.decision)] += 1;
            kinds.0 += u32::from(got.kind == case.kind);
            kinds.1 += 1;
            if got.decision != case.expect {
                wrong.push(format!(
                    "{} expected {:?} got {:?} ({:?}/{:?}, score {}) {:?}",
                    case.id, case.expect, got.decision, got.kind, got.reason, got.score, case.text
                ));
            }
        }
        Self {
            matrix,
            wrong,
            kinds,
        }
    }

    fn counts(&self) -> (f64, f64, f64) {
        let tp = f64::from(self.matrix[0][0]);
        let fp = f64::from(self.matrix[1][0] + self.matrix[2][0]);
        let fn_ = f64::from(self.matrix[0][1] + self.matrix[0][2]);
        (tp, fp, fn_)
    }

    fn precision(&self) -> f64 {
        let (tp, fp, _) = self.counts();
        tp / (tp + fp).max(1.0)
    }

    fn recall(&self) -> f64 {
        let (tp, _, fn_) = self.counts();
        tp / (tp + fn_).max(1.0)
    }

    fn f1(&self) -> f64 {
        let (p, r) = (self.precision(), self.recall());
        if p + r == 0.0 {
            0.0
        } else {
            2.0 * p * r / (p + r)
        }
    }

    fn print(&self, name: &str, mode: Mode) {
        eprintln!(
            "[{name} {mode:?}] respond P={:.3} R={:.3} F1={:.3} kind-accuracy={}/{} matrix(rows expected respond/wait/ignore)={:?}",
            self.precision(),
            self.recall(),
            self.f1(),
            self.kinds.0,
            self.kinds.1,
            self.matrix
        );
        for line in &self.wrong {
            eprintln!("    {line}");
        }
    }
}

#[test]
fn report_on_the_development_corpus() {
    let report = Report::new(DEV, Mode::Balanced);
    report.print("dev", Mode::Balanced);
    assert!(report.f1() >= 0.95, "{:?}", report.wrong);
}

fn decision(context: &[&str], text: &str, mode: Mode) -> Decision {
    run(context, text, mode).decision
}

#[test]
fn reported_cases_follow_structure_and_context_not_exact_phrases() {
    let balanced = Mode::Balanced;
    // A: an exam-style noun phrase is a request only when the context is a questioning one.
    let case = "Agente químico causal de la alucinación por consumo de hongos silvestres";
    assert_eq!(
        decision(
            &["La siguiente pregunta es de toxicología."],
            case,
            balanced
        ),
        Decision::Respond
    );
    assert_eq!(
        decision(
            &["Ayer recogimos hongos silvestres en el campo."],
            case,
            balanced
        ),
        Decision::Wait
    );
    assert_eq!(decision(&[], case, balanced), Decision::Wait);
    // The same structure with other words.
    assert_eq!(
        decision(
            &["Pregunta cinco."],
            "Causa principal de la neumonía adquirida en hospitales",
            balanced
        ),
        Decision::Respond
    );
    // A plain noun phrase or a statement is never answered.
    assert_eq!(
        decision(&["Pregunta cinco."], "El clima de la ciudad", balanced),
        Decision::Ignore
    );
    assert_eq!(
        decision(&[], "Los hongos silvestres crecen en otoño.", balanced),
        Decision::Ignore
    );

    // B: recalling one's own words waits (a resolution may follow); it is never answered.
    for text in [
        "¿Qué era lo que quería decir?",
        "What was I about to mention?",
        "¿Cuál era la palabra que quería usar?",
    ] {
        let got = run(&[], text, balanced);
        assert_ne!(got.decision, Decision::Respond, "{text}");
    }
    assert_eq!(
        run(&[], "¿Qué era lo que quería decir?", balanced).decision,
        Decision::Wait
    );
    // C: asking what a referred term means is answered.
    assert_eq!(
        decision(&[], "¿Qué es lo que quiere decir ese término?", balanced),
        Decision::Respond
    );
    assert_eq!(
        decision(&[], "¿Qué quería decir el profesor con eso?", balanced),
        Decision::Respond
    );
    assert_eq!(
        decision(&[], "What does that acronym stand for?", balanced),
        Decision::Respond
    );
    // D: the question is resolved in the same intervention.
    for text in [
        "¿Qué era lo que quería decir? Ah, ya me acordé.",
        "Where was I going with this? Oh right, the cache.",
    ] {
        assert_eq!(decision(&[], text, balanced), Decision::Ignore, "{text}");
    }
    // A real question after the resolution is still answered, without the self-directed part.
    let both = run(
        &[],
        "¿Qué era lo que quería decir? Ah, ya me acordé. ¿Cuál es la capital de Perú?",
        balanced,
    );
    assert_eq!(both.decision, Decision::Respond);
    assert_eq!(
        both.request.as_deref(),
        Some("¿Cuál es la capital de Perú?")
    );
}

#[test]
fn the_request_drops_lead_ins_and_keeps_the_question() {
    let got = run(
        &[],
        "Perfecto, voy contigo. Primera pregunta: cuéntame de tu experiencia como Full Stack, ¿qué proyectos has hecho?",
        Mode::Balanced,
    );
    assert_eq!(got.decision, Decision::Respond);
    assert_eq!(
        got.request.as_deref(),
        Some("cuéntame de tu experiencia como Full Stack, ¿qué proyectos has hecho?")
    );
    let got = run(
        &[],
        "Okay, let's start. Describe a time you handled a production incident.",
        Mode::Balanced,
    );
    assert_eq!(
        got.request.as_deref(),
        Some("Describe a time you handled a production incident.")
    );
    let got = run(&[], "¿Qué es JWT? ¿Y cómo se firma?", Mode::Balanced);
    assert_eq!(
        got.request.as_deref(),
        Some("¿Qué es JWT? ¿Y cómo se firma?")
    );
}

#[test]
fn modes_trade_missed_requests_against_unneeded_answers() {
    let ask = "tienes experiencia con microservicios";
    assert_ne!(decision(&[], ask, Mode::Strict), Decision::Respond);
    assert_eq!(decision(&[], ask, Mode::Balanced), Decision::Respond);
    let bare = "Diferencia entre mitosis y meiosis";
    assert_ne!(decision(&[], bare, Mode::Strict), Decision::Respond);
    assert_eq!(decision(&[], bare, Mode::Balanced), Decision::Wait);
    assert_eq!(decision(&[], bare, Mode::Flexible), Decision::Respond);
    // A clear question is answered in every mode.
    for mode in [Mode::Strict, Mode::Balanced, Mode::Flexible] {
        assert_eq!(
            decision(&[], "¿Qué es un closure en JavaScript?", mode),
            Decision::Respond
        );
        assert_eq!(
            decision(&[], "Ayer fui al supermercado y compré pan.", mode),
            Decision::Ignore
        );
    }
}

#[test]
fn a_waiting_intervention_takes_its_continuation_once_and_only_briefly() {
    let mut tracker = Tracker::new(Mode::Balanced);
    let start = Instant::now();
    let (first, _) = tracker.observe(1, "Explícame la diferencia entre", start);
    assert_eq!(
        (first.decision, first.reason),
        (Decision::Wait, Reason::Incomplete)
    );
    let (second, absorbed) = tracker.observe(2, "REST y GraphQL", start + Duration::from_secs(3));
    assert_eq!(second.decision, Decision::Respond);
    assert!(second.joined);
    assert_eq!(absorbed, Some(1));
    assert_eq!(
        second.request.as_deref(),
        Some("Explícame la diferencia entre REST y GraphQL")
    );
    // The continuation is consumed: a third intervention does not join anything.
    let (third, absorbed) = tracker.observe(3, "REST y GraphQL", start + Duration::from_secs(5));
    assert_eq!(absorbed, None);
    assert_ne!(third.decision, Decision::Respond);

    // Too late: the hold has expired and the words stand alone.
    let mut tracker = Tracker::new(Mode::Balanced);
    tracker.observe(1, "Explícame la diferencia entre", start);
    let (late, absorbed) = tracker.observe(2, "REST y GraphQL", start + Duration::from_secs(30));
    assert_eq!((late.decision, absorbed), (Decision::Ignore, None));
}

#[test]
fn a_self_directed_question_is_resolved_by_the_next_intervention() {
    let mut tracker = Tracker::new(Mode::Balanced);
    let start = Instant::now();
    let (first, _) = tracker.observe(1, "¿Qué era lo que quería decir?", start);
    assert_eq!(first.decision, Decision::Wait);
    let (second, absorbed) =
        tracker.observe(2, "Ah, ya me acordé.", start + Duration::from_secs(2));
    assert_eq!(second.decision, Decision::Ignore);
    assert_eq!(absorbed, Some(1));
    // A real request that follows is answered on its own, not merged with the hold.
    let mut tracker = Tracker::new(Mode::Balanced);
    tracker.observe(1, "¿Qué era lo que quería decir?", start);
    let (second, absorbed) = tracker.observe(
        2,
        "¿Cuál es la capital de Perú?",
        start + Duration::from_secs(2),
    );
    assert_eq!(
        (second.decision, second.joined, absorbed),
        (Decision::Respond, false, None)
    );
}

#[test]
fn video_outro_captions_invented_over_silence_are_never_requests() {
    // Whisper can answer silence with these. They are not dropped from the transcript (a filter
    // only ever dropped real speech); the intent engine is what keeps them from being answered.
    for text in [
        "¡Gracias por ver el video!",
        "Gracias por ver.",
        "Thanks for watching.",
        "Gracias.",
        "Suscríbete al canal.",
        "Subtítulos realizados por la comunidad de Amara.org",
    ] {
        for mode in [Mode::Strict, Mode::Balanced, Mode::Flexible] {
            let verdict = run(&["¿Qué es JWT?"], text, mode);
            assert_ne!(verdict.decision, Decision::Respond, "{text} in {mode:?}");
        }
    }
}

#[test]
fn a_held_fragment_is_not_joined_across_an_interruption_of_the_audio() {
    let start = Instant::now();
    let held = |gap: bool| {
        let mut tracker = Tracker::new(Mode::Balanced);
        tracker.observe(1, "Explícame la diferencia entre", start);
        if gap {
            tracker.gap();
        }
        tracker.observe(2, "REST y GraphQL", start + Duration::from_secs(3))
    };
    // Without a gap the continuation completes the held request.
    let (joined, absorbed) = held(false);
    assert_eq!((joined.decision, absorbed), (Decision::Respond, Some(1)));
    // After a pause and resume the words in between were never heard: they stay apart.
    let (apart, absorbed) = held(true);
    assert_eq!(absorbed, None);
    assert_ne!(apart.decision, Decision::Respond);
}

#[test]
fn context_is_bounded_in_time_and_in_length() {
    let mut tracker = Tracker::new(Mode::Balanced);
    let start = Instant::now();
    tracker.observe(1, "Pregunta tres.", start);
    // Within two minutes the questioning session still counts; after that it does not.
    let (near, _) = tracker.observe(
        2,
        "Diferencia entre mitosis y meiosis",
        start + Duration::from_secs(60),
    );
    assert_eq!(near.decision, Decision::Respond);
    let mut tracker = Tracker::new(Mode::Balanced);
    tracker.observe(1, "Pregunta tres.", start);
    let (far, _) = tracker.observe(
        2,
        "Diferencia entre mitosis y meiosis",
        start + Duration::from_secs(400),
    );
    assert_eq!(far.decision, Decision::Wait);
    for index in 0..50 {
        tracker.observe(
            10 + index,
            "Ayer fui al supermercado.",
            start + Duration::from_secs(400 + index),
        );
    }
    assert!(tracker.entries.len() <= CONTEXT_LEN);
}

#[test]
fn classification_is_fast() {
    let mut micros: Vec<u128> = Vec::new();
    let context = Context {
        questioning: true,
        topic: vec!["mitosis".into()],
    };
    for case in cases(DEV) {
        let began = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(classify(&case.text, &context, Mode::Balanced));
        }
        micros.push(began.elapsed().as_micros() / 20);
    }
    micros.sort_unstable();
    let (p50, p95) = (micros[micros.len() / 2], micros[micros.len() * 95 / 100]);
    eprintln!("[latency] p50={p50}us p95={p95}us (debug build)");
    assert!(p95 < 5_000, "p95 {p95}us");
}

/// The evaluation corpus was written independently of the rules (see docs/INTENT_ENGINE.md). Its
/// first run, before any rule saw it, gave Balanced P=0.864 R=0.745 F1=0.800; the rules were
/// then generalized after reading those errors, so the bounds below guard against regressions
/// and are no longer an independent measurement.
#[test]
fn report_on_the_evaluation_corpus() {
    let reports: Vec<_> = [Mode::Strict, Mode::Balanced, Mode::Flexible]
        .into_iter()
        .map(|mode| {
            let report = Report::new(EVAL, mode);
            report.print("eval", mode);
            report
        })
        .collect();
    let (strict, balanced, flexible) = (&reports[0], &reports[1], &reports[2]);
    assert!(
        balanced.precision() >= 0.88 && balanced.recall() >= 0.95,
        "balanced {:?}",
        balanced.wrong
    );
    assert!(strict.precision() >= 0.9, "strict {:?}", strict.wrong);
    // More permissive modes answer more of the real requests.
    assert!(flexible.recall() >= balanced.recall() && balanced.recall() >= strict.recall());
    assert!(strict.precision() >= flexible.precision());
}

// ------------------------------------------------ P-LOCAL-10 independent corpus
// `corpus_p10_*.json` were written by a separate author who never saw the rules or the older
// corpora. Their first run is the held-out measurement of the rule engine; the numbers are
// recorded in docs/INTENT_ENGINE.md. Nothing is tuned on `corpus_p10_eval.json`.

#[derive(Deserialize)]
struct Plain {
    id: String,
    #[serde(default)]
    context: Vec<String>,
    text: String,
    expect: Decision,
}

const P10_DEV: &str = include_str!("corpus_p10_dev.json");
const P10_EVAL: &str = include_str!("corpus_p10_eval.json");

fn run_plain(case: &Plain, mode: Mode) -> Verdict {
    let context: Vec<&str> = case.context.iter().map(String::as_str).collect();
    run(&context, &case.text, mode)
}

/// With `VOZVI_INTENT_DUMP=<file>` also writes every decision as JSON for offline comparison.
#[test]
fn measure_the_independent_corpus() {
    let mut dump = Vec::new();
    for (name, source) in [("p10-dev", P10_DEV), ("p10-eval", P10_EVAL)] {
        let plain: Vec<Plain> = serde_json::from_str(source).expect("corpus parses");
        for mode in [Mode::Strict, Mode::Balanced, Mode::Flexible] {
            let mut matrix = [[0u32; 3]; 3];
            let mut micros = Vec::new();
            let mut wrong = Vec::new();
            for case in &plain {
                let began = Instant::now();
                let got = run_plain(case, mode);
                micros.push(began.elapsed().as_micros());
                matrix[index(case.expect)][index(got.decision)] += 1;
                if got.decision != case.expect {
                    wrong.push(format!(
                        "{} want {:?} got {:?} {:?}",
                        case.id, case.expect, got.decision, case.text
                    ));
                }
                if mode == Mode::Balanced {
                    dump.push(serde_json::json!({"set": name, "id": case.id, "decision": format!("{:?}", got.decision).to_lowercase()}));
                }
            }
            micros.sort_unstable();
            let tp = f64::from(matrix[0][0]);
            let fp = f64::from(matrix[1][0] + matrix[2][0]);
            let fn_ = f64::from(matrix[0][1] + matrix[0][2]);
            let (p, r) = (tp / (tp + fp).max(1.0), tp / (tp + fn_).max(1.0));
            eprintln!(
                "[{name} {mode:?}] respond P={p:.3} R={r:.3} F1={:.3} FP={fp} FN={fn_} matrix={matrix:?} latency p50={}us p95={}us (includes tracker setup)",
                if p + r > 0.0 {
                    2.0 * p * r / (p + r)
                } else {
                    0.0
                },
                micros[micros.len() / 2],
                micros[micros.len() * 95 / 100],
            );
            if name == "p10-dev" && mode == Mode::Balanced {
                for line in &wrong {
                    eprintln!("    {line}");
                }
            }
        }
    }
    for (name, source) in [("old-dev", DEV), ("old-eval", EVAL)] {
        for case in cases(source) {
            let got = run_case(&case, Mode::Balanced);
            dump.push(serde_json::json!({"set": name, "id": case.id, "decision": format!("{:?}", got.decision).to_lowercase()}));
        }
    }
    if let Ok(path) = std::env::var("VOZVI_INTENT_DUMP") {
        std::fs::write(path, serde_json::to_string(&dump).unwrap()).unwrap();
    }
}

// ------------------------------------------------ request extraction (P-LOCAL-10)

fn extract(text: &str) -> Verdict {
    run(&[], text, Mode::Balanced)
}

#[test]
fn an_introduction_is_set_aside_and_the_question_is_kept() {
    let v = extract(
        "Voy a seguir exactamente tu frase. ¿Cómo habrías evitado que ese problema volviera a ocurrir?",
    );
    assert_eq!(v.decision, Decision::Respond);
    let request = v.request.unwrap();
    assert!(request.contains("habrías evitado"), "{request}");
    assert!(!request.contains("Voy a seguir"), "{request}");
    assert!(v.set_aside.unwrap().contains("Voy a seguir"));

    let v = extract("Perfecto, gracias. ¿Cómo manejarías las migraciones?");
    assert_eq!(v.decision, Decision::Respond);
    assert!(!v.request.as_deref().unwrap().contains("Perfecto"));
}

#[test]
fn a_lead_in_inside_the_same_sentence_does_not_hide_the_question() {
    let v = extract(
        "Déjame pensarla contigo, ¿cuál fue el problema técnico más complicado que solucionaste ahí?",
    );
    assert_eq!(v.decision, Decision::Respond);
    assert!(v.request.unwrap().contains("problema técnico"));
    let v = extract("Tecnologías de tu proyecto. ¿Qué tecnologías utilizaste en ese proyecto?");
    assert_eq!(v.decision, Decision::Respond);
    assert!(v.request.unwrap().contains("utilizaste"));
}

#[test]
fn background_that_the_question_needs_is_kept() {
    // The introduction carries a fact the question depends on, so it stays in the request.
    let v = extract("Mi stack es NestJS con PostgreSQL. ¿Cómo manejarías las migraciones?");
    assert_eq!(v.decision, Decision::Respond);
    assert!(v.request.unwrap().contains("NestJS"));
}

#[test]
fn the_requested_answer_language_is_reported_and_never_dropped() {
    let v = extract("Cambiando a inglés, ¿puedes explicar tu respuesta anterior en inglés?");
    assert_eq!(v.decision, Decision::Respond);
    assert_eq!(v.answer_language, Some("en"));
    let v = extract("Cambiando a inglés, explícame cómo funciona un refresh token");
    assert_eq!(v.decision, Decision::Respond);
    assert_eq!(v.answer_language, Some("en"));
    assert!(v.request.unwrap().contains("inglés"));
    let v = extract("Ok, in Spanish please. Tell me about your last project.");
    assert_eq!(v.answer_language, Some("es"));
    assert!(v.request.unwrap().contains("Spanish"));
    assert_eq!(extract("¿Qué es un refresh token?").answer_language, None);
}

#[test]
fn related_questions_are_counted() {
    assert!(extract("¿Qué base de datos usaste? ¿Y por qué la elegiste?").questions >= 2);
    assert_eq!(extract("¿Qué base de datos usaste?").questions, 1);
}

#[test]
fn requests_for_something_other_than_an_answer_are_not_questions() {
    for text in [
        "María, ¿me puedes mandar la factura de este mes?",
        "Dave, could you share the screen for a second?",
        "can you mute your mic please, there is an echo",
    ] {
        assert_eq!(extract(text).decision, Decision::Ignore, "{text}");
    }
    // The same verbs with a subject that is an answer stay requests.
    assert_eq!(
        extract("Can you share an example of a time you led a migration?").decision,
        Decision::Respond
    );
    assert_eq!(
        extract("¿Cómo probarías un lector de pantalla en una app web?").decision,
        Decision::Respond
    );
}

#[test]
fn a_question_the_speaker_answers_is_not_a_request() {
    for text in [
        "¿Y por qué usamos colas? Pues porque así desacoplamos los servicios.",
        "Why do we index? Because scans get slow.",
        "¿Cómo se dice esto en inglés? Ah, deployment, sí.",
    ] {
        assert_eq!(extract(text).decision, Decision::Ignore, "{text}");
    }
}
