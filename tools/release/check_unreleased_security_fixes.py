#!/usr/bin/env python3
"""Fail when a merged security fix has waited too long for a release.

    check_unreleased_security_fixes.py [--tag-pattern GLOB] [--subject REGEX]
        [--max-age-days N] [--ref REF] [--path PATH ...] [--github-label LABEL]
        [--github-repo OWNER/NAME]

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

The `--github-label` option adds an opt-in signal: commits that are merge
commits of PRs closed by issues labelled LABEL are also counted as security
fixes, regardless of their subject matching --subject. Without the option,
behaviour is unchanged.

Only the standard library and `git` are needed.
"""

import argparse
import re
import subprocess
import sys
import time
from urllib.error import HTTPError
from urllib.request import urlopen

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
    result = subprocess.run(
        ["git", "describe", "--tags", "--abbrev=0", "--match", pattern, ref],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise CannotRun(f"{ref} contains no tag that matches {pattern!r}")
    return result.stdout.strip()


def gh_repo_owner_repo() -> str:
    """Return 'owner/name' from GITHUB_REPOSITORY env, or empty string."""
    return subprocess.check_output(
        ["bash", "-c", "echo ${GITHUB_REPOSITORY:-}"], text=True
    ).strip()


def gh_merge_commits(label: str, repo: str) -> list[tuple[str, int]]:
    """Query GitHub for merge commits of PRs closed by issues with *label*.

    Returns list of (sha, committed_timestamp) for each unique merge commit
    whose PR or linked issue carries the given label. Exits 2 on API failure.
    """
    owner, name = repo.split("/", 1)
    api = f"https://api.github.com/repos/{owner}/{name}"
    token = subprocess.check_output(
        ["bash", "-c", "echo ${GITHUB_TOKEN:-}"], text=True
    ).strip()
    if not token:
        raise CannotRun("GITHUB_TOKEN not set; cannot query GitHub API")

    labels_url = f"{api}/labels"
    labels_req = urlopen(labels_url)
    all_labels = json.loads(labels_req.read().decode())
    target_label = next(
        (l for l in all_labels if l["name"] == label), None
    )
    if target_label is None:
        raise CannotRun(f"label '{label}' not found in {repo}")

    # Collect issue numbers closed by PRs with this label, plus PRs themselves
    issue_numbers: set[int] = set()
    pr_shas: set[str] = set()

    # Query issues with this label, closed by pull requests
    search_url = f"{api}/issues?q=label%3A{label}+is:issue+is:closed"
    search_req = urlopen(search_url)
    issues_data = json.loads(search_req.read().decode())
    for issue in issues_data:
        number = issue["number"]
        # Get timeline events to find closing pull request
        events_url = f"{api}/issues/{number}/events"
        events_req = urlopen(events_url)
        events = json.loads(events_req.read().decode())
        for event in events:
            if event.get("event") == "closed" and event.get("pull_request"):
                pr = event["pull_request"]
                pr_shas.add(pr["head"]["sha"])
                break

    # Also query PRs with this label
    pr_search_url = f"{api}/pulls?q=is:merged+label%3A{label}"
    pr_search_req = urlopen(pr_search_url)
    prs_data = json.loads(pr_search_req.read().decode())
    for pr in prs_data:
        pr_shas.add(pr["merge_commit_sha"])

    # For each SHA, verify it exists in this repo and get its commit time
    found: list[tuple[str, int]] = []
    for sha in pr_shas:
        try:
            log = git(
                "log", "--format=%H%x09%ct", "-1", sha,
            )
            parts = log.split("\t", 1)
            if len(parts) == 2:
                commit_sha, committed = parts
                found.append((commit_sha, int(committed)))
        except CannotRun:
            # SHA not in this repo; skip
            pass

    return found


def unreleased(
    ref: str,
    tag: str,
    pattern: str,
    subject: re.Pattern,
    paths: list[str],
    gh_commits: list[tuple[str, int]] | None = None,
) -> list[tuple[str, int, str]]:
    """(sha, commit time, subject) of each matching commit in no tag of the family, oldest first."""
    log = git("log", "--reverse", "--format=%H%x09%ct%x09%s", f"{tag}..{ref}", "--", *paths)
    found: list[tuple[str, int, str]] = []

    for line in log.splitlines():
        sha, committed, title = line.split("\t", 2)
        if not subject.search(title):
            continue
        if git("tag", "--list", pattern, "--contains", sha).strip():
            continue
        found.append((sha, int(committed), title))

    # Add GitHub-labelled commits if provided
    if gh_commits is not None:
        for sha, committed in gh_commits:
            # Skip if already found from git log
            if any(s == sha for s, _, _ in found):
                continue
            # Verify SHA exists in repo and get its title
            try:
                title_log = git("log", "--format=%s", "-1", sha)
                title = title_log.strip()
                # Check if already tagged
                if not git("tag", "--list", pattern, "--contains", sha).strip():
                    found.append((sha, committed, title))
            except CannotRun:
                pass

    # Sort by commit time, oldest first
    found.sort(key=lambda x: x[1])
    return found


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
    parser.add_argument(
        "--github-label", default=None, help="opt-in: count merge commits of PRs closed by issues with this label"
    )
    parser.add_argument(
        "--github-repo", default=None, help="GitHub repo owner/name (default: GITHUB_REPOSITORY env)"
    )
    args = parser.parse_args(argv[1:])

    try:
        subject = re.compile(args.subject, re.IGNORECASE)
    except re.error as error:
        print(f"check_unreleased_security_fixes: --subject is not a regular expression: {error}", file=sys.stderr)
        return 2
    try:
        tag = newest_tag(args.ref, args.tag_pattern)
        # Resolve GitHub repo
        gh_repo = args.github_repo or gh_repo_owner_repo()
        gh_commits: list[tuple[str, int]] | None = None
        if args.github_label and gh_repo:
            gh_commits = gh_merge_commits(args.github_label, gh_repo)
        waiting = unreleased(
            args.ref, tag, args.tag_pattern, subject, args.path, gh_commits,
        )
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
