# Contributing to Vozvi

Vozvi is a public, early-stage open-source Windows desktop project. Contributions are welcome within the current project scope and maintainer review process.

## Where to help

- Reproduce Windows playback-device discovery or capture lifecycle defects.
- Improve test coverage for audio discontinuities, device recovery and cancellation.
- Improve English and Spanish localization, keyboard access and responsive layouts.
- Review privacy boundaries, documentation accuracy and reproducible build instructions.

Use synthetic or properly authorized samples. Do not attach real interview recordings, credentials, résumés, private transcripts or personal information.

## Development workflow

1. Read the [README](README.md), [architecture](docs/ARCHITECTURE.md), [security notes](docs/SECURITY.md) and [agent guidance](AGENTS.md).
2. Discuss scope with the maintainer. Identify the target branch and distinguish the default audio foundation from the experimental personal prototype.
3. Create a focused branch from a verified upstream revision. Follow [Git workflow](docs/GIT_WORKFLOW.md).
4. Keep changes small, use English for engineering content and add tests when behavior changes. Preserve both interface languages.
5. Run the relevant lint, typecheck, build and Rust checks from the README. Report any checks you could not run; do not claim they passed.
6. Open a draft pull request with the motivation, scope, test evidence and privacy/security implications. Merge only after maintainer approval and review of the exact head revision.

No direct pushes to main, force pushes, unrelated changes, secrets or generated builds.

## Reporting defects

Include the branch and commit, Windows version, expected behavior, actual behavior and minimal reproduction steps. Include only sanitized diagnostic information. For audio defects, describe the playback endpoint type, session state and whether a device change occurred; do not include private audio.

For sensitive security concerns, contact the maintainer privately using an established channel rather than publishing an exploitable report or sensitive evidence. See [security notes](docs/SECURITY.md).

## Responsible use

Test only with permission. Vozvi is intended for practice and authorized assistance, not to evade monitoring or assessment rules. Contributions must respect third-party provider terms and licenses.

## Licensing

The default branch includes the [GNU General Public License, version 3](LICENSE). Contributions must be compatible with that license; do not submit material you do not have permission to contribute.
