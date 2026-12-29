//! Finds, installs and undoes releases of cz-rs itself. The reasons are in ADR 0036.

use crate::{gh, git::at, Repo};
use std::{
    env,
    fmt::{self, Display},
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    str::FromStr,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// `CZ_RS_RELEASES` replaces it, as in the install scripts.
const RELEASES: &str = "https://github.com/H3xKatana/cz-rs/releases";
const PROJECT: &str = "H3xKatana/cz-rs";
const BUILD: &str = "cargo install --locked --git https://github.com/H3xKatana/cz-rs cz-rs";
const INSTALL: &str = if cfg!(windows) {
    "& ([scriptblock]::Create((irm https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install.ps1)))"
} else {
    "curl -fsSL https://raw.githubusercontent.com/H3xKatana/cz-rs/main/install.sh | sh"
};
/// Beside the program, so that a rename stays on one disk. Holds a lock, `new` and `old`.
const WORK: &str = ".cz-rs-upgrade";
/// Part of the folder, and what upgrades a program there.
const MANAGERS: [(&str, &str); 5] = [
    ("/Cellar/", "brew upgrade cz-rs"),
    ("/mise/installs/", "mise upgrade"),
    ("/nix/store/", "nix profile upgrade cz-rs"),
    ("/scoop/apps/", "scoop update cz-rs"),
    ("/usr/bin/", "the package manager of your system"),
];

/// Ordered as releases are: a prerelease comes before its release.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    number: [u64; 3],
    stable: bool,
    pre: String,
}

impl Version {
    /// The version of the program that is running.
    pub fn running() -> Self {
        let own = env!("CARGO_PKG_VERSION").parse();
        own.expect("cargo checks the version")
    }

    /// Whether going from `self` to `new` breaks nothing by the rules of semantic versioning.
    pub fn is_compatible(&self, new: &Self) -> bool {
        let same = if self.number[0] == 0 { 2 } else { 1 };
        self.number[..same] == new.number[..same]
    }

    /// The release notes.
    pub fn notes(&self) -> String {
        format!("{}/tag/v{self}", releases())
    }
}

impl Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.number;
        let mark = if self.stable { "" } else { "-" };
        write!(f, "{major}.{minor}.{patch}{mark}{}", self.pre)
    }
}

impl FromStr for Version {
    type Err = String;

    /// Strict, because the result goes into addresses and onto the screen.
    fn from_str(text: &str) -> Result<Self, String> {
        let read = || {
            let text = text.strip_prefix('v').unwrap_or(text);
            let (number, pre) = match text.split_once('-') {
                Some((_, "")) => return None,
                Some(parts) => parts,
                None => (text, ""),
            };
            let is_pre = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
            let digits = |p: &str| {
                p.chars()
                    .all(|c| c.is_ascii_digit())
                    .then(|| p.parse().ok())
            };
            let number: Option<Vec<u64>> = number.split('.').map(|p| digits(p)?).collect();
            Some(Self {
                number: number?.try_into().ok()?,
                stable: pre.is_empty(),
                pre: pre.chars().all(is_pre).then(|| pre.into())?,
            })
        };
        read().ok_or_else(|| format!("{text:?} is not a version such as 0.2.0"))
    }
}

fn releases() -> String {
    let own = env::var("CZ_RS_RELEASES").ok().filter(|v| !v.is_empty());
    own.unwrap_or_else(|| RELEASES.into())
}

/// On Windows the one from the system: a `tar` that comes with Git cannot read zip files.
fn tool(name: &str) -> Command {
    match env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => Command::new(Path::new(&root).join(format!("System32/{name}.exe"))),
        None => Command::new(name),
    }
}

/// `-q` ignores the user's `.curlrc`, which could add something personal to the request.
fn curl(url: &str, seconds: u32) -> Command {
    let mut curl = tool("curl");
    curl.args(["-q", "-fsS", "--connect-timeout", "10", "--max-time"]);
    curl.arg(seconds.to_string()).stdin(Stdio::null());
    if url.starts_with("https:") {
        curl.args(["--proto", "=https", "--proto-redir", "=https"]);
    }
    curl.arg(url);
    curl
}

/// Runs a program to its end. For programs that print little: a full pipe would block them.
fn output(command: &mut Command, limit: Duration) -> Result<Output, String> {
    let name = Path::new(command.get_program()).display().to_string();
    let deadline = Instant::now() + limit;
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("{name}: {e}"))?;
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{name} did not finish in {limit:?}"));
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().map_err(|e| e.to_string())
}

/// Like `output`, and a failure of the program is an error too.
fn succeed(command: &mut Command, limit: Duration) -> Result<String, String> {
    let done = output(command, limit)?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).into_owned());
    }
    let text = String::from_utf8_lossy(&done.stderr);
    let why = text.lines().map(str::trim).find(|l| !l.is_empty());
    Err(why.map_or_else(|| done.status.to_string(), String::from))
}

/// GitHub answers this address with a redirect to the newest release that is not a prerelease.
/// Unlike the API it needs no login and has no low limit.
fn lookup(seconds: u32) -> Command {
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut curl = curl(&format!("{}/latest", releases()), seconds);
    curl.args(["-o", nowhere, "-w", "%{redirect_url}"]);
    curl
}

fn from_address(text: &str) -> Option<Version> {
    let version = text.trim().rsplit_once("/tag/")?.1.parse::<Version>();
    version.ok().filter(|v| v.stable)
}

pub fn newest() -> Result<Version, String> {
    let address = succeed(&mut lookup(10), Duration::from_secs(15))
        .map_err(|e| format!("cannot ask {} for the newest release: {e}", releases()))?;
    from_address(&address).ok_or_else(|| format!("{} has no release yet", releases()))
}

/// A newer release that this person was not told about today. Never waits: when nothing asked
/// today, a lookup starts in the background and a later call finds its answer.
pub fn news() -> Option<Version> {
    let dir = |name| {
        let dir = env::var_os(name).filter(|d| !d.is_empty());
        dir.map(PathBuf::from)
    };
    let home = || dir("HOME").or_else(|| dir("USERPROFILE"));
    let cache = dir("XDG_CACHE_HOME").or_else(|| home().map(|h| h.join(".cache")))?;
    let cache = cache.join("cz-rs");
    fs::create_dir_all(&cache).ok()?;
    let answer = cache.join("newest");
    let found = fs::read_to_string(&answer).unwrap_or_default();
    if first_today(&cache, "asked") {
        let mut lookup = lookup(5);
        lookup.stdout(File::create(&answer).ok()?);
        let _ = detach(lookup.stderr(Stdio::null())).spawn();
    }
    let found = from_address(&found).filter(|v| *v > Version::running())?;
    first_today(&cache, "told").then_some(found)
}

/// True for one caller a day, also when several ask at once.
fn first_today(dir: &Path, what: &str) -> bool {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let today = format!("{what}-{}", since.map_or(0, |d| d.as_secs() / 86_400));
    if File::create_new(dir.join(&today)).is_err() {
        return false;
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&format!("{what}-")) && name != today {
            let _ = fs::remove_file(entry.path());
        }
    }
    true
}

/// Ctrl-C and closing the terminal then do not reach it.
#[cfg(unix)]
fn detach(command: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    command.process_group(0)
}

#[cfg(windows)]
fn detach(command: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW and CREATE_NEW_PROCESS_GROUP
    command.creation_flags(0x0800_0000 | 0x200)
}

/// Whether the repo is in the middle of a merge, rebase, cherry-pick or revert.
pub fn is_busy(repo: &Repo) -> bool {
    let states = [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
    ];
    let exists = |name: &&str| repo.git_path(name).is_ok_and(|p| p.exists());
    states.iter().any(exists)
}

fn file(name: &str) -> String {
    format!("{name}{}", env::consts::EXE_SUFFIX)
}

/// The name release.yml gives the archive for this system.
fn archive() -> Result<&'static str, String> {
    Ok(match (env::consts::OS, env::consts::ARCH) {
        ("linux", "x86_64") => "cz-rs-x86_64-unknown-linux-musl.tar.gz",
        ("linux", "aarch64") => "cz-rs-aarch64-unknown-linux-musl.tar.gz",
        ("macos", "x86_64") => "cz-rs-x86_64-apple-darwin.tar.gz",
        ("macos", "aarch64") => "cz-rs-aarch64-apple-darwin.tar.gz",
        // Windows on Arm runs x64 programs.
        ("windows", _) => "cz-rs-x86_64-pc-windows-msvc.zip",
        (os, arch) => return Err(format!("no build for {os} {arch}. Build it: {BUILD}")),
    })
}

/// What a program says about its version, which also proves that it starts.
fn version_of(program: &Path) -> Result<Version, String> {
    let mut command = Command::new(program);
    let command = command.arg("--version").stdin(Stdio::null());
    let text = succeed(command, Duration::from_secs(10))?;
    let version = text.trim();
    version.strip_prefix("cz-rs ").unwrap_or(version).parse()
}

/// The folder of the running program, once it is clear that we may replace what is in it.
pub struct Place {
    dir: PathBuf,
}

impl Place {
    pub fn find() -> Result<Self, String> {
        let program = env::current_exe().map_err(|e| e.to_string())?;
        // Not on Windows, where the result is a form of path that some programs cannot read.
        let program = match cfg!(windows) {
            true => program,
            false => fs::canonicalize(&program).map_err(|e| at(&program, e))?,
        };
        let mut dir = program.parent().unwrap_or(Path::new("/"));
        // The kept program can undo an upgrade to one that is broken.
        if dir.ends_with(Path::new(WORK).join("old")) {
            dir = dir.ancestors().nth(2).unwrap_or(dir);
        }
        let shown = dir.display();
        archive()?;
        if let Some(command) = manager(dir) {
            return Err(format!(
                "cz-rs in {shown} was not installed by its install script, nothing was changed. Upgrade it with: {command}"
            ));
        }
        if !dir.join(file("cz-rs")).is_file() {
            return Err(format!(
                "there is no cz-rs in {shown}. Install it: {INSTALL}"
            ));
        }
        let probe = dir.join(format!("{WORK}-{}", std::process::id()));
        if let Err(e) = fs::create_dir(&probe).and_then(|()| fs::remove_dir(&probe)) {
            return Err(format!(
                "you cannot write to {shown} ({e}), nothing was changed. Ask whoever installed cz-rs there, or install your own copy: {INSTALL}"
            ));
        }
        Ok(Self { dir: dir.into() })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn work(&self, name: &str) -> PathBuf {
        self.dir.join(WORK).join(name)
    }

    pub fn installed(&self) -> Result<Version, String> {
        version_of(&self.dir.join(file("cz-rs")))
    }

    /// The version `rollback` goes back to.
    pub fn previous(&self) -> Result<Version, String> {
        let program = self.work("old").join(file("cz-rs"));
        if !program.is_file() {
            return Err("there is no earlier cz-rs to go back to. Name one: cz-rs upgrade --version <version>".into());
        }
        version_of(&program)
            .map_err(|e| format!("the earlier cz-rs does not start, nothing was changed: {e}"))
    }

    /// Held until the returned file is dropped, or the process dies.
    fn lock(&self) -> Result<File, String> {
        let path = self.work("lock");
        let open = fs::create_dir_all(self.dir.join(WORK)).and_then(|()| File::create(&path));
        let file = open.map_err(|e| at(&path, e))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(fs::TryLockError::WouldBlock) => {
                Err("another upgrade is running, nothing was changed. Wait for it to finish".into())
            }
            Err(fs::TryLockError::Error(e)) => Err(at(&path, e)),
        }
    }

    /// Puts this release in place of the installed program, and keeps that one for `rollback`.
    /// `seconds` is the limit for each download.
    pub fn install(&self, version: &Version, seconds: u32) -> Result<(), String> {
        let _lock = self.lock()?;
        // Another process may have been faster. Going on would replace the kept program too.
        if self.installed().as_ref() == Ok(version) {
            return Ok(());
        }
        let new = self.work("new");
        let _ = fs::remove_dir_all(&new);
        let done = fetch(version, &new, seconds).and_then(|()| self.swap(&new));
        let _ = fs::remove_dir_all(&new);
        done
    }

    pub fn rollback(&self) -> Result<(), String> {
        let _lock = self.lock()?;
        self.previous()?;
        let (old, new) = (self.work("old"), self.work("new"));
        let _ = fs::remove_dir_all(&new);
        fs::create_dir(&new).map_err(|e| at(&new, e))?;
        let shift = |from: &Path, to: &Path| {
            let files = ["cz", "cz-rs"].map(file).into_iter();
            let mut files = files.filter(|n| from.join(n).is_file());
            files.try_for_each(|n| fs::rename(from.join(&n), to.join(&n)))
        };
        let done = shift(&old, &new).map_err(|e| at(&old, e));
        let done = done.and_then(|()| self.swap(&new));
        if done.is_err() {
            let _ = shift(&new, &old);
        }
        let _ = fs::remove_dir_all(&new);
        done
    }

    /// Moves the programs in `new` to their place and what was there to `old`, or changes nothing.
    fn swap(&self, new: &Path) -> Result<(), String> {
        let old = self.work("old");
        fs::create_dir_all(&old).map_err(|e| at(&old, e))?;
        let mut replaced = Vec::new();
        let mut replace = |name: &String| {
            let (from, to, kept) = (new.join(name), self.dir.join(name), old.join(name));
            fs::set_permissions(&from, to.metadata()?.permissions())?;
            let _ = fs::remove_file(&kept);
            // Windows cannot overwrite a running program, but it can rename it. Elsewhere the
            // copy means that hooks find a cz-rs at every moment.
            match cfg!(windows) {
                true => fs::rename(&to, &kept)?,
                false => fs::copy(&to, &kept).map(drop)?,
            }
            replaced.push((kept, to.clone()));
            fs::rename(from, to)
        };
        let names = ["cz", "cz-rs"].map(file);
        let both = |n: &&String| new.join(n).is_file() && self.dir.join(n).is_file();
        let done = names.iter().filter(both).try_for_each(&mut replace);
        done.map_err(|e| {
            for (kept, to) in &replaced {
                let _ = fs::rename(kept, to);
            }
            format!("{}, nothing was changed", at(&self.dir, e))
        })
    }

    /// What the installed program says is wrong with the hooks in this repo.
    pub fn hook_problems(&self, repo: &Repo) -> Vec<String> {
        let mut doctor = Command::new(self.dir.join(file("cz-rs")));
        let doctor = doctor.arg("doctor").current_dir(repo.dir());
        let Ok(found) = output(doctor.stdin(Stdio::null()), Duration::from_secs(20)) else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&found.stderr);
        let problems = text.lines().filter_map(|l| l.strip_prefix("error: "));
        let hooks = problems.filter(|p| p.contains("setup"));
        hooks.map(String::from).collect()
    }
}

fn manager(dir: &Path) -> Option<&'static str> {
    // Cargo lists what it installed beside its `bin` folder.
    let list = dir.parent().map(|root| root.join(".crates.toml"));
    let list = list.and_then(|path| fs::read_to_string(path).ok());
    if list.is_some_and(|text| text.contains("\"cz-rs ")) && dir.ends_with("bin") {
        return Some(BUILD);
    }
    let dir = format!("{}/", dir.display()).replace('\\', "/");
    let mut known = MANAGERS.iter();
    known.find(|(part, _)| dir.contains(part)).map(|m| m.1)
}

/// Downloads, checks and unpacks a release into `new`, and proves that it starts.
fn fetch(version: &Version, new: &Path, seconds: u32) -> Result<(), String> {
    let archive = archive()?;
    fs::create_dir_all(new).map_err(|e| at(new, e))?;
    let get = |name: &str| {
        let url = format!("{}/download/v{version}/{name}", releases());
        let path = new.join(name);
        let mut curl = curl(&url, seconds);
        succeed(
            curl.arg("-L").arg("-o").arg(&path),
            Duration::from_secs(u64::from(seconds) + 10),
        )
        .map_err(|e| {
            format!(
                "cannot download {url}, nothing was changed: {e}. The releases are at {}",
                releases()
            )
        })?;
        Ok::<_, String>(path)
    };
    let sums = get("SHA256SUMS")?;
    let text = fs::read(&sums).map_err(|e| at(&sums, e))?;
    let want = listed(&String::from_utf8_lossy(&text), archive)
        .ok_or_else(|| format!("SHA256SUMS of {version} does not list {archive}, so there is nothing to install on this system. Nothing was changed"))?;
    let path = get(archive)?;
    let got = sha256(&path)?;
    if !got.eq_ignore_ascii_case(&want) {
        return Err(format!(
            "{archive} does not match its checksum, nothing was changed. Expected {want}, got {got}"
        ));
    }
    let workflow = format!("{PROJECT}/.github/workflows/release.yml");
    gh::attested(&path, PROJECT, &workflow, &format!("refs/tags/v{version}")).map_err(|why| {
        format!("gh could not confirm where cz-rs {version} was built, nothing was changed: {why}")
    })?;
    // Relative names, because some versions of tar read `C:` as the name of a computer.
    let mut tar = tool("tar");
    tar.current_dir(new).args(["-xf", archive]);
    tar.args(["cz", "cz-rs"].map(file)).stdin(Stdio::null());
    succeed(&mut tar, Duration::from_secs(60))
        .map_err(|e| format!("cannot unpack {archive}, nothing was changed: {e}"))?;
    match version_of(&new.join(file("cz-rs"))) {
        Ok(found) if found == *version => Ok(()),
        Ok(found) => Err(format!(
            "the release {version} holds cz-rs {found}, nothing was changed"
        )),
        Err(e) => Err(format!(
            "cz-rs {version} does not start here, nothing was changed: {e}"
        )),
    }
}

/// The checksum of a file in the output of `sha256sum`.
fn listed(sums: &str, name: &str) -> Option<String> {
    let find = |line: &str| {
        let mut words = line.split_whitespace();
        let (sum, file) = (words.next()?, words.next()?);
        let found = file.strip_prefix('*').unwrap_or(file) == name && is_sha256(sum);
        found.then(|| sum.to_string())
    };
    sums.lines().find_map(find)
}

fn is_sha256(word: &str) -> bool {
    word.len() == 64 && word.chars().all(|c| c.is_ascii_hexdigit())
}

fn sha256(path: &Path) -> Result<String, String> {
    let run = |name: &str, args: &[&str]| {
        let mut command = tool(name);
        command.args(args);
        match cfg!(windows) {
            true => command.arg(path).arg("SHA256").stdin(Stdio::null()),
            // Not as an argument, because the tools mark names that hold odd characters.
            false => command.stdin(File::open(path).ok()?),
        };
        let text = succeed(&mut command, Duration::from_secs(60)).ok()?;
        let sum = text.split_whitespace().find(|w| is_sha256(w));
        sum.map(String::from)
    };
    let sum = match cfg!(windows) {
        true => run("certutil", &["-hashfile"]),
        false => run("sha256sum", &[]).or_else(|| run("shasum", &["-a", "256"])),
    };
    let missing = "cannot compute a checksum, nothing was changed. Install sha256sum or shasum";
    sum.ok_or_else(|| missing.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    #[test]
    fn u1_versions_are_ordered_and_read_strictly() {
        let order = [
            "0.1.0",
            "0.1.9",
            "0.1.10",
            "0.2.0-rc.1",
            "v0.2.0",
            "1.0.0-beta",
            "1.0.0",
        ];
        assert!(order.map(version).is_sorted());
        assert_eq!(version("v0.2.0-rc.1").to_string(), "0.2.0-rc.1");
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "+1.2.3",
            "1.2.3-",
            "1.2.3-a/b",
            "1..3",
            "1.2.3 4",
            "1.2.3-\u{1b}[31m",
        ] {
            assert!(bad.parse::<Version>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn u1_only_a_stable_release_is_read_from_the_address() {
        let base = "https://github.com/H3xKatana/cz-rs/releases";
        let read = |end: &str| from_address(&format!("{base}{end}"));
        assert_eq!(read("/tag/v0.2.0\n"), Some(version("0.2.0")));
        for other in ["", "/tag/v0.2.0-rc.1", "/tag/nightly"] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn u16_a_step_that_may_break_is_not_compatible() {
        for (from, to, same) in [
            ("0.1.0", "0.1.9", true),
            ("0.1.9", "0.2.0", false),
            ("0.9.0", "1.0.0", false),
            ("1.2.0", "1.9.0", true),
            ("1.2.0", "2.0.0", false),
        ] {
            assert_eq!(
                version(from).is_compatible(&version(to)),
                same,
                "{from} {to}"
            );
        }
    }

    #[test]
    fn u3_finds_the_checksum_of_exactly_this_file() {
        let sum = "a1".repeat(32);
        let text = format!("{sum}  x.tar.gz\n{sum} *y.zip\nshort z.zip\n");
        assert_eq!(listed(&text, "x.tar.gz"), Some(sum.clone()));
        assert_eq!(listed(&text, "y.zip"), Some(sum));
        assert_eq!(listed(&text, "z.zip"), None);
        assert_eq!(listed(&text, "tar.gz"), None);
    }
}
