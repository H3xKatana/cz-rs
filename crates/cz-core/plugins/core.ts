// installed by cz-rs: sends each shell command to `cz-rs agent-hook`, which holds all the rules
import { execFile } from "node:child_process"

export type Answer = { decision: "allow" | "ask" | "deny" | "unchecked"; reason: string }

// cz-rs itself answers within 5 seconds. This is for a program that cannot.
const LIMIT = 10_000

export function check(command: string, cwd: string, dialog: boolean): Promise<Answer> {
  return new Promise((resolve) => {
    // A broken or missing cz-rs must not stop other work. The git hooks still refuse a commit.
    const skip = (why: string) =>
      resolve({ decision: "unchecked", reason: `cz-rs ${why}, so git commands are not checked.` })
    // No `cwd` option here: a missing folder would look like a missing program.
    const child = execFile(
      "cz-rs",
      ["agent-hook"],
      { timeout: LIMIT, killSignal: "SIGKILL", windowsHide: true },
      (error, stdout) => {
        if (error?.code === "ENOENT") return skip("is not on the PATH")
        if (error) return skip(error.killed ? "took too long" : "stopped with an error")
        if (!stdout.trim()) return resolve({ decision: "allow", reason: "" })
        try {
          const answer = JSON.parse(stdout).hookSpecificOutput
          const decision = answer.permissionDecision === "ask" ? "ask" : "deny"
          resolve({ decision, reason: String(answer.permissionDecisionReason) })
        } catch {
          skip("gave an answer this plugin cannot read")
        }
      },
    )
    // The program can stop before it has read everything.
    child.stdin?.on("error", () => {})
    child.stdin?.end(JSON.stringify({ tool_input: { command }, cwd, cz_dialog: dialog }))
  })
}
