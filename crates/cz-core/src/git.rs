use crate::Error;
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
};

/// Any directory inside a git repository.
#[derive(Clone, Debug)]
pub struct Repo {
    dir: PathBuf,
    settings: OnceLock<HashMap<String, String>>,
    root: OnceLock<PathBuf>,
    own_dir: OnceLock<PathBuf>,
}

impl Repo {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            settings: OnceLock::new(),
            root: OnceLock::new(),
            own_dir: OnceLock::new(),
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
        let out = self.git().args(args).output().map_err(cannot_run)?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    /// A git setting, with its section and name in lower case. All are read once,
    /// so use `output` for one that this process changes or that depends on the branch.
    pub(crate) fn setting(&self, key: &str) -> Option<&str> {
        let settings = self.settings.get_or_init(|| {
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

    /// Absolute path of `name` inside this worktree's git directory.
    pub fn git_path(&self, name: &str) -> Result<PathBuf, String> {
        self.output(&["rev-parse", "--path-format=absolute", "--git-path", name])
            .map(PathBuf::from)
    }

    /// Absolute path of a file that cz-rs keeps in this worktree's git directory.
    pub(crate) fn own_file(&self, name: &str) -> Result<PathBuf, String> {
        self.path_once(&self.own_dir, "--absolute-git-dir")
            .map(|dir| dir.join(name))
    }

    pub fn root(&self) -> Result<PathBuf, String> {
        self.path_once(&self.root, "--show-toplevel")
    }

    fn path_once(&self, known: &OnceLock<PathBuf>, question: &str) -> Result<PathBuf, String> {
        if let Some(path) = known.get() {
            return Ok(path.clone());
        }
        let path = PathBuf::from(self.output(&["rev-parse", question])?);
        Ok(known.get_or_init(|| path).clone())
    }

    /// Becomes git, so signals, pagers and exit codes behave as they do without cz.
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
    pub(crate) fn commit(&self, message: &str, extra: &[String]) -> Result<(), Error> {
        let path = self.own_file("CZ_COMMIT_OUTPUT")?;
        let log = File::create(&path).map_err(|e| at(&path, e))?;
        let log_too = log.try_clone().map_err(|e| at(&path, e))?;
        let mut child = self
            .git()
            .args(["commit", "--quiet", "--file=-"])
            .args(extra)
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
        let text = fs::read(&path).unwrap_or_default();
        let _ = fs::remove_file(&path);
        if status.success() {
            return Ok(());
        }
        Err(Error::Refused(String::from_utf8_lossy(&text).trim().into()))
    }
}

fn cannot_run(e: std::io::Error) -> String {
    format!("cannot run git: {e}")
}

pub(crate) fn at(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}
