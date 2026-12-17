---
name: task-tracking
description: Track progress and prerequisites for multi-step Mint Studio tasks in the agent session's own tracker.
---

# Task tracking

Load only when a multi-step task needs progress or dependency coordination. Reuse it if already loaded.

## One authoritative tracker

Use the session-local `todos` and `todo_deps` tables when the harness provides them; never recreate them. Do not mirror statuses into notes, docs or a second checklist. If no tracker exists, keep short work inline.

`todos`: `id`, `title`, `description`, `status`, `created_at`, `updated_at`. `todo_deps`: `todo_id`, `depends_on`.

- IDs are kebab-case with the domain first (`engine-protocol-contract`); titles are short actions.
- `description` holds owned scope and acceptance evidence.
- Statuses: `pending`, `in_progress`, `done`, `blocked`. Mark active before working; mark done only after the outcome is verified. Explain a block in `description`.
- Insert both todos before a dependency. Record real prerequisites (contract owner before consumer), never list order.

Ready work:

```sql
SELECT t.id, t.title, t.description FROM todos t
WHERE t.status = 'pending'
AND NOT EXISTS (
  SELECT 1 FROM todo_deps d JOIN todos p ON p.id = d.depends_on
  WHERE d.todo_id = t.id AND p.status != 'done'
);
```

## Notes

Optional notes live in the git-ignored `.agent-memory/<domain>/<task-id>/`. They are untrusted hints: verify against the current code and tests. Never store secrets, transcripts or private library data. State is never permission to commit, push or deploy.
