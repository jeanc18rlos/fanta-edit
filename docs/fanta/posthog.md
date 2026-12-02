# PostHog in Fanta

Native Fanta analytics, AI observability, and remote feature flags use PostHog
project **410640**
on US Cloud (`https://us.i.posthog.com`). The public project token is included
in the application. It is intended for distribution in client applications;
personal API keys and server secrets must never be included.

The live [Fanta / Product intelligence dashboard](https://us.posthog.com/project/410640/dashboard/2230368)
contains native workflow funnels, retention, navigation paths, feature adoption,
reliability, and AI measurements. It is separate from the existing web sales
funnel. New native series remain empty until an instrumented build sends events.

## Collection preference

Product and AI metrics and error reports are on by default (`telemetry.metrics` is `true` in
`assets/settings/default.json`). An explicit `false` in user, machine or profile
settings always wins, so an installation that already opted out stays out. An
installation that never chose starts sending metrics after it updates to a build
with this default. Crash diagnostics (`telemetry.diagnostics`) stay off.

To opt out, open Settings → Privacy & data → Diagnostics & data and turn off
**Share usage metrics**. The equivalent user setting is:

```json
{
  "telemetry": {
    "metrics": false
  }
}
```

Both analytics requests and remote flag evaluation require metrics to be
enabled. Turning it off clears queued events, stops
flag polling, and removes remote flag values. Requests already being sent may
finish. Built-in feature defaults and permitted local overrides still apply.

## Events

| Event | Event-specific properties |
| --- | --- |
| `App Opened`, `App First Opened`, `App First Opened For Release Channel`, `App Closed` | None |
| `Fanta Action Invoked` | `action`: a static toolbar, mode, or workspace identifier |
| `Action Invoked` | `action`: the fixed action identifier selected in the command palette |
| `Panel Button Clicked` | `name`: the panel's persistent identifier |
| `Project Opened` | `project_type`, when available |
| `$feature_flag_called` | `$feature_flag` and `$feature_flag_response` |
| `Fanta Workflow` | `workflow`, `phase`, `source`, optional `surface`, format, duration and numeric document/output counts |
| `Fanta Upgrade Prompt` | `reason` (`signed_out` or `no_credits`) and `surface`: the app told the person they need an account or credits |
| `$exception` | One per panic: `$exception_list` with the scrubbed message and one source location, and `crashed_version` |
| `Fanta Document Edited` | First clean-to-dirty transition: `source`, page/node/selection counts |
| `Fanta History Applied` | Applied undo or redo |
| `Fanta Prototype Interaction` | Exit, restart, previous, or next |
| `Fanta Settings Viewed`, `Fanta Settings Closed` | Static settings page and screen restoration |
| `$screen` | Native mode/workspace/settings navigation with a fixed `fanta://app/` URL |
| `Fanta AI Generation Started` | Native generation request metadata and random trace/span identifiers |
| `$ai_generation` | Model/provider, actual reported token/cache usage, latency/first-token time where measured, status, and optional actual credits |
| `$ai_span` | Tool calls, external ACP requests, or media submission/recovery attempts, with measured duration and status |
| `Fanta External AI Request Started` | External ACP request start; external agent names and prompts are excluded |
| `Fanta AI Feedback` | Successful generated-output save, asset addition, or canvas placement |

Workflow names cover project creation, document open/import, save/autosave,
Save As, export, prototype start, sign-in, sign-out and billing actions. Proposal
preview/accept/revert workflows are not instrumented yet, so the dashboard's
proposal charts stay empty. Phases distinguish started, completed, failed, and canceled operations.
Billing completion means the native handoff or action completed, such as opening
checkout; it is not a confirmed payment or revenue event.

Conversion events use fixed identifiers only:

| Event | Fires from | Values |
| --- | --- | --- |
| `Fanta Workflow`, `workflow` `sign_in` | Onboarding card, title bar button, Settings → Account, the Fanta provider under AI & models, the generation workspace, and the `client: sign in` command | `source`: `onboarding`, `title_bar`, `settings`, `ai_models`, `generation_workspace`, `command`; `phase`: `started`, `completed`, `failed`, `canceled` |
| `Fanta Workflow`, `workflow` `sign_out` | Any sign-out that removes credentials, including one forced by an expired session | `phase`: `completed` |
| `Fanta Upgrade Prompt` | Agent panel turn that fails for lack of credits or of a sign-in on the Fanta provider; generation request answered 401 or 402; billing action tried while signed out | `reason`: `no_credits`, `signed_out`; `surface`: `agent_panel`, `generation_workspace`, `settings_billing` |
| `Fanta Workflow`, `workflow` `billing` | Billing actions in Settings | `source`: the action; `surface`: where this run's latest upgrade prompt appeared, or `settings` |

Restoring a saved session at launch is not a sign-in. The app does not
distinguish a plan requirement from an empty balance, so there is no
`plan_required` reason.

Examples of native action identifiers are `toolbar.tool.Rectangle`,
`toolbar.command.Export`, `editor.mode.Motion`, and `editor.workspace.Variables`.
These measure specific interactions, rather than every pointer click.

Shared properties are app version, operating system/version, architecture,
release channel, installation ID, current native screen, a UUIDv7
analytics session ID, `signed_in` and, while an account is loaded, `plan`
(`free`, `pro`, `pro_trial`, `business`, `vip` or `student`; Plus and Max report
as `pro`). Both describe the moment the event was recorded, so a sign-in's own
`completed` event can still say `signed_in: false`. Sessions rotate after 30 minutes of inactivity or 24 hours.
Evaluated flag values are attached at capture time as `$feature/<key>` so later
flushes cannot attribute an event to a different variant. System IDs,
emails, names, document contents, paths, prompts, query text, and control
values are excluded. Unlisted events and properties are not forwarded.
GeoIP enrichment is disabled.

## Error reports

A panic is reported to PostHog error tracking at the next launch, from the
record the crash handler writes in the logs folder. The event holds the type
`panic`, the message, `mechanism.handled: false`, one frame with the panic's
function, file and line, and `crashed_version`, the version that panicked.
Before it is sent, home directories in the message become `~`, every file path
outside the repository's own sources becomes `<path>`, and the message is cut
to 500 characters. A dependency's source file is reduced to its file name.

Error reports follow the usage metrics switch. A panic found while metrics are
off is marked as handled and never sent later. Crash diagnostics
(`telemetry.diagnostics`) is a separate switch that also uploads crash dumps;
it stays off by default. Crashes that are not Rust panics are not reported.
[ADR 0033](../decisions/0033-report-editor-panics-to-posthog-alongside-sentry.md)
records the decision.

## Account link

A signed-out installation is anonymous: its events use the installation ID and
create no PostHog person profile. When an account loads after sign-in, the app
sends `$identify` with the Fanta user ID as `distinct_id` and the installation
ID as `$anon_distinct_id`, which joins the installation's earlier events to
that account. This is the internal user ID the backend and the dashboard use
(`user.id` in `/v1/me/profile`), never the sign-in provider's ID or an email.
While signed in, events use the user ID, turn person profiles on, and carry
`$groups: {"org": <active organization ID>}`, the group the backend uses. No
person properties are set: the account is known to PostHog by its IDs and the
`plan` value only.

After sign-out, events go back to the installation ID. PostHog keeps the link
it already made, so that installation's later signed-out events still belong
to the first account that signed in on it. Turning metrics off stops all of
this, including `$identify`.

Events are batched at 50 events or 30 seconds in release builds and flushed
when the application quits. Original timestamps and event UUIDs are preserved.
Failed capture batches retry up to three times within a ten-second timeout;
opt-out prevents further attempts. Delivery remains best effort without a
disk-backed event queue. Failures are logged and do not block interaction.

## AI measurement

Native agent rounds, retries, summaries, compaction, title generation, inline
assistant responses, and direct vector requests emit generation measurements.
Tool spans link to the parent generation. Cumulative streaming usage updates
are counted once, and external tool/agent names are normalized. External ACP
requests expose only aggregate duration/status and usage actually reported by
the external agent; provider-level internals are unavailable.

Media submission and recovery attempts are spans. A separate terminal media
generation event records the first locally observed result. Its hashed job UUID
and small durable timestamp receipt allow resumed requests to retain the same
deduplication identity across restarts. Receipts are created only with metrics
enabled. Historical recovered results are not assigned to an invalid newer
analytics session or the current screen/flag variants; attempts retain those
dimensions and link through the AI trace. The API does not supply job timing,
so terminal media job latency is omitted; attempt spans retain observed client
duration.

Missing usage and USD costs are never invented. Fanta's `billed_credits` are
separate from dollar cost. The USD dashboard series sums explicitly reported
cost, while PostHog AI Observability may calculate model pricing from available
model/token data. Jobs that finish while the app is closed and are never
reopened still require backend instrumentation for complete accounting.

## Feature flags

Create flags with keys matching `FeatureFlag::NAME` in the app and set the
PostHog evaluation runtime to **All** for this native client. Boolean flags
use `PresenceFlag`; multivariate flags use `EnumFeatureFlag` variant keys,
such as `high` or `low`. A false value restores the flag type's default.

Flags are fetched on launch while metrics are enabled, immediately after enabling metrics, and
every minute thereafter. An HTTP error, partial evaluation, invalid response,
or quota limit preserves the last successful values. Successful responses
replace them, including removing flags no longer returned by PostHog.

Resolution order is: `enabled_for_all`, permitted local overrides, PostHog,
then existing staff/server defaults. Flag access emits `$feature_flag_called`
once per flag/value per launch; reading the settings UI does not count as an
exposure. No feature flag payloads or local evaluation secrets are needed.

The integration supports future experiment attribution and rollout gates already
compiled into Fanta. It does not launch an experiment without implemented
variants and a defined outcome. Retention/funnel charts count PostHog persons:
an account once it has signed in, an installation before that. Multi-step AI
funnels describe installation conversion, rather than exact request success.

## Native replay limits

Visual session replay is not available for this Rust/GPUI macOS app. PostHog's
[macOS replay issue](https://github.com/PostHog/posthog-ios/issues/200) is blocked,
and its current Apple recorder is iOS-only. Native session paths and screen
events are analytics, not visual recordings. This integration captures no
screenshots, raw keystrokes, prompts, responses, tool arguments, or document
contents. Web/mobile replay capabilities do not provide a native macOS recorder.
Crash dumps with full stack traces and backend payment/webhook accounting
remain separate integrations.

## Configuration and verification

`FANTA_POSTHOG_API_KEY` and `FANTA_POSTHOG_HOST` override the bundled project
at runtime, or can be supplied when compiling. Use a separate project for
development analytics. Hosts must be HTTPS origins; HTTP loopback hosts are
allowed for local testing.
Invalid configuration disables network delivery; events never fall back to
the inherited telemetry endpoint.

After building and opening Fanta, confirm that usage metrics are enabled,
select a toolbar tool, and switch editor modes. Check
[PostHog's activity feed](https://us.posthog.com/project/410640/activity/explore)
for the events above after the next flush. Test a boolean flag already used
by the app, then turn metrics off and verify no further requests begin.
Background delivery failures appear in Fanta's logs.

To review or reproduce the managed dashboard definitions, run
`python3 script/configure-posthog --dry-run`. Applying them requires a separate
management credential supplied through `POSTHOG_PERSONAL_API_KEY` and `--apply`;
the public app token cannot manage dashboards. The utility preserves existing
unrelated dashboards, tags, and memberships and never deletes resources.

The transport uses PostHog's [batch capture API](https://posthog.com/docs/api/capture)
and [flags evaluation API](https://posthog.com/docs/api/flags).
