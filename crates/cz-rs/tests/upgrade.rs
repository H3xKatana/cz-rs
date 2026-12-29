//! `cz-rs upgrade` and the notice, with real `curl` and `tar` against a server in the test.
//! Test names start with the requirement in docs/specs/SPEC-upgrade.md.
#![cfg(unix)]
mod common;

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const OWN: &str = env!("CARGO_PKG_VERSION");
const ARCHIVES: [&str; 4] = [
    "cz-rs-x86_64-unknown-linux-musl.tar.gz",
    "cz-rs-aarch64-unknown-linux-musl.tar.gz",
    "cz-rs-x86_64-apple-darwin.tar.gz",
    "cz-rs-aarch64-apple-darwin.tar.gz",
];

/// What the server does.
#[derive(Default)]
struct Site {
    files: HashMap<String, Vec<u8>>,
    /// The tag that `/latest` leads to.
    newest: Option<String>,
    /// Whole requests, headers included.
    seen: Vec<String>,
    /// Archives stop after the first half.
    cuts: bool,
    /// Archives wait while this is set.
    holds: bool,
}

type Shared = Arc<Mutex<Site>>;

fn answer(mut stream: TcpStream, site: &Shared) -> std::io::Result<()> {
    let lines = BufReader::new(stream.try_clone()?).lines();
    let request: Vec<String> = lines
        .map_while(Result::ok)
        .take_while(|l| !l.is_empty())
        .collect();
    let path = request.first().and_then(|l| l.split(' ').nth(1));
    let path = path.unwrap_or_default().to_string();
    site.lock().unwrap().seen.push(request.join("\n"));
    let is_archive = path.ends_with(".tar.gz");
    wait_until(|| !(is_archive && site.lock().unwrap().holds));
    let site = site.lock().unwrap();
    if path == "/latest" {
        // GitHub leads to the list when there is no release.
        let to = site
            .newest
            .as_ref()
            .map_or("/".into(), |t| format!("/tag/{t}"));
        return write!(stream, "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
    let Some(body) = site.files.get(&path) else {
        return write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    let sent = if site.cuts && is_archive {
        body.len() / 2
    } else {
        body.len()
    };
    stream.write_all(&body[..sent])
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60), "waited too long");
        thread::sleep(Duration::from_millis(5));
    }
}

/// A home with an installed cz-rs, a repo, and a server with releases.
struct Machine {
    root: TempDir,
    site: Shared,
    address: String,
}

impl Machine {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let site = Shared::default();
        let m = Self {
            root: TempDir::new().unwrap(),
            address: format!("http://{}", listener.local_addr().unwrap()),
            site: site.clone(),
        };
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let site = site.clone();
                thread::spawn(move || answer(stream, &site));
            }
        });
        // Not with fs::copy: a program that another test thread starts meanwhile would inherit
        // the open file, and a file open for writing cannot run.
        m.sh(&format!(
            "mkdir -p 'my bin' repo .config/cz-rs && cp '{0}' 'my bin/cz-rs' && echo theirs > 'my bin/cz'
             cd repo && git init -q -b main && git config user.name T && git config user.email t@example.com",
            env!("CARGO_BIN_EXE_cz-rs")
        ));
        // Without a terminal every upgrade needs approval, which has its own test.
        m.config("[rules]\napproval = 'off'");
        m
    }
    fn root(&self) -> PathBuf {
        self.root.path().canonicalize().unwrap()
    }
    fn bin(&self) -> PathBuf {
        self.root().join("my bin")
    }
    fn config(&self, text: &str) {
        fs::write(self.root().join(".config/cz-rs/config.toml"), text).unwrap();
    }
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.root().join("repo"))
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/local/bin:/usr/bin:/bin", self.bin().display()),
            )
            .env("HOME", self.root())
            .env("CZ_RS_RELEASES", &self.address)
            .stdin(Stdio::null());
        command
    }
    fn sh(&self, script: &str) {
        let mut sh = self.command("sh");
        let o = sh
            .args(["-ec", script])
            .current_dir(self.root())
            .output()
            .unwrap();
        assert!(o.status.success(), "{script}\n{}", err(&o));
    }
    fn cz(&self, args: &[&str]) -> Output {
        self.command("cz-rs").args(args).output().unwrap()
    }
    /// Runs it in a terminal, with these variables, and returns the screen.
    fn screen(&self, args: &[&str], variables: &[(&str, &str)]) -> String {
        let command = |program: &str, args: &[&str]| {
            let mut command = self.command(program);
            command.args(args).envs(variables.iter().copied());
            command
        };
        common::answer(command, args, "no question", "")
    }
    /// Publishes a release whose program is this script, for every system.
    fn release_script(&self, version: &str, script: &str) {
        let made = self.root().join("made");
        let _ = fs::remove_dir_all(&made);
        fs::create_dir(&made).unwrap();
        fs::write(made.join("cz-rs"), script).unwrap();
        self.pack(version);
    }
    /// Archives `made/cz-rs` as the release workflow does.
    fn pack(&self, version: &str) {
        self.sh("cd made && chmod 755 cz-rs && tar -czf a.tar.gz cz-rs");
        let made = self.root().join("made");
        let archive = fs::read(made.join("a.tar.gz")).unwrap();
        self.sh("cd made && (sha256sum a.tar.gz || shasum -a 256 a.tar.gz) > sum");
        let sum = fs::read_to_string(made.join("sum")).unwrap();
        let sum = sum.split(' ').next().unwrap();
        let sums: String = ARCHIVES.map(|a| format!("{sum}  {a}\n")).concat();
        let mut site = self.site.lock().unwrap();
        let folder = format!("/download/v{version}");
        site.files
            .insert(format!("{folder}/SHA256SUMS"), sums.into());
        for name in ARCHIVES {
            site.files
                .insert(format!("{folder}/{name}"), archive.clone());
        }
    }
    /// Publishes a working release as the newest.
    fn release(&self, version: &str) {
        self.release_script(version, &format!("#!/bin/sh\necho 'cz-rs {version}'\n"));
        self.site.lock().unwrap().newest = Some(format!("v{version}"));
    }
    fn version(&self, program: &Path) -> String {
        let out = self
            .command(program.to_str().unwrap())
            .arg("--version")
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().into()
    }
    fn installed(&self) -> String {
        self.version(&self.bin().join("cz-rs"))
    }
    fn is(&self, version: &str) {
        assert_eq!(self.installed(), format!("cz-rs {version}"));
        // Another tool may have a `cz` in the same folder.
        assert_eq!(
            fs::read_to_string(self.bin().join("cz")).unwrap(),
            "theirs\n"
        );
    }
    /// The upgrade is refused with this text, and the installed program is as before.
    fn refuses(&self, args: &[&str], text: &str) {
        let o = self.cz(args);
        assert_eq!(o.status.code(), Some(1), "{} {}", out(&o), err(&o));
        assert!(err(&o).contains(text), "{}", err(&o));
        assert!(
            err(&o).contains("othing was changed") || text.contains("no "),
            "{}",
            err(&o)
        );
        self.is(OWN);
        let work = self.bin().join(".cz-rs-upgrade");
        assert!(!work.join("new").exists(), "half an upgrade is left");
        assert!(!work.join("old").exists(), "something was replaced");
    }
    fn lookups(&self) -> usize {
        let site = self.site.lock().unwrap();
        site.seen
            .iter()
            .filter(|r| r.starts_with("GET /latest "))
            .count()
    }
    /// Lets the first command of the day ask, and waits for the answer.
    fn ask(&self) {
        let shown = self.screen(&["check"], &[]);
        assert!(
            shown.contains("ok nothing blocks") && !shown.contains("available"),
            "{shown}"
        );
        let answer = self.root().join(".cache/cz-rs/newest");
        wait_until(|| fs::read_to_string(&answer).is_ok_and(|t| !t.is_empty()));
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A version of the same length with the same major and minor number, for `patched`.
fn next_patch() -> String {
    let last = if OWN.ends_with('9') { '8' } else { '9' };
    format!("{}{last}", &OWN[..OWN.len() - 1])
}

#[test]
fn u1_u2_installs_the_newest_release_and_names_the_notes() {
    let m = Machine::new();
    m.release("99.0.0");
    let o = m.cz(&["upgrade", "--check"]);
    assert!(
        out(&o).contains(&format!("cz-rs 99.0.0 is available, you have {OWN}")),
        "{}",
        err(&o)
    );
    m.is(OWN);
    let o = m.cz(&["upgrade"]);
    assert!(o.status.success(), "{}", err(&o));
    let notes = format!(
        "cz-rs {OWN} -> 99.0.0 in {}. Notes: {}/tag/v99.0.0",
        m.bin().display(),
        m.address
    );
    assert!(out(&o).starts_with(&notes), "{}", out(&o));
    assert!(out(&o).contains("ok cz-rs 99.0.0 installed"), "{}", out(&o));
    m.is("99.0.0");
    let mode = fs::metadata(m.bin().join("cz-rs"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);
}

#[test]
fn u1_never_goes_back_or_to_a_prerelease_unless_named() {
    let m = Machine::new();
    m.refuses(&["upgrade"], "has no release yet");
    m.release("0.0.1");
    for args in [&["upgrade"][..], &["upgrade", "--check"]] {
        assert!(out(&m.cz(args)).starts_with("ok "));
        m.is(OWN);
    }
    // A server that offers one anyway is not followed.
    m.release("99.0.0-rc.1");
    m.refuses(&["upgrade"], "has no release yet");
    for named in ["99.0.0-rc.1", "0.0.1"] {
        let o = m.cz(&["upgrade", "--version", named]);
        assert!(o.status.success(), "{}", err(&o));
        m.is(named);
        // The scripts above cannot undo it, the kept program can.
        let kept = m.bin().join(".cz-rs-upgrade/old/cz-rs");
        let o = m
            .command(kept.to_str().unwrap())
            .args(["upgrade", "--rollback"])
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", err(&o));
        m.is(OWN);
    }
    let o = m.cz(&["upgrade", "--version", "../../x"]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn u3_u4_a_bad_release_changes_nothing() {
    let m = Machine::new();
    m.release("99.0.0");
    let sums = "/download/v99.0.0/SHA256SUMS";
    let good = m.site.lock().unwrap().files[sums].clone();

    let damaged = String::from_utf8(good.clone()).unwrap();
    let damaged: String = damaged
        .lines()
        .map(|l| format!("{}{}\n", "0".repeat(64), &l[64..]))
        .collect();
    m.site
        .lock()
        .unwrap()
        .files
        .insert(sums.into(), damaged.into());
    m.refuses(&["upgrade"], "does not match its checksum");

    m.site
        .lock()
        .unwrap()
        .files
        .insert(sums.into(), "0000  other.tar.gz\n".into());
    m.refuses(
        &["upgrade"],
        "so there is nothing to install on this system",
    );

    m.site.lock().unwrap().files.remove(sums);
    m.refuses(&["upgrade"], "cannot download");

    m.site.lock().unwrap().files.insert(sums.into(), good);
    m.site.lock().unwrap().cuts = true;
    m.refuses(&["upgrade"], "cannot download");
    m.site.lock().unwrap().cuts = false;

    m.release_script("99.0.0", "#!/bin/sh\necho broken >&2\nexit 3\n");
    m.refuses(
        &["upgrade"],
        "does not start here, nothing was changed: broken",
    );
    // A program for another system.
    m.release_script("99.0.0", "\u{7f}ELF not for this machine");
    m.refuses(&["upgrade"], "does not start here");
    m.release_script("99.0.0", "#!/bin/sh\necho cz-rs 98.0.0\n");
    m.refuses(&["upgrade"], "holds cz-rs 98.0.0");
    m.refuses(&["upgrade", "--version", "97.0.0"], "cannot download");

    m.release("99.0.0");
    assert!(m.cz(&["upgrade"]).status.success());
    m.is("99.0.0");
}

#[test]
fn u3_checks_the_attestation_when_gh_can() {
    let m = Machine::new();
    m.release("99.0.0");
    let gh = |script: &str| {
        fs::write(m.root().join("gh.txt"), format!("#!/bin/sh\n{script}\n")).unwrap();
        m.sh("cp gh.txt 'my bin/gh' && chmod 755 'my bin/gh'");
    };
    let log = "echo \"$*\" >> \"$HOME/gh.log\"";
    gh(&format!(
        "{log}\ncase \"$*\" in *--repo*) echo 'no attestation found' >&2; exit 1;; esac"
    ));
    m.refuses(&["upgrade"], "gh could not confirm where cz-rs 99.0.0 was built, nothing was changed: gh: no attestation found");
    let asked = fs::read_to_string(m.root().join("gh.log")).unwrap();
    for part in [
        "--repo H3xKatana/cz-rs",
        "--signer-workflow H3xKatana/cz-rs/.github/workflows/release.yml",
        "--source-ref refs/tags/v99.0.0",
    ] {
        assert!(asked.contains(part), "{asked}");
    }
    // Without a login gh cannot ask, so only the checksum counts.
    gh("case \"$*\" in 'attestation verify --help') ;; *) exit 1;; esac");
    let o = m.cz(&["upgrade"]);
    assert!(o.status.success(), "{}", err(&o));
    m.is("99.0.0");
}

#[test]
fn u5_only_one_of_several_upgrades_runs() {
    let m = Machine::new();
    m.release("99.0.0");
    m.site.lock().unwrap().holds = true;
    let start = |out: Stdio| {
        m.command("cz-rs")
            .arg("upgrade")
            .stdout(out)
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut first = start(Stdio::null());
    wait_until(|| {
        m.site
            .lock()
            .unwrap()
            .seen
            .iter()
            .any(|r| r.contains(".tar.gz"))
    });
    let o = m.cz(&["upgrade"]);
    assert!(
        err(&o).contains("another upgrade is running, nothing was changed"),
        "{}",
        err(&o)
    );
    // A killed upgrade blocks nobody.
    first.kill().unwrap();
    first.wait().unwrap();
    m.is(OWN);
    m.site.lock().unwrap().holds = false;
    let mut all: Vec<_> = (0..4).map(|_| start(Stdio::null())).collect();
    let done = all.iter_mut().map(|p| p.wait().unwrap().success());
    assert!(done.filter(|ok| *ok).count() >= 1);
    m.is("99.0.0");
    // The kept program is still the one from before, not a copy of the new one.
    let kept = m.bin().join(".cz-rs-upgrade/old");
    assert_eq!(m.version(&kept.join("cz-rs")), format!("cz-rs {OWN}"));
    assert_eq!(m.version(&kept.join("cz-rs")), format!("cz-rs {OWN}"));
}

/// The second one looked before the first had finished, and gets the lock after it.
#[test]
fn u5_a_late_upgrade_keeps_the_earlier_program() {
    let m = Machine::new();
    m.release("99.0.0");
    fs::create_dir(m.root().join("slow")).unwrap();
    let git = "#!/bin/sh\ntouch \"$HOME/waits\"\nuntil [ -e \"$HOME/go\" ]; do sleep 0.02; done\nPATH=/usr/local/bin:/usr/bin:/bin exec git \"$@\"\n";
    fs::write(m.root().join("slow/git.txt"), git).unwrap();
    m.sh("cp slow/git.txt slow/git && chmod 755 slow/git");
    let mut late = m.command(m.bin().join("cz-rs").to_str().unwrap());
    late.env(
        "PATH",
        format!("{}:/usr/bin:/bin", m.root().join("slow").display()),
    );
    let mut late = late.arg("upgrade").stdout(Stdio::null()).spawn().unwrap();
    wait_until(|| m.root().join("waits").exists());
    assert!(m.cz(&["upgrade"]).status.success());
    fs::write(m.root().join("go"), "").unwrap();
    assert!(late.wait().unwrap().success());
    m.is("99.0.0");
    let kept = m.bin().join(".cz-rs-upgrade/old/cz-rs");
    assert_eq!(m.version(&kept), format!("cz-rs {OWN}"));
}

/// Goes there and back with real programs. Linux only: a changed program breaks its signature
/// on macOS.
#[cfg(target_os = "linux")]
#[test]
fn u6_rolls_back_and_forward_again() {
    let m = Machine::new();
    m.refuses(&["upgrade", "--rollback"], "there is no earlier cz-rs");
    let next = next_patch();
    let mut program = fs::read(env!("CARGO_BIN_EXE_cz-rs")).unwrap();
    for at in 0..program.len() - OWN.len() {
        if program[at..].starts_with(OWN.as_bytes()) {
            program[at..at + OWN.len()].copy_from_slice(next.as_bytes());
        }
    }
    fs::create_dir(m.root().join("made")).unwrap();
    fs::write(m.root().join("made/cz-rs"), program).unwrap();
    m.pack(&next);
    m.site.lock().unwrap().newest = Some(format!("v{next}"));
    for (args, now) in [
        (&["upgrade"][..], next.as_str()),
        (&["upgrade", "--rollback"], OWN),
        (&["upgrade", "--rollback"], &next),
        (&["upgrade", "--version", &next], &next),
        (&["upgrade", "--rollback"], OWN),
    ] {
        let o = m.cz(args);
        assert!(o.status.success(), "{}", err(&o));
        m.is(now);
    }
    // The kept program replaces one that is broken.
    m.sh("printf '#!/bin/sh\nexit 1\n' > x && chmod 755 x && mv x 'my bin/cz-rs'");
    let kept = m.bin().join(".cz-rs-upgrade/old/cz-rs");
    let mut kept = m.command(kept.to_str().unwrap());
    let o = kept.args(["upgrade", "--rollback"]).output().unwrap();
    assert!(o.status.success(), "{}", err(&o));
    m.is(&next);
    // The broken one is kept now, and is not put back.
    let o = m.cz(&["upgrade", "--rollback"]);
    assert!(
        err(&o).contains("does not start, nothing was changed"),
        "{}",
        err(&o)
    );
    m.is(&next);
}

#[test]
fn u7_leaves_a_program_that_others_manage() {
    let m = Machine::new();
    m.release("99.0.0");
    m.sh("mv 'my bin' bin && ln -s bin 'my bin'");
    let list = m.root().join(".crates.toml");
    fs::write(
        &list,
        "[v1]\n\"cz-rs 0.1.0 (git+https://x)\" = [\"cz-rs\"]\n",
    )
    .unwrap();
    m.refuses(
        &["upgrade"],
        "Upgrade it with: cargo install --locked --git",
    );
    fs::remove_file(&list).unwrap();
    m.sh("rm 'my bin' && mkdir -p Cellar/cz-rs/1 && mv bin Cellar/cz-rs/1/bin && ln -s Cellar/cz-rs/1/bin 'my bin'");
    m.refuses(&["upgrade"], "Upgrade it with: brew upgrade cz-rs");
    assert_eq!(m.lookups(), 0);
}

#[test]
fn u7_leaves_a_folder_it_cannot_write_to() {
    let m = Machine::new();
    m.release("99.0.0");
    m.sh("chmod 555 'my bin'");
    if fs::write(m.bin().join("x"), "").is_ok() {
        return; // root can write everywhere
    }
    m.refuses(
        &["upgrade"],
        "nothing was changed. Ask whoever installed cz-rs there, or install your own copy: curl",
    );
    assert!(!err(&m.cz(&["upgrade"])).contains("sudo"));
    m.sh("chmod 755 'my bin'");
}

#[test]
fn u7_offline_changes_nothing() {
    let mut m = Machine::new();
    m.address = "http://127.0.0.1:1".into();
    let o = m.cz(&["upgrade"]);
    assert!(
        err(&o).contains("cannot ask http://127.0.0.1:1 for the newest release"),
        "{}",
        err(&o)
    );
    let o = m.cz(&["upgrade", "--version", "99.0.0"]);
    assert!(err(&o).contains("cannot download"), "{}", err(&o));
    m.is(OWN);
}

#[test]
fn u8_an_agent_needs_a_person_to_agree() {
    let m = Machine::new();
    m.config("");
    m.release("99.0.0");
    assert!(m.cz(&["upgrade", "--check"]).status.success());
    // Also when the agent has a terminal.
    for shown in [
        err(&m.cz(&["upgrade"])),
        m.screen(&["upgrade"], &[("CLAUDECODE", "1")]),
    ] {
        assert!(shown.contains("Ask them to run `cz-rs approve`"), "{shown}");
        m.is(OWN);
    }
    let shown = common::answer(
        |program, args| {
            let mut command = m.command(program);
            command.args(args).env("DO_NOT_TRACK", "1");
            command
        },
        &["approve"],
        "Allow this once?",
        "y",
    );
    assert!(
        shown.contains(&format!("replace cz-rs {OWN} -> 99.0.0 in"))
            && shown.contains(&format!("{}/tag/v99.0.0", m.address)),
        "{shown}"
    );
    // The approval was for the newest release only.
    m.release("99.0.1");
    assert_eq!(m.cz(&["upgrade"]).status.code(), Some(5));
    m.is(OWN);
    // A person at a terminal has already decided.
    let shown = m.screen(&["upgrade"], &[]);
    assert!(shown.contains("ok cz-rs 99.0.1 installed"), "{shown}");
    m.is("99.0.1");
}

#[test]
fn u8_outside_a_repo_an_agent_is_refused() {
    let m = Machine::new();
    m.config("");
    m.release("99.0.0");
    let mut command = m.command("cz-rs");
    let o = command
        .arg("upgrade")
        .current_dir(m.root())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(5), "{}", err(&o));
    assert!(
        err(&o).contains("Ask them to run it in a terminal"),
        "{}",
        err(&o)
    );
    m.is(OWN);
}

#[test]
fn u9_names_the_hooks_that_are_older_than_the_new_program() {
    let m = Machine::new();
    m.release("99.0.0");
    m.release_script(
        "99.0.0",
        "#!/bin/sh
case $1 in
  --version) echo cz-rs 99.0.0 ;;
  doctor)
    echo 'error: the pi hook is missing or outdated. Run: cz-rs setup --agent pi' >&2
    echo 'error: the git commit-msg hook is missing or outdated. Run: cz-rs setup' >&2
    exit 1 ;;
esac
",
    );
    let o = m.cz(&["upgrade"]);
    let shown = out(&o);
    assert!(
        shown.contains(
            "hooks here: the pi hook is missing or outdated. Run: cz-rs setup --agent pi"
        ),
        "{shown}"
    );
    // This one was missing before.
    assert!(!shown.contains("commit-msg"), "{shown}");
    assert!(
        shown.contains("next: run cz-rs doctor in each repo you set up"),
        "{shown}"
    );
}

#[test]
fn u10_u13_tells_a_person_once_a_day() {
    let m = Machine::new();
    m.release("99.0.0");
    m.ask();
    let shown = m.screen(&["check"], &[]);
    let line = format!("cz-rs 99.0.0 is available, you have {OWN}. Run: cz-rs upgrade. Notes: ");
    assert_eq!(shown.matches(&line).count(), 1, "{shown}");
    let shown = m.screen(&["check"], &[]);
    assert!(!shown.contains("available"), "{shown}");
    assert_eq!(m.lookups(), 1);
    m.is(OWN);
    let request = m.site.lock().unwrap().seen[0].clone();
    let names: Vec<_> = request
        .lines()
        .skip(1)
        .map(|l| l.split(':').next().unwrap())
        .collect();
    assert_eq!(names, ["Host", "User-Agent", "Accept"], "{request}");
    assert!(request.contains("User-Agent: curl/"), "{request}");

    // The next day one lookup starts, and yesterday's answer is shown.
    m.sh("cd .cache/cz-rs && for f in asked-* told-*; do mv $f ${f%-*}-1; done");
    let shown = m.screen(&["check"], &[]);
    assert!(shown.contains(&line), "{shown}");
    wait_until(|| m.lookups() == 2);
    assert_eq!(
        fs::read_dir(m.root().join(".cache/cz-rs")).unwrap().count(),
        3
    );
}

#[test]
fn u10_says_nothing_without_a_newer_release() {
    let m = Machine::new();
    m.release(OWN);
    m.ask();
    assert!(!m.screen(&["check"], &[]).contains("available"));
}

#[test]
fn u11_u12_tells_nobody_else_and_does_not_ask() {
    let m = Machine::new();
    m.release("99.0.0");
    fs::write(m.root().join("message"), "fix: close the socket").unwrap();
    let quiet = |shown: String| {
        assert!(!shown.contains("available"), "{shown}");
        assert!(
            !m.root().join(".cache/cz-rs").exists(),
            "a lookup started: {shown}"
        );
    };
    for name in [
        "CI",
        "DO_NOT_TRACK",
        "CLAUDECODE",
        "CODEX_THREAD_ID",
        "OPENCODE",
        "PI_CODING_AGENT",
        "GIT_INDEX_FILE",
    ] {
        let value = if name == "GIT_INDEX_FILE" {
            ".git/index"
        } else {
            "1"
        };
        quiet(m.screen(&["check"], &[(name, value)]));
    }
    // Hooks, git's own commands and the upgrade itself.
    for args in [
        &["pre-commit"][..],
        &["commit-msg", "../message"],
        &["status"],
        &["upgrade", "--check"],
    ] {
        let shown = m.screen(args, &[]);
        if args[0] != "upgrade" {
            quiet(shown);
        }
    }
    assert!(!m.root().join(".cache/cz-rs").exists());
    // A pipe on any side.
    let o = m.cz(&["check"]);
    quiet(out(&o) + &err(&o));
    let piped = |program: &str, _: &[&str]| {
        let mut command = m.command(program);
        command.args(["-qec", "cz-rs check | cat", "/dev/null"]);
        command
    };
    if cfg!(target_os = "linux") {
        quiet(common::answer(piped, &["check"], "no question", ""));
    }
    m.config("upgrade = 'off'");
    quiet(m.screen(&["check"], &[]));
    // An agent's hook reads its event from a pipe.
    let mut hook = m.command("cz-rs");
    let hook = hook
        .arg("agent-hook")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut hook = hook.spawn().unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(b"{\"tool_input\":{\"command\":\"ls\"}}")
        .unwrap();
    quiet(out(&hook.wait_with_output().unwrap()));
}

#[test]
fn u13_a_slow_server_delays_nothing() {
    let m = Machine::new();
    // Accepts and never answers.
    let slow = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", slow.local_addr().unwrap());
    let start = Instant::now();
    let shown = m.screen(&["check"], &[("CZ_RS_RELEASES", &address)]);
    assert!(shown.contains("ok nothing blocks"), "{shown}");
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "{:?}",
        start.elapsed()
    );
    slow.accept().unwrap();
}

#[test]
fn u14_only_the_users_own_file_turns_automatic_upgrades_on() {
    let m = Machine::new();
    let next = next_patch();
    m.release(&next);
    m.sh("cd repo && echo \"upgrade = 'auto'\" > cz-rs.toml && git add . && git commit -qm x");
    m.ask();
    let shown = m.screen(&["check"], &[]);
    assert!(
        shown.contains(&format!("cz-rs {next} is available")),
        "{shown}"
    );
    m.is(OWN);
}

#[test]
fn u15_u16_upgrades_itself_within_the_same_minor_version() {
    let m = Machine::new();
    let next = next_patch();
    m.config("upgrade = 'auto'");
    m.release(&next);
    m.ask();
    let shown = m.screen(&["check"], &[]);
    let line =
        format!("cz-rs upgraded itself from {OWN} to {next}. Undo: cz-rs upgrade --rollback.");
    assert!(shown.contains(&line), "{shown}");
    assert!(
        shown.find("ok nothing blocks") < shown.find(&line),
        "{shown}"
    );
    m.is(&next);

    // Back to the old one: the same release is offered, not installed again.
    let kept = m.bin().join(".cz-rs-upgrade/old/cz-rs");
    let o = m
        .command(kept.to_str().unwrap())
        .args(["upgrade", "--rollback"])
        .env("CI", "1")
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(5),
        "an agent needs approval: {}",
        err(&o)
    );
    m.config("upgrade = 'auto'\n[rules]\napproval = 'off'");
    let o = m
        .command(kept.to_str().unwrap())
        .args(["upgrade", "--rollback"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", err(&o));
    m.sh("rm .cache/cz-rs/told-*");
    let shown = m.screen(&["check"], &[]);
    assert!(
        shown.contains(&format!("cz-rs {next} is available")),
        "{shown}"
    );
    m.is(OWN);
}

#[test]
fn u15_an_automatic_upgrade_that_fails_says_so_in_one_line() {
    let m = Machine::new();
    let next = next_patch();
    m.config("upgrade = 'auto'");
    m.release(&next);
    m.release_script(&next, "#!/bin/sh\nexit 1\n");
    m.ask();
    let shown = m.screen(&["check"], &[]);
    let line = shown
        .lines()
        .find(|l| l.contains(&format!("could not upgrade itself to {next}")));
    assert!(
        line.is_some_and(|l| l.contains("nothing was changed")),
        "{shown}"
    );
    m.is(OWN);
}

#[test]
fn u16_u17_offers_a_larger_step_and_waits_for_a_merge() {
    let m = Machine::new();
    m.config("upgrade = 'auto'");
    m.release("99.0.0");
    m.ask();
    assert!(m
        .screen(&["check"], &[])
        .contains("cz-rs 99.0.0 is available"));
    m.is(OWN);

    let m = Machine::new();
    m.config("upgrade = 'auto'");
    m.release(&next_patch());
    m.ask();
    m.sh("cd repo && git commit -q --allow-empty -m x && git rev-parse HEAD > .git/MERGE_HEAD");
    assert!(m.screen(&["check"], &[]).contains("is available"));
    m.is(OWN);
}
