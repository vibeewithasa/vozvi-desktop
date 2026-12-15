# Publication readiness

Vozvi Desktop is a public GPLv3 Windows development preview. This checklist covers source alignment and the work required before distributing a binary.

## Source and collaboration

- [x] GPLv3 license text and package metadata.
- [x] Contribution guide, issue and PR templates, code of conduct, and private vulnerability reporting.
- [x] Publication review for the local source changes and the public Git history. The public RSA signing fixture is used by OAuth tests.
- [x] Initial dependency license inventory and audit of the Windows lockfiles. See [third-party notices](../THIRD_PARTY_NOTICES.md).
- [ ] Verify the exact PR revision with Windows Actions and review the diff before the maintainer approves a history-preserving merge.
- [ ] Verify the resulting main revision and push CI after merge.

## Before distributing a binary

- Review the resolved dependency graph, including native code, and preserve all necessary notices and corresponding source. Record origin and terms for weights if any are distributed.
- Re-run dependency advisories. The Windows audit still reports [crypto-bigint](https://rustsec.org/advisories/RUSTSEC-2026-0387.html), [curve25519-dalek](https://rustsec.org/advisories/RUSTSEC-2026-0620.html) and [rsa](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) in the JWT dependency graph. Production JWT handling accepts RS256 and verifies public-key signatures. Private-key signing is confined to the test fixture. Review these production call paths and available upstream updates before shipping an executable.
- Run the authorized audio-device test matrix and an independent clean Windows CPU build. Validate Vulkan separately, including its driver and SDK requirements.
- Exercise allowed provider flows with synthetic data, including cancellation and failure. Check the provider terms, privacy copy and account eligibility before offering a public build.
- Verify keyboard operation, screen-reader announcements, display scaling, data retention and deletion.
- Obtain maintainer approval before publishing an executable.

## Maintainer program

Use the [current Codex for Open Source program](https://developers.openai.com/community/codex-for-oss) and [application](https://openai.com/form/codex-for-oss/). Use the public repository URL and factual evidence of maintainership and project activity.
