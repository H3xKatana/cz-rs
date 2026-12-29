#!/usr/bin/env python3
"""Measures secret scanners on made-up tokens and on real code. Run it with dev/bench/leaks.sh.

leaks.py generate <folder>             write files with fake tokens, and lines that only look like some
leaks.py score <folder> <name=report>  recall and false alarms for each report
leaks.py count <name=report>...        findings in code that holds no known leak

The tokens are random and made at run time, so this file holds nothing that a scanner reports.
"""
import base64, collections, json, pathlib, random, re, sys, zlib

LOWER, UPPER, DIGITS = "abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "0123456789"
ALNUM = DIGITS + UPPER + LOWER
WORD, HEX, LOWNUM, B64 = ALNUM + "_-", DIGITS + "abcdef", DIGITS + LOWER, ALNUM + "+/"
AWS = UPPER + "234567"
rnd = random.Random(33)


def r(chars, n):
    # Real tokens of this length practically always hold a digit; short ones are redrawn.
    while True:
        text = "".join(rnd.choice(chars) for _ in range(n))
        if n < 12 or not set(chars) & set(DIGITS) or set(text) & set(DIGITS):
            return text


def with_crc(prefix, n=30):
    """GitHub and npm: the last six characters are a CRC32 of the random part, in base 62."""
    body = r(ALNUM, n)
    crc, tail = zlib.crc32(body.encode()), ""
    for _ in range(6):
        crc, digit = divmod(crc, 62)
        tail = ALNUM[digit] + tail
    return prefix + body + tail


def uuid():
    return "-".join(r(HEX, n) for n in (8, 4, 4, 4, 12))


def jwt():
    enc = lambda d: base64.urlsafe_b64encode(json.dumps(d).encode()).decode().rstrip("=")
    return f"{enc({'alg': 'HS256', 'typ': 'JWT'})}.{enc({'sub': r(DIGITS, 10), 'role': 'service'})}.{r(WORD, 43)}"


# One maker per format, from the public documentation of each provider.
FORMATS = {
    "GitHub classic": lambda: with_crc(rnd.choice(["ghp_", "gho_", "ghu_", "ghs_", "ghr_"])),
    "GitHub fine-grained": lambda: "github_pat_" + r(ALNUM, 22) + "_" + r(ALNUM, 59),
    "GitLab personal": lambda: "glpat-" + r(WORD, 20),
    "GitLab personal, routable": lambda: "glpat-" + r(WORD, 27) + ".01." + r(LOWNUM, 9),
    "GitLab other": lambda: rnd.choice(["gldt-", "glrt-", "glft-", "glsoat-"]) + r(WORD, 20),
    "GitLab trigger": lambda: "glptt-" + r(HEX, 40),
    "Anthropic": lambda: "sk-ant-api03-" + r(WORD, 93) + "AA",
    "OpenAI project": lambda: "sk-proj-" + r(WORD, 74) + "T3Blbk" + "FJ" + r(WORD, 74),
    "OpenAI service": lambda: "sk-svcacct-" + r(WORD, 74) + "T3Blbk" + "FJ" + r(WORD, 74),
    "OpenAI old": lambda: "sk-" + r(ALNUM, 20) + "T3Blbk" + "FJ" + r(ALNUM, 20),
    "OpenRouter": lambda: "sk-or-v1-" + r(HEX, 64),
    "Hugging Face": lambda: "hf_" + r(UPPER + LOWER, 34),
    "Groq": lambda: "gsk_" + r(ALNUM, 52),
    "xAI": lambda: "xai-" + r(ALNUM, 80),
    "Perplexity": lambda: "pplx-" + r(ALNUM, 48),
    "Replicate": lambda: "r8_" + r(ALNUM, 37),
    "AWS key id": lambda: rnd.choice(["AKIA", "ASIA"]) + r(AWS, 16),
    "AWS Bedrock": lambda: "ABSK" + r(B64, 128),
    "Google API": lambda: "AIza" + r(WORD, 35),
    "Google OAuth secret": lambda: "GOCSPX-" + r(WORD, 28),
    "Azure AD secret": lambda: r(ALNUM, 3) + "8Q~" + r(WORD, 34),
    "Azure storage": lambda: "DefaultEndpointsProtocol=https;AccountName=acme;AccountKey=" + r(B64, 86) + "==",
    "Alibaba": lambda: "LTAI" + r(ALNUM, 20),
    "DigitalOcean": lambda: rnd.choice(["dop_v1_", "doo_v1_"]) + r(HEX, 64),
    "Cloudflare origin": lambda: "v1.0-" + r(HEX, 24) + "-" + r(HEX, 146),
    "Heroku": lambda: "HRKU-AA" + r(WORD, 58),
    "Fly.io": lambda: "fm2_" + r(B64, 120),
    "Netlify": lambda: "nfp_" + r(ALNUM, 36),
    "Supabase": lambda: "sbp_" + r(HEX, 40),
    "PlanetScale": lambda: rnd.choice(["pscale_tkn_", "pscale_pw_"]) + r(WORD, 43),
    "Databricks": lambda: "dapi" + r(HEX, 32),
    "Vault": lambda: "hvs." + r(WORD, 96),
    "Terraform Cloud": lambda: r(ALNUM, 14) + ".atlasv1." + r(WORD, 67),
    "Pulumi": lambda: "pul-" + r(HEX, 40),
    "Doppler": lambda: "dp.pt." + r(ALNUM, 43),
    "1Password": lambda: "ops_eyJ" + r(B64, 260),
    "Stripe": lambda: rnd.choice(["sk_live_", "rk_live_"]) + r(ALNUM, 24),
    "Stripe webhook": lambda: "whsec_" + r(ALNUM, 32),
    "Square": lambda: "sq0atp-" + r(WORD, 22),
    "Shopify": lambda: rnd.choice(["shpat_", "shpss_", "shpca_"]) + r(HEX, 32),
    "EasyPost": lambda: "EZAK" + r(ALNUM, 54),
    "Slack bot": lambda: "xoxb-" + r(DIGITS, 12) + "-" + r(DIGITS, 12) + "-" + r(ALNUM, 24),
    "Slack app": lambda: "xapp-1-A" + r(UPPER + DIGITS, 10) + "-" + r(DIGITS, 13) + "-" + r(HEX, 64),
    "Slack webhook": lambda: "https://hooks.slack.com/services/T" + r(UPPER + DIGITS, 10) + "/B" + r(UPPER + DIGITS, 10) + "/" + r(ALNUM, 24),
    "Discord bot": lambda: "M" + r(ALNUM, 25) + "." + r(WORD, 6) + "." + r(WORD, 38),
    "Discord webhook": lambda: "https://discord.com/api/webhooks/" + r(DIGITS, 19) + "/" + r(WORD, 68),
    "Telegram": lambda: r("123456789", 10) + ":AA" + r(WORD, 33),
    "Twilio": lambda: "SK" + r(HEX, 32),
    "SendGrid": lambda: "SG." + r(WORD, 22) + "." + r(WORD, 43),
    "Mailchimp": lambda: r(HEX, 32) + "-us" + r("12", 2),
    "Brevo": lambda: "xkeysib-" + r(HEX, 64) + "-" + r(ALNUM, 16),
    "npm": lambda: with_crc("npm_"),
    "PyPI": lambda: "pypi-AgEIcHlwaS5vcmc" + r(WORD, 150),
    "RubyGems": lambda: "rubygems_" + r(HEX, 48),
    "crates.io": lambda: "cio" + r(ALNUM, 32),
    "Docker Hub": lambda: "dckr_pat_" + r(WORD, 27),
    "Artifactory": lambda: "AKCp8" + r(ALNUM, 68),
    "Linear": lambda: "lin_api_" + r(ALNUM, 40),
    "Notion": lambda: "ntn_" + r(DIGITS, 11) + r(ALNUM, 35),
    "Postman": lambda: "PMAK-" + r(HEX, 24) + "-" + r(HEX, 34),
    "Figma": lambda: "figd_" + r(WORD, 40),
    "Atlassian": lambda: "ATATT3" + r(WORD, 186),
    "Airtable": lambda: "pat" + r(ALNUM, 14) + "." + r(HEX, 64),
    "HubSpot": lambda: "pat-na1-" + uuid(),
    "Grafana": lambda: "glsa_" + r(ALNUM, 32) + "_" + r(HEX, 8),
    "New Relic": lambda: "NRAK-" + r(UPPER + DIGITS, 27),
    "Sentry": lambda: "sntryu_" + r(HEX, 64),
    "SonarQube": lambda: rnd.choice(["squ_", "sqp_", "sqa_"]) + r(HEX, 40),
    "Tailscale": lambda: "tskey-auth-" + r(ALNUM, 17) + "-" + r(ALNUM, 32),
    "Age": lambda: "AGE-SECRET-KEY-1" + r("QPZRY9X8GF2TVDW0S3JN54KHCE6MUA7L", 58),
}

# How tokens sit in files. {t} is the token.
PLACES = [
    ("app.py", 'client = connect("{t}")'),
    ("app.ts", "const c = new Client('{t}', {{ retry: 3 }});"),
    ("prod.env", "SERVICE_VALUE={t}"),
    ("config.yml", "  auth: {t}"),
    ("data.json", '  "auth": "{t}",'),
    ("deploy.sh", "export SERVICE_VALUE={t}"),
    ("call.sh", 'curl -H "Authorization: Bearer {t}" https://api.acme.io/v1'),
    ("notes.md", "The key is {t}, ask before you use it."),
    ("log.json", '{{"text":"first line\\n{t}\\nlast line"}}'),
    ("bundle.js", "x" * 90_000 + ';f("{t}");' + "y" * 500),
]

# Values without a format of their own: only the name beside them gives them away.
NAMED = {
    "named, quoted": [
        ("app.py", 'API_KEY = "{t}"'),
        ("app.go", 'dbPassword := "{t}"'),
        ("app.ts", "  clientSecret: '{t}',"),
        ("data.json", '  "authToken": "{t}",'),
        ("data.json", '{{"id": 7, "name": "x", "api_key": "{t}"}}'),
        ("App.java", 'private static final String SECRET_KEY = "{t}";'),
        ("call.py", 'login(user="app", password="{t}")'),
    ],
    "named, bare": [
        ("prod.env", "DB_PASSWORD={t}"),
        ("config.yml", "  secret_key: {t}"),
        ("deploy.sh", "export AWS_SECRET_ACCESS_KEY={t}"),
        ("credentials", "aws_secret_access_key = {t}"),
        ("Dockerfile", "ENV API_TOKEN={t}"),
        ("deploy.sh", "tool --api-key {t} --region eu"),
    ],
    "named, header": [
        ("call.sh", "curl -H 'X-Api-Key: {t}' https://api.acme.io"),
        ("app.py", 'headers = {{"Authorization": "Bearer {t}"}}'),
    ],
}
VALUES = [lambda: r(ALNUM, 32), lambda: r(HEX, 32), lambda: r(B64, 40), lambda: uuid(), lambda: r(ALNUM + "!#%&*", 16)]

# Lines without a secret that share a shape with one.
CLEAN = [
    ("app.py", lambda: f'commit = "{r(HEX, 40)}"'),
    ("app.py", lambda: 'password = os.environ["DB_PASSWORD_2024"]'),
    ("app.ts", lambda: "const token = await getTokenFromCache2(user.id);"),
    ("config.yml", lambda: "token: ${{ secrets.DEPLOY_TOKEN_2 }}"),
    ("config.yml", lambda: f"image: registry.acme.io/api@sha256:{r(HEX, 64)}"),
    ("config.yml", lambda: "secretName: ingress-tls-2024-wildcard"),
    ("data.json", lambda: f'"integrity": "sha512-{r(B64, 86)}=="'),
    ("data.json", lambda: f'"id": "{uuid()}"'),
    ("prod.env", lambda: "API_KEY=<your-api-key-1234567>"),
    ("prod.env", lambda: "API_KEY=${VAULT_API_KEY_V2}"),
    ("app.go", lambda: "tokenURL := \"https://auth.acme.io/oauth2/v2/token\""),
    ("app.py", lambda: 'TOKEN_PATH = "/var/run/secrets/kubernetes.io/token1"'),
    ("app.rs", lambda: 'const PUBLIC_KEY_ID: &str = "projects/acme/keys/v2-signing";'),
    ("app.css", lambda: f".sk-{r(LOWER, 8)}-{r(LOWER, 8)}-{r(LOWER, 8)} {{ color: #{r(HEX, 6)}; }}"),
    ("app.py", lambda: 'token = "' + "ghp_" + "x" * 36 + '"'),
    ("notes.md", lambda: "Tokens start with " + "ghp_ or glpat- and are secret."),
    ("app.ts", lambda: 'const passwordResetTemplate = "user-password-reset-v2";'),
    ("app.py", lambda: 'SECRET_BACKEND = "django.contrib.sessions.backends.signed_cookies2"'),
]


def generate(folder):
    root, truth = pathlib.Path(folder), {}

    def put(kind, n, name, line):
        path = f"{re.sub('[^a-z0-9]+', '-', kind.lower())}/{n:02}-{name}"
        (root / path).parent.mkdir(parents=True, exist_ok=True)
        (root / path).write_text(f"first line\n{line}\nlast line\n")
        truth[path] = kind

    for kind, make in FORMATS.items():
        for n, (name, place) in enumerate(PLACES * 2):
            put(kind, n, name, place.format(t=make()))
    for n, (name, place) in enumerate(PLACES * 2):
        put("JWT", n, name, place.format(t=jwt()))
        kind = rnd.choice(["RSA ", "EC ", "OPENSSH ", ""])
        first, last = (f"-----{word} {kind}PRIVATE KEY-----" for word in ("BEGIN", "END"))
        block = "\n".join([first, *(r(B64, 64) for _ in range(6)), last])
        put("private key", n, name, place.format(t=block if name in ("notes.md", "config.yml") else block.replace("\n", "\\n")))
        put("password in a URL", n, name, place.format(t=f"postgres://app:{r(ALNUM, 16)}@db.acme.io/main"))
    for kind, places in NAMED.items():
        for n, (name, place) in enumerate(places * len(VALUES)):
            value = VALUES[n % len(VALUES)]()
            put(kind, n, name, place.format(t=value))
    for n, (name, line) in enumerate(CLEAN * 5):
        put("clean", n, name, line())
    (root / "truth.json").write_text(json.dumps(truth))


def report(path):
    """Findings as (file, line, kind), from gitleaks, `cz-rs scan --json` or the text output."""
    text = pathlib.Path(path).read_text()
    if text.lstrip()[:1] in "[{":
        data = json.loads(text)
        if isinstance(data, dict):
            data = data["findings"]
        return {(f.get("File") or f["path"], f.get("StartLine") or f["line"], f.get("RuleID") or f["kind"]) for f in data}
    found = re.findall(r"^(?:error|warning): (.+?):(\d+): (.+)$", text, re.M)
    return {(path, int(line), kind) for path, line, kind in found}


def reports(args):
    return {name: report(path) for name, path in (a.split("=", 1) for a in args)}


def score(folder, args):
    truth = json.loads((pathlib.Path(folder) / "truth.json").read_text())
    names, kinds = reports(args), list(dict.fromkeys(truth.values()))
    files = {name: {f[0] for f in found} for name, found in names.items()}
    total = collections.Counter(truth.values())
    print(f"{'made-up secrets found':32}{'of':>6}" + "".join(f"{n:>12}" for n in names))
    sums = collections.Counter()
    for kind in kinds:
        hits = {n: sum(k == kind and p in files[n] for p, k in truth.items()) for n in names}
        if kind == "clean":
            clean = hits
            continue
        sums.update(hits)
        print(f"{kind:32}{total[kind]:>6}" + "".join(f"{hits[n]:>12}" for n in names))
    planted = sum(total.values()) - total["clean"]
    print(f"{'recall':32}{planted:>6}" + "".join(f"{sums[n] / planted:>12.1%}" for n in names))
    print(f"{'false alarms, look-alikes':32}{total['clean']:>6}" + "".join(f"{clean[n]:>12}" for n in names))


def count(args):
    for name, found in reports(args).items():
        kinds = collections.Counter(kind for _, _, kind in found).most_common()
        print(f"{name}: {len(found)}  " + ", ".join(f"{k} {n}" for k, n in kinds))


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["generate", folder]:
            generate(folder)
        case ["score", folder, *args]:
            score(folder, args)
        case ["count", *args]:
            count(args)
        case _:
            sys.exit(__doc__)
