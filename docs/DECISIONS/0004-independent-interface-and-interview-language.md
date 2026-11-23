# 0004. Independent interface localization and interview language

Status: Accepted. Interface localization is implemented; interview language is not.

## Context

The product must work in English and Spanish from the first launch. A user may use the interface in one language while interviews are conducted in the other.

## Decision

Keep two separate preferences.

1. **Interface locale** (`en` or `es`): chosen on first launch, stored only in WebView `localStorage` under `vozvi.ui.locale`, changeable at runtime, with English as fallback. Strings live in `src/i18n/translations.ts`; keys and identifiers stay in English.
2. **Interview transcription language** (Spanish or English): a future per-interview setting that selects the STT language. It is never inferred from the interface locale and never changes it.

Repository engineering content is English-only; Spanish is allowed for user-facing localization resources (see `AGENTS.md`).

## Consequences

- No SQLite or other storage service is needed for the locale preference.
- The temporary language control on the main screen is replaced by the Settings screen later.
- The API must not vary its wire contracts by the desktop interface language.
- Adding a third interface language requires a new `Locale` entry and a complete translation set (a compile-time check enforces completeness).
