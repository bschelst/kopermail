"""Tags main as a nightly pre-release (.github/workflows/nightly.yml); the next job of that
workflow starts build.yml for the tag, with its own token that may only do that.

Tag: v<next minor>.0-nightly.<UTC yyyymmddhhmm>. It sorts above the last release and below the next
one (release_feed.rs), so a nightly install moves on to the next release on its own. Only a build
that runs a pre-release is offered pre-releases, so stable installs never see nightlies.
"""

import datetime
import json
import os
import re
import subprocess
import sys
import urllib.parse

STABLE_TAG = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
NIGHTLY_TAG = re.compile(r"^v\d+\.\d+\.\d+-nightly\.\d{12}$")
KEEP_NIGHTLIES = 7


def next_version(tags: list[str]) -> str:
    stable = [tuple(map(int, match.groups())) for match in map(STABLE_TAG.match, tags) if match]
    major, minor, _ = max(stable, default=(0, 0, 0))
    return f"{major}.{minor + 1}.0"


def nightly_tag(tags: list[str], now: datetime.datetime) -> str:
    return f"v{next_version(tags)}-nightly.{now.strftime('%Y%m%d%H%M')}"


def stale_nightlies(tags: list[str], keep: int = KEEP_NIGHTLIES) -> list[str]:
    nightlies = sorted((tag for tag in tags if NIGHTLY_TAG.match(tag)), key=lambda tag: tag.rsplit(".", 1)[1])
    return nightlies[:-keep] if keep else nightlies


def run(*command: str) -> str:
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()


def gh_api(method: str, path: str, *fields: str) -> str:
    return run("gh", "api", "-X", method, path, *fields)


def delete_nightly(repository: str, tag: str) -> None:
    try:
        release = json.loads(gh_api("GET", f"repos/{repository}/releases/tags/{urllib.parse.quote(tag)}"))
        gh_api("DELETE", f"repos/{repository}/releases/{release['id']}")
    except subprocess.CalledProcessError:
        pass
    run("git", "push", "--delete", "origin", tag)


def write_output(name: str, value: str) -> None:
    """A step output for the next job (GITHUB_OUTPUT), printed when run by hand."""
    path = os.environ.get("GITHUB_OUTPUT")
    if not path:
        print(f"{name}={value}")
        return
    with open(path, "a", encoding="utf-8") as out:
        out.write(f"{name}={value}\n")


def tag_and_prune() -> int:
    """Needs contents: write only. The build is started by the next job."""
    repository = run("gh", "repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner")
    if any(NIGHTLY_TAG.match(tag) for tag in run("git", "tag", "--points-at", "HEAD").split()):
        print("main has not moved since the last nightly")
        write_output("tag", "")
        return 0
    tags = run("git", "tag", "--list", "v*").split()
    tag = nightly_tag(tags, datetime.datetime.now(datetime.timezone.utc))
    run("git", "tag", tag)
    run("git", "push", "origin", tag)
    write_output("tag", tag)
    print(f"tagged {tag}")
    for stale in stale_nightlies(tags + [tag]):
        delete_nightly(repository, stale)
        print(f"deleted {stale}")
    return 0


def main(argv: list[str]) -> int:
    if argv[1:] not in ([], ["tag"]):
        print("usage: nightly.py [tag]", file=sys.stderr)
        return 2
    return tag_and_prune()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
