// Runs the plugins against a stand-in `cz-rs`. Needs Node 22.18 or later, which reads TypeScript directly.
import assert from "node:assert/strict"
import { chmodSync, mkdtempSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { delimiter, join } from "node:path"
import { beforeEach, test } from "node:test"
import { check } from "./core.ts"
import opencode from "./opencode.ts"
import pi from "./pi.ts"

const path = process.env.PATH
let folder = ""

beforeEach(() => {
  folder = mkdtempSync(join(tmpdir(), "cz-"))
  process.env.PATH = folder + delimiter + path
})

/** Puts a program named `cz-rs` first on the PATH. Each run adds a line to `calls`. */
function program(script: string) {
  const file = join(folder, "cz-rs")
  writeFileSync(file, `#!/bin/sh\ncat >> ${folder}/calls\necho >> ${folder}/calls\n${script}\n`)
  chmodSync(file, 0o755)
}

const says = (permissionDecision: string) =>
  program(`echo '${JSON.stringify({ hookSpecificOutput: { permissionDecision, permissionDecisionReason: "why" } })}'`)

const calls = async () => {
  const { readFileSync } = await import("node:fs")
  return readFileSync(join(folder, "calls"), "utf8").trim().split("\n")
}

test("the answer of cz-rs is passed on", async () => {
  says("deny")
  assert.deepEqual(await check("git commit", "/repo", true), { decision: "deny", reason: "why" })
  assert.deepEqual(JSON.parse((await calls())[0]!), {
    tool_input: { command: "git commit" },
    cwd: "/repo",
    cz_dialog: true,
  })
  says("ask")
  assert.equal((await check("git push", "/repo", true)).decision, "ask")
  program("")
  assert.equal((await check("ls", "/repo", true)).decision, "allow")
})

test("a missing cz-rs lets commands run and says so", async () => {
  process.env.PATH = folder
  const answer = await check("git commit", "/no/such/folder", true)
  assert.equal(answer.decision, "unchecked")
  assert.match(answer.reason, /not on the PATH/)
})

test("a broken cz-rs lets commands run and says so", async () => {
  for (const script of ["exit 101", "kill -SEGV $$", "echo oops", "echo '{}'"]) {
    program(script)
    const answer = await check("ls", "/repo", true)
    assert.equal(answer.decision, "unchecked", script)
    assert.match(answer.reason, /^cz-rs .*not checked/)
  }
})

test("a program that stops before it reads a long command does no harm", async () => {
  writeFileSync(join(folder, "cz-rs"), "#!/bin/sh\nexit 1\n")
  chmodSync(join(folder, "cz-rs"), 0o755)
  assert.equal((await check("x".repeat(1_000_000), "/repo", true)).decision, "unchecked")
})

test("a program that hangs is stopped and the command runs", async () => {
  program("exec sleep 60")
  const start = Date.now()
  const answer = await check("ls", "/repo", true)
  assert.equal(answer.decision, "unchecked")
  assert.match(answer.reason, /took too long/)
  assert.ok(Date.now() - start < 15_000)
})

type Handler = (event: any, ctx?: any) => Promise<any>

async function loadOpencode(assertPermission: (input: any) => Promise<void> = async () => {}) {
  const hooks: Record<string, Handler> = {}
  const hook = async (name: string, callback: Handler) => void (hooks[name] = callback)
  const ctx = { location: { directory: "/repo" }, tool: { hook }, permission: { hook, assert: assertPermission } }
  await opencode.setup(ctx as any)
  const run = (command: string, more = {}) =>
    hooks["execute.before"]!({ tool: "shell", sessionID: "s", messageID: "m", id: "c", input: { command, ...more } })
  return { hooks, run }
}

test("opencode: a refusal is an error the agent reads", async () => {
  says("deny")
  const { run } = await loadOpencode()
  await assert.rejects(run("git commit", { workdir: "sub" }), { message: "why" })
  assert.equal(JSON.parse((await calls())[0]!).cwd, "/repo/sub")
})

test("opencode: a question waits for the person and cannot be answered by --auto", async () => {
  says("ask")
  let asked: any
  const { hooks, run } = await loadOpencode(async (input) => void (asked = input))
  await run("git push")
  assert.equal(asked.action, "why")
  assert.deepEqual(asked.resources, ["git push"])
  assert.equal(asked.metadata.required, true)
  const event = { ...asked, effect: "allow" }
  await hooks.evaluate!(event)
  assert.equal(event.effect, "ask")
  const other = { action: "shell", effect: "allow" }
  await hooks.evaluate!(other)
  assert.equal(other.effect, "allow")
  const no = await loadOpencode(async () => Promise.reject(new Error("no")))
  await assert.rejects(no.run("git push"), { message: "no" })
})

function loadPi() {
  let handler: Handler | undefined
  pi({ on: (_: string, callback: Handler) => void (handler = callback) } as any)
  return handler!
}

const bash = (command: string) => ({ toolName: "bash", input: { command } })

test("pi: a refusal and a no block the call, a yes lets it run", async () => {
  says("deny")
  const handler = loadPi()
  const ctx = (answer: boolean) => ({ cwd: "/repo", hasUI: true, ui: { confirm: async () => answer } })
  assert.deepEqual(await handler(bash("git commit"), ctx(true)), { block: true, reason: "why" })
  says("ask")
  assert.equal((await handler(bash("git push"), ctx(false))).block, true)
  assert.equal(await handler(bash("git push"), ctx(true)), undefined)
  assert.equal(await handler({ toolName: "read", input: { path: "a" } }, ctx(true)), undefined)
})

test("pi: two copies check a call once, and a repeated command again", async () => {
  says("ask")
  let asked = 0
  const ctx = { cwd: "/repo", hasUI: true, ui: { confirm: async () => ++asked > 0 } }
  const copies = [loadPi(), loadPi()]
  for (const event of [bash("git push"), bash("git push")]) for (const copy of copies) await copy(event, ctx)
  assert.equal(asked, 2)
  assert.equal((await calls()).length, 2)
})
