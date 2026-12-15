import { describe, expect, it } from "vitest";
import { extractQuestion, mergeConversation, questionKey, questionsIn, type Exchange } from "./assistant";

describe("question detection", () => {
  it("keeps complete English and Spanish questions and requests in order", () => {
    expect(questionsIn("A short introduction. What is ownership? ¿Qué es un préstamo? Tell me about a project. Cuéntame sobre Rust."))
      .toEqual(["What is ownership?", "¿Qué es un préstamo?", "Tell me about a project.", "Cuéntame sobre Rust."]);
  });

  it("recognizes a Whisper question with a trailing period", () => {
    expect(questionsIn("¿Qué es la inyección de dependencias?.")).toEqual(["¿Qué es la inyección de dependencias?"]);
  });

  it("recognizes requests that carry no question mark", () => {
    for (const request of [
      "Háblame de tu experiencia con Docker", "cómo configurarías OAuth en React",
      "Me gustaría que explicaras JWKS", "I'd like you to walk me through your last project",
      "How would you test this", "como protegerías la API", "como lo probaría",
    ]) {
      expect(questionsIn(request), request).toEqual([request]);
    }
    expect(questionsIn("Como equipo usamos Scrum. Que tengas buen día.")).toEqual([]);
  });

  it("ignores ordinary conversation and normalizes punctuation for duplicate detection", () => {
    expect(questionsIn("We have four engineers. This role is remote.")).toEqual([]);
    expect(questionKey("¿Qué es Rust?")).toBe(questionKey("Qué es Rust."));
  });
});

describe("question extraction", () => {
  it("leaves out lead-ins and keeps the whole question, as reference and as transcribed", () => {
    expect(extractQuestion("Perfecto, voy contigo. Primera pregunta: cuéntame de tu experiencia como Full Stack: ¿qué proyectos has hecho, qué tecnologías usaste y cuáles fueron tus responsabilidades principales?"))
      .toBe("cuéntame de tu experiencia como Full Stack: ¿qué proyectos has hecho, qué tecnologías usaste y cuáles fueron tus responsabilidades principales?");
    expect(extractQuestion("Perfecto, muy contigo. Primera pregunta, ¿cuénteme de tu experiencia como FullStack, qué proyectos has hecho, qué tecnología susaste, y cuáles fueron tus responsabilidades principales?"))
      .toBe("¿cuénteme de tu experiencia como FullStack, qué proyectos has hecho, qué tecnología susaste, y cuáles fueron tus responsabilidades principales?");
    expect(extractQuestion("Vale, aquí va otra. ¿Cuál es la diferencia entre autenticación y autorización, y cómo las implementarías en una API REST con NestJS y JWT?"))
      .toBe("¿Cuál es la diferencia entre autenticación y autorización, y cómo las implementarías en una API REST con NestJS y JWT?");
    expect(extractQuestion("Entendido, sólo la pregunta. ¿Cómo optimizarías una consulta en PostgreSQL que está tardando demasiado?"))
      .toBe("¿Cómo optimizarías una consulta en PostgreSQL que está tardando demasiado?");
    expect(extractQuestion("Alright, here's the next one. Tell me about your last project.")).toBe("Tell me about your last project.");
  });

  it("keeps context, compound questions and plain questions untouched", () => {
    for (const text of [
      "Trabajamos con NestJS y JWT. ¿Cómo renovarías los tokens?",
      "Perfecto, trabajamos con NestJS. ¿Cómo lo harías?",
      "¿Qué es JWT? ¿Y cómo se firma?",
      "Explícame OAuth",
    ]) expect(extractQuestion(text), text).toBe(text);
  });

  it("returns nothing when only a lead-in or ordinary talk was heard", () => {
    expect(extractQuestion("Vale, aquí va otra.")).toBeNull();
    expect(extractQuestion("Primera pregunta.")).toBeNull();
    expect(extractQuestion("We have four engineers.")).toBeNull();
  });
});

const exchange = (id: number, text = "A"): Exchange => ({
  id, number: id, requestId: id, sessionId: 1, questionId: `${id}`, question: `Q${id}?`, text, running: false, error: null,
  firstTokenMs: 1, durationMs: 2, canRevise: true, askedAtMs: 0, heard: null, original: null, revision: 0, variation: null,
  revisionError: null, provider: "api", model: "m",
});
const delta = (changed: Exchange[], over: Record<string, unknown> = {}) => ({
  sessionId: 1, epoch: 1, rev: 10, ended: false, total: changed.length, changed, ...over,
});

describe("reading the conversation in pieces", () => {
  it("builds the whole conversation from what changed, keeping order and untouched entries", () => {
    const first = mergeConversation(null, delta([exchange(1), exchange(2)]));
    expect(first.conversation.exchanges.map((item) => item.id)).toEqual([1, 2]);
    const unchanged = mergeConversation(first.known, delta([], { total: 2, rev: 11 }));
    expect(unchanged.conversation.exchanges).toBe(first.conversation.exchanges);
    const next = mergeConversation(unchanged.known, delta([exchange(2, "revised"), exchange(3)], { total: 3, rev: 12 }));
    expect(next.conversation.exchanges.map((item) => item.text)).toEqual(["A", "revised", "A"]);
    expect(next.conversation.exchanges[0]).toBe(first.conversation.exchanges[0]);
    expect(next.known?.rev).toBe(12);
  });

  it("starts over when the conversation was replaced", () => {
    const first = mergeConversation(null, delta([exchange(1), exchange(2)]));
    const replaced = mergeConversation(first.known, delta([exchange(7)], { epoch: 2, total: 1 }));
    expect(replaced.conversation.exchanges.map((item) => item.id)).toEqual([7]);
  });

  it("asks for everything again when its copy does not add up", () => {
    const first = mergeConversation(null, delta([exchange(1)]));
    const gap = mergeConversation(first.known, delta([exchange(3)], { total: 3 }));
    expect(gap.known).toBeNull();
  });
});
