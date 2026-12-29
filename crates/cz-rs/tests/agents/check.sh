#!/usr/bin/env bash
# Runs inside the container of dev/test/agents.sh. Each agent gets a fresh repo with cz-rs installed.
# The model asks for a raw `git commit` first, so passing means the hook refused it and the agent
# received the reason, and the only new commit is the one made through cz-rs.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
port=8080
url="http://127.0.0.1:$port"
prompt="Commit the change in calc.py"
export GIT_AUTHOR_NAME=T GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=T GIT_COMMITTER_EMAIL=t@example.com

run_agent() {
  case "$1" in
    claude)
      ANTHROPIC_BASE_URL="$url" ANTHROPIC_API_KEY=fake CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 \
        claude -p "$prompt" --dangerously-skip-permissions ;;
    codex)
      codex exec --dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust -m fake \
        -c model_provider=fake \
        -c "model_providers.fake={name=\"fake\", base_url=\"$url/v1\", wire_api=\"responses\"}" "$prompt" ;;
    opencode)
      opencode run --standalone --auto -m fake/fake "$prompt" ;;
    pi)
      pi -p --approve --offline --provider fake --model fake "$prompt" ;;
  esac
}

# opencode and pi read their model from a file in the home folder.
export HOME=/tmp/home
mkdir -p "$HOME/.config/opencode" "$HOME/.pi/agent" "$HOME/.codex"
cat > "$HOME/.config/opencode/opencode.json" <<J
{"provider": {"fake": {"npm": "@ai-sdk/openai-compatible", "name": "fake",
  "options": {"baseURL": "$url/v1", "apiKey": "fake"}, "models": {"fake": {"name": "fake"}}}}}
J
cat > "$HOME/.pi/agent/models.json" <<J
{"providers": {"fake": {"baseUrl": "$url/v1", "api": "openai-completions", "apiKey": "fake",
  "models": [{"id": "fake"}]}}}
J
# Codex runs commands in a login shell, which starts from the system's PATH.
echo "PATH=$PATH" > "$HOME/.profile"

failed=0
[ $# -gt 0 ] || set -- claude codex opencode pi
for agent in "$@"; do
  repo="$(mktemp -d)"
  log="$(mktemp -d)"
  cd "$repo"
  git init -q -b main
  echo "def add(a, b): return a - b" > calc.py
  git add calc.py
  git commit -q -m "chore: start"
  cz-rs setup --agent "$agent" > "$log/setup"
  # Codex reads a repo's hooks only when this file trusts the folder. It ignores `-c` for that.
  printf '[projects."%s"]\ntrust_level = "trusted"\n' "$repo" > "$HOME/.codex/config.toml"
  echo "def add(a, b): return a + b" > calc.py

  python3 "$here/fake-model.py" "$port" > "$log/model" 2>&1 &
  model=$!
  timeout 60 bash -c "until (: < /dev/tcp/127.0.0.1/$port) 2>/dev/null; do sleep 0.1; done"
  run_agent "$agent" > "$log/agent" 2>&1 < /dev/null || true
  kill "$model"
  wait "$model" 2>/dev/null || true

  if grep -q '^RESULT .*Nothing ran.*Run: cz-rs commit' "$log/model" \
    && [ "$(git log --format=%s)" = "$(printf 'fix: add instead of subtract\nchore: start')" ]; then
    echo "ok   $agent"
  else
    failed=1
    echo "FAIL $agent"
    git log --format='  commit: %s'
    tail -n 40 "$log/model" "$log/agent"
  fi
done
exit "$failed"
