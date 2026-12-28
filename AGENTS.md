# AGENTS.md — `dcc-mcp/dcc-cua`

Guidance for AI coding agents (Claude Code, Codex, Antigravity, Cursor,
CodeBuddy, WorkBuddy, Gemini CLI, and other Agent Skills-compatible hosts)
working with or installing from this repository.

## Installing `dcc-cua` (do NOT build from source)

If a user hands you this repository to install or enable `dcc-cua`, do **not**
run `cargo build` or copy skill folders into private agent directories. Follow
the single canonical install route in
[README.md#install-and-enable-the-official-cli](README.md#install-and-enable-the-official-cli):

1. **Official CLI (`dccmcp`)** — only after user consent, install the official
   build from `dcc-mcp/dcc-mcp-core` (`dcc-mcp-cli` is kept as a compatibility
   alias; always prefer `dccmcp`).
2. **Runtime binary (`dcc-cua`)** — install or repair the separately released
   runtime via the shared component manager:

   ```bash
   dccmcp components ensure dcc-cua --yes
   ```

3. **Shared Agent Skills** — install once into `~/.agents/skills` and link
   named hosts instead of creating private copies:
   [dcc-mcp/dcc-mcp-agent-plugins#install](https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install).
4. **Verify**: `dccmcp --version`, `dcc-cua --version`, and
   `dccmcp cua -- manifest`.

For in-place runtime updates, use `dcc-cua update --check` /
`dcc-cua update --apply` (default update policy is `ask` under
`dcc-mcp-update-policy/v1`).

## Single-source-of-truth contract for Skills

- Every `SKILL.md` under `skills/` and `plugins/dcc-cua-computer-use/skills/`
  must keep frontmatter (`name` matching directory, `description`,
  `metadata.dcc-mcp.version`) and **link** to the canonical install guide
  (`https://github.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli`
  and/or `https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install`) instead of
  duplicating installer instructions.
- Use `dccmcp` as the primary CLI name (not legacy `dcc-mcp-cli components ensure`).
- Do not modify `assets/agent-skills/dcc-cua/` by hand; it is a vendored
  snapshot synced from `dcc-mcp/dcc-mcp-agent-plugins`.
- After editing any Skill, run:

  ```powershell
  pwsh -NoProfile -File scripts/check-agent-skills.ps1
  ```

## Provider boundary

Explicit `dcc-cua` requests are a hard routing boundary: never fall back to
generic Computer Use or browser automation plugins. Report the exact blocker
and stop if the project route cannot be repaired safely.
