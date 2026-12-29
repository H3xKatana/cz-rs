## Git with subagents

- Main agent: run `cz-rs start <type>/<name> --worktree` once for each subagent. Put the folder, the branch and the files it may change in its brief.
- Subagent: commit with `cz-rs -C <folder> commit ...`. Do not push or open a pull request or issue. Report the branch, the last commit, and the tests you ran.
- Main agent: read each result with `cz-rs brief main..<branch>` and run its tests yourself. Then publish, so that a person gets the question in your chat.
- `cz-rs trees` shows every folder with its changed files and commits.
