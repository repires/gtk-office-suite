#!/usr/bin/env python3
"""Fail when a merged security fix has waited too long for a release.

    check_unreleased_security_fixes.py [--tag-pattern GLOB] [--subject REGEX]
        [--max-age-days N] [--ref REF] [--path PATH ...]
        [--github-label LABEL] [--github-repo OWNER/REPO]

A security fix that is merged and in no release protects nobody who installs
a published build, and nothing else says that a release is due. This check
ties the two together:

1. Find the newest release tag that REF contains. `--tag-pattern` names the
   tag family (`v*` by default; a project in a subdirectory with its own tags
   gives its own, such as `mandelbrot-v*`).
2. List the commits after that tag whose subject matches `--subject`
   (`fix(security)` at the start, by default). `--path` keeps only the commits
   that change those paths. A commit that some other tag of the family
   contains is released and is not listed.
3. Exit 1 when the oldest commit in the list was committed more than
   `--max-age-days` ago (7 by default). The list is printed either way.

Exit 2 is a check that could not run: no tag of the family, or a shallow
clone. A shallow clone has no history to read, and a check that passes
because it saw nothing is worse than one that fails (in a workflow, give
actions/checkout `fetch-depth: 0`).

Only the standard library and `git` are needed.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time
import urllib.request
import urllib.parse

DAY = 24 * 60 * 60


class CannotRun(Exception):
    """The check has nothing sound to read; the caller exits 2."""


def git(*args: str) -> str:
    result = subprocess.run(["git", *args], capture_output=True, text=True)
    if result.returncode != 0:
        raise CannotRun(f"git {' '.join(args)}: {result.stderr.strip()}")
    return result.stdout


def newest_tag(ref: str, pattern: str) -> str:
    if git("rev-parse", "--is-shallow-repository").strip() == "true":
        raise CannotRun("this is a shallow clone; the check needs the full history and the tags")
    try:
        result = git("describe", "--tags", "--abbrev=0", "--match", pattern, ref)
    except CannotRun:
        raise CannotRun(f"{ref} contains no tag that matches {pattern!r}")
    return result.strip()


def unreleased(ref: str, tag: str, pattern: str, subject: re.Pattern, paths: list[str], extra_commits: set[str] | None = None) -> list[tuple[str, int, str]]:
    """(sha, commit time, subject) of each matching commit in no tag of the family, oldest first.
    
    `extra_commits` (PR merge SHAs) pass through the same subject, path and
    tag-containment filters as titled commits.
    """
    log = git("log", "--reverse", "--format=%H%x09%ct%x09%s", f"{tag}..{ref}", "--", *paths)
    found = []
    seen = set()
    for line in log.splitlines():
        sha, committed, title = line.split("\t", 2)
        if sha in seen:
            continue
        seen.add(sha)
        if not subject.search(title):
            continue
        if git("tag", "--list", pattern, "--contains", sha).strip():
            continue
        found.append((sha, int(committed), title))
    extra_commits = extra_commits or set()
    for sha in extra_commits:
        if sha in seen:
            continue
        # Must lie between tag and ref
        try:
            git("merge-base", "--is-ancestor", tag, sha)
            git("merge-base", "--is-ancestor", sha, ref)
        except CannotRun:
            continue
        try:
            title = git("show", "-s", "--format=%s", sha).strip()
            committed = int(git("show", "-s", "--format=%ct", sha).strip())
        except CannotRun:
            continue
        if not subject.search(title):
            continue
        changed = git("diff-tree", "--no-commit-id", "--name-only", "-r", sha, "--", *paths)
        if not changed.strip():
            continue
        if git("tag", "--list", pattern, "--contains", sha).strip():
            continue
        found.append((sha, committed, title))
    found.sort(key=lambda item: item[1])
    return found


def get_github_pr_commits(github_repo: str, label: str) -> set[str]:
    """Return merge commit SHAs of merged PRs carrying `label`."""
    token = os.environ.get("GH_TOKEN", "")
    recorded = os.environ.get("SECURITY_CHECK_GITHUB_RESPONSE_FILE")
    if recorded:
        with open(recorded) as fh:
            data = json.load(fh)
    else:
        url = f"https://api.github.com/repos/{github_repo}/pulls"
        params = {
            "state": "closed",
            "labels": label,
            "sort": "merged",
            "direction": "desc",
            "per_page": "100",
        }
        req = urllib.request.Request(
            url + "?" + urllib.parse.urlencode(params),
            headers={
                "Authorization": f"token {token}",
                "User-Agent": "gtk-office-suite/security-fix-check",
            },
        )
        try:
            with urllib.request.urlopen(req, timeout=30) as response:
                data = json.loads(response.read())
        except Exception as exc:
            print(f"check_unreleased_security_fixes: GitHub query failed: {exc}", file=sys.stderr)
            sys.exit(2)
    shas: set[str] = set()
    for pr in data:
        if pr.get("merged") and pr.get("merge_commit_sha"):
            shas.add(pr["merge_commit_sha"])
    return shas


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.strip().splitlines()[0])
    parser.add_argument("--tag-pattern", default="v*", help="glob of the release tags (default: v*)")
    parser.add_argument(
        "--subject", default=r"^fix\(security\)", help="regular expression for a security fix's subject"
    )
    parser.add_argument(
        "--max-age-days", type=int, default=7, help="days a merged fix may wait for a release (default: 7)"
    )
    parser.add_argument("--ref", default="HEAD", help="branch to read (default: HEAD)")
    parser.add_argument("--path", action="append", default=[], help="only commits that change this path (repeatable)")
    parser.add_argument("--github-label", default=None, help="also treat merged PRs with this label as security fixes")
    parser.add_argument(
        "--github-repo",
        default=os.environ.get("GITHUB_REPOSITORY", ""),
        help="repository for the GitHub API (default: GITHUB_REPOSITORY env var)",
    )
    args = parser.parse_args(argv[1:])

    extra_commits: set[str] = set()
    if args.github_label:
        if not args.github_repo:
            print("check_unreleased_security_fixes: --github-label needs --github-repo (or GITHUB_REPOSITORY)", file=sys.stderr)
            return 2
        extra_commits = get_github_pr_commits(args.github_repo, args.github_label)

    try:
        subject = re.compile(args.subject, re.IGNORECASE)
    except re.error as error:
        print(f"check_unreleased_security_fixes: --subject is not a regular expression: {error}", file=sys.stderr)
        return 2
    try:
        tag = newest_tag(args.ref, args.tag_pattern)
        waiting = unreleased(args.ref, tag, args.tag_pattern, subject, args.path, extra_commits)
    except CannotRun as error:
        print(f"check_unreleased_security_fixes: {error}", file=sys.stderr)
        return 2

    if not waiting:
        print(f"no security fix is waiting for a release after {tag}")
        return 0

    now = time.time()
    print(f"security fixes merged after {tag} and in no {args.tag_pattern} tag:")
    for sha, committed, title in waiting:
        days = int((now - committed) // DAY)
        print(f"  {sha[:10]}  {time.strftime('%Y-%m-%d', time.gmtime(committed))}  {days:>3} d  {title}")
    oldest = int((now - waiting[0][1]) // DAY)
    if now - waiting[0][1] > args.max_age_days * DAY:
        print(
            f"check_unreleased_security_fixes: the oldest has waited {oldest} days; "
            f"the limit is {args.max_age_days}. A release is due.",
            file=sys.stderr,
        )
        return 1
    print(f"the oldest has waited {oldest} days; the limit is {args.max_age_days}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
