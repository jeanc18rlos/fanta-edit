# Specs

A spec says what we build, why, and how we will know it works, before
anyone writes the code. The [process guide](../docs/process/spec-driven-development.md)
explains when a change needs one and how specs move from draft to
implemented.

## Layout

| File | Holds | Approved at |
| --- | --- | --- |
| `spec.md` | Problem, goals, non-goals, numbered requirements, acceptance criteria, open questions | Gate 1: the founder accepts the what |
| `design.md` | Approach, interfaces and data, alternatives, risks, verification | Gate 2: the founder accepts the how and its ADRs |
| `tasks.md` | Ordered tasks, one pull request each, ticked as they merge | Gate 3: each task's pull request |

## Writing one

```bash
script/architecture new spec "Fill templates from a CSV file"
```

The command creates the next numbered folder from [`templates/`](templates)
and adds it to the index below.

| Status | Meaning |
| --- | --- |
| `draft` | Written, not yet approved |
| `accepted` | The founder approved the spec and its design; work may start |
| `in-progress` | At least one task has merged |
| `implemented` | Every task merged and every acceptance criterion holds |
| `abandoned` | Dropped; the spec says why |

An accepted spec needs `design.md` and `tasks.md`, and an implemented spec
has no open tasks. `script/architecture index --check` enforces both in CI.

## Index

<!-- specs:start -->
| Spec | Title | Status | Date | Decisions |
| --- | --- | --- | --- | --- |
| [0001](0001-architecture-map-and-boundaries/spec.md) | Architecture map and boundaries | implemented | 2026-10-27 | 0001, 0023 |
| [0002](0002-fanta-engine-repository/spec.md) | The fanta-engine repository | accepted | 2026-10-27 | 0023, 0024, 0025, 0026 |
| [0003](0003-github-organization/spec.md) | One GitHub organization | draft | 2026-10-27 | 0025 |
| [0004](0004-pen-drawing-that-closes-snaps-and-previews/spec.md) | Pen drawing that closes, snaps and previews | draft | 2026-10-29 | — |
| [0005](0005-view-a-project-as-plain-web-files/spec.md) | View a project as plain web files | accepted | 2026-11-09 | 0027 |
| [0006](0006-a-fanta-plugin-for-claude-code-and-codex/spec.md) | A Fanta plugin for Claude Code and Codex | draft | 2026-11-09 | — |
| [0007](0007-store-projects-as-plain-web-files/spec.md) | Store projects as plain web files | accepted | 2026-11-10 | 0027 |
| [0008](0008-a-web-canvas-for-browsers-and-agent-hosts/spec.md) | A web canvas for browsers and agent hosts | accepted | 2026-11-11 | — |
| [0009](0009-check-repair-and-snapshot-project-files/spec.md) | Check, repair and snapshot project files | accepted | 2026-11-12 | 0026, 0027 |
| [0010](0010-measure-generated-code-against-designs/spec.md) | Measure generated code against designs | accepted | 2026-11-12 | 0027 |
| [0011](0011-internal-operations-platform/spec.md) | Internal operations platform | draft | 2026-11-04 | 0028, 0029 |
| [0012](0012-fast-gated-ci-and-the-agent-harness/spec.md) | Fast, gated CI and the agent harness | in-progress | 2026-11-12 | 0013, 0030 |
| [0013](0013-split-the-editors-largest-files-and-cap-file-size/spec.md) | Split the editor's largest files and cap file size | draft | 2026-11-12 | 0023, 0031 |
| [0014](0014-evaluate-the-product-agent-on-design-tasks/spec.md) | Evaluate the product agent on design tasks | draft | 2026-11-12 | — |
| [0015](0015-return-to-fnx-source-with-linked-images-and/spec.md) | Return to FNX source with linked images and project fonts | draft | 2026-11-24 | 0032, 0033 |
| [0016](0016-hold-many-kinds-of-document-in-one-project/spec.md) | Hold many kinds of document in one project | draft | 2026-12-02 | 0032, 0033 |
| [0017](0017-make-fnx-and-fss-one-language-that-agents/spec.md) | Make FNX and FSS one language that agents can write | draft | 2026-12-15 | 0032, 0036, 0037 |
| [0018](0018-share-a-project-as-a-password-protected-website/spec.md) | Share a project as a password-protected website | draft | 2026-11-27 | 0032, 0039 |
| [0019](0019-generate-verified-react-and-react-native-components/spec.md) | Generate verified React and React Native components | draft | 2026-11-27 | 0032, 0038, 0040 |
<!-- specs:end -->
