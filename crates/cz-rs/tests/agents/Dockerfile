# The real agents, at the versions the README names. Used by dev/agents.sh.
FROM node:22-bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates git python3 ripgrep \
 && rm -rf /var/lib/apt/lists/* \
 && npm install -g @anthropic-ai/claude-code@2.1.358 @openai/codex@0.145.0 \
      @opencode/cli@2.4.2 @earendil-works/pi-coding-agent@1.6.0 \
 && npm cache clean --force
ENV HOME=/tmp
WORKDIR /w
