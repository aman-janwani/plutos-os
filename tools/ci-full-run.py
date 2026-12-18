#!/usr/bin/env python3
"""The full runs of ci.yml: every push to a release/** or integration-* branch
runs every job (pull requests and main run the unit jobs only).

  tools/ci-full-run.py green SHA
      exit 0 when commit SHA has a green full run on a release/** or
      integration-* branch: every test job passed (testing-channel and
      full-report are not judged). release.yml and sign-addons.yml publish
      nothing without one.
  tools/ci-full-run.py report RESULT
      after a full run (RESULT success or failure) on branch B: on failure
      open, or comment on, the one issue titled "Full tests failing on B",
      with the commits since B's last green full run and links to the failing
      jobs; on success close that issue with a comment.

Needs GITHUB_TOKEN, GITHUB_REPOSITORY, and for report GITHUB_RUN_ID, GITHUB_SHA,
GITHUB_REF_NAME and GITHUB_SERVER_URL (all set in a GitHub Actions job).
Standard library only: the pikko-box runners have python3 but not gh.
"""
import json
import os
import sys
import urllib.parse
import urllib.request

WORKFLOW = "ci.yml"
# Only a full run runs this job (a unit run skips it).
MARKER_JOB = "desktop-session"


def full_branch(name):
    return name.startswith("release/") or name.startswith("integration-")


def api(path, method="GET", body=None):
    url = "https://api.github.com" + path
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Authorization", "Bearer " + os.environ["GITHUB_TOKEN"])
    req.add_header("Accept", "application/vnd.github+json")
    req.add_header("X-GitHub-Api-Version", "2022-11-28")
    if data is not None:
        req.add_header("Content-Type", "application/json")
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)


def repo():
    return os.environ["GITHUB_REPOSITORY"]


def runs(**params):
    q = urllib.parse.urlencode(dict(params, per_page=100))
    return api(f"/repos/{repo()}/actions/workflows/{WORKFLOW}/runs?{q}")["workflow_runs"]


def jobs(run_id):
    return api(f"/repos/{repo()}/actions/runs/{run_id}/jobs?per_page=100")["jobs"]


# Jobs that are not tests: a branch the github-pages environment does not allow
# fails testing-channel, and full-report only files issues. The gate ignores them.
NOT_TESTS = ("testing-channel", "full-report", "labwc-upstream")


def is_test(job):
    return not any(job["name"] == n or job["name"].startswith(n + " ") for n in NOT_TESTS)


def tests_green(run):
    """A finished push run on a release/** or integration-* branch that ran the
    full jobs, every test job of which passed (testing-channel and full-report
    are not judged)."""
    if run["event"] != "push" or not full_branch(run["head_branch"]) or run["status"] != "completed":
        return False
    tests = [j for j in jobs(run["id"]) if is_test(j)]
    if not any(j["name"] == MARKER_JOB and j["conclusion"] == "success" for j in tests):
        return False
    return all(j["conclusion"] in ("success", "skipped") for j in tests)


def cmd_green(sha):
    for run in runs(head_sha=sha, status="completed"):
        if tests_green(run):
            print(f"commit {sha[:12]} has a green full run on {run['head_branch']}: {run['html_url']}")
            return 0
    print(f"commit {sha[:12]} has no green full run on a release/** or integration-* branch")
    return 1


def last_green_sha(branch):
    for run in runs(branch=branch, event="push", status="completed"):
        if tests_green(run):
            return run["head_sha"]
    return None


BOT = "github-actions[bot]"


def open_issue(title):
    """The open issue with this title that this job itself opened (never one a
    person opened with the same title), looking through every page."""
    page = 1
    while True:
        batch = api(f"/repos/{repo()}/issues?state=open&creator={urllib.parse.quote(BOT)}&per_page=100&page={page}")
        for issue in batch:
            if issue["title"] == title and "pull_request" not in issue and issue["user"]["login"] == BOT:
                return issue
        if len(batch) < 100:
            return None
        page += 1


def cmd_report(result):
    server = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
    run_id = os.environ["GITHUB_RUN_ID"]
    sha = os.environ["GITHUB_SHA"]
    branch = os.environ["GITHUB_REF_NAME"]
    title = f"Full tests failing on {branch}"
    run_url = f"{server}/{repo()}/actions/runs/{run_id}"
    issue = open_issue(title)
    if result == "success":
        if issue:
            api(f"/repos/{repo()}/issues/{issue['number']}/comments", "POST",
                {"body": f"The full tests pass again on {sha[:12]}: {run_url}"})
            api(f"/repos/{repo()}/issues/{issue['number']}", "PATCH", {"state": "closed"})
            print(f"closed #{issue['number']}")
        return 0
    failed = [j for j in jobs(run_id) if j["conclusion"] in ("failure", "cancelled", "timed_out")]
    green = last_green_sha(branch)
    if green:
        commits = f"[`{green[:12]}...{sha[:12]}`]({server}/{repo()}/compare/{green}...{sha})"
    else:
        commits = f"everything up to `{sha[:12]}` (no green full run found yet)"
    lines = [f"The full run failed on {branch} at `{sha[:12]}`: {run_url}", "",
             f"Commits since the last green full run: {commits}", "", "Failing jobs:"]
    lines += [f"- [{j['name']}]({j['html_url']}) ({j['conclusion']})" for j in failed] or ["- (none listed: see the run)"]
    body = "\n".join(lines)
    if issue:
        api(f"/repos/{repo()}/issues/{issue['number']}/comments", "POST", {"body": body})
        print(f"commented on #{issue['number']}")
    else:
        made = api(f"/repos/{repo()}/issues", "POST", {"title": title, "body": body})
        print(f"opened #{made['number']}")
    return 0


def main(argv):
    if len(argv) == 3 and argv[1] == "green":
        return cmd_green(argv[2])
    if len(argv) == 3 and argv[1] == "report" and argv[2] in ("success", "failure"):
        return cmd_report(argv[2])
    print("usage: tools/ci-full-run.py green SHA | report success|failure", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
