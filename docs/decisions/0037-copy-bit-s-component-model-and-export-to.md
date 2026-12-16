---
status: proposed
date: 2026-12-15
decision-makers: Jean Rojas
tags: [components, registry, distribution]
---

# Copy Bit's component model and export to Bit instead of storing in it

## Context

The founder wants Fanta's components to scale the way
[Bit](https://bit.dev)'s do, without the user seeing the machinery, and
asked on 2026-12-15 whether Fanta should use Bit itself.

What a Bit component is, from its
[anatomy page](https://bit.dev/reference/components/component-anatomy):
source, dependencies, configuration, artifacts and metadata, under one
folder, with a main file, tests, docs and compositions.

What using it would take, checked on 2026-12-15:

- Its source is Apache-2.0 (`LICENSE` in `teambit/bit`; `@teambit/bit`
  2.3.37 declares the same on npm).
- Its CLI reference documents self-hosted remotes over HTTP or file
  (`bit remote`, `bit init --bare`). Its README sends builds to Ripple CI on
  bit.cloud by default, with `--build` to build locally.
- A new file type can take part in its dependency graph: a
  `DependencyDetector` declares the extensions it reads
  (`scopes/dependencies/dependency-resolver/detector-hook.ts`).
- It is a Node toolchain with 163 direct dependencies, 135 of them its own.
  Installing it from the public npm registry failed with a 404 for
  `@teambit/base-react.navigation.link`; it has its own installer.
- It makes an npm package from every component.

What Fanta has: projects whose files are authoritative
([0009](0009-make-project-files-authoritative.md)), private snapshots in git
(spec 0009), and in `fanta-backend` a design-system registry with releases,
semantic versioning, a changelog, subscriptions and token exports.

## Decision

Copy Bit's model, keep Fanta's storage, and offer Bit as an export target
for teams that already use it.

- A component is one folder that holds its source, style, stories, code
  connection and ids. Its dependencies are read from its imports.
- The registry in `fanta-backend` holds released versions. A project may
  import a component from it by package name.
- The user sees components, where they are used and their versions. Scopes,
  snaps, tags, lanes and environments are not words in the product.
- Generated React packages can be published to a Bit scope by an adapter
  outside the engine, when a customer asks.

## Options considered

1. **Copy the model, export to Bit** (chosen). Keeps one source of truth and
   no Node runtime inside a Rust desktop app.
2. **Store FNX components in Bit scopes.** Versions, graph and registry come
   built. It loses because a scope is a second store beside the project
   files and their git history, the app would have to ship and update a Node
   toolchain, and every component would need an environment that produces an
   npm package from a file that is not JavaScript.
3. **Fork Bit.** Full control of the code in 1. It loses on size alone.
4. **Plain npm packages with no component graph.** Simple. It loses the
   answer to "what breaks if this changes", which is the reason to look at
   Bit.

## Consequences

- Good: nothing new to install, host or sign in to.
- Good: the graph, the changelog and the affected tests work offline.
- Bad: Fanta builds and maintains the graph and the affected-tests run.
- Bad: no access to components published on bit.cloud, except as the npm
  packages their owners publish.
- Follow-up: the registry does not see components inside a variant set. Its
  summary matches `components/<slug>/def.json` only, so for
  `docs/samples/auth-wizard` it lists 0 components, and deleting Button
  needs no version bump. It must be fixed before it holds releases that
  others depend on.

## Confirmation

Review of any pull request that adds a Node dependency to the engine or the
app. A registry test publishes a project with a variant set, deletes the
component and expects a major version.

## References

- [Spec 0017](../../specs/0017-make-fnx-and-fss-one-language-that-agents/spec.md)
- [0009](0009-make-project-files-authoritative.md),
  [0036](0036-define-fnx-and-fss-as-one-versioned-language.md)
- [teambit/bit](https://github.com/teambit/bit), read on 2026-12-15
