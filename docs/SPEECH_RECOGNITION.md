# Speech recognition and end of question

Everything here runs on this computer. No audio or document leaves it.

## How an intervention becomes a question

`src-tauri/src/turns.rs` accumulates the captured audio of one intervention.

| State | Meaning |
|---|---|
| Idle | No speech. Steady background noise stays here: speech must stand above the quietest recent audio. |
| Speech detected / Accumulating | At least 100 ms of consecutive speech. Audio keeps accumulating. |
| Pending completion | 600 ms of silence: the whole intervention so far is transcribed. Speech resumed now continues it. |
| Completed | The silence window elapsed. One intervention is at most one question. |
| Cancelled | Capture paused or ended. Heard words stay visible but are never sent automatically. |

Silence windows (**Settings → End of question**): Fast 1.1 s, Balanced 1.8 s (default), Patient 2.8 s. A sentence that visibly ends in a connector or comma waits 1.5 s longer. Interventions are cut at 60 s; audio beyond 25 s keeps its text and starts a new buffer.

Automatic sending is off unless enabled in the session or in **Settings**, only sends finished interventions of the current capture segment, and switches itself off after a quota rejection. **Join with previous question** merges a continuation that arrived after the question closed.

## Voice detection

`src-tauri/src/vad.rs` runs the Silero v5.1.2 voice model (MIT, `ggml-silero-v5.1.2.bin`, 885 KB, from the official `ggml-org/whisper-vad` release, SHA-256 `29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf`) through whisper.cpp. Place it in the models folder ([search order](STORAGE.md#where-the-application-finds-models)). Without it, or with **Settings → Tell voice from noise with a model** off, the previous loudness test is used.

The model only labels audio as voice or not, in 200 ms batches over the last second. The turn detector still decides when an intervention ends: the silence windows, the 600 ms re-transcription and the unfinished-sentence extension are unchanged, and the 300 ms pre-roll and 1 s tail around speech still keep the first and last words. Sensitivity (Low, Normal, High) sets the speech probability that counts as voice (0.65, 0.5, 0.35).

Turn scenarios (same 21 scenarios, Base, `stt_endpointing`): music and steady noise opened no turn with either detector. Noise whose volume swings made the loudness test open a turn and transcribe it as "WebSockets.js, Node.js, Node.js…" in every mode; the voice model opened none. In Balanced and Patient every pause scenario gives the same turns and decodes as before, except that the 500 ms pause now decodes twice (the voice model sees the pause start earlier). In Fast, where the window is 1.1 s, the 1 s pause and the 2.5 s unfinished pause now split into two interventions, because the voice model marks the silence about 100–200 ms earlier than the loudness test did; use Balanced for those.

## Transcript clean-up

`src-tauri/src/normalize.rs` rewrites the recognizer's text conservatively: known terms get their usual spelling ("nestJS" → NestJS, "APIrest" or "API rest" → API REST, "FullStack" → Full Stack, "type script" → TypeScript, "jWT" → JWT), together with the technical terms of the session vocabulary that have capitals, dots or digits. It also fixes spacing before punctuation, doubled commas and a lowercase first letter. It does not correct words: "exploración" stays "exploración", "apierrest" stays as heard, plain words such as "react" or "go" are never changed, and words are only joined inside one clause. The unmodified text is kept (`original`) next to the cleaned one (`text`) on every transcript.

Measured on the corpus (see below), the clean-up lowered WER for every configuration and made no clip worse.

## Question extraction

`extractQuestion` (`src/assistant/assistant.ts`) is what automatic sending submits. It drops leading clauses made only of lead-in words ("Perfecto, voy contigo.", "Primera pregunta:", "Vale, aquí va otra.", "Entendido, solo la pregunta.", "Alright, here's the next one.") when the question follows, and keeps everything else: a clause with any other word is context ("Trabajamos con NestJS. ¿Cómo renovarías los tokens?"), compound questions stay whole and imperatives ("Cuéntame…", "Explícame…", "Tell me about…") are recognised. The transcript list shows the full text; the editable candidate and the request carry the extracted question.

## Decoding

Whisper multilingual, beam size 5, spoken language fixed, no context carried between interventions. The initial prompt lists vocabulary from the glossary and, when allowed, the profile and job technologies and names or acronyms in enabled documents. It biases recognition only. Whisper keeps about 224 prompt tokens, so the glossary goes last. The Settings view lists the models installed next to the program, shows what the session really loaded (model, backend, voice detection) and never reports a graphics card unless the engine's own log says it took the model; the backend is read from that log at load time.

## Measurements (2026-12-11, Ryzen 7 7800X3D, CPU only)

Corpus and references: `scripts/audio-validation/stt-corpus.json` (28 clips: the earlier 18, kept as regression, plus the three reported questions as written and with phonetic spellings, music and variable noise), references fixed before any run. Audio is synthetic Windows speech (es-MX and en-US voices), not a person: the numbers compare configurations, they are not accuracy on real voices. WER and critical terms (96 in total) are shown on the raw recognizer output and after clean-up; "reported" is the six clips of the reported questions. Latency is one decode of one clip, after a warm-up decode; load is the cold model load.

| Configuration | WER raw → clean | Reported raw → clean | Terms | S/D/I | decode p50 / p95 | Real-time factor | Peak RAM |
|---|---|---|---|---|---|---|---|
| Base, no vocabulary | 20.6% → 17.6% | 16.7% → 12.5% | 63/96 | 65/4/14 | 748 / 794 ms | 0.09 | 405 MiB |
| Base, 6-term list | 12.7% → 10.7% | 14.1% → 9.9% | 80/96 | 46/4/1 | 708 / 901 ms | 0.09 | 412 MiB |
| Base, sentence prompt | 13.2% → 10.9% | 12.0% → 8.9% | 82/96 | 43/5/5 | 745 / 926 ms | 0.10 | 420 MiB |
| **Base, 14-term list** | 12.2% → 10.2% | 13.0% → 8.9% | 81/96 | 42/5/2 | 749 / 816 ms | 0.09 | 435 MiB |
| Small q5_1, 14-term list | 5.7% → 5.2% | 5.2% → 4.2% | 90/96 | 20/2/1 | 2806 / 3225 ms | 0.36 | 650 MiB |
| Small f16, 14-term list | 6.0% → 4.5% | 5.7% → 2.6% | 92/96 | 17/4/3 | 2339 / 2742 ms | 0.30 | 933 MiB |
| Medium q5_0, 14-term list | 2.2% → 2.2% | 1.6% → 1.6% | 94/96 | 5/1/3 | 8088 / 9620 ms | 1.05 | 1350 MiB |
| Large v3 Turbo q5_0, 14-term list | 1.7% → 0.7% | 3.1% → 1.0% | 95/96 | 5/2/0 | 11502 / 11909 ms | 1.48 | 1071 MiB |

On the CPU alone only Base and Small keep up with the speech (real-time factor below 1); Medium and Large v3 Turbo are the most accurate but need the graphics card to be usable: see "Graphics card" for the same clips on the RTX 4070 SUPER.

The reported questions with Large v3 Turbo q5_0 and clean-up: "Perfecto, voy contigo. Primera pregunta, cuéntame de tu experiencia como Full Stack, qué proyectos has hecho, qué tecnologías usaste y cuáles fueron tus responsabilidades principales." and "…implementarías en una API REST con NestJS y JWT?". With Base the same text arrives as "muy contigo", "tecnología susaste", "ranienta sus harías" in the original report; Base on this synthetic voice still mangles some of those words.

## Graphics card

Verified on an NVIDIA GeForce RTX 4070 SUPER (12 GB, driver 610.88) through Vulkan 1.4. Whisper is built with `whisper-rs --features vulkan`; the build needs the Vulkan headers, `vulkan-1.lib` and the `glslc` shader compiler, none of which is installed system-wide, so they were assembled in `C:\Projects\Vozvi\toolchain\sdk` (outside any build folder, so a clean never removes them) (headers from KhronosGroup/Vulkan-Headers, `glslc` built from google/shaderc, an import library generated from the system `vulkan-1.dll`). Two details of this machine matter: the shaders need a short target path (`CARGO_TARGET_DIR=C:\Projects\Vozvi\gt`, otherwise a nested CMake step exceeds the Windows path limit; both variants now share it) and the current shaderc optimizer rejects the `set_rows_*_rte` shaders, so `glslc.exe` in that folder is a 40-line wrapper that retries without `-O` (`glslc-wrapper.cpp`).

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\vozvi.ps1 build -Variant vulkan -Publish
```

The CPU build is `vozvi.ps1 build -Variant cpu -Publish` (it still needs `libclang` and CMake, both found by the script; see [Storage](STORAGE.md)). The Vulkan executable imports the system `vulkan-1.dll`, so it only starts on a machine that has a Vulkan driver; keep the CPU executable for others.

**What proves the card is used.** The engine's own log is read when a model loads: only the line `whisper_model_load: Vulkan0 total size = … MB` (weights placed on the card) makes the Settings view say "Graphics card (Vulkan)"; finding devices does not. In the benchmark the same run shows the process taking CPU 14 s instead of 2081 s for the same 28 clips, the card at 100% and +1.1 GB of video memory for Turbo (+2.4 GB for Large v3). In the release application, `nvidia-smi` sampled during the validation run went from 2.5 GB to 5.0 GB used and up to 82–100% utilisation, and `speech_engine` reported `ggml-large-v3-q5_0.bin` on `vulkan`.

**Fallback.** If the card cannot load the model it is loaded on the CPU (backend reported as CPU); with **Processing → CPU only** the Vulkan build runs on the CPU as well (Base, same clips: 947 ms p50, backend `cpu`). With no model chosen, a graphics build loads the first of Large v3 q5_0, Large v3 Turbo q5_0 and Base that is installed beside the program and ends up on the card; a large model that landed on the CPU is skipped for the next, down to Base, because it would be slower than the speech. A model chosen explicitly is always honoured. The first decode on a card compiles shaders, so a loaded model decodes once on silence before listening starts.

GPU measurements (same 28 clips, same references, Vulkan, decode of one clip after the warm-up):

| Configuration | WER raw → clean | Reported raw → clean | Terms | S/D/I | decode p50 / p95 | Real-time factor | Video memory | Load (cold) |
|---|---|---|---|---|---|---|---|---|
| Base, 14-term list | 12.2% → 10.2% | 12.5% → 8.3% | 81/96 | 42/5/2 | 183 / 209 ms | 0.02 | +470 MiB | 696 ms |
| Small q5_1 | 6.0% → 5.0% | 5.7% → 3.6% | 92/96 | 20/4/0 | 245 / 364 ms | 0.03 | +714 MiB | 933 ms |
| Small f16 | 4.0% → 3.5% | 4.7% → 3.6% | 92/96 | 13/2/1 | 273 / 354 ms | 0.03 | +1054 MiB | 790 ms |
| Medium q5_0 | 2.5% → 2.5% | 1.6% → 1.6% | 93/96 | 6/1/3 | 423 / 637 ms | 0.06 | +1468 MiB | 975 ms |
| Large v3 Turbo q5_0, no vocabulary | 6.0% → 5.0% | 4.7% → 2.6% | 85/96 | 15/2/7 | 302 / 378 ms | 0.04 | +1167 MiB | 912 ms |
| Large v3 Turbo q5_0, 6 terms | 3.2% → 2.2% | 3.1% → 1.0% | 90/96 | 10/2/1 | 328 / 413 ms | 0.04 | +1292 MiB | 839 ms |
| Large v3 Turbo q5_0, sentence prompt | 3.2% → 2.7% | 2.1% → 1.0% | 90/96 | 10/1/2 | 307 / 376 ms | 0.04 | +1118 MiB | 813 ms |
| Large v3 Turbo q5_0, 14 terms | 1.7% → 0.7% | 3.1% → 1.0% | 95/96 | 5/2/0 | 293 / 365 ms | 0.04 | +1148 MiB | 770 ms |
| Large v3 Turbo q8_0, 14 terms | 2.0% → 1.0% | 3.1% → 1.0% | 94/96 | 6/2/0 | 315 / 400 ms | 0.04 | +1474 MiB | 1090 ms |
| **Large v3 q5_0, 14 terms** | 0.5% → 0.5% | 1.0% → 1.0% | 96/96 | 2/0/0 | 627 / 861 ms | 0.08 | +2357 MiB | 1301 ms |

Large v3 q5_0 heard all 96 critical terms and the four reported questions word for word ("…como full stack…", "…una API REST con NestJS y JWT?", "…una consulta en PostgreSQL…", "…la expiración y renovación de tokens?"); the clean-up only adds "Full Stack". It costs about 0.6 s per decode and 2.4 GB of video memory, which fits comfortably, so it is the default of a graphics build. A longer vocabulary list helps every model (Turbo: 6.0% without, 3.2% with 6 terms, 1.7% with 14); the sentence-style prompt did no better than the plain list. Every Whisper model, silence and music included, invents text over pure silence ("¡Gracias por ver el video!"); that never reaches the question because the turn detector does not start a turn on silence (see Voice detection).

Turn scenarios with Large v3 q5_0 on the card and the voice model (21 scenarios): Balanced and Patient end with exactly the expected number of interventions in all 21, including the 1 s and 1.5 s mid-question pauses, music, steady noise and noise with changing volume, with a finished question reported 1.8 s (Balanced) after the last word. The loudness test alone failed the changing-volume noise in every mode. Fast splits the 1 s pause, the 2.5 s unfinished pause and the reported intro+question clips (window of 1.1 s).

## Long interventions

Every pause transcribes the whole buffer of the open intervention (at most 25 s; beyond that the text so far is kept and a new buffer starts). Whisper always encodes a padded 30 s window, so the cost grows little with the length (`stt_scaling`, release, one decode):

| Buffer | Base | Small q5_1 |
|---|---|---|
| 5 s | 0.7–1.5 s | 2.8–3.9 s |
| 15 s | 1.0–1.5 s | 3.2 s |
| 25 s | 1.1–1.7 s | 3.8 s |
| 30 s (two windows, never reached) | 1.0–1.1 s | 6.1–6.3 s |

On the card Large v3 q5_0 takes 0.48 s at 5 s, 1.0–1.1 s at 10–15 s and 1.5 s at 25 s (Turbo 0.25, 0.4 and 0.55 s). A 60 s intervention costs at most three of these buffers and never more than the 25 s figure per pause. Incremental processing of stable fragments was therefore not built: it would add overlap handling and duplicate risk to save little, and it is cheaper still on the graphics card. Revisit it if a model with a real-time factor above 1 is used on the CPU.

## Invented text over silence ("¡Gracias por ver el video!")

Whisper was trained on captioned video, so over silence or noise it can answer with a video outro. The `stt_signals` experiment (`cargo test --release --lib stt_signals -- --ignored --nocapture`, Base, CPU, synthetic audio) printed the signals available per segment:

| Input | no_speech | mean token p | min token p | Text |
|---|---|---|---|---|
| 5 s silence | 0.000 | 0.994 | 0.982 | [Música] |
| noise 0.05 / 0.3 | 0.000 | 0.935 / 0.873 | 0.83 / 0.65 | [Música] |
| 440 Hz tone | 0.000 | 0.762 | 0.496 | [música] |
| real technical speech (JWT, NestJS, refresh tokens) | 0.000 | 0.50–0.84 | 0.02–0.17 | the question, with mangled terms |

Findings:
- `no_speech_probability()` reads 0.000 in this configuration (beam search, `no_context`), including on silence, so the `> 0.72` guard never fires here. It was left alone, not relied on.
- The invented text is at least as confident as real speech: silence scores 0.98+ while correct technical speech has token probabilities as low as 0.02. **No confidence threshold separates them**, and any such threshold would drop real questions with technical terms. None was added.
- Silence and noise on this build produced only bracketed tags ("[Música]"), which `Model::decode` already discards. The exact outro phrase was **not reproduced** with synthetic audio; the cause is plausible (training data) but unverified on real rooms.
- The silence the application sends is already gated: the turn detector does not open a turn on silence, and the voice model (Silero) is used where installed.

### Evaluation with Large v3 q5_0 on Vulkan (P-LOCAL-10B) and decision: the filter was removed

A phrase filter (closed list of outro captions, clip RMS < 0.004) was added in P-LOCAL-10. It was re-evaluated with the main model, Whisper Large v3 q5_0 on Vulkan, using `stt_outro_eval` (`outro-clips.ps1` renders the spoken caption and two plain-conversation clips in Spanish and English with the Windows voices; the technical and "reported question" clips come from `stt-corpus.ps1`). Every clip was decoded raw at gains 1, 0.1, 0.03 and 0.01 (RMS about 0.09 down to 0.0009, i.e. normal speech down to roughly 40 dB quieter). Raw output is in `evidence\long-session\outro-eval-large-v3-vulkan.txt`.

| Input | What Large v3 returned |
|---|---|
| 5 s silence | "Gracias." (not on the list) |
| noise at RMS 0.003 | "Gracias." (not on the list) |
| noise at RMS 0.012 and 0.029 | "Gracias por ver el video." (above the 0.004 threshold, so never filtered) |
| the outro caption actually spoken, ES and EN, RMS 0.09 and 0.009 | the caption (kept) |
| the same spoken caption at RMS 0.003 and 0.001 | the caption, **dropped by the filter** (4 of 4) |
| plain conversation, technical speech and the four reported questions, ES and EN, every gain | always complete text, never dropped (0 of 28 decodes) |

Result: in this evaluation the filter fired only on real speech (four false positives) and never on an invented caption, because the inventions came out either off the list ("Gracias.") or above the volume threshold. Confidence signals cannot replace it (see above) and extending the list was ruled out, so the filter was **removed** (`is_outro_boilerplate`, `QUIET_CLIP_RMS` and the phrase list are gone). What still protects the user: the turn detector and Silero do not open a turn on silence, and the Intent Engine never treats these captions as a request (`video_outro_captions_invented_over_silence_are_never_requests`, in all three modes). An invented caption can still appear in the transcript; it is never answered and never auto-sent. Limits: synthetic voices, not recordings of people; the real-room origin of the invention is still unverified.

## Known limits

- On the synthetic voice Base hears "exploración" for "expiración" and often mangles "tokens"; Small and larger models get "expiración" right.
- A vocabulary term can replace an unclear word: one run heard "Node.js" where "tokens" was said. Review questions before sending, or add the missing word to the glossary.
- With the voice model, Fast mode may split a 1 s pause; with the loudness test, music or changing noise can hold an intervention open.
- The corpus is synthetic speech; real voices, accents and rooms are not covered.

## Reproduce

In a shell that can build the application:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/audio-validation/stt-corpus.ps1
```

```powershell
python scripts/audio-validation/stt-bench.py [configuration-prefix ...]
```

```powershell
$env:VOZVI_STT_CORPUS="$PWD/src-tauri/target/stt-corpus"; $env:VOZVI_STT_MODEL="C:\Projects\Vozvi\dist-local\models\ggml-base.bin"; powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\vozvi.ps1 cargo -CargoArgs "test --release --locked --lib stt_scaling -- --ignored --nocapture"
```

```powershell
$env:VOZVI_STT_CORPUS="$PWD/src-tauri/target/stt-corpus"; $env:VOZVI_STT_MODEL="C:\Projects\Vozvi\dist-local\models\ggml-base.bin"; powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\vozvi.ps1 cargo -CargoArgs "test --release --locked --lib stt_endpointing -- --ignored --nocapture"
```

Add `$env:VOZVI_STT_VAD="0.5"; $env:VOZVI_STT_VAD_MODEL="…/ggml-silero-v5.1.2.bin"` to run the same scenarios with the voice model.
