#!/usr/bin/env python3
"""A small stand-in for `gh`: PRs live in a JSON file, branches in a bare repo next to it."""
import json, os, subprocess, sys

root = os.environ["FAKE_GH"]
path = os.path.join(root, "gh.json")
args = sys.argv[1:]
try:
    db = json.load(open(path))
except FileNotFoundError:
    db = {"prs": [], "queue": False, "checks": []}


def git(*a):
    bare = os.path.join(root, "acme/app.git")
    return subprocess.run(["git", "-C", bare, "-c", "user.name=G", "-c", "user.email=g@example.com", *a],
                          capture_output=True, text=True)


def save():
    json.dump(db, open(path, "w"))


def option(name, default=None):
    joined = [a.split("=", 1)[1] for a in args if a.startswith(name + "=")]
    return joined[0] if joined else args[args.index(name) + 1] if name in args else default


def fields():
    found = {}
    for flag, value in zip(args, args[1:]):
        if flag in ("-f", "-F"):
            key, _, value = value.partition("=")
            found.setdefault(key, []).append(value)
    return found


def fail(text):
    save()
    sys.exit(print(text, file=sys.stderr) or 1)


def pr(number):
    return next(p for p in db["prs"] if p["number"] == int(number))


def head(p):
    return p.get("headRefOid") or git("rev-parse", "refs/heads/" + p["headRefName"]).stdout.strip()


def merge(p, method):
    base = "refs/heads/" + p["baseRefName"]
    ours, theirs = git("rev-parse", base).stdout.strip(), head(p)
    done = git("merge-tree", "--write-tree", ours, theirs)
    if done.returncode:
        fail("Merge conflict")
    parents = ["-p", ours] + (["-p", theirs] if method == "merge" else [])
    commit = git("commit-tree", done.stdout.split()[0], *parents, "-m", p["title"]).stdout.strip()
    git("update-ref", base, commit, ours)
    p.update(state="MERGED", headRefOid=theirs, mergeCommit={"oid": commit})
    return commit


def view(p):
    return {"isCrossRepository": False, "headRepositoryOwner": {"login": "acme"},
            "url": f"https://github.com/acme/app/pull/{p['number']}", "isDraft": False, "statusCheckRollup": db["checks"], "mergeCommit": None,
            **p, "headRefOid": head(p)}


# What someone else does while cz-rs is looking at the PRs.
meanwhile = os.path.join(root, "meanwhile")
if args[:2] == ["pr", "list"] and os.path.exists(meanwhile):
    os.rename(meanwhile, meanwhile + ".done")
    subprocess.run(["sh", meanwhile + ".done"], check=True)

data = fields()
if args[:2] == ["pr", "list"]:
    state, name = option("--state").upper(), option("--head")
    found = [view(p) for p in db["prs"]
             if state in ("ALL", p["state"]) and name in (None, p["headRefName"])]
    keys = option("--json").split(",")
    print(json.dumps([{k: p[k] for k in keys} for p in found]))
elif args[:2] == ["repo", "view"]:
    print(json.dumps({"nameWithOwner": "acme/app", "defaultBranchRef": {"name": "main"}}))
elif args[:2] == ["pr", "create"]:
    number = len(db["prs"]) + 1
    for name in (option("--head"), option("--base")):
        if git("rev-parse", "--verify", "refs/heads/" + name).returncode:
            fail(f"no branch {name}")
    db["prs"].append({"number": number, "state": "OPEN", "headRefName": option("--head"),
                      "baseRefName": option("--base"), "title": option("--title"), "body": sys.stdin.read(),
                      "isDraft": "--draft" in args})
    print(f"https://github.com/acme/app/pull/{number}")
elif args[:2] == ["pr", "edit"]:
    pr(args[2])["baseRefName"] = option("--base")
elif args[0] == "test-merge":
    merge(pr(args[1]), args[2])
elif args[:2] == ["api", "graphql"] and "dequeuePullRequest" in data["query"][0]:
    del pr(data["id"][0])["entry"]
    print("{}")
elif args[:2] == ["api", "graphql"]:
    p = pr(data["number"][0])
    print(json.dumps({"data": {"repository": {"pullRequest": {
        "id": str(p["number"]), "state": p["state"], "isMergeQueueEnabled": db["queue"],
        "mergeQueueEntry": p.get("entry"), "timelineItems": {"nodes": p.get("left", [])}}}}}))
elif "/merge-async/" in args[-1]:
    print(json.dumps(db["result"]))
elif args[:3] == ["api", "--method", "PUT"]:
    p = pr(args[3].split("/")[-2])
    if data["sha"][0] != head(p):
        fail("Head branch was modified")
    if data.get("merge_action") == ["merge_queue"]:
        members = p.get("stack", [p["number"]])
        for at, number in enumerate(members[:members.index(p["number"]) + 1]):
            pr(number)["entry"] = {"position": at + 1, "state": "AWAITING_CHECKS", "estimatedTimeToMerge": 90}
        print(json.dumps({"status": "enqueued", "details": {"message": "queued"}}))
    else:
        commit = merge(p, data["merge_method"][0])
        db["result"] = {"status": "merged", "details": {"message": "merged", "sha": commit}}
        print(json.dumps({"status": "pending", "details": {"message": "", "uuid": "u1"}}))
elif args[:3] == ["api", "--method", "POST"]:
    numbers = [int(n) for n in data["pull_requests[]"]]
    for n in numbers:
        pr(n)["stack"] = numbers
    print("{}")
elif args[0] == "api" and "/pulls/" in args[1]:
    linked = "stack" in pr(args[1].split("/")[-1])
    print(json.dumps({"stack": {"number": 1} if linked else None}))
else:
    fail(f"fake gh does not know {args}")
save()
