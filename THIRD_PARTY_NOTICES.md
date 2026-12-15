# Third-party notices

Vozvi Desktop's source is licensed under [GPL-3.0-only](LICENSE). The components below retain their own licenses. The versioned source and dependency snapshots are in [pnpm-lock.yaml](pnpm-lock.yaml) and [Cargo.lock](src-tauri/Cargo.lock).

| Component | License or notice |
| --- | --- |
| Geist and Geist Mono fonts under `src/assets/fonts` and `docs/design/fonts` | [SIL Open Font License 1.1 and copyright notice](docs/design/fonts/LICENSE-Geist-OFL.txt) |
| React and React DOM | [MIT](https://github.com/facebook/react/blob/main/LICENSE) |
| fflate | [MIT](https://github.com/101arrowz/fflate/blob/master/LICENSE) |
| Mozilla PDF.js (`pdfjs-dist`) | [Apache-2.0](https://github.com/mozilla/pdf.js/blob/master/LICENSE) |
| Tauri and Tauri JavaScript API | [MIT or Apache-2.0](https://github.com/tauri-apps/tauri) |
| whisper-rs and whisper-rs-sys | [Unlicense](https://codeberg.org/tazz4843/whisper-rs) |
| whisper.cpp and GGML code built through whisper-rs-sys | [MIT](https://github.com/ggml-org/whisper.cpp/blob/master/LICENSE) |
| rubato | [MIT or Apache-2.0](https://github.com/HEnquist/rubato) |
| Windows API bindings | [MIT or Apache-2.0](https://github.com/microsoft/windows-rs) |

The Rust Windows dependency graph includes MPL-2.0 crates. Consult the notices and source for [cssparser](https://crates.io/crates/cssparser), [cssparser-macros](https://crates.io/crates/cssparser-macros), [dtoa-short](https://crates.io/crates/dtoa-short), [option-ext](https://crates.io/crates/option-ext) and [selectors](https://crates.io/crates/selectors). See the [Mozilla license guide](https://www.mozilla.org/en-US/MPL/2.0/FAQ/) for how to pass those notices and source on to recipients.

The Windows SDK and WebView2 Runtime are external prerequisites. Optional Vulkan and CUDA stacks have their own terms. The repository does not ship them.

Speech weights are obtained separately. See the [whisper.cpp model catalog](https://github.com/ggml-org/whisper.cpp/tree/master/models) and [Silero VAD](https://github.com/snakers4/silero-vad/blob/master/LICENSE). [models.json](scripts/dev/models.json) lists the expected SHA-256 digests. Verify upstream provenance and redistribution terms for the exact weight files before shipping any model.

Before distributing a compiled build, review the resolved Windows dependency graph and the native code it embeds. Preserve upstream license text and required notices with the binaries, and meet the corresponding source obligations in [GPLv3](LICENSE). The table is a source inventory for major dependencies and checked-in assets.
