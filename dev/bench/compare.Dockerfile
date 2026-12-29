# The dev image plus the npm tools that dev/bench/compare.py measures.
ARG BASE
FROM node:22.24.0-bookworm-slim AS node
RUN npm install -g git-cz@4.9.0 @commitlint/cli@21.3.0 @commitlint/config-conventional@21.3.0
FROM $BASE
COPY --from=node /usr/local/bin/node /usr/local/bin/
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/git-cz/bin/git-cz.js /usr/local/bin/git-cz \
 && ln -s ../lib/node_modules/@commitlint/cli/cli.js /usr/local/bin/commitlint
