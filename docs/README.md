# Fanta docs

Fanta's documentation is plain Markdown in this directory. There is no doc build
step: read the files here, or on GitHub.

How Fanta is built and decided:

- [`architecture/README.md`](./architecture/README.md) — the system, the
  repositories, the engine's layers, how changes flow and the known debt;
  [`architecture/crate-map.md`](./architecture/crate-map.md) is generated
  from the code.
- [`decisions/`](./decisions/README.md) — one record per decision, from the
  Zed fork onward, with the proposals that await a decision.
- [`process/spec-driven-development.md`](./process/spec-driven-development.md)
  — when a change needs a spec or a decision record, and who approves it.
  Specs live in [`/specs`](../specs/README.md).

- [`alpha/PUBLIC_ALPHA.md`](./alpha/PUBLIC_ALPHA.md) — current 1.0.0 installation, requirements, manual updates, limitations and support.
- [`alpha/DEMO_GUIDE.md`](./alpha/DEMO_GUIDE.md) — three launch demos and the common ten-minute exercise.
- [`fanta/agent-quickstart.md`](./fanta/agent-quickstart.md) — current local connection, 15-tool interface, scopes and a bounded first task.
- [`fanta/design-to-code.md`](./fanta/design-to-code.md) — from a design to a password-protected website and to verified React and React Native code, run in the app's terminal.

- [`alpha/`](./alpha) — what ships in the alpha: [`SMOKE.md`](./alpha/SMOKE.md)
  (the manual pass before a build goes out), [`RELEASE_NOTES.md`](./alpha/RELEASE_NOTES.md)
  and [`KNOWN_ISSUES.md`](./alpha/KNOWN_ISSUES.md).
- [`alpha/LAUNCH.md`](./alpha/LAUNCH.md) — backend, billing, analytics, and
  GitHub installer requirements for the first customer release.
- [`alpha/AI_DESIGNER.md`](./alpha/AI_DESIGNER.md) — designer modes, project
  specifications, reasoning controls, collaboration, and asset preparation.
- [`alpha/MAC_APP_STORE.md`](./alpha/MAC_APP_STORE.md) — historical Apple signing,
  App Review, and Shipaton checklist from the September 2026 App Store attempt.
- [`alpha/RELEASE_VALIDATION.md`](./alpha/RELEASE_VALIDATION.md) — measured
  performance, completed checks, and remaining release verification.
- [`fanta/capabilities.md`](./fanta/capabilities.md) — current editor capability
  guide; [`alpha/CAPABILITY_COVERAGE.md`](./alpha/CAPABILITY_COVERAGE.md) maps
  capabilities to automated suites and the 5–11 October release gates.
  [Dated evidence](./alpha/RELEASE_EVIDENCE_2026-10-05.md) retains the build-specific
  results and original failures.
- [`alpha/RELEASE_STATUS_2026-09-12.md`](./alpha/RELEASE_STATUS_2026-09-12.md) —
  dated release report; [`SOL_ULTRA_HANDOFF.md`](./alpha/SOL_ULTRA_HANDOFF.md)
  provides the ordered continuation plan and ready-to-paste instructions.
- [`alpha/SOL_REVIEW_2026-09-12.md`](./alpha/SOL_REVIEW_2026-09-12.md) —
  review findings, reproduced failures, completed Sol work, and remaining gaps.
- [`fanta/`](./fanta) — notes on the app itself, including
  [`project-schema.md`](./fanta/project-schema.md) for the editable project tree (FNX source and JSON) and
  [`runtime-bundle.md`](./fanta/runtime-bundle.md) for compiling a project into the bundle the runtime loads,
  [`website-export.md`](./fanta/website-export.md) for sharing a project as a static website that plays the prototype, optionally behind a password,
  [`windows-development.md`](./fanta/windows-development.md) for building and testing on Windows, and
  [`code-first-audit.md`](./fanta/code-first-audit.md) for the architecture review,
  [`posthog.md`](./fanta/posthog.md) for native analytics and remote feature flags, plus
  [`disabled-services-binnacle.md`](./fanta/disabled-services-binnacle.md),
  the record of which inherited Fanta services are switched off and why.
- [`live-mcp-v2.md`](./live-mcp-v2.md) and
  [`live-mcp-v2-implementation.md`](./live-mcp-v2-implementation.md) — the live
  MCP server agents connect to.
- [`cloud-engine-contracts.md`](./cloud-engine-contracts.md) — the frozen
  interfaces between the app, the v2 API and the cloud engine worker for cloud
  review and generation.
- [`fanta/engine-parity.md`](./fanta/engine-parity.md) — how Fanta's engine
  compares with IMG.LY's CE.SDK, and the phased roadmap to close the gaps.

The inherited mdBook (`docs/src`, `docs/theme`, `book.toml`) was removed: none
of it described Fanta.
