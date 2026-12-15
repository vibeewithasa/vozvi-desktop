"""Offline comparison of the rule engine with a small multilingual embedding classifier.

Reproduce (nothing here ships in the application):
  1. python -m venv <work>/venv, then install: onnxruntime tokenizers numpy scikit-learn (wheels only).
  2. Put intfloat/multilingual-e5-small (MIT) files in <work>/model: onnx/model_qint8_avx512_vnni.onnx and
     tokenizer.json from revision 614241f622f53c4eeff9890bdc4f31cfecc418b3 (SHA-256 in docs/INTENT_ENGINE.md).
  3. VOZVI_INTENT_DUMP=<work>/rules.json cargo test --lib measure_the_independent_corpus
  4. <work>/venv/Scripts/python.exe -I scripts/intent-eval/semantic-eval.py <work>
"""
"""Semantic intent evaluation: multilingual-e5-small (ONNX int8) + logistic regression vs the rule engine.
Train: old dev + old eval + p10 dev.  Test: p10 eval (never used for fitting or selection)."""
import json, sys, time, statistics, pathlib, warnings
warnings.filterwarnings('ignore')
import numpy as np, onnxruntime as ort
from tokenizers import Tokenizer
from sklearn.linear_model import LogisticRegression
from sklearn.model_selection import StratifiedKFold, cross_val_predict

SRC = pathlib.Path(__file__).resolve().parents[2] / "src-tauri" / "src" / "intent"
# Work folder: model/ (tokenizer.json + the ONNX file) and rules.json (see the header comment).
HERE = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else pathlib.Path(__file__).parent
rules = {(r["set"], r["id"]): r["decision"] for r in json.load(open(HERE / "rules.json"))}
LABELS = ["respond", "wait", "ignore"]

def load(name, tag):
    return [dict(c, set=tag) for c in json.load(open(SRC / name, encoding="utf-8"))]

train = load("corpus_dev.json", "old-dev") + load("corpus_eval.json", "old-eval") + load("corpus_p10_dev.json", "p10-dev")
test = load("corpus_p10_eval.json", "p10-eval")

tok = Tokenizer.from_file(str(HERE / "model/tokenizer.json"))
tok.enable_truncation(max_length=128); tok.enable_padding()
opts = ort.SessionOptions(); opts.intra_op_num_threads = 4
sess = ort.InferenceSession(str(HERE / "model/model_qint8_avx512_vnni.onnx"), opts, providers=["CPUExecutionProvider"])
names = {i.name for i in sess.get_inputs()}

def embed(texts):
    enc = tok.encode_batch(["query: " + t for t in texts])
    ids = np.array([e.ids for e in enc], dtype=np.int64); mask = np.array([e.attention_mask for e in enc], dtype=np.int64)
    feed = {"input_ids": ids, "attention_mask": mask}
    if "token_type_ids" in names: feed["token_type_ids"] = np.zeros_like(ids)
    hidden = sess.run(None, feed)[0]
    pooled = (hidden * mask[..., None]).sum(1) / mask.sum(1, keepdims=True)
    return pooled / np.linalg.norm(pooled, axis=1, keepdims=True)

def features(cases, with_rules):
    text = embed([c["text"] for c in cases])
    ctx = embed([" ".join(c["context"][-2:]) or "" for c in cases])
    has = np.array([[1.0 if c["context"] else 0.0] for c in cases])
    parts = [text, ctx * has, has]
    if with_rules:
        parts.append(np.array([[float(rules[(c["set"], c["id"])] == l) for l in LABELS] for c in cases]))
    return np.hstack(parts)

def metrics(y, pred, name, extra=""):
    m = [[0]*3 for _ in range(3)]
    for a, b in zip(y, pred): m[LABELS.index(a)][LABELS.index(b)] += 1
    tp = m[0][0]; fp = m[1][0] + m[2][0]; fn = m[0][1] + m[0][2]
    p = tp / max(tp+fp, 1); r = tp / max(tp+fn, 1); f = 2*p*r/(p+r) if p+r else 0
    acc = sum(m[i][i] for i in range(3)) / len(y)
    print(f"{name:28s} P={p:.3f} R={r:.3f} F1={f:.3f} FP={fp} FN={fn} acc3={acc:.3f} matrix={m} {extra}")
    return f

ytr = [c["expect"] for c in train]; yte = [c["expect"] for c in test]
# latency: one text at a time, as in the app (text + context = two embeddings)
lat = []
for c in test[:60]:
    t = time.perf_counter(); embed([c["text"]]); embed([" ".join(c["context"][-2:])]); lat.append((time.perf_counter()-t)*1000)
lat.sort(); print(f"embedding latency per intervention (text+context, 4 threads): p50={lat[len(lat)//2]:.1f} ms p95={lat[int(len(lat)*.95)]:.1f} ms")

metrics(yte, [rules[("p10-eval", c["id"])] for c in test], "rules (Balanced)")
for with_rules, label in [(False, "semantic (e5-small + LR)"), (True, "hybrid (semantic + rules)")]:
    Xtr, Xte = features(train, with_rules), features(test, with_rules)
    # C is picked by 5-fold CV on the training data only
    best = max((LogisticRegression(C=C, max_iter=2000, class_weight="balanced") for C in (0.3, 1, 3, 10, 30)),
               key=lambda m: (cross_val_predict(m, Xtr, ytr, cv=StratifiedKFold(5, shuffle=True, random_state=0)) == np.array(ytr)).mean())
    best.fit(Xtr, ytr)
    pred = list(best.predict(Xte)); probs = best.predict_proba(Xte)
    metrics(yte, pred, label, f"C={best.C}")
    if with_rules:  # cost view: how respond precision/recall trade with a stricter respond threshold
        for thr in (0.5, 0.6, 0.7):
            alt = [("respond" if probs[i][list(best.classes_).index("respond")] >= thr else ("wait" if pred[i]=="respond" else pred[i])) for i in range(len(pred))]
            metrics(yte, alt, f"  hybrid respond>={thr}")
# error lists for the semantic model


# ---------------------------------------------------------------- extra analysis
Xtr, Xte = features(train, False), features(test, False)
model = LogisticRegression(C=30, max_iter=4000, class_weight="balanced").fit(Xtr, ytr)
sem = list(model.predict(Xte)); prob = dict(zip(model.classes_, model.predict_proba(Xte).T))
rul = [rules[("p10-eval", c["id"])] for c in test]
def f1_of(pred):
    tp=sum(p=="respond" and y=="respond" for p,y in zip(pred,yte)); fp=sum(p=="respond" and y!="respond" for p,y in zip(pred,yte)); fn=sum(p!="respond" and y=="respond" for p,y in zip(pred,yte))
    return 2*tp/max(2*tp+fp+fn,1)
# training-free combinations of the two (no stacking: the rules were tuned on the training sets)
metrics(yte, ["respond" if (a=="respond" and b!="ignore") else (b if a!="respond" else a) for a,b in zip(sem,rul)], "sem respond AND rules!=ignore")
metrics(yte, ["respond" if (a=="respond" and b=="respond") else ("wait" if a=="respond" or b=="respond" else a) for a,b in zip(sem,rul)], "both agree on respond")
metrics(yte, ["respond" if (a=="respond" or b=="respond") else a for a,b in zip(sem,rul)], "either says respond")
# text only (no context features)
Xtr0=Xtr[:, :384]; Xte0=Xte[:, :384]
m0=LogisticRegression(C=30,max_iter=4000,class_weight="balanced").fit(Xtr0,ytr); metrics(yte, list(m0.predict(Xte0)), "semantic, text only")
# paired bootstrap of the respond-F1 difference
rng=np.random.default_rng(0); n=len(yte); diffs=[]
for _ in range(5000):
    idx=rng.integers(0,n,n)
    f=lambda pred: (lambda t: 2*t[0]/max(2*t[0]+t[1]+t[2],1))((sum(pred[i]=="respond" and yte[i]=="respond" for i in idx),sum(pred[i]=="respond" and yte[i]!="respond" for i in idx),sum(pred[i]!="respond" and yte[i]=="respond" for i in idx)))
    diffs.append(f(sem)-f(rul))
diffs=np.array(diffs); print(f"bootstrap F1(sem)-F1(rules): mean={diffs.mean():.3f} 95% CI=[{np.percentile(diffs,2.5):.3f}, {np.percentile(diffs,97.5):.3f}] P(sem better)={np.mean(diffs>0):.3f}")
# by language
for lang in ("es","en","mixed"):
    ix=[i for i,c in enumerate(test) if c["lang"]==lang]
    print(lang, len(ix), "rules F1=%.3f"%(lambda p,y: 2*sum(a=="respond" and b=="respond" for a,b in zip(p,y))/max(sum(a=="respond" for a in p)+sum(b=="respond" for b in y),1))([rul[i] for i in ix],[yte[i] for i in ix]),
          "sem F1=%.3f"%(lambda p,y: 2*sum(a=="respond" and b=="respond" for a,b in zip(p,y))/max(sum(a=="respond" for a in p)+sum(b=="respond" for b in y),1))([sem[i] for i in ix],[yte[i] for i in ix]))
print("semantic errors:")
for i,c in enumerate(test):
    if sem[i]!=yte[i]: print(f"  {c['id']} want {yte[i]} got {sem[i]} rules={rul[i]} {c['text'][:90]!r}")
