# AGENTS.md

Instructions for AI coding agents and contributors working in this repository.

## Language

- All engineering content is written in English: code, identifiers, comments, tests, documentation, commit messages, PR and issue text, logs and developer-facing errors.
- Exceptions: Spanish user-facing localization resources, brand names (Vozvi) and external identifiers. Never rewrite historical commits.
- User-facing strings are localized (English and Spanish) in `src/i18n/translations.ts`; never hard-code them in components. Keys and identifiers stay in English.
- The interface language is independent of the future interview transcription language.

## Workflow

- Do not commit directly to `main`. Work on a feature branch.
- No force-push, history rewriting, `reset --hard` or destructive clean.
- Run the project checks (see README) before every commit; do not disable checks to hide failures.
- Never commit secrets, `.env` files, local agent settings or generated artifacts (build output, dependencies).
- Respect the approved architecture and the current phase scope; do not add features, services or abstractions that were not requested.
- Follow [docs/GIT_WORKFLOW.md](docs/GIT_WORKFLOW.md) for branches, pull requests, merges and the secret-review checklist. GitHub Free cannot enforce these rules, so they are procedural.
