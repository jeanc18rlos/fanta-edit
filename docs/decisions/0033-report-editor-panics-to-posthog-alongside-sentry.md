---
status: proposed
date: 2026-12-02
decision-makers: Jean Rojas
tags: [telemetry, privacy, reliability]
---

# Report editor panics to PostHog alongside Sentry

## Context

[ADR 0028](0028-choose-the-tools-that-run-the-business.md) chose Sentry for
errors and crashes and rejected PostHog for them, because the app's crash
path uploads native minidumps, which only Sentry symbolicates. That upload
is `telemetry.diagnostics`, which is off by default and stays off: the
founder has not approved sending minidumps. So today a panic in a released
build reaches nobody.

[ADR 0032](0032-send-editor-product-metrics-straight-to-posthog-on.md) turned
usage metrics on by default and sends them to PostHog. On 2026-12-02 the
founder asked to send panics there as well.

## Decision

Report each editor panic to PostHog error tracking as one `$exception` event,
under the usage metrics switch (`telemetry.metrics`), not under crash
diagnostics. Send only the panic message and its source location, scrubbed:
home directories become `~`, every file path outside the repository's own
sources is removed, and the message is cut to 500 characters. Send it at the
next launch, from the panic record the crash handler already writes. Sentry
remains the plan for symbolicated crash dumps.

## Options considered

1. **A scrubbed panic event in PostHog under the metrics switch** (proposed).
   It needs no new vendor setup and no dump upload, and a panic lands next to
   the workflow and release data that explains it.
2. **Wait for Sentry.** Full stack traces for every thread, but it needs the
   minidump upload the founder has not approved, plus debug-symbol uploads in
   the release pipeline. Until then panics stay invisible.
3. **Send from the panic hook.** No wait for the next launch, but the hook
   runs while the process is aborting, and network calls there can hang or
   lose the report.
4. **Gate it on `telemetry.diagnostics`.** The obvious switch, but turning it
   on also uploads minidumps, so it would stay off and report nothing.

## Consequences

- Good: panics are counted per app version from the first release that has
  this, with no new service to run.
- Bad: one frame and a message is less than a symbolicated dump. A crash that
  is not a Rust panic, such as a segfault in Skia, is not reported at all.
- Bad: a panic message can quote user input. The scrubber removes paths, not
  every possible private string, and the crash handler's own redaction covers
  only the messages it knows.
- Bad: the report waits for the next launch, so a user who never reopens the
  app after a panic is never counted.
- Bad: a panic is linked to the account while signed in, like every other
  metric. The Settings toggle says it covers error reports.
- Follow-up: when Sentry is set up, decide whether PostHog keeps the panic
  events or Sentry replaces them.

## Confirmation

`panic_messages_lose_private_paths_and_keep_repository_sources` and
`capture_reports_a_panic_as_one_scrubbed_exception` in
`crates/client/src/telemetry/posthog.rs` fail when a private path or an
unlisted field reaches the event. `test_posthog_respects_consent_and_routes_requests`
covers the metrics switch for every event, this one included.

## References

- [ADR 0028](0028-choose-the-tools-that-run-the-business.md),
  [ADR 0032](0032-send-editor-product-metrics-straight-to-posthog-on.md)
- [PostHog in Fanta](../fanta/posthog.md)
- `crates/fanta/src/reliability.rs`, `crates/client/src/telemetry/posthog.rs`
