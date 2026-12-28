//! Decides whether a shell command an agent is about to run may touch git directly.
//! This is a guardrail: a script or alias can still call git, which the commit-msg hook covers.

use std::{iter::Peekable, str::Chars};

const RECIPE: &str =
    "cz-rs commit --type <type> [--scope <scope>] --subject \"<what changed>\" [--body \"<why>\"]";
const KEEP_HOOKS: &str = "Hooks cannot be skipped. Remove the option that skips them.";
const MAX_DEPTH: usize = 20;

/// Returns the reason to deny, phrased as what to do instead.
pub fn inspect(command: &str) -> Option<String> {
    inspect_at(command, 0)
}

fn inspect_at(command: &str, depth: usize) -> Option<String> {
    let mut parser = Parser {
        chars: command.chars().peekable(),
        done: Vec::new(),
        depth,
        quoted: 0,
    };
    let readable = depth < MAX_DEPTH && parser.list(None).is_some();
    if !readable {
        return Some("This command is nested too deeply to check. Split it up.".into());
    }
    let reason = parser.done.iter().find_map(|c| inspect_one(c, depth))?;
    // Agents assume an earlier `git add` in the same chain took effect.
    let chained = depth == 0 && parser.done.iter().filter(|c| c.top).count() > 1;
    Some(if chained {
        format!("Nothing ran, redo the other steps. {reason}")
    } else {
        reason
    })
}

struct Simple {
    words: Vec<String>,
    heredoc: Option<String>,
    /// False for a command inside `$(...)`.
    top: bool,
}

/// Finds the simple commands in shell text. It understands quoting, substitution, comments,
/// redirection and heredocs, and expands nothing.
struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    done: Vec<Simple>,
    depth: usize,
    quoted: usize,
}

/// A heredoc's end marker, and the index of the command it feeds once that is known.
type Heredoc = (String, Option<usize>);

impl Parser<'_> {
    /// Reads commands up to `end`. Returns `None` when nesting is too deep.
    fn list(&mut self, end: Option<char>) -> Option<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut words = Vec::new();
        let mut word: Option<String> = None;
        let mut heredocs: Vec<Heredoc> = Vec::new();
        while let Some(c) = self.chars.next() {
            if Some(c) == end {
                break;
            }
            match c {
                '\'' => {
                    let w = word.get_or_insert_with(String::new);
                    w.extend(self.chars.by_ref().take_while(|&c| c != '\''));
                }
                '$' if self.chars.peek() == Some(&'\'') => {
                    // `$'...'` is the one single-quoted form with escapes.
                    self.chars.next();
                    let w = word.get_or_insert_with(String::new);
                    while let Some(c) = self.chars.next().filter(|&c| c != '\'') {
                        if c == '\\' {
                            w.extend(self.chars.next());
                        } else {
                            w.push(c);
                        }
                    }
                }
                '"' => self.double_quoted(word.get_or_insert_with(String::new))?,
                '\\' => match self.chars.next() {
                    Some('\n') | None => {}
                    Some(c) => word.get_or_insert_with(String::new).push(c),
                },
                '$' if self.chars.peek() == Some(&'(') => {
                    word.get_or_insert_with(String::new).push_str("$()");
                    self.substitution()?;
                }
                '`' => {
                    word.get_or_insert_with(String::new).push_str("$()");
                    self.nested('`')?;
                }
                '#' if word.is_none() => while self.chars.next_if(|&c| c != '\n').is_some() {},
                '<' | '>' => {
                    // `2>` is one operator; in `x>` the word ends first.
                    if !word
                        .as_ref()
                        .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                    {
                        words.extend(word.take());
                    }
                    let operator = word.get_or_insert_with(String::new);
                    operator.push(c);
                    while let Some(c) = self.chars.next_if(|c| "<>&|".contains(*c)) {
                        operator.push(c);
                    }
                    if operator.ends_with("<<") && !operator.ends_with("<<<") {
                        word = None;
                        heredocs.push((self.heredoc_end(), None));
                    } else if self.chars.next_if_eq(&'(').is_some() {
                        self.nested(')')?;
                    }
                }
                '&' if self.chars.peek() == Some(&'>') => {
                    words.extend(word.take());
                    word = Some("&".into());
                }
                ' ' | '\t' | '\r' => words.extend(word.take()),
                '\n' | ';' | '&' | '|' | '(' | ')' => {
                    words.extend(word.take());
                    self.finish(&mut words, &mut heredocs);
                    if c == '(' {
                        self.list(Some(')'))?;
                    }
                    if c == '\n' {
                        self.read_heredocs(&mut heredocs);
                    }
                }
                c => word.get_or_insert_with(String::new).push(c),
            }
        }
        words.extend(word);
        self.finish(&mut words, &mut heredocs);
        self.depth -= 1;
        Some(())
    }

    fn finish(&mut self, words: &mut Vec<String>, heredocs: &mut [Heredoc]) {
        let words = drop_redirects(std::mem::take(words));
        if words.is_empty() {
            return;
        }
        for (_, owner) in heredocs.iter_mut() {
            owner.get_or_insert(self.done.len());
        }
        self.done.push(Simple {
            words,
            heredoc: None,
            top: self.quoted == 0,
        });
    }

    fn double_quoted(&mut self, word: &mut String) -> Option<()> {
        while let Some(c) = self.chars.next() {
            match c {
                '"' => break,
                '\\' => word.extend(self.chars.next()),
                '$' if self.chars.peek() == Some(&'(') => self.substitution()?,
                '`' => self.nested('`')?,
                c => word.push(c),
            }
        }
        Some(())
    }

    /// Reads from the `(` of `$(...)`, or skips the arithmetic of `$((...))`.
    fn substitution(&mut self) -> Option<()> {
        self.chars.next();
        if self.chars.next_if_eq(&'(').is_none() {
            return self.nested(')');
        }
        let mut open = 2;
        while open > 0 {
            match self.chars.next() {
                Some('(') => open += 1,
                Some(')') => open -= 1,
                Some(_) => {}
                None => break,
            }
        }
        Some(())
    }

    fn nested(&mut self, end: char) -> Option<()> {
        self.quoted += 1;
        self.list(Some(end))?;
        self.quoted -= 1;
        Some(())
    }

    fn heredoc_end(&mut self) -> String {
        self.chars.next_if_eq(&'-');
        while self.chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
        let mut end = String::new();
        let inside = |c: &char| !c.is_whitespace() && !";&|<>()".contains(*c);
        while let Some(c) = self.chars.next_if(inside) {
            if !"'\"\\".contains(c) {
                end.push(c);
            }
        }
        end
    }

    fn read_heredocs(&mut self, heredocs: &mut Vec<Heredoc>) {
        for (end, owner) in heredocs.drain(..) {
            let mut body = String::new();
            while self.chars.peek().is_some() {
                let line: String = self.chars.by_ref().take_while(|&c| c != '\n').collect();
                if line.trim_start_matches('\t') == end {
                    break;
                }
                body.push_str(&line);
                body.push('\n');
            }
            if let Some(owner) = owner {
                self.done[owner].heredoc = Some(body);
            }
        }
    }
}

fn drop_redirects(words: Vec<String>) -> Vec<String> {
    let mut kept = Vec::new();
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        let operator = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        if !operator.starts_with(['<', '>']) {
            kept.push(word);
        } else if operator.trim_start_matches(['<', '>', '&', '|']).is_empty() {
            words.next();
        }
    }
    kept
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(k, _)| {
        !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    name.strip_suffix(".exe").unwrap_or(name)
}

/// Skips keywords, assignments and wrappers such as `timeout 5` to reach the real program.
fn unwrap(mut words: &[String]) -> Option<&[String]> {
    loop {
        let first = words.first()?;
        if is_assignment(first) {
            words = &words[1..];
            continue;
        }
        // Options that take a separate value, then how many operands come before the program.
        let (valued, operands): (&[&str], usize) = match program(first) {
            "if" | "then" | "else" | "elif" | "while" | "until" | "do" | "!" | "{" => (&[], 0),
            "builtin" | "nohup" | "setsid" => (&[], 0),
            // Output filter for agents: `rtk git ...` and `rtk proxy git ...` run git.
            "rtk" if words.get(1).is_some_and(|w| w == "proxy") => (&[], 1),
            "rtk" => (&[], 0),
            "command" if words.get(1).is_some_and(|w| w == "-v" || w == "-V") => return None,
            "command" => (&[], 0),
            "function" => (&[], 1),
            "exec" => (&["-a"], 0),
            "time" => (&["-f", "-o"], 0),
            "sudo" => (&["-u", "-g", "-h", "-p", "-C", "-T"], 0),
            "env" => (&["-u", "-C", "-S"], 0),
            "nice" => (&["-n"], 0),
            "ionice" => (&["-c", "-n"], 0),
            "stdbuf" => (&["-i", "-o", "-e"], 0),
            "xargs" => (&["-n", "-P", "-I", "-L", "-d", "-s", "-a"], 0),
            "systemd-run" => (&["-p", "-u"], 0),
            "timeout" => (&["-s", "-k", "--signal", "--kill-after"], 1),
            "taskset" => (&[], 1),
            "flock" => (&["-w", "-E"], 1),
            _ => return Some(words),
        };
        words = &words[1..];
        while let Some(flag) = words.first().filter(|w| w.starts_with('-')) {
            let skip = if valued.contains(&flag.as_str()) {
                2
            } else {
                1
            };
            words = words.get(skip..)?;
        }
        words = words.get(operands..)?;
    }
}

fn inspect_one(command: &Simple, depth: usize) -> Option<String> {
    let mut words = unwrap(&command.words)?;
    // `find` runs what follows `-exec`. A loop over slices: agents can send very long commands.
    while program(&words[0]) == "find" {
        let runs = |a: &String| matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir");
        let at = words.iter().position(runs)?;
        words = unwrap(&words[at + 1..])?;
    }
    let args = &words[1..];
    match program(&words[0]) {
        "eval" => inspect_at(&args.join(" "), depth + 1),
        "bash" | "sh" | "zsh" | "dash" | "ksh" => match shell_script(args) {
            Script::Text(text) => inspect_at(text, depth + 1),
            Script::Stdin => inspect_at(command.heredoc.as_ref()?, depth + 1),
            Script::File => None,
        },
        "git" => inspect_git(args, false, depth),
        "cz" | "cz-rs" => inspect_git(args, true, depth),
        _ => None,
    }
}

/// Whether a short option is set, alone or in a cluster such as `-an`.
fn has_short(sub: &str, args: &[String], flag: char) -> bool {
    // Options whose value is the rest of the cluster or the next word, then those whose
    // value can only be the rest of the cluster.
    let (valued, attached) = match sub {
        "commit" => ("mFCct", "uS"),
        "push" => ("o", ""),
        "clean" => ("e", ""),
        "am" => ("Cp", "S"),
        _ => ("", ""),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.starts_with('-')) else {
            continue;
        };
        for (at, c) in cluster.char_indices() {
            if c == flag {
                return true;
            }
            if valued.contains(c) {
                if at + 1 == cluster.len() {
                    args.next();
                }
                break;
            }
            if attached.contains(c) {
                break;
            }
        }
    }
    false
}

/// What a shell was asked to run.
enum Script<'a> {
    Text(&'a str),
    Stdin,
    File,
}

fn shell_script(args: &[String]) -> Script<'_> {
    let (mut text, mut stdin) = (false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" || arg == "-" {
            break;
        }
        if arg == "--rcfile" || arg == "--init-file" {
            args.next();
        } else if let Some(cluster) = arg.strip_prefix(['-', '+']) {
            if !cluster.starts_with('-') {
                text |= cluster.contains('c');
                stdin |= cluster.contains('s');
                // `-euo pipefail`: the next word names the option.
                if cluster.ends_with('o') {
                    args.next();
                }
            }
        } else if text {
            return Script::Text(arg);
        } else {
            return if stdin { Script::Stdin } else { Script::File };
        }
    }
    match args.next() {
        Some(arg) if text => Script::Text(arg),
        Some(_) if !stdin => Script::File,
        _ => Script::Stdin,
    }
}

fn inspect_git(args: &[String], ours: bool, depth: usize) -> Option<String> {
    let mut i = 0;
    let mut only_dir = true;
    while let Some(arg) = args.get(i).filter(|a| a.starts_with('-')) {
        let valued = ["-C", "-c", "--git-dir", "--work-tree", "--namespace"];
        only_dir &= arg == "-C";
        i += if valued.contains(&arg.as_str()) { 2 } else { 1 };
    }
    let sub = args.get(i)?.as_str();
    let rest = &args[i + 1..];
    // With other global options, `cz` hands the whole command to git.
    let checked = ours && only_dir && sub == "commit";
    let split = rest.iter().position(|a| a == "--").unwrap_or(rest.len());
    let rest = match checked {
        // Only what follows `--` reaches git.
        true => rest.get(split + 1..).unwrap_or_default(),
        false if matches!(sub, "submodule" | "rebase") => rest,
        false => &rest[..split],
    };
    let has = |long: &str| rest.iter().any(|a| a == long);
    let short = |flag| has_short(sub, rest, flag);
    let has_hooks = matches!(sub, "commit" | "push" | "merge" | "rebase" | "am" | "pull");
    let skips_hooks =
        (has_hooks && has("--no-verify")) || (matches!(sub, "commit" | "am") && short('n'));
    match sub {
        "commit" if checked => skips_hooks.then(|| KEEP_HOOKS.into()),
        "commit" => {
            // Finishing a merge or amending content writes no new message.
            let long = |a: &String| a.starts_with("--message") || a.starts_with("--file");
            let writes = rest.iter().any(long) || short('m') || short('F');
            let keeps_message = has("--no-edit") && !writes && !skips_hooks;
            let harmless = has("--help") || has("-h") || has("--dry-run");
            (!keeps_message && !harmless).then(|| format!("Commit through cz-rs. Run: {RECIPE}"))
        }
        _ if skips_hooks => Some(KEEP_HOOKS.into()),
        "push"
            if short('f')
                || rest
                    .iter()
                    .any(|a| a.starts_with("--force") || a.starts_with('+')) =>
        {
            Some("Force-push is blocked. Add a new commit and push normally.".into())
        }
        "reset" if has("--hard") => {
            Some("reset --hard discards work. Run: git stash push -u".into())
        }
        "clean" if (short('f') || has("--force")) && !(short('n') || has("--dry-run")) => {
            Some("clean -f deletes files. List them with: git clean -n, then ask the user.".into())
        }
        "submodule" => {
            let at = rest.iter().position(|a| a == "foreach")?;
            let command: Vec<_> = rest[at + 1..]
                .iter()
                .skip_while(|a| a.starts_with('-'))
                .map(String::as_str)
                .collect();
            inspect_at(&command.join(" "), depth + 1)
        }
        "rebase" => rest.iter().enumerate().find_map(|(at, arg)| {
            let script = match arg.strip_prefix("--exec=") {
                Some(script) => script,
                None if arg == "-x" || arg == "--exec" => rest.get(at + 1)?,
                None => return None,
            };
            inspect_at(script, depth + 1)
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denies_direct_commits_in_every_shape() {
        for c in [
            "git commit -m x",
            "git -C /tmp/r -c user.name=x commit -m x",
            "/usr/bin/git commit",
            "cd r && git add . && git commit -m 'a; b'",
            "GIT_EDITOR=true git commit",
            "timeout 5 git commit -m x",
            "if true; then git commit -m x; fi",
            "bash -lc 'git commit -m x'",
            "git commit -m \"$(cat <<'EOF'\nfeat: x\nEOF\n)\"",
            "cat <<EOF > f\nhi\nEOF\ngit commit -m x",
            "echo $(git commit -m x)",
            "git commit --amend --no-edit --no-verify",
            "git commit \\\n -m x",
        ] {
            assert!(
                inspect(c).is_some_and(|r| r.contains("cz-rs commit")),
                "{c}"
            );
        }
    }

    #[test]
    fn a_denied_chain_says_that_nothing_ran() {
        let chained = inspect("git add a && git commit -m x").unwrap();
        assert!(
            chained.starts_with("Nothing ran, redo the other steps."),
            "{chained}"
        );
        assert!(chained.len() <= 200, "{}", chained.len());
        assert!(!inspect("git commit -m x").unwrap().contains("Nothing ran"));
    }

    #[test]
    fn denies_destructive_commands_even_through_cz() {
        for c in [
            "git push -f",
            "git push --force-with-lease origin main",
            "git push origin +main",
            "git reset --hard HEAD~1",
            "git clean -fd",
            "cz reset --hard",
            "cz-rs push --force",
            "cz-rs commit --type fix --subject x -- --no-verify",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
    }

    #[test]
    fn allows_everything_else() {
        for c in [
            "git status",
            "git log --grep commit",
            "echo 'git commit -m x'",
            "echo git commit",
            "rg 'git commit' src",
            "cat > notes.md <<'EOF'\ngit commit -m x\nEOF",
            "# git commit\nls",
            "cz-rs commit --type fix --subject x",
            "git commit --no-edit",
            "git push -u origin feat/x",
            "git reset HEAD f",
            "git clean -n",
            "",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn looks_inside_quoted_substitutions() {
        for c in [
            "OUT=\"$(git commit -m x 2>&1)\"",
            "echo \"$(git reset --hard)\"",
            "echo \"`git commit -m x`\"",
            "gh x --body \"$(cat <<'EOF'\nA 5\" screen.\nEOF\n)\" && git push --force",
            "echo $((1 << 4))\ngit commit -m x",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in [
            "cz-rs commit --type docs --subject x --body \"$(cat <<'EOF'\nRun \"cd app && git commit -m x\" now.\nEOF\n)\"",
            "gh pr create --body \"$(cat <<'EOF'\nIt's `git push --force` that broke (again).\nEOF\n)\"",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn denies_skipping_hooks_anywhere() {
        for c in [
            "cz-rs commit --type fix --subject x -- -n",
            "cz-rs commit --type fix --subject x -- -an",
            "git push --no-verify",
            "cz push --no-verify",
            "git merge --no-verify x",
            "git rebase --no-verify main",
            "git commit --no-edit -m 'bad message'",
            "git commit --no-edit -n",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in ["git push -n", "git merge -n x", "git cherry-pick -n x"] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn follows_wrappers_and_nested_shells() {
        for c in [
            "bash <<'EOF'\ngit reset --hard\nEOF",
            "git submodule foreach --recursive git clean -ffdx",
            "git submodule foreach 'git reset --hard'",
            "systemd-run --scope -p MemoryMax=4G git commit -m x",
            "setsid git commit -m x",
            "stdbuf -oL git commit -m x",
            "taskset -c 0-3 git commit -m x",
            "timeout -k 5 60 git commit -m x",
            "sudo -u me env A=1 git commit -m x",
            "git rebase -x 'git commit --amend -m x' main",
            "dash -c 'git commit -m x'",
            "git.exe commit -m x",
            "SHELL=/bin/bash git commit -m x",
            "git commit -m x>log",
            "cz --no-pager commit -m x",
            "rtk git commit -m x",
            "rtk proxy git push --force",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
    }

    #[test]
    fn allows_mentions_after_wrappers_and_harmless_modes() {
        for c in [
            "for f in a b; do echo git commit; done",
            "timeout 5 rg git commit src",
            "find . | xargs grep -l git commit",
            "command -v git commit",
            "git clean -nfd",
            "git clean --dry-run -f",
            "git commit --help",
            "git commit --dry-run",
            "cz -C dir commit --type fix --subject x",
            "bash script.sh git commit",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn only_real_chains_say_that_nothing_ran() {
        for c in [
            "git commit -m x 2>&1",
            "git commit -m \"$(cat <<'EOF'\nx\nEOF\n)\"",
        ] {
            assert!(!inspect(c).unwrap().contains("Nothing ran"), "{c}");
        }
    }

    #[test]
    fn deep_nesting_is_denied_without_crashing() {
        assert!(inspect(&"eval ".repeat(50_000)).is_some());
        assert!(inspect(&"$(".repeat(50_000)).is_some());
    }

    #[test]
    fn option_values_do_not_hide_or_fake_a_flag() {
        for c in [
            "git push -uf origin main",
            "git push --force-with-lease=main origin",
            "git commit --no-edit --message=bad",
            "git am -n x.patch",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        for c in [
            "git log -S --no-verify",
            "git grep -e --no-verify",
            "git log --grep '--no-verify'",
            "git push -o ci.skip origin",
            "git clean -n -e f",
        ] {
            assert_eq!(inspect(c), None, "{c}");
        }
    }

    #[test]
    fn reads_scripts_given_to_a_shell() {
        for c in [
            "bash -euo pipefail <<'EOF'\ngit reset --hard\nEOF",
            "bash -s -- a <<EOF\ngit reset --hard\nEOF",
            "bash -o pipefail -c 'git reset --hard'",
            "bash --norc -ec 'git reset --hard'",
            "echo $'it\\'s' && git reset --hard",
            "function f { git reset --hard; }",
            "find . -name x -execdir git reset --hard \\;",
            "timeout --signal KILL 5 git reset --hard",
        ] {
            assert!(inspect(c).is_some(), "{c}");
        }
        assert_eq!(inspect("bash run.sh <<EOF\ngit reset --hard\nEOF"), None);
    }
}
