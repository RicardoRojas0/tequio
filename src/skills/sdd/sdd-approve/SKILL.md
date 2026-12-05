---
name: sdd-approve
description: Approve SPEC.md and build it. Only the user runs this.
disable-model-invocation: true
---
# Spec-driven change: build

The user approved SPEC.md. Build it now:

1. Implement what SPEC.md describes, and nothing else. If the spec turns out to be wrong, stop and tell the user instead of editing it: changing SPEC.md withdraws the approval.
2. Keep the changes small and run the verify command from SPEC.md.
3. Finish only when the verify command passes. Report what changed and the command's result.
