# Local STT benchmark protocol

Status: **protocol only (F0-07).** No audio has been collected, no model has been downloaded, no inference has been run and no measurement exists. No engine is selected. Selecting one requires executing this protocol and recording the decision in a later ADR (see [ADR 0003](DECISIONS/0003-local-stt-and-local-first-data.md)).

Templates: [corpus manifest](stt-benchmark/CORPUS_MANIFEST_TEMPLATE.csv), [results](stt-benchmark/RESULTS_TEMPLATE.csv), [hardware profiles](stt-benchmark/HARDWARE_PROFILES_TEMPLATE.csv). They contain headers and, for the manifest, one placeholder row; none contains real data.

## 1. Purpose and fixed principles

Compare local English and Spanish speech-to-text engines fairly, on the same inputs, under the same procedure, on documented Windows hardware. Principles inherited from the approved architecture and ADRs:

- STT runs locally. Spanish and English are both required.
- The input is the **full output mix** of a playback device (WASAPI Loopback, [ADR 0002](DECISIONS/0002-wasapi-loopback-full-output.md)); the local microphone is not deliberately captured.
- Raw audio is not persisted or uploaded by default. Benchmark audio is handled under section 3.
- The interview language is independent of the interface language ([ADR 0004](DECISIONS/0004-independent-interface-and-interview-language.md)). Every run specifies its transcription language explicitly.
- The baseline is CPU-only on Windows 11 x64.

Out of scope: audio capture, the AI pipeline, end-to-end latency (see section 5).

## 2. Candidates

None is a winner. Fields marked *to verify* must be filled with evidence (source link and date) before any run; do not assume candidates support both languages equally or expose comparable streaming interfaces.

| Field | Moonshine Voice Streaming | Parakeet TDT v3 | whisper.cpp |
|---|---|---|---|
| Role | Initial preferred candidate | Comparative candidate | Contingency candidate, if appropriate |
| Model and version (exact) | to verify | to verify | to verify |
| EN support / ES support | to verify / to verify | to verify / to verify | to verify / to verify |
| License (code and weights) | to verify | to verify | to verify |
| Native Windows x64 feasibility (CPU-only) | to verify | to verify | to verify |
| Streaming interface (true streaming, chunked, or offline only) | to verify | to verify | to verify |
| Runtime and version | to verify | to verify | to verify |
| Model disk footprint | measured in run | measured in run | measured in run |

A candidate that is offline-only is still benchmarked, but the harness must state how it was chunked and the comparison note must say so; its latencies are not directly comparable to true streaming (section 8).

## 3. Corpus

### 3.1 Structure

Two language subsets, **EN** and **ES**, each split by test purpose:

| Part | Purpose | Notes |
|---|---|---|
| A. Clean-source accuracy | WER and critical-term recall without distortions | Original quality audio |
| B. Compressed call audio | Same content as A, passed through a documented video-call-style codec chain | Keeps content identical to A so deltas isolate compression |
| C. Mixed-output robustness | Speech mixed with notifications, music or other system audio at documented levels | Reported separately; never averaged into A or B |
| D. Silence and pauses | Non-speech stretches, long pauses and digital silence | For hallucination and silence handling |

Required scenario coverage (per language where applicable):

- ES: Mexican and wider Latin American accents. EN: several accents.
- Technical software-development vocabulary (languages, frameworks, tools, acronyms), including code-switching between ES and EN terms.
- General professional interview questions and realistic follow-up questions.
- Short utterances (under about 3 s) and long ones (over about 30 s).
- Consecutive questions with little or no pause.
- Quiet and noisy output, and compressed video-call audio.

### 3.2 Samples and references

- Every candidate is run on the **same sample files** (identified by SHA-256 in the manifest) and scored against the **same reference transcripts**.
- Reference transcripts: written by humans from scripted or licensed material; two independent passes, disagreements resolved and logged; normalization rules from section 4.1 applied only at scoring time, never edited into the reference. Each reference carries segment boundaries (start and end sample offsets, hand-verified) and a list of critical terms with allowed aliases.
- Selection of samples is fixed and recorded in the manifest **before** any engine is run. Samples may not be added, removed or re-cut after seeing results; if a sample is defective, it is removed for all candidates and the change is logged.
- Synthetic (text-to-speech) audio may supplement coverage but must be labeled `synthetic` and reported separately; it never replaces natural speech for accuracy claims.

### 3.3 Provenance, consent and privacy

For each sample the manifest records: source type (`scripted_recording`, `licensed_dataset`, `synthetic`), license or consent reference, permitted use, whether speakers are identifiable, retention deadline and deletion status.

Rules:

- Do **not** use real interview recordings, recordings of third parties without consent, or content with personal or confidential data. Scripts must not contain personal data.
- Speakers who record scripted samples give written consent covering benchmarking use and retention. Consent records are stored outside Git.
- Licensed datasets are used only within their license; the license and a source link are recorded.
- Raw audio, models, confidential transcripts and credentials are never committed. Store them under a git-ignored local path (`benchmark-data/`) or encrypted external storage; the repository holds only manifests with IDs and hashes.
- Delete raw audio at the end of the campaign, or at the retention deadline in the manifest, unless the license and consent explicitly allow keeping it. Record the deletion in the manifest.
- No sample has been collected yet; every manifest row starts as `not_collected`.

## 4. Metrics

All metrics are computed per (candidate, language, corpus part, hardware profile, condition) and reported with sample counts.

### 4.1 Text normalization (applies to reference and hypothesis identically)

Versioned as `norm-v1`; any change creates a new version and invalidates comparisons across versions.

1. Unicode NFC; lowercase.
2. Remove punctuation. Keep apostrophes inside English words (`don't`) and hyphens inside words (split on hyphen for scoring).
3. Keep Spanish diacritics (they are significant). Also report a secondary accent-insensitive WER for ES.
4. Numbers: convert digits to words with a per-language rule set fixed in the scoring script; apply to both sides.
5. Remove annotated fillers and non-lexical sounds from the reference; remove the same filler list from hypotheses.
6. Tokenize on whitespace.

### 4.2 Accuracy

- **WER** = (S + D + I) / N, using Levenshtein word alignment. Aggregate at **corpus level** (sum of edits over sum of reference words), not as an average of per-utterance rates. Report confidence intervals by bootstrap over utterances (1000 resamples, 95%).
- **Critical-term recall** = recalled occurrences / total occurrences, where a term (a contiguous token sequence after normalization, or an allowed alias) counts as recalled if it appears in the hypothesis for its segment. No fuzzy matching.
- **CER** (optional): the same edit-distance over characters, after normalization, spaces kept.
- **Segment completeness**: fraction of reference segments with at least one aligned hypothesis word, plus deletion rate D / N. Both expose omissions that WER alone can hide.

### 4.3 Latency (streaming runs)

Method: a harness replays the sample at real-time pace into the engine and records, on one monotonic clock (`QueryPerformanceCounter`), when each audio chunk is fed and when each partial and final transcript is emitted. Segment start and end instants come from the hand-verified segment offsets in the reference.

- **Time to first partial** = emission time of the first partial with at least one token minus the instant the segment's speech starts being fed.
- **Finalization latency** = emission time of the final transcript minus the instant the segment's last audio sample is fed.
- **Percentiles** use the nearest-rank method: p_k is the value at rank ceil(k/100 × n) in the sorted sample. Report p50 always; p95 only if n ≥ 20 and p99 only if n ≥ 100, otherwise write `insufficient_samples`.
- **Real-time factor (RTF)** = processing wall time / audio duration, measured in offline batch mode with the same thread configuration. RTF < 1 means faster than real time. For true streaming it is a secondary, informational figure.
- **Measurement window:** start after the model is loaded and after a documented warm-up (the first inference is reported separately and excluded from percentiles); end after the last sample. Model loading is measured separately (4.4).
- **Repetitions:** at least 3 runs per configuration; report the median run and the range.

### 4.4 Resources

Sampled once per second for the engine process (and its children) over the same window:

- **CPU:** mean and p95 utilization, normalized by logical core count.
- **RAM:** working set and private bytes; **peak**, and **steady** (median over the second half of the run).
- **Model load time:** process start to ready-for-input, measured cold (after reboot or cache purge) and warm.
- **Disk footprint:** total size of model files plus runtime libraries.
- **Thermal behavior:** record CPU temperature or clock frequency where tooling allows; otherwise `not_measured`. Compare finalization latency of the first and last 10 minutes of the stability run.
- **Stability:** see 6.2.

### 4.5 Robustness

- **Dropouts:** inject zero-sample gaps of 100 ms, 500 ms and 2000 ms; record whether the engine recovers, and the time to the next correct final transcript.
- **Silence:** feed 60 s of digital silence and of low-level noise; report words emitted per minute of non-speech (hallucination rate).
- **Mixed-output contamination:** on part C, report WER delta against the same speech in part A, for each documented mix level (levels chosen and fixed before runs; proposal: speech-to-interferer ratios of 20, 10 and 5 dB).
- **Recovery after failure:** terminate the engine process during a run and measure time to resume transcription with the restarted engine; record lost audio.
- **Partial-to-final consistency:** the word-level edit distance between the last partial and the final of each segment, divided by final length, and the number of partial revisions per segment.

## 5. Scope of latency

These are **STT-only** latencies. The project's end-to-end latency (end of question to first useful AI suggestion) includes the future AI connection and cannot be measured until the later integrated phase (F3). STT results must never be reported as end-to-end latency.

## 6. Hardware and procedure

### 6.1 Profiles

Record each machine once in the hardware profiles template. Baseline conditions: Windows 11 x64, **CPU-only inference** and no dedicated GPU used.

| Profile | RAM | Notes |
|---|---|---|
| P-8 | 8 GB | Baseline for low-memory machines |
| P-16 | 16 GB | Baseline for typical machines |

Conditions per profile: **idle** system, and **under concurrent video-call load** when authorized and available (a real call, or a documented simulation such as video playback plus a fixed synthetic CPU load). A simulated load must be described precisely and labeled as simulated.

Record per run: CPU model, RAM, Windows build, power mode, audio device, model version, runtime version, thread configuration, language, sample ID, normalization version, and all timing and resource measurements.

Fix before runs: power mode (document it; use the same on every candidate), thread count (run a documented default and one fixed value), background applications closed, and the same warm-up.

### 6.2 Stability test (planned, not executed)

A continuous 90-minute run per candidate and profile that loops the corpus with realistic pauses. Record crashes, errors, latency drift, CPU and RAM over time. Proposed acceptance criteria, to be fixed before the run: no crash, no unrecoverable stall, and steady RAM growth between minute 15 and minute 90 of at most 5%.

None of these hardware tests has been performed.

## 7. Targets (aspirational, not achieved)

| Target | Scope |
|---|---|
| WER ≤ 10% | STT, parts A and B, per language |
| Critical-term recall ≥ 90% | STT, per language |
| p95 finalization latency < 1 s after segment completion | STT-only |
| End-to-end median latency ≤ 3 s from end of question to first useful AI suggestion | **Future F3 integrated test; not an STT result** |

Reporting: for each candidate and profile, state `pass`, `fail` or `insufficient_data` per target, language and corpus part, with the sample counts and confidence intervals. Part C and the robustness results are reported next to them; their acceptance thresholds are an engineering decision recorded before runs.

An **engineering decision** is required (record it in the decision ADR) when: a candidate passes in one language only; it passes on P-16 but not on P-8; differences between candidates fall within the confidence intervals; a candidate fails on licensing or Windows feasibility; or a target proves unrealistic.

## 8. Reproducibility and valid comparison

1. **Select samples** (3.2) and freeze the manifest with hashes.
2. **Prepare references** (3.2) and freeze the critical-term list.
3. **Version candidates:** exact model and runtime versions, source and checksum of every model file, recorded in the results.
4. **Collect measurements** with the same harness, clock and sampling rates for every candidate.
5. **Compare fairly:** same samples, same normalization version, same hardware and power mode, same thread configuration, same warm-up.
6. **Missing data:** leave the value empty and set the row `status`: `measured`, `not_supported`, `not_applicable`, `not_run` or `failed`. Never write 0 for missing data.
7. **Detect invalid comparisons** and exclude them from the decision: different manifest hashes or sample sets, different `norm-v1` versions, different power mode or thread settings, thermal throttling, an unrecorded runtime version, offline-only candidates compared with streaming ones on latency without the chunking noted.
8. **Record the decision** in a later ADR with the evidence rows, the engineering decisions of section 7 and any invalidated comparisons.

Harness code, models and audio are not part of this activity; none is added by F0-07.

## 9. Status and limitations

- No corpus, model, measurement or hardware test exists. All results templates are empty.
- Candidate facts (versions, languages, licenses, Windows feasibility, interfaces) are unverified.
- Proposed levels and thresholds marked as proposals must be fixed before the first run.
- The `csp: null` issue in [SECURITY.md](SECURITY.md) is unrelated to this protocol but remains release-blocking.
