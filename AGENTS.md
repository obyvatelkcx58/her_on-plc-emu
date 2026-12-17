# AGENTS.md

Read CONTRIBUTING.md first.

See:
- https://agents.md/
- https://agents.md/#examples

Unless explicitly overridden below, all instructions from CONTRIBUTING.md apply to AI agents.

## Overrides

- As an AI never `git commit` or `git push` anything into the git repository without human supervision or being asked to do so.
  - Never commit/push/PR without asking first: developers commit and push their own work, always.
  - As developers we want full control of what is pushed upstream: to revise AI changes, understand them and approve them.
- Never run commands that rewrite git history or remote state (`git push --force`, `git rebase`, `git reset --hard` of a pushed branch) without asking first.
- Never introduce new 3rd party tools or dependencies (crates, toolchains, pre-commit hooks) without asking for approval.
- Never introduce a breaking change without asking for approval, highlighting it (changelog, docs) and having an important reason for it.
  - Breaking from the perspective of the users of the emulator: the commands and their options, the formats of sites, maps, vendors hw specs and scenarios, the REST API, and what a device of a given personality answers on the wire.
- Keep the repository generic: no names, addresses, maps or programs of a particular company, site or product, and no copyright or authorship headers. The devices of one's own belong in the project that uses the emulator: a site, maps, personality and library files of its own.
- Do not copy code from GPL projects (OpenPLC, Beremiz, ...): read them for behaviour, not for code.
- `plc-emu probe` stays read-only: never give it a function code that writes (5, 6, 15, 16, 22, 23).
- Do not put comments everywhere, just in places where the flow cannot be inferred easily other way than reading the comment.
