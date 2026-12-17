# Current State

## Date

2026-12-17

## Project State

Scheduled collection runs the collector as its own process, and that process exits. The panel reads the published record. In addition to Cursor, Codex, and Claude Code, the collector now supports Pi, OpenCode, and Antigravity (`agy`), supports `--since <YYYY-MM-DD>`, deduplicates Codex repeated `total_token_usage` snapshots and Claude streaming `message.id` entries, and uses per-source resume caches under `<state>/resume/<source>`.

## Active Task

Local collector audit and reader expansion completed and verified.

## Constraints

- Do not write private reference names, paths, URLs, or copied text into repository files.
- Keep business code free of explanatory comments.
- Keep each committed stage independently buildable and reviewable.
