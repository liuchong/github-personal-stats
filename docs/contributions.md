# Project contributions

Use the contributions card to compare a single account across repositories. The
SVG shows the largest rows for the selected measure. The optional JSON file
includes all visible rows and dates and numbers for issues, merged PRs and PRs
reviewed. Use the repository name and number to find the original record.

```sh
cargo run -p github-personal-stats -- generate --card contributions \
  --user octo --year 2025 --sort merged --limit 12 \
  --output profile/contributions.svg --json profile/projects.json
```

Set `GITHUB_TOKEN` in the environment. Leave out `--year` for this UTC year.
Public is the default, even with a token that sees private projects. Choose
`commits`, `merged`, `reviews`, `issues`, `months` or `stars` for `--sort`.
The default limit is 10 (range 1–100). Use `--theme dark` for a dark background.
The card sizes itself to the selected rows. Existing dashboard settings are
independent of this card.

A merged PR belongs to the target repository and the year it was merged.
Reviews count distinct PRs. Commits use GitHub's daily contribution counts.
Active months count distinct months with observed activity. Stars and forks
are current at collection time. They describe the project, not individual
merit. The collector queries calendar months, requests up to 100 commit
repositories per month and follows cursors for issues, reviews and merged PRs.
The `partial` flag and SVG warning indicate detected truncation, including
search results beyond 1,000 or the 20-page monthly guard. Visibility and
GitHub attribution rules still apply. Failed requests stop generation.

For offline reproduction, add
`--fixture crates/cli/tests/integration_test/window.json` to the example.
This fixture is an array of synthetic GraphQL data pages. Do not store live
responses as fixtures. To serve a saved public report set `STATS_PUBLIC_REPORT`
to its JSON path in the server environment and request `/api/contributions`
with optional `sort`, `limit`, `theme` or `format=json` query parameters.
The request cannot select a file, credential or private account.

## Owner-only analytics

Use a user credential for the target account restricted to approved repositories
and read access to the relevant issues, PRs and commits. A workflow's built-in
token does not grant account-wide private access. Both modes below filter out
public and internal repositories and require an explicit output file.

```sh
github-personal-stats generate --card contributions --user octo \
  --private summary --output "$HOME/private-summary.svg"
github-personal-stats generate --card contributions --user octo \
  --private aliases --output "$HOME/private-projects.svg"
```

For aliases, supply a high-entropy secret of at least 24 bytes through
`STATS_ALIAS_KEY`. Reuse it for stable aliases across repository renames.
Changing it changes the pseudonyms. Neither mode exports raw repository IDs,
names, per-event links or dates. Counts, account login and aliases can still
be identifying. Keep these reports outside version control, public artifacts
and site builds. The public server rejects private rows.

For the Action, use `card: contributions`, `path: profile/contributions.svg`
and `options: --user octo --sort merged --json profile/projects.json` with a
binary that includes this card. The Action downloads a binary and does not
compile a changed source tree.
