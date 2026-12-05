---
name: sdd
description: Start a spec-driven change. Use when the user wants to agree on a plan before any code changes. Writes SPEC.md and waits for the user's approval.
argument-hint: <task>
---
# Spec-driven change: specify

Task: $ARGUMENTS

1. Read the code the task touches. Change nothing except SPEC.md.
2. Write SPEC.md in the project root with:
   - **Goal**: one or two sentences.
   - **Scope**: what changes, and what explicitly does not.
   - **Acceptance criteria**: a numbered list; each one checkable.
   - A fenced block tagged `verify` holding one shell command that exits 0 only when the criteria hold, for example the test command.
3. Give the user a short summary and ask them to approve it with /sdd-aprobar or cancel with /sdd-cancelar.

Do not start building until the user runs /sdd-aprobar.
