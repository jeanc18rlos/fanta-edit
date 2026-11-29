# Agent surface rules

`design_surface` is the seam between agents and the canvas: the `DesignSurface` trait, plus the `DesignOp` and query types and `DESIGN_GUIDELINES`, which live in `crates/fanta-design-ops` so the headless engine shares them, and are re-exported here. It is implemented by `crates/fig_viewer/src/agent_surface.rs`, served to external agents by `crates/fig_viewer/src/live_mcp.rs`, and used by the built-in agent's tools in `crates/agent/src/tools/design_*_tool.rs` and `place_generation_tool.rs`. Read these rules before changing any of those files.

PR numbers point at the change that found each trap (`gh pr view <n>`).

## Keep agent guidance in sync

Agent-facing behavior is described in several places that nothing checks against each other. When you add, rename or change a `DesignOp`, an MCP tool or a tool's arguments, update in the same change:

1. `DESIGN_GUIDELINES` in `crates/fanta-design-ops/src/fanta_design_ops.rs` (served by `get_guidelines`).
2. The live MCP tool in `crates/fig_viewer/src/live_mcp.rs`, the headless server in `crates/fanta-mcp/src/main.rs` (the shared argument structs in `crates/fanta-design-ops` usually carry both), and the built-in tool in `crates/agent/src/tools/`, as applicable.
3. The seeded project guide `AGENTS_MD` in `crates/fanta-format/src/project/layout.rs`. Add the SHA-256 of the replaced text to `previous_seeds`, or existing projects keep the old guide.
4. The tool table and tool count in `docs/fanta/agent-quickstart.md`, and `README.md` ("Connect an agent") if the count changes.
5. `examples/claude-plugin/skills/fanta-repair/SKILL.md`, when a diagnostic code is added or its repair changes. The same file is compiled into the app as a built-in skill (`crates/agent_skills`), so keep it free of plugin-only instructions. (#213)
6. The agent prompt templates in `crates/agent/src/templates/` when the canvas workflow they describe changes.
7. The built-in `fanta-design` skill in `crates/agent_skills/builtin/fanta-design/SKILL.md`, which teaches the native tools and FNX source editing.

Then run `cargo test --locked -p agent --lib test_fanta_specs` and `test_design_progress` (both CI gates), and `script/smoke-mcp` against a running app (see the `fanta-verify` skill).

## Traps

- Ids that agents send and receive use the prefixed `Display` form (`n_…` for nodes, `c_…` for components), while project files store bare ULIDs. Tools accept and return the prefixed form; convert only where project files are read or written. (#128)
- Prompt preparation calls `DesignSurface::project_root`, which does not build the project overview. Call `state` (full design metadata) only when the prompt actually needs it. (#126)
- Tool calls can arrive while the canvas entity is being updated. Defer work that reads the same entity to a spawned foreground task; see the re-entrancy rules in `crates/fig_viewer/AGENTS.md`. (#26)
- A live MCP tool checks its input as strictly as the built-in tool it mirrors, because nothing prompts the user for an external agent's call. `import_image` reads only files inside the project and fetches only HTTPS URLs on public hosts, without redirects. (#176)
