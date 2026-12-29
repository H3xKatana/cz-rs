import { check } from "./core.ts"
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent"

// A copy for this repo and one for all repos can load together. The first to see a call answers.
const shared = globalThis as { [key: symbol]: WeakSet<object> | undefined }
const seen = (shared[Symbol.for("cz-rs")] ??= new WeakSet())

export default function (pi: ExtensionAPI) {
  let warned = false
  pi.on("tool_call", async (event, ctx) => {
    const command = "command" in event.input ? event.input.command : undefined
    if (!["bash", "powershell"].includes(event.toolName) || typeof command !== "string") return
    if (seen.has(event)) return
    seen.add(event)
    const { decision, reason } = await check(command, ctx.cwd, ctx.hasUI)
    if (decision === "unchecked" && !warned) {
      warned = true
      if (ctx.hasUI) ctx.ui.notify(reason, "warning")
      else console.error(reason)
    }
    if (decision === "deny") return { block: true, reason }
    if (decision === "ask" && !(await ctx.ui.confirm(reason, command)))
      return { block: true, reason: "The user said no." }
  })
}
