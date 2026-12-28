// installed by cz-rs: checks git commands before opencode runs them
import { spawnSync } from "node:child_process"

function denial(command) {
  const input = JSON.stringify({ tool_input: { command } })
  const run = spawnSync("cz-rs", ["agent-hook"], { input, encoding: "utf8" })
  // Without cz-rs on this machine there is nothing to check against.
  if (run.status !== 0 || !run.stdout) return undefined
  return JSON.parse(run.stdout).hookSpecificOutput.permissionDecisionReason
}

export default {
  id: "cz-rs",
  async setup(ctx) {
    await ctx.tool.hook("execute.before", (event) => {
      if (!["bash", "shell"].includes(event.tool) || typeof event.input?.command !== "string") return
      const reason = denial(event.input.command)
      // opencode hooks can change a call but not refuse it, so run a command that only reports.
      if (reason) event.input.command = `printf '%s\\n' '${reason.replaceAll("'", `'\\''`)}' >&2; exit 1`
    })
  },
}
