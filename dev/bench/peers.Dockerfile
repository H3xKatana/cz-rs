# The image of dev/bench/compare.sh plus lefthook and gitleaks, for dev/bench/peers.py.
ARG BASE
FROM ghcr.io/gitleaks/gitleaks:v8.30.1 AS gitleaks
FROM $BASE
COPY --from=gitleaks /usr/bin/gitleaks /usr/local/bin/gitleaks
RUN curl -fsSL -o /usr/local/bin/lefthook https://github.com/evilmartians/lefthook/releases/download/v2.3.3/lefthook_2.3.3_Linux_x86_64 \
 && echo "4c3fe083094aac832cd739a7bc66db729d176c4094b5a6440de122634504d7d7  /usr/local/bin/lefthook" | sha256sum -c - && chmod 755 /usr/local/bin/lefthook
