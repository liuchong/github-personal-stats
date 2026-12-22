# Current State

## Date

2026-12-22

## Project State

Scheduled collection runs the collector as its own process, and the panel reads the published record. Cursor, Codex, Claude Code, Pi, OpenCode and Antigravity provide activity data. The agent readers now count completed file changes by language and model, including deletions where the source reports them. Resume caches preserve line facts alongside time and tokens. Recent breakdowns display the dates of their own evidence.

## Active Task

Count verified source edits and rank eligible activity languages, aggregating the remainder.

## Constraints

- Do not write private reference names, paths, URLs, or copied text into repository files.
- Keep business code free of explanatory comments.
- Keep each committed stage independently buildable and reviewable.
