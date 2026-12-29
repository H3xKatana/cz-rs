use crate::Error;
use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    fs::{self, File, TryLockError},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{mpsc, Arc, OnceLock},
    thread,
    time::{Duration, Instant},
};

/// How long one git command may wait for a remote.
const REMOTE_LIMIT: Duration = Duration::from_secs(120);
/// Job logs can be huge and their end matters most, so only the last part is kept.
const MAX_OUTPUT: usize = 8 * 1024 * 1024;

/// For these git reads every worktree, also to see where a branch is checked out. It fails when
/// another call adds or removes one meanwhile.
const READ_WORKTREES: [&str; 6] = [
    "branch",
    "fetch",
    "for-each-ref",
    "rev-list",
    "switch",
    "worktree",
];

/// Runs git again while it stumbles over a worktree that comes or goes.
fn steady(
    args: &[&str],
    mut run: impl FnMut() -> Result<String, String>,
) -> Result<String, String> {
    let reads = args.first().is_some_and(|a| READ_WORKTREES.contains(a));
    // Git's messages may be translated, but they always name the worktree's record.
    let signs = [" worktrees/", "/worktrees/"];
    let mut left = if reads { 50 } else { 0 };
    loop {
        match run() {
            // A lock file can be there for good, so its callers decide how long to wait.
            Err(e) if left > 0 && !e.contains(".lock") && signs.iter().any(|s| e.contains(s)) => {
                left -= 1;
                thread::sleep(Duration::from_millis(40));
            }
            done => return done,
        }
    }
}

/// How long a commit waits for another one. The hooks of that one may take minutes.
const TURN_LIMIT: Duration = Duration::from_secs(120);

/// The right to commit in a worktree, and the file for what git prints meanwhile.
pub(crate) struct Turn {
    path: PathBuf,
    log: File,
    lock: File,
}

impl Drop for Turn {
    fn drop(&mut self) {
        // A program that a hook left running still has the file open.
        let _ = self.lock.unlock();
    }
}

/// Keeps `HEAD` of a worktree where it is. Git holds the lock, and lets go when this is dropped
/// or the process is killed, because its input ends.
pub(crate) struct Held(Child);

impl Drop for Held {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// Any directory inside a git repository.
#[derive(Clone, Debug)]
pub struct Repo {
    dir: PathBuf,
    /// Shared by the clones, so that none asks again.
    known: Arc<Known>,
}

/// What git said about a repo, kept in memory for this process only.
#[derive(Debug, Default)]
struct Known {
    settings: OnceLock<HashMap<String, String>>,
    /// In the order of `FOLDERS`, or why git could not name all of them.
    folders: OnceLock<Result<[PathBuf; 3], String>>,
}

const ROOT: usize = 0;
const OWN: usize = 1;
const COMMON: usize = 2;
/// The options of `git rev-parse` that print each folder.
const FOLDERS: [&[&str]; 3] = [
    // First, so when all are asked and git fails, its message answers this one.
    &["--show-toplevel"],
    &["--absolute-git-dir"],
    // Last, because the first option also changes how git prints what follows it.
    &["--path-format=absolute", "--git-common-dir"],
];

impl Repo {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            known: Arc::default(),
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    fn git(&self) -> Command {
        let mut command = Command::new("git");
        command.current_dir(&self.dir);
        command
    }

    pub fn output(&self, args: &[&str]) -> Result<String, String> {
        steady(args, || self.output_once(args))
    }

    fn output_once(&self, args: &[&str]) -> Result<String, String> {
        let out = self.git().args(args).output().map_err(cannot_run)?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    /// The name that git gives to this content. Nothing is stored.
    pub(crate) fn blob(&self, content: &str) -> Result<String, String> {
        let mut command = self.git();
        command.args(["hash-object", "--stdin"]);
        match within(command, content, Duration::from_secs(10)).map_err(cannot_run)? {
            Some(out) if out.status.success() => {
                Ok(String::from_utf8_lossy(&out.stdout).trim().into())
            }
            _ => Err("git hash-object failed".into()),
        }
    }

    /// `output` for a command that talks to a remote. A push may have arrived all the same when
    /// this fails, so look before saying that it did not.
    pub(crate) fn remote(&self, args: &[&str]) -> Result<String, String> {
        steady(args, || self.remote_within(args, REMOTE_LIMIT))
    }

    fn remote_within(&self, args: &[&str], limit: Duration) -> Result<String, String> {
        let mut command = self.git();
        command.args(args);
        // Not worded like a network error: waiting again would take as long again.
        let silent = || {
            let (what, limit) = (args.first().unwrap_or(&""), limit.as_secs());
            format!("git {what} got no answer in {limit} seconds, so it was stopped")
        };
        let out = within(command, "", limit).map_err(cannot_run)?;
        let out = out.ok_or_else(silent)?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
        match out.status.success() {
            true => Ok(text(&out.stdout)),
            false => Err(text(&out.stderr)),
        }
    }

    /// A git setting, with its section and name in lower case. All are read once,
    /// so use `output` for one that this process changes or that depends on the branch.
    pub(crate) fn setting(&self, key: &str) -> Option<&str> {
        let settings = self.known.settings.get_or_init(|| {
            let list = self.output(&["config", "--list", "-z"]);
            let list = list.unwrap_or_default();
            // The last value of a key wins, as in `git config <key>`.
            list.split('\0')
                .map(|entry| entry.split_once('\n').unwrap_or((entry, "")))
                .map(|(key, value)| (key.into(), value.trim_end().into()))
                .collect()
        });
        settings.get(key).map(String::as_str)
    }

    /// Starts git with its output piped, for results too large to hold in memory.
    pub(crate) fn stream(&self, args: &[&str]) -> Result<Child, String> {
        let mut command = self.git();
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command.spawn().map_err(cannot_run)
    }

    /// The size of each object, or `None` where git does not find one. Asks one git for all.
    pub(crate) fn sizes(&self, names: &[String]) -> Result<Vec<Option<u64>>, String> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        // Git reads one name a line, so a name with a line break is asked for alone.
        if names.iter().any(|n| n.contains('\n')) {
            let size = |n: &String| self.output(&["cat-file", "-s", n]).ok()?.parse().ok();
            return Ok(names.iter().map(size).collect());
        }
        let mut child = self
            .git()
            .args(["cat-file", "--batch-check=%(objectsize)", "--buffer"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(cannot_run)?;
        let mut input = child.stdin.take().expect("stdin is piped");
        let list = names.join("\n") + "\n";
        // Written beside the reading, or both sides could wait on a full pipe.
        let writer = std::thread::spawn(move || input.write_all(list.as_bytes()));
        let out = child.wait_with_output().map_err(cannot_run)?;
        let _ = writer.join();
        let text = String::from_utf8_lossy(&out.stdout);
        let sizes: Vec<_> = text.lines().map(|l| l.parse().ok()).collect();
        if sizes.len() != names.len() {
            return Err("git could not read the size of every file".into());
        }
        Ok(sizes)
    }

    pub fn has_ref(&self, name: &str) -> bool {
        self.output(&["rev-parse", "--verify", "--quiet", name])
            .is_ok()
    }

    /// The current commit, or an empty string before the first one.
    pub fn head(&self) -> String {
        self.output(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .unwrap_or_default()
    }

    /// Makes every commit and switch in the worktree with this git directory fail from now on.
    /// Refuses when its `HEAD` is not at `commit`.
    pub(crate) fn hold_head(&self, git_dir: &Path, commit: &str) -> Result<Held, String> {
        let mut command = self.git();
        command.arg("--git-dir").arg(git_dir);
        command.args(["update-ref", "--no-deref", "--stdin"]);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let child = command.stderr(Stdio::piped()).spawn().map_err(cannot_run)?;
        let mut held = Held(child);
        let ask = format!("start\nverify HEAD {commit}\nprepare\n");
        // When git stopped already, its message says why.
        let _ = held.0.stdin.as_mut().map(|i| i.write_all(ask.as_bytes()));
        let said = BufReader::new(held.0.stdout.take().expect("stdout is piped"));
        if said
            .lines()
            .map_while(Result::ok)
            .any(|l| l == "prepare: ok")
        {
            return Ok(held);
        }
        let mut why = String::new();
        let _ = held.0.stderr.take().map(|mut e| e.read_to_string(&mut why));
        Err(why.trim().into())
    }

    /// Waits until no other `cz-rs commit` runs in this worktree.
    pub(crate) fn turn(&self) -> Result<Turn, Error> {
        let path = self.own_file("CZ_COMMIT_OUTPUT")?;
        let open = |path: &Path| {
            let mut options = File::options();
            let file = options.create(true).append(true).open(path);
            file.map_err(|e| at(path, e))
        };
        let log = open(&path)?;
        // Git writes to the locked file, so the lock lasts as long as git does, also when this
        // process is killed first. Windows would refuse git the writing.
        let lock = match cfg!(windows) {
            true => open(&self.own_file("CZ_COMMIT_LOCK")?)?,
            false => log.try_clone().map_err(|e| at(&path, e))?,
        };
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if start.elapsed() < TURN_LIMIT => {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(TryLockError::WouldBlock) => {
                    let why = "another commit is still running in this worktree, nothing was committed. Wait for it, then repeat this command";
                    return Err(Error::Other(why.into()));
                }
                Err(TryLockError::Error(e)) => return Err(at(&path, e).into()),
            }
        }
        log.set_len(0).map_err(|e| at(&path, e))?;
        Ok(Turn { path, log, lock })
    }

    /// Absolute path of `name` inside this worktree's git directory.
    pub fn git_path(&self, name: &str) -> Result<PathBuf, String> {
        self.output(&["rev-parse", "--path-format=absolute", "--git-path", name])
            .map(PathBuf::from)
    }

    /// Absolute path of a file that cz-rs keeps in this worktree's git directory.
    pub(crate) fn own_file(&self, name: &str) -> Result<PathBuf, String> {
        Ok(self.own_dir()?.join(name))
    }

    /// Absolute path of this worktree's git directory.
    pub(crate) fn own_dir(&self) -> Result<PathBuf, String> {
        self.folder(OWN)
    }

    /// The repo in another folder, seen from this one. `None` without that folder.
    pub(crate) fn enter(&self, to: &Path) -> Option<Self> {
        if to.as_os_str().is_empty() {
            return Some(self.clone());
        }
        let dir = self.path_to(to)?;
        dir.is_dir().then(|| Self::at(dir))
    }

    /// A path as a shell in this folder reads it.
    pub(crate) fn path_to(&self, path: &Path) -> Option<PathBuf> {
        Some(match path.strip_prefix("~") {
            Ok(rest) => PathBuf::from(env::var_os("HOME")?).join(rest),
            Err(_) => self.dir.join(path),
        })
    }

    pub fn root(&self) -> Result<PathBuf, String> {
        self.folder(ROOT)
    }

    /// Absolute path of the git directory that all worktrees share.
    pub(crate) fn common_dir(&self) -> Result<PathBuf, String> {
        self.folder(COMMON)
    }

    fn folder(&self, which: usize) -> Result<PathBuf, String> {
        let ask = |options: &[&str]| self.output(&[&["rev-parse"], options].concat());
        // One git for all three, because a command that needs one mostly needs the others.
        let all = self.known.folders.get_or_init(|| {
            let text = ask(&FOLDERS.concat())?;
            let paths = text.split('\n').map(|line| line.trim_end().into());
            // A path with a line break gives more lines.
            let paths: Result<[PathBuf; 3], _> = paths.collect::<Vec<_>>().try_into();
            paths.map_err(|_| String::new())
        });
        match all {
            Ok(paths) => Ok(paths[which].clone()),
            Err(why) if which == ROOT && !why.is_empty() => Err(why.clone()),
            // A bare repo has no root, but it has the others.
            Err(_) => ask(FOLDERS[which]).map(PathBuf::from),
        }
    }

    /// Becomes git, so signals, pagers and exit codes behave as they do without cz-rs.
    #[cfg(unix)]
    pub fn passthrough(&self, args: &[OsString]) -> Result<i32, String> {
        use std::os::unix::process::CommandExt;
        Err(cannot_run(self.git().args(args).exec()))
    }

    #[cfg(not(unix))]
    pub fn passthrough(&self, args: &[OsString]) -> Result<i32, String> {
        let status = self.git().args(args).status().map_err(cannot_run)?;
        Ok(status.code().unwrap_or(1))
    }

    /// Output goes to a file: with a pipe, a process a hook leaves running would keep us waiting.
    /// Returns what git and its hooks printed.
    pub(crate) fn commit(
        &self,
        turn: &Turn,
        message: &str,
        extra: &[String],
    ) -> Result<String, Error> {
        let (path, log) = (&turn.path, &turn.log);
        let log = log.try_clone().map_err(|e| at(path, e))?;
        let log_too = log.try_clone().map_err(|e| at(path, e))?;
        let mut child = self
            .git()
            .args(["commit", "--quiet", "--file=-"])
            .args(extra)
            .env(crate::metrics::INSIDE, "1")
            .stdin(Stdio::piped())
            .stdout(log)
            .stderr(log_too)
            .spawn()
            .map_err(cannot_run)?;
        // Git may exit before reading stdin; its own error is the useful one then.
        let _ = child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(message.as_bytes());
        let status = child.wait().map_err(cannot_run)?;
        let text = fs::read(path).unwrap_or_default();
        // The file stays, because it is what others wait for.
        let _ = turn.log.set_len(0);
        let text = String::from_utf8_lossy(&text).trim().to_string();
        match status.success() {
            true => Ok(text),
            false => Err(Error::Refused(text)),
        }
    }
}

/// Runs a program with `input` on stdin, and stops it after `limit`: then the result is `None`.
pub(crate) fn within(
    mut command: Command,
    input: &str,
    limit: Duration,
) -> std::io::Result<Option<Output>> {
    let deadline = Instant::now() + limit;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_string();
    // On its own thread, so a program that never reads cannot keep us waiting.
    thread::spawn(move || stdin.write_all(input.as_bytes()));
    let stdout = collect(child.stdout.take().expect("stdout is piped"));
    let stderr = collect(child.stderr.take().expect("stderr is piped"));
    let left = || deadline.saturating_duration_since(Instant::now());
    let read = |from: mpsc::Receiver<Vec<u8>>| from.recv_timeout(left()).ok();
    // Both close when the program ends, so waiting for them is waiting for it.
    let (Some(stdout), Some(stderr)) = (read(stdout), read(stderr)) else {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(None);
    };
    let status = child.wait()?;
    Ok(Some(Output {
        status,
        stdout,
        stderr,
    }))
}

fn collect(mut from: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = vec![0; 64 * 1024];
        while let Ok(count @ 1..) = from.read(&mut buffer) {
            kept.extend_from_slice(&buffer[..count]);
            if kept.len() > 2 * MAX_OUTPUT {
                kept.drain(..kept.len() - MAX_OUTPUT);
            }
        }
        let _ = send.send(kept);
    });
    receive
}

fn cannot_run(e: std::io::Error) -> String {
    format!("cannot run git: {e}")
}

pub(crate) fn at(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_repo_knows_its_folders() {
        let temp = tempfile::TempDir::new().unwrap();
        let temp = temp.path();
        // Git and Windows write the same path in different ways.
        let real = temp.canonicalize().unwrap();
        let inside = |path: PathBuf| {
            let path = path.canonicalize().unwrap();
            path.strip_prefix(&real).unwrap().to_path_buf()
        };
        let git = |args: &[&str]| Repo::at(temp).output(args).unwrap();
        let folders = |dir: &str| {
            let repo = Repo::at(temp.join(dir));
            let all = [repo.root(), repo.own_dir(), repo.common_dir()];
            // A clone says the same, and so does a second question.
            assert_eq!(repo.clone().root(), all[0]);
            all.map(|path| path.map(inside))
        };
        let found = |paths: [&str; 3]| paths.map(|path| Ok::<_, String>(path.into()));
        // Windows allows no line break in a name.
        let names = ["plain", "with\nbreak"];
        for name in &names[..if cfg!(windows) { 1 } else { 2 }] {
            git(&["init", "-q", name]);
            let own = format!("{name}/.git");
            assert_eq!(folders(name), found([name, &own, &own]));
        }
        let user = [
            "-C",
            "plain",
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
        ];
        git(&[&user[..], &["commit", "-qm", "x", "--allow-empty"]].concat());
        git(&["-C", "plain", "worktree", "add", "-q", "../linked"]);
        let linked = ["linked", "plain/.git/worktrees/linked", "plain/.git"];
        assert_eq!(folders("linked"), found(linked));
        git(&["init", "-q", "--bare", "bare"]);
        let [root, own, common] = folders("bare");
        assert!(root.unwrap_err().contains("work tree"));
        assert_eq!([own, common], [Ok("bare".into()), Ok("bare".into())]);
        fs::create_dir(temp.join("none")).unwrap();
        for answer in folders("none") {
            assert!(answer.unwrap_err().contains("not a git repository"));
        }
    }

    #[test]
    fn a_silent_remote_is_given_up() {
        let start = Instant::now();
        let ask = [
            "-c",
            "protocol.ext.allow=always",
            "ls-remote",
            "ext::sleep 30",
        ];
        let done = Repo::at(".").remote_within(&ask, Duration::from_secs(1));
        let why = done.unwrap_err();
        assert!(why.contains("no answer in 1 seconds"), "{why}");
        assert!(!crate::host::is_network(&why), "{why}");
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
