// installed by cz-rs: checks git commands before pi runs them
import { spawnSync } from "node:child_process"

function review(command: string, dialog: boolean): { decision: string; reason: string } | undefined {
  const input = JSON.stringify({ tool_input: { command }, cz_dialog: dialog })
  const run = spawnSync("cz-rs", ["agent-hook"], { input, encoding: "utf8" })
  // Without cz-rs on this machine there is nothing to check against.
  if (run.status !== 0 || !run.stdout) return undefined
  const answer = JSON.parse(run.stdout).hookSpecificOutput
  return { decision: answer.permissionDecision, reason: answer.permissionDecisionReason }
}

export default function (pi: any) {
  pi.on("tool_call", async (event: any, ctx: any) => {
    if (event.toolName !== "bash" || typeof event.input?.command !== "string") return
    const answer = review(event.input.command, Boolean(ctx?.hasUI))
    if (!answer) return
    if (answer.decision === "ask" && (await ctx.ui.confirm(answer.reason, event.input.command))) return
    return { block: true, reason: answer.decision === "ask" ? "The user said no." : answer.reason }
  })
}
