// installed by cz-rs: checks git commands before pi runs them
import { spawnSync } from "node:child_process"

function denial(command: string): string | undefined {
  const input = JSON.stringify({ tool_input: { command } })
  const run = spawnSync("cz-rs", ["agent-hook"], { input, encoding: "utf8" })
  // Without cz-rs on this machine there is nothing to check against.
  if (run.status !== 0 || !run.stdout) return undefined
  return JSON.parse(run.stdout).hookSpecificOutput.permissionDecisionReason
}

export default function (pi: any) {
  pi.on("tool_call", async (event: any) => {
    if (event.toolName !== "bash" || typeof event.input?.command !== "string") return
    const reason = denial(event.input.command)
    if (reason) return { block: true, reason }
  })
}
