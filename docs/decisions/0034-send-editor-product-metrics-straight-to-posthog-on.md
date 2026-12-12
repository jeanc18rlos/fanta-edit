---
status: proposed
date: 2026-12-02
decision-makers: Jean Rojas
tags: [telemetry, privacy]
---

# Send editor product metrics straight to PostHog, on by default

## Context

The editor reported nothing about how it is used. `telemetry.metrics` was off
by default, and when a user turned it on the events went to the inherited
telemetry route, which stores raw batches and feeds no product analysis. A
PostHog integration had been written in October but was never committed.

On 2026-12-02 the founder asked for PostHog in every Fanta surface, with
particularly good telemetry in the editor, enabled by default with an
opt-out. The landing page and the backend already report to PostHog project
410640.

## Decision

Send an allowlist of product and AI events from the app directly to PostHog
project 410640, with `telemetry.metrics` on by default. An explicit `false`
wins, and Settings → Privacy & data turns it off, which clears the queue and
stops feature-flag polling. Events carry an installation id and counts. On
sign-in the app links the installation to the account: it sends `$identify`
with the internal Fanta user id, and while signed in events use that id, the
active organization as the `org` group and the plan. They never carry emails,
names, prompts, paths or document content, and they never fall back to the
inherited telemetry route. Crash diagnostics stay off.

## Options considered

1. **Directly to PostHog, on by default** (proposed). The transport, the
   allowlist, the AI measurements, the feature flags and the dashboard
   definitions already exist, and it needs no backend work.
2. **Through the backend's `/v2/telemetry/events` catalog.** One place owns
   every event, but each new editor event needs a backend release, the route
   requires a signed-in account, and it has no feature flags or AI
   measurements.
3. **Keep metrics opt-in.** The least privacy risk, but almost nobody opts in,
   so there is no activation, retention or failure data to steer the product.

## Consequences

- Good: activation, retention, workflow failures and AI latency and cost are
  measurable per release, and PostHog flags can gate compiled features.
- Bad: an installation that never set a preference starts reporting when it
  updates. The default needs a clear disclosure in the app, the docs and the
  privacy policy, and collecting by default is not consent under EU rules.
- Good: editor usage joins the account events the backend and the dashboard
  send, so one person's path from install to payment is one PostHog person.
- Bad: metrics are no longer anonymous once signed in. The Settings toggle,
  the docs and the privacy policy must say so, and PostHog becomes a processor
  of account-linked usage data.
- Follow-up: [ADR 0028](0028-choose-the-tools-that-run-the-business.md) names
  PostHog EU, but project 410640 is on PostHog's US cloud. Decide whether to
  move it. A move changes the token and host in every surface.
- Follow-up: the proposal preview, accept and revert workflows are not
  measured, because `project_proposals` is not on main.

## Confirmation

The `client` telemetry tests fail when an unlisted event or a private
property is forwarded (`capture_skips_unknown_events_and_requires_installation_identity`,
`capture_filters_private_properties_and_preserves_event_timestamps`) and when
opting out leaves events queued
(`test_posthog_opt_out_clears_pending_events_and_flags`).
[PostHog in Fanta](../fanta/posthog.md) lists every event; review rejects a
new event that is missing from it.

## References

- [PostHog in Fanta](../fanta/posthog.md)
- [Disabled services binnacle](../fanta/disabled-services-binnacle.md)
- [ADR 0028](0028-choose-the-tools-that-run-the-business.md)
- `crates/client/src/telemetry/posthog.rs`, `script/configure-posthog`
