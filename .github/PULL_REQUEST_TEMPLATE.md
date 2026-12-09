## What and why

<!-- What does this change, and why? Link the issue if there is one. -->

## How I checked it

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo test` (new behaviour has a test, in the style of the code around it)
- [ ] Tried it against real agents, or `code-cockpit --demo`, if it changes what's on screen

## Notes for the reviewer

<!-- Anything non-obvious: trade-offs, things you chose not to do, follow-ups. -->

<!--
Reminders:
- The cockpit is read-only. It must never kill, stop, or modify anything.
- Every data source is best-effort: a missing tool or file means an empty widget, never a crash.
- Colours live in src/theme.rs. Don't hardcode them in widgets.
- Update README.md / CHANGELOG.md / docs/ if behaviour or config changed.
-->
