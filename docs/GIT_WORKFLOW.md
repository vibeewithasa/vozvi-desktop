# Git workflow and repository safety

This repository is private on GitHub Free. GitHub Free does **not** offer enforceable branch protection or rulesets for private repositories (the API returns HTTP 403 "Upgrade to GitHub Pro or make this repository public"). Nothing below is enforced by GitHub, and we do not plan to upgrade or change visibility. The safety of `main` depends on following this procedure.

## What enforces what

| Layer | Controls | Strength |
|---|---|---|
| A. GitHub-enforced | Repository permissions; the token and Actions settings (workflow `contents: read`); private visibility | Real, but there is no rule that forces PRs or green CI before a merge |
| B. Local machine | Optional versioned `pre-push` hook (below); `.gitignore`; `.gitattributes` | Convenience only. Bypassed by `git push --no-verify`, by not enabling it, or by another clone |
| C. Procedure and agent instructions | This document and `AGENTS.md` | Only as strong as the people and agents who follow it |

An authorized repository administrator can bypass every procedural control. CI results are informational: GitHub will not stop a merge with failing checks on this plan.

## Policy

1. No routine development on `main`. Start each activity from a freshly fetched, verified `origin/main` on a focused branch (`feat/...`, `fix/...`, `docs/...`, `chore/...`).
2. Commit real changes with meaningful English messages. Do not commit generated files, secrets or local agent state.
3. Push only to your own feature branch. Never push to `main`.
4. One pull request per logical change. Keep it a **draft** while work is in progress.
5. Before integration: review the full diff against the intended base, and confirm CI passed on the **exact current head SHA** of the PR.
6. Merging needs explicit human approval. Merge only after re-checking that the PR head SHA equals the reviewed SHA (`gh pr merge --merge --match-head-commit <sha>`).
7. Preferred method: merge commits, which preserve history. Do not squash or rebase unless separately agreed.
8. No force-push, history rewriting, `reset --hard`, destructive `clean` or branch deletion without explicit authorization.
9. Merging must never deploy as a side effect. No workflow here deploys.
10. After the merge, verify the push-to-`main` CI run and the resulting `main` SHA.

### Controlled exception

A maintenance operation that breaks these rules (for example removing an accidentally committed secret from history) needs: a written reason, explicit approval from the repository owner for that specific operation, a backup branch or tag first, and a note in the related PR or issue. Credentials found in history must be revoked or rotated before any history work. No exception is authorized by this document.

## Optional local safeguard: block pushes to `main`

`scripts/git-hooks/pre-push` refuses any push whose remote ref is `refs/heads/main`. It is plain shell, has no dependencies and changes nothing until you enable it for this clone.

Enable (local config only, nothing global is touched):

```powershell
git config --local core.hooksPath scripts/git-hooks
```

Check and disable:

```powershell
git config --local --get core.hooksPath
git config --local --unset core.hooksPath
```

If you already use another `core.hooksPath` or have your own hooks, do not enable this; run the manual checks below instead. Feature-branch pushes are unaffected. This is **not** server-side protection.

## Manual checks before every push

```powershell
git branch --show-current          # must not be main
git status --short                 # nothing unexpected
git diff --cached --name-only      # only intended files
```

## Pre-commit secret review checklist

1. `git diff --cached --name-only`: no `.env*`, key, certificate, database, local-settings or build-output files.
2. Scan the staged diff for credentials without printing them back: `git diff --cached | Select-String -Pattern 'BEGIN [A-Z ]*PRIVATE KEY','gh[pousr]_[A-Za-z0-9]{20,}','AKIA[0-9A-Z]{16}','sk-[A-Za-z0-9]{20,}' -Quiet` (a `True` result needs inspection).
3. Check connection strings, passwords and tokens in config and tests. Use placeholders.
4. Confirm new ignore needs with `git check-ignore -v <path>`.
5. If a real credential was ever committed or pushed, treat it as compromised: revoke or rotate it first, then discuss history cleanup under the controlled exception above.

A passing scan does not prove the repository is free of secrets.

## Related

- [AGENTS.md](../AGENTS.md)
- [SECURITY.md](SECURITY.md) and [TESTING.md](TESTING.md)
- Sibling repository: [vozvi-api](https://github.com/vibeewithasa/vozvi-api) (same workflow)
