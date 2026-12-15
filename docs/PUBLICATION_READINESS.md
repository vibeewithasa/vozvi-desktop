# Publication readiness

This checklist records remaining public-repository review and release requirements. The repository is already public; this does not approve merging the personal prototype or distributing binaries.

## Current state

- Default branch: Windows audio foundation, with known WebView CSP release blocker.
- Personal prototype: separate development branch with experimental local transcription and contextual AI assistance.
- Backend: separate, private .NET foundation; no deployed service is required for the personal prototype.
- The default branch includes GPL v3; no public installer or production readiness claim.

## Public repository review (outstanding unless verified)

- [ ] Maintainer explicitly approves the source publication scope (including all branches, tags, history and associated GitHub content).
- [ ] Review all reachable history and current files for credentials, tokens, personal context, real transcripts, model artifacts and private paths. Rotate any exposed credentials; do not assume deletion in a new commit removes historical data.
- [ ] Audit dependency, model, sample and asset licensing and redistribution conditions.
- [x] Add GPL v3 license text on the default branch.
- [ ] Confirm ownership, license scope across branches and required third-party notices.
- [ ] Review external provider authentication and API integration against applicable provider documentation and terms. Do not claim endorsement or guaranteed subscription compatibility.
- [ ] Review repository metadata, README links and any internal-only documents for public suitability.
- [ ] Configure contribution and private vulnerability reporting channels. Review branch protection, Actions permissions and spending limits.
- [ ] Verify that the published source matches its documented status and does not expose private backend material.

## Before distributing a build

- [ ] Resolve default-branch security release blockers and review prototype-specific controls.
- [ ] Validate authorized end-to-end audio, transcription, cancellation, device recovery and provider failure handling.
- [ ] Validate supported hardware, CPU and GPU modes, display scaling and accessibility.
- [ ] Document reproducible builds, model acquisition and checksums, installation and uninstall.
- [ ] Review local data retention, deletion, encrypted storage and external sharing disclosures.
- [ ] Document known limitations and supported Windows versions.
- [ ] Publish only after explicit release approval.

## Maintainer-program applications

Apply only after satisfying the actual program requirements, including public visibility and applicable open-source licensing. Report genuine maintenance activity and adoption; do not invent users, downloads, stars, contributors, releases or test outcomes. Improving documentation is useful but does not establish ecosystem adoption or guarantee acceptance.

The [official Codex for Open Source program](https://developers.openai.com/community/codex-for-oss) describes its current selection criteria.
