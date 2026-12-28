import { check } from "./core.ts"
import { resolve } from "node:path"
import type { Plugin } from "@opencode/plugin"

export default {
  id: "cz-rs",
  async setup(ctx) {
    // Our own permission always asks, whatever the rules in `opencode.json` allow.
    await ctx.permission.hook("evaluate", (event) => {
      if (event.metadata?.["cz-rs"] && event.effect !== "deny") event.effect = "ask"
    })
    await ctx.tool.hook("execute.before", async (event) => {
      const input = event.input as { command?: unknown; workdir?: unknown } | undefined
      if (!["bash", "shell"].includes(event.tool) || typeof input?.command !== "string") return
      const cwd = resolve(ctx.location.directory, typeof input.workdir === "string" ? input.workdir : "")
      const { decision, reason } = await check(input.command, cwd, true)
      if (decision === "unchecked") console.warn(reason)
      // An error here refuses the call, and the agent reads its message.
      if (decision === "deny") throw new Error(reason)
      if (decision === "ask")
        await ctx.permission.assert({
          sessionID: event.sessionID,
          agent: event.agent,
          source: { type: "tool", messageID: event.messageID, id: event.id },
          // The dialog shows the action's name and nothing else of ours, so the name is the reason.
          action: reason,
          resources: [input.command],
          // `required` keeps `opencode run --auto` from answering for the person.
          metadata: { "cz-rs": true, required: true },
        })
    })
  },
} satisfies Plugin.Plugin
