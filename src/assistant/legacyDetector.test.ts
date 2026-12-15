import dev from "../../src-tauri/src/intent/corpus_dev.json?raw";
import evaluation from "../../src-tauri/src/intent/corpus_eval.json?raw";
import { describe, expect, it } from "vitest";
import { extractQuestion } from "./assistant";

type Case = { id: string; context: string[]; text: string; expect: "respond" | "wait" | "ignore" };
const corpora: Record<string, string> = { "corpus_dev.json": dev, "corpus_eval.json": evaluation };
const load = (name: string) => JSON.parse(corpora[name]) as Case[];

/** The detector that shipped before the intent engine: a question mark or a request opener, no context. */
const legacy = (text: string) => (extractQuestion(text) ? "respond" : "ignore");

function measure(cases: Case[]) {
  let tp = 0, fp = 0, fn = 0;
  const wrong: string[] = [];
  for (const item of cases) {
    const got = legacy(item.text);
    if (got === "respond" && item.expect === "respond") tp++;
    else if (got === "respond") { fp++; wrong.push(`FP ${item.id} ${item.text}`); }
    else if (item.expect === "respond") { fn++; wrong.push(`FN ${item.id} ${item.text}`); }
  }
  const precision = tp / Math.max(1, tp + fp), recall = tp / Math.max(1, tp + fn);
  return { tp, fp, fn, precision, recall, f1: (2 * precision * recall) / Math.max(1e-9, precision + recall), wrong };
}

describe("the detector that preceded the intent engine", () => {
  it("is measured on the same corpora, for the comparison in docs/INTENT_ENGINE.md", () => {
    for (const name of ["corpus_dev.json", "corpus_eval.json"]) {
      const { wrong, ...numbers } = measure(load(name));
      console.info(`[legacy ${name}]`, JSON.stringify(numbers, (_, v) => (typeof v === "number" ? Math.round(v * 1000) / 1000 : v)));
      if (name === "corpus_eval.json") console.info(wrong.join("\n"));
    }
  });

  it("answers a question that the speaker asks themselves and misses a request without a question mark", () => {
    expect(legacy("¿Qué era lo que quería decir?")).toBe("respond");
    expect(legacy("¿Qué era lo que quería decir? Ah, ya me acordé.")).toBe("respond");
    expect(legacy("Agente químico causal de la alucinación por consumo de hongos silvestres")).toBe("ignore");
  });
});
