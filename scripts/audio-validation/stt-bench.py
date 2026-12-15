"""Runs the corpus through Whisper configurations and scores them against the fixed references.

  python scripts/audio-validation/stt-bench.py [name-prefix ...]

Needs stt-corpus.ps1 run first and the models in dist-local/models (or VOZVI_MODELS_DIR). Set VOZVI_STT_GPU=1 to
run the build with a GPU backend (it must have been compiled with one). Reports go to
src-tauri/target/stt-corpus/report-<name>.json.
"""
import ctypes, json, os, re, statistics, subprocess, sys, threading, time, unicodedata
from ctypes import wintypes
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CORPUS = json.loads((ROOT / "scripts/audio-validation/stt-corpus.json").read_text(encoding="utf-8"))
AUDIO = ROOT / "src-tauri/target/stt-corpus"
MODELS = Path(os.environ.get("VOZVI_MODELS_DIR") or ROOT.parent / "dist-local" / "models")
FEATURES = os.environ.get("VOZVI_STT_FEATURES", "")
BACKEND = os.environ.get("VOZVI_STT_GPU", "0")
# (name, model file, vocabulary key, beam size)
CONFIGS = [
    ("base-none-b3", "ggml-base.bin", "none", 3),
    ("base-none", "ggml-base.bin", "none", 5),
    ("base-list14", "ggml-base.bin", "list14", 5),
    ("base-list6", "ggml-base.bin", "list6", 5),
    ("base-sentence", "ggml-base.bin", "sentence", 5),
    ("small-q5_1-list14", "ggml-small-q5_1.bin", "list14", 5),
    ("small-list14", "ggml-small.bin", "list14", 5),
    ("medium-q5_0-list14", "ggml-medium-q5_0.bin", "list14", 5),
    ("turbo-q5_0-none", "ggml-large-v3-turbo-q5_0.bin", "none", 5),
    ("turbo-q5_0-list14", "ggml-large-v3-turbo-q5_0.bin", "list14", 5),
    ("turbo-q5_0-list6", "ggml-large-v3-turbo-q5_0.bin", "list6", 5),
    ("turbo-q5_0-sentence", "ggml-large-v3-turbo-q5_0.bin", "sentence", 5),
    ("turbo-q8_0-list14", "ggml-large-v3-turbo-q8_0.bin", "list14", 5),
    ("large-v3-q5_0-list14", "ggml-large-v3-q5_0.bin", "list14", 5),
]


def words(text):
    text = unicodedata.normalize("NFC", text.lower())
    return [w.strip(".") for w in re.sub(r"[^\w.#+ ]+", " ", text).split() if w.strip(".")]


def squash(text):
    return re.sub(r"[^\w#+]+", "", unicodedata.normalize("NFC", text.lower()))


def edits(reference, hypothesis):
    """(substitutions, deletions, insertions) of the cheapest alignment of two sequences."""
    table = [[(j, 0, 0, j) for j in range(len(hypothesis) + 1)]]
    for i in range(1, len(reference) + 1):
        row = [(i, 0, i, 0)]
        for j in range(1, len(hypothesis) + 1):
            c, s, d, n = table[i - 1][j - 1]
            wrong = reference[i - 1] != hypothesis[j - 1]
            best = (c + wrong, s + wrong, d, n)
            c, s, d, n = table[i - 1][j]
            best = min(best, (c + 1, s, d + 1, n))
            c, s, d, n = row[j - 1]
            row.append(min(best, (c + 1, s, d, n + 1)))
        table.append(row)
    return table[-1][-1][1:]


class Memory(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
        (name, ctypes.c_size_t) for name in ("peak", "working", "a", "b", "c", "d", "e", "f")]


def usage(process):
    """CPU seconds and peak working set of a finished child, read from its still open handle."""
    handle = wintypes.HANDLE(int(process._handle))
    times = [wintypes.FILETIME() for _ in range(4)]
    ctypes.windll.kernel32.GetProcessTimes(handle, *map(ctypes.byref, times))
    cpu = sum((t.dwHighDateTime << 32 | t.dwLowDateTime) / 1e7 for t in times[2:])
    memory = Memory(cb=ctypes.sizeof(Memory))
    ctypes.windll.psapi.GetProcessMemoryInfo(handle, ctypes.byref(memory), memory.cb)
    return cpu, memory.peak / 2**20


def sample_gpu(stop, samples):
    """Peak GPU utilization and memory, polled while the benchmark runs."""
    while not stop.is_set():
        out = subprocess.run(["nvidia-smi", "--query-gpu=utilization.gpu,memory.used", "--format=csv,noheader,nounits"],
                             capture_output=True, text=True).stdout.strip().split(",")
        if len(out) == 2:
            samples.append((float(out[0]), float(out[1])))
        stop.wait(0.25)


def percentile(values, share):
    values = sorted(values)
    return values[min(len(values) - 1, int(len(values) * share))]


def score(heard, which="text"):
    groups = {}
    for item in CORPUS["items"]:
        result = heard[item["id"]]
        text = result[which]
        total = groups.setdefault(item["group"], dict(words=0, errors=0, chars=0, char_errors=0, terms=0, found=0, invented=0))
        total["invented"] += not item["reference"] and bool(text.strip())
        if not item["reference"]:
            continue
        reference, hypothesis = words(item["reference"]), words(text)
        s, d, n = edits(reference, hypothesis)
        result.setdefault("wer", {})[which] = round((s + d + n) / len(reference), 3)
        cs, cd, cn = edits(list(" ".join(reference)), list(" ".join(hypothesis)))
        total["words"] += len(reference)
        total["errors"] += s + d + n
        total["chars"] += len(" ".join(reference))
        total["char_errors"] += cs + cd + cn
        for key, count in (("s", s), ("d", d), ("n", n)):
            total[key] = total.get(key, 0) + count
        missed = [term for term in item["terms"] if squash(term) not in squash(text)]
        result.setdefault("missed", {})[which] = missed
        total["terms"] += len(item["terms"])
        total["found"] += len(item["terms"]) - len(missed)
    every = {key: sum(g.get(key, 0) for g in groups.values()) for key in
             ("words", "errors", "chars", "char_errors", "terms", "found", "invented", "s", "d", "n")}
    groups["all"] = every
    return {name: dict(
        wer=round(g["errors"] / g["words"], 3) if g["words"] else None,
        cer=round(g["char_errors"] / g["chars"], 3) if g["chars"] else None,
        recall=f"{g['found']}/{g['terms']}", s=g.get("s", 0), d=g.get("d", 0), n=g.get("n", 0), invented=g["invented"])
        for name, g in groups.items()}


def main():
    build = subprocess.run(
        ["cargo", "test", "--release", "--locked", "--lib", "--no-run", "--message-format=json",
         "--manifest-path", str(ROOT / "src-tauri/Cargo.toml"), *(["--features", FEATURES] if FEATURES else [])],
        capture_output=True, text=True, encoding="utf-8")
    if build.returncode:
        sys.exit(build.stderr[-4000:])
    binary = next(m["executable"] for m in map(json.loads, build.stdout.splitlines())
                  if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"])
    wanted = sys.argv[1:]
    for name, model, vocabulary, beam in CONFIGS:
        if wanted and not any(name.startswith(prefix) for prefix in wanted):
            continue
        if not (MODELS / model).exists():
            print(f"{name:26} skipped: {model} not downloaded")
            continue
        env = dict(os.environ, VOZVI_STT_CORPUS=str(AUDIO), VOZVI_STT_MODEL=str(MODELS / model),
                   VOZVI_STT_PROMPT=vocabulary, VOZVI_STT_BEAM=str(beam), VOZVI_STT_GPU=BACKEND)
        stop, gpu = threading.Event(), []
        sampler = threading.Thread(target=sample_gpu, args=(stop, gpu), daemon=True)
        sampler.start()
        began = time.perf_counter()
        process = subprocess.Popen([binary, "stt_benchmark", "--ignored", "--nocapture", "--test-threads=1"],
                                   env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        output = process.communicate()[0].decode("utf-8", "replace")
        wall = time.perf_counter() - began
        stop.set()
        sampler.join()
        if process.returncode:
            sys.exit(f"{name} failed:\n{output[-3000:]}")
        cpu, peak = usage(process)
        heard, load, warmup, backends = {}, {}, {}, {}
        for line in output.splitlines():
            for tag, store in (("LOAD\t", load), ("WARMUP\t", warmup)):
                if tag in line:
                    _, lang, ms, *backend = line[line.index(tag):].split("\t")
                    store[lang] = int(ms)
                    if backend:
                        backends[lang] = backend[0]
            if "RESULT\t" in line:
                _, key, ms, audio, *texts = line[line.index("RESULT\t"):].split("\t")
                heard[key] = {"ms": int(ms), "audioMs": int(audio), "text": texts[0],
                              **({"normalized": texts[1]} if len(texts) > 1 else {})}
        scores = {"raw": score(heard)}
        if all("normalized" in h for h in heard.values()):
            scores["normalized"] = score(heard, "normalized")
        spoken = [h for k, h in heard.items() if not k.startswith(("silence", "noise"))]
        decode = [h["ms"] for h in spoken]
        base = gpu[0] if gpu else (0, 0)
        report = {
            "scores": scores,
            "decodeMsP50": int(statistics.median(decode)), "decodeMsP95": percentile(decode, 0.95),
            "rtf": round(sum(decode) / sum(h["audioMs"] for h in spoken), 3),
            "loadMs": load, "warmupMs": warmup, "backend": backends, "cpuSeconds": round(cpu, 1), "wallSeconds": round(wall, 1),
            "peakRamMiB": round(peak),
            "gpuPeakUtilPercent": max((g[0] for g in gpu), default=0),
            "gpuPeakMemUsedMiB": max((g[1] for g in gpu), default=0), "gpuBaselineMemMiB": base[1],
            "clips": heard,
        }
        (AUDIO / f"report-{name}{os.environ.get('VOZVI_STT_TAG', '')}.json").write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
        raw = scores["raw"]
        print(f"{name:24} [{','.join(sorted(set(backends.values()))) or 'cpu'}] WER {raw['all']['wer']:.1%} (reported {raw['reported']['wer']:.1%}) CER {raw['all']['cer']:.1%} "
              f"terms {raw['all']['recall']} S{raw['all']['s']} D{raw['all']['d']} I{raw['all']['n']} invented {raw['all']['invented']} | "
              f"p50/p95 {report['decodeMsP50']}/{report['decodeMsP95']} ms RTF {report['rtf']} load {load.get('es')} ms "
              f"cpu {report['cpuSeconds']}s ram {report['peakRamMiB']} MiB gpu {report['gpuPeakUtilPercent']}% "
              f"vram +{report['gpuPeakMemUsedMiB'] - base[1]} MiB", flush=True)


if __name__ == "__main__":
    main()
