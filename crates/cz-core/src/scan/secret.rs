//! Recognises secrets in one line of text. Formats come from the documentation of each provider
//! and were compared with the rules of gitleaks (MIT licence, github.com/gitleaks/gitleaks).

/// What a token holds after its prefix.
#[derive(Clone, Copy)]
enum Set {
    Hex,
    /// Upper case and digits.
    Upper,
    Alnum,
    /// `Alnum` with `_` and `-`.
    Word,
    /// `Word` with `.`.
    Dots,
    /// `Alnum` with `+` and `/`.
    Base64,
}
use Set::{Alnum, Base64, Dots, Hex, Upper, Word};

impl Set {
    fn has(self, b: u8) -> bool {
        match self {
            Hex => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
            Upper => b.is_ascii_digit() || b.is_ascii_uppercase(),
            Alnum => b.is_ascii_alphanumeric(),
            Word => is_token_byte(b),
            Dots => is_token_byte(b) || b == b'.',
            Base64 => b.is_ascii_alphanumeric() || b == b'+' || b == b'/',
        }
    }
}

/// A secret in a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Secret<'a> {
    pub kind: &'a str,
    /// The gitleaks rule for the same thing, or nothing.
    pub rule: &'static str,
    /// Never printed: only compared with the words that a person accepts.
    pub value: &'a str,
}

const ANY: usize = usize::MAX;

/// Prefix, what follows it, shortest and longest length of that, what it is, and the name of the
/// gitleaks rule for it, if there is one. Sorted by first letter; with the same start, the longer
/// prefix comes first.
#[rustfmt::skip]
const TOKENS: &[(&str, Set, usize, usize, &str, &str)] = &[
    ("ABIA", Alnum, 16, 16, "AWS key", "aws-access-token"),
    ("ABSK", Base64, 100, ANY, "AWS key", "aws-amazon-bedrock-api-key-long-lived"),
    ("ACCA", Alnum, 16, 16, "AWS key", "aws-access-token"),
    ("AGE-SECRET-KEY-1", Upper, 58, 58, "age key", "age-secret-key"),
    ("AIza", Word, 35, 35, "Google key", "gcp-api-key"),
    ("AKCp", Alnum, 60, ANY, "Artifactory key", "artifactory-api-key"),
    ("AKIA", Alnum, 16, 16, "AWS key", "aws-access-token"),
    ("ASIA", Alnum, 16, 16, "AWS key", "aws-access-token"),
    ("ATATT3", Word, 100, ANY, "Atlassian token", "atlassian-api-token"),
    ("ATBB", Alnum, 32, 32, "Bitbucket password", ""),
    ("ATCTT3", Word, 80, ANY, "Bitbucket token", ""),
    ("CLOJARS_", Alnum, 60, 60, "Clojars token", "clojars-api-token"),
    ("EZAK", Alnum, 54, 54, "EasyPost key", "easypost-api-token"),
    ("GOCSPX-", Word, 28, 28, "Google OAuth secret", ""),
    ("HRKU-AA", Word, 50, ANY, "Heroku key", "heroku-api-key-v2"),
    ("LTAI", Alnum, 16, 20, "Alibaba key", "alibaba-access-key-id"),
    ("NRAK-", Upper, 27, 27, "New Relic key", "new-relic-user-api-key"),
    ("PMAK-", Word, 59, 59, "Postman key", "postman-api-token"),
    ("SG.", Dots, 66, 66, "SendGrid key", "sendgrid-api-token"),
    ("SK", Hex, 32, 32, "Twilio key", "twilio-api-key"),
    ("api_org_", Alnum, 34, 34, "Hugging Face token", "huggingface-organization-api-token"),
    ("bkua_", Hex, 40, 40, "Buildkite token", ""),
    ("cio", Alnum, 32, 32, "crates.io token", ""),
    ("dapi", Hex, 32, 32, "Databricks token", "databricks-api-token"),
    ("dckr_oat_", Word, 27, ANY, "Docker token", ""),
    ("dckr_pat_", Word, 27, ANY, "Docker token", ""),
    ("doo_v1_", Hex, 64, 64, "DigitalOcean token", "digitalocean-access-token"),
    ("dop_v1_", Hex, 64, 64, "DigitalOcean token", "digitalocean-pat"),
    ("dor_v1_", Hex, 64, 64, "DigitalOcean token", "digitalocean-refresh-token"),
    ("dp.ct.", Alnum, 40, ANY, "Doppler token", ""),
    ("dp.pt.", Alnum, 40, ANY, "Doppler token", "doppler-api-token"),
    ("dp.sa.", Alnum, 40, ANY, "Doppler token", ""),
    ("dp.st.", Dots, 40, ANY, "Doppler token", ""),
    ("dt0c01.", Dots, 80, ANY, "Dynatrace token", "dynatrace-api-token"),
    ("duffel_live_", Word, 43, ANY, "Duffel token", "duffel-api-token"),
    ("figd_", Word, 38, ANY, "Figma token", ""),
    ("fm2_", Base64, 100, ANY, "Fly.io token", "flyio-access-token"),
    ("fo1_", Word, 43, 43, "Fly.io token", "flyio-access-token"),
    ("ghp_", Word, 36, ANY, "GitHub token", "github-pat"),
    ("gho_", Word, 36, ANY, "GitHub token", "github-oauth"),
    ("ghr_", Word, 36, ANY, "GitHub token", "github-refresh-token"),
    ("ghs_", Dots, 36, ANY, "GitHub token", "github-app-token"),
    ("ghu_", Word, 36, ANY, "GitHub token", "github-app-token"),
    ("github_pat_", Word, 40, ANY, "GitHub token", "github-fine-grained-pat"),
    ("glagent-", Word, 50, ANY, "GitLab token", "gitlab-kubernetes-agent-token"),
    ("glcbt-", Word, 20, ANY, "GitLab token", "gitlab-cicd-job-token"),
    ("gldt-", Word, 20, ANY, "GitLab token", "gitlab-deploy-token"),
    ("glffct-", Word, 20, ANY, "GitLab token", "gitlab-feature-flag-client-token"),
    ("glft-", Word, 20, ANY, "GitLab token", "gitlab-feed-token"),
    ("glimt-", Word, 25, ANY, "GitLab token", "gitlab-incoming-mail-token"),
    ("gloas-", Word, 64, ANY, "GitLab token", "gitlab-oauth-app-secret"),
    ("glpat-", Word, 20, ANY, "GitLab token", "gitlab-pat"),
    ("glptt-", Hex, 40, 40, "GitLab token", "gitlab-ptt"),
    ("glrt-", Word, 20, ANY, "GitLab token", "gitlab-runner-authentication-token"),
    ("glrtr-", Word, 20, ANY, "GitLab token", ""),
    ("glsoat-", Word, 20, ANY, "GitLab token", "gitlab-scim-token"),
    ("glwt-", Word, 20, ANY, "GitLab token", ""),
    ("glc_eyJ", Base64, 40, ANY, "Grafana token", "grafana-cloud-api-token"),
    ("glsa_", Word, 41, 41, "Grafana token", "grafana-service-account-token"),
    ("gsk_", Alnum, 48, ANY, "Groq key", ""),
    ("hf_", Alnum, 30, ANY, "Hugging Face token", "huggingface-access-token"),
    ("hvb.", Word, 100, ANY, "Vault token", "vault-batch-token"),
    ("hvs.", Word, 24, ANY, "Vault token", "vault-service-token"),
    ("lin_api_", Alnum, 32, ANY, "Linear key", "linear-api-key"),
    ("lsv2_", Word, 40, ANY, "LangSmith key", ""),
    ("nfp_", Alnum, 36, ANY, "Netlify token", ""),
    ("npm_", Alnum, 36, ANY, "npm token", "npm-access-token"),
    ("ntn_", Alnum, 40, ANY, "Notion token", "notion-api-token"),
    ("ops_eyJ", Base64, 200, ANY, "1Password token", "1password-service-account-token"),
    ("oy2", Alnum, 43, 43, "NuGet key", ""),
    ("pat-eu1-", Word, 36, 36, "HubSpot token", ""),
    ("pat-na1-", Word, 36, 36, "HubSpot token", ""),
    ("pat", Dots, 79, 79, "Airtable token", "airtable-personnal-access-token"),
    ("phx_", Alnum, 40, ANY, "PostHog key", ""),
    ("pplx-", Alnum, 40, ANY, "Perplexity key", "perplexity-api-key"),
    ("pscale_oauth_", Dots, 32, ANY, "PlanetScale token", "planetscale-oauth-token"),
    ("pscale_pw_", Dots, 32, ANY, "PlanetScale password", "planetscale-password"),
    ("pscale_tkn_", Dots, 32, ANY, "PlanetScale token", "planetscale-api-token"),
    ("pul-", Hex, 40, 40, "Pulumi token", "pulumi-api-token"),
    ("pypi-", Word, 50, ANY, "PyPI token", "pypi-upload-token"),
    ("r8_", Alnum, 37, 37, "Replicate token", ""),
    ("rk_live_", Alnum, 20, ANY, "Stripe key", "stripe-access-token"),
    ("rubygems_", Hex, 48, 48, "RubyGems key", "rubygems-api-token"),
    ("sbp_", Hex, 40, 40, "Supabase token", ""),
    ("sb_secret_", Word, 30, ANY, "Supabase key", ""),
    ("secret_", Alnum, 43, 43, "Notion token", ""),
    ("sgp_", Word, 40, ANY, "Sourcegraph token", "sourcegraph-access-token"),
    ("shpat_", Hex, 32, 32, "Shopify token", "shopify-access-token"),
    ("shpca_", Hex, 32, 32, "Shopify token", "shopify-custom-access-token"),
    ("shppa_", Hex, 32, 32, "Shopify token", "shopify-private-app-access-token"),
    ("shpss_", Hex, 32, 32, "Shopify secret", "shopify-shared-secret"),
    ("sk-admin-", Word, 40, ANY, "OpenAI key", "openai-api-key"),
    ("sk-ant-", Word, 40, ANY, "Anthropic key", "anthropic-api-key"),
    ("sk-or-v1-", Word, 40, ANY, "OpenRouter key", ""),
    ("sk-proj-", Word, 40, ANY, "OpenAI key", "openai-api-key"),
    ("sk-svcacct-", Word, 40, ANY, "OpenAI key", "openai-api-key"),
    ("sk-", Alnum, 32, ANY, "API key", "openai-api-key"),
    ("sk_live_", Alnum, 20, ANY, "Stripe key", "stripe-access-token"),
    ("sntrys_", Base64, 40, ANY, "Sentry token", "sentry-org-token"),
    ("sntryu_", Hex, 64, 64, "Sentry token", "sentry-user-token"),
    ("sq0atp-", Word, 22, 22, "Square token", "square-access-token"),
    ("sq0csp-", Word, 43, 43, "Square secret", ""),
    ("sqa_", Hex, 40, 40, "SonarQube token", ""),
    ("sqp_", Hex, 40, 40, "SonarQube token", ""),
    ("squ_", Hex, 40, 40, "SonarQube token", ""),
    ("tfp_", Word, 40, ANY, "Typeform token", ""),
    ("tskey-", Word, 20, ANY, "Tailscale key", ""),
    ("v1.0-", Word, 171, 171, "Cloudflare key", "cloudflare-origin-ca-key"),
    ("whsec_", Base64, 24, ANY, "webhook secret", ""),
    ("xai-", Alnum, 70, ANY, "xAI key", ""),
    ("xapp-", Word, 40, ANY, "Slack token", "slack-app-token"),
    ("xkeysib-", Word, 80, 81, "Brevo key", "sendinblue-api-token"),
    ("xoxa-", Word, 20, ANY, "Slack token", "slack-legacy-workspace-token"),
    ("xoxb-", Word, 20, ANY, "Slack token", "slack-bot-token"),
    ("xoxe", Dots, 100, ANY, "Slack token", "slack-config-access-token"),
    ("xoxp-", Word, 20, ANY, "Slack token", "slack-user-token"),
    ("xoxr-", Word, 20, ANY, "Slack token", "slack-legacy-workspace-token"),
    ("xoxs-", Word, 20, ANY, "Slack token", "slack-legacy-token"),
    ("ya29.", Word, 60, ANY, "Google token", ""),
];

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

pub(super) fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_-".contains(c)
}

/// How many bytes at the start of `text` belong to `set`. Stops after `limit`, so that a line
/// of repeated prefixes costs no more than any other.
fn run(text: &[u8], set: Set, limit: usize) -> usize {
    let text = &text[..text.len().min(limit)];
    text.iter().position(|&b| !set.has(b)).unwrap_or(text.len())
}

/// Whether `text`, which follows a prefix, has the right shape.
fn after_prefix(text: &str, set: Set, least: usize, most: usize) -> bool {
    // Enough of a long token to know that it is one.
    let limit = if most == ANY { least } else { most + 1 };
    let mut length = run(text.as_bytes(), set, limit);
    if most != ANY && matches!(set, Dots) && text[..length].ends_with('.') {
        length -= 1;
    }
    let next = text.as_bytes().get(length);
    // `ASIA_PACIFIC` and `npm_config_x` are names: a token does not go on with `_`.
    let ends = |b: &u8| set.has(*b) || !is_token_byte(*b);
    let fits = (least..=most).contains(&length) && next.is_none_or(ends);
    fits && !is_placeholder(&text[..length])
}

fn known_token(text: &str) -> Option<Secret<'_>> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at + 20 <= bytes.len() {
        if !is_token_byte(bytes[at]) {
            at += 1;
            continue;
        }
        // In `\nghp_...`, `\u0022ghp_...` and `%20ghp_...` the token starts inside the word.
        let skip = match at.checked_sub(1).map(|b| bytes[b]) {
            Some(b'\\') if b"nrt".contains(&bytes[at]) => 1,
            Some(b'\\') if bytes[at] == b'x' => 3,
            Some(b'\\') if bytes[at] == b'u' => 5,
            Some(b'%') => 2,
            _ => 0,
        };
        let found = token_at(&text[at..])
            .or_else(|| (skip > 0).then(|| token_at(text.get(at + skip..)?))?);
        if found.is_some() {
            return found;
        }
        let end = at + run(&bytes[at..], Word, ANY);
        // Behind a word of its own, as in `tok_ghp_...`.
        let mut inside = (at..end).filter(|&i| bytes[i] == b'_');
        let found = inside.find_map(|i| {
            let shape = prefix_at(&text[i + 1..])?;
            Some(whole(&text[i + 1..], shape))
        });
        if found.is_some() {
            return found;
        }
        at = end;
    }
    None
}

/// The token at the start of `text`.
fn token_at(text: &str) -> Option<Secret<'_>> {
    Some(whole(text, shape_at(text)?))
}

fn whole<'a>(text: &'a str, (kind, rule): (&'static str, &'static str)) -> Secret<'a> {
    // To its end, also where fewer characters were enough to know it.
    let end = |c: char| c.is_whitespace() || "\"'`,;()<>\\".contains(c);
    let value = &text[..text.find(end).unwrap_or(text.len())];
    Secret { kind, rule, value }
}

/// The format in `TOKENS` that the text starts with.
fn prefix_at(text: &str) -> Option<(&'static str, &'static str)> {
    let first = *text.as_bytes().first()?;
    let from = TOKENS.partition_point(|t| t.0.as_bytes()[0] < first);
    for &(prefix, set, least, most, kind, rule) in &TOKENS[from..] {
        if prefix.as_bytes()[0] != first {
            break;
        }
        let rest = text.strip_prefix(prefix);
        if rest.is_some_and(|t| after_prefix(t, set, least, most)) {
            return Some((kind, rule));
        }
    }
    None
}

/// What the text starts with, and the gitleaks rule for that.
fn shape_at(text: &str) -> Option<(&'static str, &'static str)> {
    if let Some(found) = prefix_at(text) {
        return Some(found);
    }
    let bytes = text.as_bytes();
    let first = *bytes.first()?;
    // Formats that a prefix alone does not tell.
    let part = |at: usize, set| run(bytes.get(at..).unwrap_or_default(), set, 200);
    if bytes.starts_with(b"eyJ") {
        let head = run(bytes, Word, 4_000);
        let body = bytes.get(head..).unwrap_or_default();
        let length = run(body.get(1..).unwrap_or_default(), Word, 4_000);
        let sign = body.get(length + 2..).unwrap_or_default();
        let is_jwt = body.starts_with(b".eyJ") && body.get(length + 1) == Some(&b'.');
        return (is_jwt && run(sign, Word, 20) == 20).then_some(("signed token (JWT)", "jwt"));
    }
    if (b'M'..=b'O').contains(&first) && (24..=28).contains(&part(0, Alnum)) {
        let id = part(0, Alnum);
        let dots = bytes.get(id) == Some(&b'.') && bytes.get(id + 7) == Some(&b'.');
        let fits = dots && part(id + 1, Word) == 6 && (27..=40).contains(&part(id + 8, Word));
        return fits.then_some(("Discord token", "discord-api-token"));
    }
    if part(0, Hex) == 32 && bytes[32..].starts_with(b"-us") && part(35, Upper) > 0 {
        return Some(("Mailchimp key", "mailchimp-api-key"));
    }
    let bot = (8..=10).contains(&run(bytes, Upper, 11)) && first.is_ascii_digit();
    if bot && bytes[8..].iter().take(3).any(|&b| b == b':') {
        let id = run(bytes, Upper, 11);
        let fits = bytes[id..].starts_with(b":AA") && part(id + 1, Word) == 35;
        return fits.then_some(("Telegram token", "telegram-bot-api-token"));
    }
    let id = part(0, Alnum);
    if id == 14 && bytes[id..].starts_with(b".atlasv1.") && part(id + 9, Word) >= 60 {
        return Some(("Terraform token", "hashicorp-tf-api-token"));
    }
    // Azure: three characters, a digit, `Q~`.
    let azure = bytes.get(4..6) == Some(b"Q~") && bytes[3].is_ascii_digit();
    let long = bytes
        .get(6..)
        .is_some_and(|b| b.iter().take(31).all(|&b| Dots.has(b) || b == b'~'));
    (azure && long && bytes.len() >= 37).then_some(("Azure secret", "azure-ad-client-secret"))
}

/// Whether gitleaks has a rule of this name for a format that is known here.
pub(super) fn is_rule(name: &str) -> bool {
    !name.is_empty() && TOKENS.iter().any(|t| t.5 == name)
}

/// Formats of the user's own config: a prefix, and how many characters follow it at least.
pub(super) fn custom<'a>(tokens: &'a super::Tokens, text: &'a str) -> Option<Secret<'a>> {
    tokens.iter().find_map(|(prefix, token)| {
        let mut places = text.match_indices(prefix.as_str());
        places.find_map(|(at, _)| {
            let inside = text[..at].ends_with(is_token_char);
            let rest = &text[at + prefix.len()..];
            let fits = !inside && after_prefix(rest, Dots, token.length, ANY);
            fits.then_some(Secret {
                kind: &token.name,
                rule: "",
                value: &text[at..],
            })
        })
    })
}

/// Addresses and settings that let anyone who knows them in.
fn secret_address(text: &str) -> Option<(&'static str, &'static str)> {
    let after = |marker: &str| text.split_once(marker).map(|t| t.1.as_bytes());
    if after("hooks.slack.com/services/T").is_some_and(|t| run(t, Base64, 40) == 40) {
        return Some(("Slack webhook", "slack-webhook-url"));
    }
    if let Some(rest) = after("/api/webhooks/").filter(|_| text.contains("discord")) {
        let id = run(rest, Hex, 21);
        let key = rest.get(id + 1..).unwrap_or_default();
        if id >= 17 && run(key, Word, 60) == 60 {
            return Some(("Discord webhook", ""));
        }
    }
    let azure = after("AccountKey=").is_some_and(|t| run(t, Base64, 86) == 86);
    azure.then_some(("Azure storage key", ""))
}

/// A format that is clear without the words around it.
pub(super) fn known_format(text: &str) -> Option<Secret<'_>> {
    let address = |(kind, rule)| Secret {
        kind,
        rule,
        value: text,
    };
    known_token(text).or_else(|| secret_address(text).map(address))
}

pub(super) fn secret<'a>(path: &str, text: &'a str) -> Option<Secret<'a>> {
    // One unbroken header, so code that only looks for the header is not a key.
    let header = text
        .split_once("-----BEGIN ")
        .and_then(|t| t.1.split_once("-----"));
    // Nothing but the header in quotes is code that looks for one.
    let is_key = |(kind, rest): (&str, &str)| {
        kind.contains("PRIVATE KEY") && !rest.starts_with(['"', '\'', '`'])
    };
    if header.is_some_and(is_key) {
        let (kind, rule) = ("private key", "private-key");
        let value = text;
        return Some(Secret { kind, rule, value });
    }
    if let Some(found) = known_format(text) {
        return Some(found);
    }
    if let Some(value) = password_in_url(text) {
        let (kind, rule) = ("password in a URL", "");
        return Some(Secret { kind, rule, value });
    }
    let (kind, rule) = ("value that looks like a secret", "generic-api-key");
    assigned_secret(path, text).map(|value| Secret { kind, rule, value })
}

fn is_placeholder(value: &str) -> bool {
    let lower = value.to_lowercase();
    let words = [
        "example",
        "placeholder",
        "changeme",
        "change-me",
        "change_me",
        "your",
        "xxxx",
        "dummy",
        "fake",
        "redacted",
        "todo",
        "****",
        "....",
        "test",
    ];
    let first = value.chars().next();
    // `12345678` and `abcdefgh` are typed by a person who needs an example.
    let mut steps = 0;
    let counts = value.as_bytes().windows(2).any(|w| {
        steps = if w[1] == w[0].wrapping_add(1) {
            steps + 1
        } else {
            0
        };
        steps == 7
    });
    counts
        || words.iter().any(|w| lower.contains(w))
        || value.starts_with(['$', '<', '{', '%', '['])
        || value.chars().all(|c| Some(c) == first)
}

fn password_in_url(text: &str) -> Option<&str> {
    text.match_indices("://").find_map(|(at, _)| {
        let rest = &text[at + 3..];
        let end = rest.find(|c: char| c.is_whitespace() || "/\"'`<>?#".contains(c));
        let host = &rest[..end.unwrap_or(rest.len())];
        let (login, server) = host.rsplit_once('@')?;
        // Only this machine, or an address that documentation uses.
        let server = format!(".{}", server.split(':').next().unwrap_or_default());
        let local = [".localhost", ".127.0.0.1", ".example.com", ".example.org"];
        if local.iter().any(|l| server.ends_with(l)) {
            return None;
        }
        login
            .split_once(':')
            .filter(|(user, p)| {
                // `root:root` and the like are local defaults.
                let common = ["password", "pass", "postgres", "secret"];
                let is_common = common.contains(&p.to_lowercase().as_str());
                let is_syntax = p.contains(['(', ')', '[', ']', '{', '\\']);
                p.len() >= 4 && !is_syntax && p != user && !is_placeholder(p) && !is_common
            })
            .map(|(_, p)| p)
    })
}

/// `api_key = "..."`, `API_KEY=...`, `--api-key ...` and `Authorization: Bearer ...`.
fn assigned_secret<'a>(path: &str, text: &'a str) -> Option<&'a str> {
    // What `secret_value` asks of a value, for the whole word around it.
    let may_hold = |word: &str| {
        word.len() >= 12
            && word.bytes().any(|b| b.is_ascii_digit())
            && word.bytes().any(|b| b.is_ascii_alphabetic())
    };
    if !text.split_whitespace().any(may_hold) {
        return None;
    }
    if let Some(value) = bare_password(path, text) {
        return Some(value);
    }
    if !text.contains(['=', ':']) && !text.contains(" --") && !text.contains("</") {
        return None;
    }
    let settings = [
        ".env",
        ".yml",
        ".yaml",
        ".ini",
        ".toml",
        ".conf",
        ".cfg",
        ".properties",
        ".tfvars",
        ".sh",
        "Dockerfile",
        "credentials",
    ];
    let name = path.rsplit('/').next().unwrap_or(path);
    // Lock files are full of checksums, and hold no secrets.
    if ["go.sum", "package-lock.json", "pnpm-lock.yaml"].contains(&name) || name.ends_with(".lock")
    {
        return None;
    }
    if let Some(value) = authorization(text) {
        return Some(value);
    }
    if let Some(value) = curl_login(text) {
        return Some(value);
    }
    let settings = settings.iter().any(|s| name.contains(s));
    let mut start = 0;
    for part in text.split_inclusive([',', ';', '{', '(']) {
        let from = start;
        start += part.len();
        let Some(name_end) = secret_name(part) else {
            continue;
        };
        let is_flag = part[..name_end].rsplit(' ').next();
        if is_flag.is_some_and(|f| f.starts_with("--")) && part[name_end..].starts_with(' ') {
            if let Some(value) = secret_value(&text[from + name_end..], settings) {
                return Some(value);
            }
        }
        let after = &text[from + name_end..];
        // `<password>...</password>`
        let element = after.strip_prefix('>').and_then(|t| t.split_once("</"));
        if let Some(value) = element.and_then(|(inner, _)| secret_value(inner, true)) {
            return Some(value);
        }
        // `DB_PASSWORD=...` is a setting in any file.
        let word = |c: char| !is_token_char(c);
        let word = part[..name_end].rsplit(word).next().unwrap_or_default();
        if after.starts_with('=') && !word.contains(|c: char| c.is_ascii_lowercase()) {
            let value = secret_value(after, true);
            let value = value.filter(|v| switches(v) >= 3 && !v.contains('.'));
            if value.is_some() {
                return value;
            }
        }
        // More than one sign, because a type can stand in between: `KEY: &str = "..."`.
        let signs = part[name_end..].match_indices(['=', ':']).take(4);
        for (at, _) in signs {
            if let Some(value) = secret_value(&text[from + name_end + at + 1..], settings) {
                return Some(value);
            }
        }
    }
    None
}

/// `Authorization: Bearer ...` and the like, in a header or in code.
fn authorization(text: &str) -> Option<&str> {
    let kinds = ["Bearer ", "bearer ", "Basic ", "Token ", "token "];
    kinds.iter().find_map(|kind| {
        let (before, value) = text.split_once(kind)?;
        let before = before.to_ascii_lowercase();
        secret_value(value, false).filter(|_| before.contains("authorization"))
    })
}

/// `mysql -p...`, `sshpass -p ...` and the lines of `.netrc`, where no sign stands before it.
fn bare_password<'a>(path: &str, text: &'a str) -> Option<&'a str> {
    let after = |mark: &str| text.split_once(mark).map(|t| t.1);
    if path.ends_with("netrc") || (text.contains("machine ") && text.contains(" login ")) {
        return secret_value(after("password ")?, true);
    }
    if let Some(value) = after("sshpass -p") {
        return secret_value(value, true);
    }
    let (_, value) = after("mysql")
        .or_else(|| after("mariadb"))?
        .split_once(" -p")?;
    // With a space, the next word is the name of the database.
    secret_value(value, true).filter(|_| !value.starts_with(' '))
}

/// `curl -u name:password`
fn curl_login(text: &str) -> Option<&str> {
    let (_, options) = text.split_once("curl")?;
    let mut login = [" -u ", " --user "].iter();
    let login = login.find_map(|o| options.split_once(o))?.1;
    let login = login.trim_start_matches(['"', '\'']);
    let end = login.find(|c: char| c.is_whitespace() || "\"'".contains(c));
    let (_, password) = login[..end.unwrap_or(login.len())].split_once(':')?;
    secret_value(password, true)
}

/// Where a name such as `api_key` ends. Names of things around a secret, such as `token_url`
/// and `secretName`, don't count, and neither do the one-time tokens of web forms.
fn secret_name(text: &str) -> Option<usize> {
    let text = text.to_ascii_lowercase().replace('-', "_");
    let names = [
        "password",
        "passwd",
        "passphrase",
        "pwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "private_key",
        "privatekey",
        "access_key",
        "accesskey",
        "account_key",
        "auth_key",
        "authkey",
        "encryption_key",
        "encryptionkey",
        "signing_key",
        "signingkey",
    ];
    let around = [
        "name", "url", "uri", "path", "endpoint", "arn", "type", "iz", "file", "header", "field",
        "ref", "count", "hash", "digest",
    ];
    if text.contains("csrf") || text.contains("authenticity_token") {
        return None;
    }
    let ends = |name: &&str| {
        let mut places = text
            .match_indices(name)
            .map(|(at, _)| (at, at + name.len()));
        let found = places.find(|&(at, end)| {
            let rest = &text[end..];
            // The number of a token, and the public name of a .NET library.
            if *name == "token" && (rest.starts_with("_id") || text[..at].ends_with("publickey")) {
                return false;
            }
            let rest = rest.strip_prefix('s').unwrap_or(rest);
            let rest = rest.strip_prefix('_').unwrap_or(rest);
            !around.iter().any(|a| rest.starts_with(a))
        });
        found.map(|(_, end)| end)
    };
    names.iter().filter_map(ends).min()
}

fn secret_value(text: &str, settings: bool) -> Option<&str> {
    let value = text.trim_start_matches(['=', ':', ' ', '\t']);
    let quote = value.chars().next().filter(|q| "\"'`".contains(*q));
    let value = match quote {
        Some(quote) => value[1..].split(quote).next().unwrap_or_default(),
        None => {
            let bare = |c: char| c.is_ascii_alphanumeric() || "_-+/=.".contains(c);
            let end = value.find(|c| !bare(c)).unwrap_or(value.len());
            let closes = |c: char| c.is_whitespace() || ",;}\"'\\".contains(c);
            match value[end..].chars().next().is_none_or(closes) {
                true => &value[..end],
                false => "",
            }
        }
    };
    // Code can hold a name there, so without quotes only a random value counts.
    let random = value.len() >= 16 && switches(value) >= 3 && !value.contains('.');
    let hash = [
        "pbkdf2_", "$2", "$6$", "$argon2", "bcrypt", "sha1-", "sha256-", "sha384-", "sha512-",
    ];
    let is_secret = value.len() >= 12
        && (quote.is_some() || settings || random)
        && !value.contains(|c: char| c.is_whitespace() || "\"(),".contains(c))
        && !value.contains("://")
        && !hash.iter().any(|h| value.starts_with(h))
        && value.chars().any(|c| c.is_ascii_digit())
        && value.chars().any(|c| c.is_ascii_alphabetic())
        && !is_placeholder(value)
        && !is_plain_name(value)
        && entropy(value) >= 3.0;
    is_secret.then_some(value)
}

/// How often letters and digits take turns.
fn switches(text: &str) -> usize {
    let digits = text.bytes().map(|b| b.is_ascii_digit());
    let next = digits.clone().skip(1);
    digits.zip(next).filter(|(a, b)| a != b).count()
}

/// Several ordinary words, such as `my-app-tls-v2` or `meta-llama/Llama-3.1-8B`. In random text
/// letters and digits alternate.
fn is_plain_name(value: &str) -> bool {
    let is_word = |word: &str| word.len() <= 4 || switches(word) <= 1;
    let mut words = value.split(|c: char| !c.is_ascii_alphanumeric());
    value.contains(['-', '_', '.', '/', ':']) && words.all(is_word)
}

/// Bits per byte. Words and repeated patterns score low, random text high.
fn entropy(text: &str) -> f64 {
    let mut counts = [0u32; 256];
    for b in text.bytes() {
        counts[usize::from(b)] += 1;
    }
    let shares = counts.iter().filter(|&&n| n > 0);
    let shares = shares.map(|&n| f64::from(n) / text.len() as f64);
    shares.map(|p| -p * p.log2()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Joined at run time, so this file holds nothing that scanners would report.
    fn fake(prefix: &str, length: usize) -> String {
        let body = "a8Kd02mQzR7vLx5TnB3cWy9JpHs4Gf6E"
            .chars()
            .cycle()
            .take(length);
        prefix.chars().chain(body).collect()
    }

    #[test]
    fn s2_finds_secrets() {
        for (prefix, length) in [("ghp_", 36), ("sk-ant-", 60), ("AKIA", 16), ("xoxb-", 30)] {
            let line = format!("let x = \"{}\";", fake(prefix, length));
            assert!(secret("a.rs", &line).is_some(), "{prefix}");
        }
        let value = fake("", 24);
        assert!(secret("a.py", &format!("API_KEY = '{value}'")).is_some());
        assert!(secret("prod.env", &format!("DB_PASSWORD={value}")).is_some());
        assert!(secret("a", &format!("{}RSA PRIVATE KEY-----", "-----BEGIN ")).is_some());
        assert!(secret(
            "a",
            "t.contains(\"-----BEGIN \") && t.contains(\"PRIVATE KEY\")"
        )
        .is_none());
        assert!(secret("a", &format!("postgres://app:{value}@db/x")).is_some());
    }

    #[test]
    fn l3_finds_every_known_prefix_and_no_shorter_one() {
        assert!(TOKENS.is_sorted_by_key(|t| t.0.as_bytes()[0]));
        for &(prefix, set, least, _, kind, _) in TOKENS {
            let body = |length| {
                let hex = fake("", 32).to_lowercase() + "0f3b9d27c1e85a46";
                let all = hex + &fake("", 32);
                let all: Vec<_> = all.chars().filter(|c| set.has(*c as u8)).collect();
                all.into_iter().cycle().take(length).collect::<String>()
            };
            let place = |token| format!("f(\"{token}\")");
            let found = |text: &str| secret("a.rs", text).map(|s| s.kind.to_string());
            let whole = place(prefix.to_string() + &body(least));
            assert_eq!(found(&whole).as_deref(), Some(kind), "{prefix}");
            let short = place(prefix.to_string() + &body(least - 1));
            assert_ne!(found(&short).as_deref(), Some(kind), "short {prefix}");
        }
    }

    #[test]
    fn l3_finds_shapes_without_a_prefix() {
        let (a, hex) = (|n| fake("", n), "a8d02e7f5b3c9146");
        for (kind, token) in [
            ("signed token (JWT)", format!("eyJ{0}.eyJ{0}.{0}", a(24))),
            ("Discord token", format!("M{}.{}.{}", a(25), a(6), a(38))),
            ("Mailchimp key", format!("{hex}{hex}-us12")),
            ("Telegram token", format!("7391826405:AA{}", a(33))),
            ("Terraform token", format!("{}.atlasv1.{}", a(14), a(67))),
            ("Azure secret", format!("aB38Q~{}", a(34))),
            ("Azure storage key", format!("AccountKey={}==", a(86))),
            (
                "Slack webhook",
                format!(
                    "https://hooks.slack.com/services/T{0}/B{0}/{1}",
                    a(10),
                    a(24)
                ),
            ),
            (
                "Discord webhook",
                format!(
                    "https://discord.com/api/webhooks/123456789012345678/{}",
                    a(68)
                ),
            ),
        ] {
            for text in [format!("x = f({token})"), token] {
                assert_eq!(secret("a.rs", &text).map(|s| s.kind), Some(kind));
            }
        }
        for text in ["first\\n", "first\\t", "a%20", "a=", "a "] {
            let text = text.to_string() + &fake("ghp_", 36);
            assert!(secret("a.rs", &text).is_some(), "{text}");
        }
    }

    #[test]
    fn l3_finds_values_by_the_name_beside_them() {
        let value = fake("", 32);
        for (path, line) in [
            ("a.sh", format!("export AWS_SECRET_ACCESS_KEY={value}")),
            ("notes.md", format!("run with API_TOKEN={value}")),
            ("notes.md", format!("tool --api-key {value} --fast")),
            ("a.sh", format!("curl -H 'Authorization: Bearer {value}' x")),
            ("a.py", format!("{{\"Authorization\": \"Token {value}\"}}")),
            ("a.sh", format!("curl -H 'X-Api-Key: {value}' x")),
            ("a.ts", format!("signingKey: '{value}',")),
        ] {
            assert!(secret(path, &line).is_some(), "{path} {line}");
        }
    }

    #[test]
    fn l3_lets_lookalikes_pass() {
        let value = fake("", 44);
        for (path, line) in [
            (
                "a.go",
                "Token string `json:\"token\" protobuf:\"bytes,1,opt,name=token\"`".to_string(),
            ),
            (
                "a.go",
                "SecretStrategy: v1beta1.Watch2ChangeDetectionStrategy3,".into(),
            ),
            ("a.go", "ProviderToken2For: k8sV1TokenSource2Of(x)".into()),
            ("go.sum", format!("example.com/token v1.0.1 h1:{value}")),
            ("yarn.lock", format!("token-x: \"{value}\"")),
            ("a.json", format!("\"token-lib\": \"sha512-{value}\"")),
            (
                "a.py",
                format!("PASSWORD = \"pbkdf2_sha256$10000${value}\""),
            ),
            ("a.yml", format!("token_hash: {value}")),
            (
                "a.html",
                format!("<input name=\"authenticity_token\" value=\"{value}\">"),
            ),
            ("a.py", format!("CSRF_TOKEN = \"{value}\"")),
            ("a.py", "API_KEY = \"abcdefghij0123456789\"".into()),
            ("a.md", "ghp_abcdefghijklmnopqrstuvwxyz0123456789".into()),
            (
                "a.yml",
                "url: mysql://app:hunter42@localhost:3306/db".into(),
            ),
            ("a.md", "https://user:PASSWORD@db.acme.io/x".into()),
            ("a.ts", "pattern: '^https?://([^:]*(:[^@]*)?@)?'".into()),
        ] {
            assert_eq!(secret(path, &line), None, "{path} {line}");
        }
        let url = format!("https://app:{}@notexample.com/", &value[..16]);
        assert!(secret("a.md", &url).is_some());
    }

    #[test]
    fn l3_finds_more_ways_to_write_one() {
        let (token, value) = (fake("ghp_", 36), |n| fake("", n));
        for (path, line) in [
            ("a.py", format!("x = \"tok_{token}\"")),
            ("a.json", format!("{{\"a\": \"\\u0022{token}\\u0022\"}}")),
            ("a.js", format!("a = '\\x22{token}'")),
            ("a.py", format!("DB_PASSWORD={}", value(14))),
            ("a.py", format!("pwd=\"{}\"", value(20))),
            ("a.md", format!("curl -u admin:{} https://x.io", value(16))),
            ("a.md", format!("curl --user 'admin:{}' x.io", value(16))),
            ("a.xml", format!("<password>{}</password>", value(14))),
        ] {
            assert!(secret(path, &line).is_some(), "{path} {line}");
        }
    }

    #[test]
    fn l3_finds_passwords_of_command_lines_and_netrc() {
        let value = fake("", 16);
        for (path, line) in [
            ("a.md", format!("mysql -u root -p{value} app")),
            ("a.sh", format!("mysqldump --all-databases -p'{value}' >x")),
            ("a.sh", format!("sshpass -p {value} ssh jo@acme.io")),
            ("a.md", format!("machine acme.io login jo password {value}")),
            ("home/.netrc", format!("  password {value}")),
        ] {
            assert!(secret(path, &line).is_some(), "{path} {line}");
        }
        for (path, line) in [
            ("a.md", format!("tar -p{value}")),
            ("a.md", format!("docker run -p 8080:80 mysql:8 {value}")),
            ("a.sh", "mysql -u root -p$MYSQL_ROOT_PASSWORD_2".into()),
            ("a.sh", "mysql -u root -p -h db2.internal.acme.io".into()),
            ("a.md", "mysql -u root -proot app2_production_eu".into()),
            ("a.md", format!("the password {value}")),
            ("a.md", "machine learning login page password reset2".into()),
        ] {
            assert_eq!(secret(path, &line), None, "{path} {line}");
        }
    }

    #[test]
    fn l3_lets_more_lookalikes_pass() {
        for line in [
            "token_id = \"6f1c2f1e-8a54-4c1e-9b0e-1f2a3b4c5d6e\"",
            "<assemblyIdentity name=\"System\" publicKeyToken=\"b77a5c561934e089\" />",
            "Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089",
            "pwd = \"/home/app/v2/data1\"",
            "PWD=/srv/app2/releases/x86_64",
            "curl -u \"$USER:$PASSWORD_2_FOR_STAGE\" https://x.io",
            "curl -u admin:admin https://x.io/v1",
            "<token>refresh_token_expired_v2</token>",
            "fn f() -> Vec<Token>",
            "API_TOKEN=FEATURE_FLAG_V2_NAME",
        ] {
            assert_eq!(secret("a.py", line), None, "{line}");
        }
    }

    #[test]
    fn s2_lets_ordinary_code_pass() {
        for line in [
            "password = os.environ['DB_PASSWORD_2024']",
            "token: ${{ secrets.GITHUB_TOKEN_123 }}",
            "api_key = \"your-api-key-here-123\"",
            "const tokenCount = \"12 tokens\"",
            "ghp_short",
            "postgres://user:password@localhost/db",
            "https://github.com/a/b@v1:2",
            "let secret_name = \"cz-rs-dev-image\";",
            "uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
        ] {
            assert_eq!(secret("a.yml", line), None, "{line}");
        }
    }

    #[test]
    fn s2_finds_secrets_wherever_the_assignment_stands() {
        let value = fake("", 24);
        for (path, line) in [
            ("a.rs", format!("const API_KEY: &str = \"{value}\";")),
            ("a.ts", format!("const apiKey: string = '{value}';")),
            ("a.py", format!("password: str = \"{value}\"")),
            (
                "a.json",
                format!("{{\"user\": \"x\", \"password\": \"{value}\"}}"),
            ),
            ("a.yml", format!("run: {{user: x, password: {value}}}")),
            (
                "a.js",
                format!("login({{ id: 1, clientSecret: `{value}` }})"),
            ),
            ("a.toml", format!("token = \"{}\"", fake("Zq-7", 9))),
        ] {
            assert!(secret(path, &line).is_some(), "{path} {line}");
        }
    }

    #[test]
    fn s2_lets_names_and_addresses_pass() {
        for line in [
            "secretName: my-app-tls-v2-2024",
            "tokenizer_name = \"meta-llama/Llama-3.1-8B\"",
            "token_url = \"https://oauth2.googleapis.com/token\"",
            "passwordResetPath: \"/api/v1/password/reset\"",
            "existingSecret: postgres-credentials-v2",
            "secret: arn:aws:secretsmanager:us-east-1:123456789012:secret:db",
            "from x import hf_hub_download_with_retry_and_backoff",
            "echo $npm_config_registry_for_the_internal_packages_x",
            "ASIA_PACIFIC_REGION_CODES = 1",
            "postgres://postgres:postgres@localhost/db",
            "mysql://root:root@localhost:3306/db",
            "amqp://guest:guest@mq:5672",
            "https://[user]:[password]@host/",
            "POSTGRES_URL=postgres://app:secret@db/x",
        ] {
            assert_eq!(secret("a.yml", line), None, "{line}");
        }
        let header = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        let code = format!("pem.replace(\"{header}\", \"\")");
        assert_eq!(secret("a.js", &code), None);
        assert!(secret("a.js", &format!("k = `{header}")).is_some());
    }
}
