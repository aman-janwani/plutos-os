#!/usr/bin/env python3
"""Checks docs/developers against itself and against the code.

    python3 tools/check-dev-docs.py

Every page is in contents.json, every link and anchor leads somewhere, and the
words, keys, commands and limits that the pages list are the code's own. Run
it after changing a page, or any of the files read below.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs/developers"
problems: list[str] = []


def check(ok: bool, words: str) -> None:
    if not ok:
        problems.append(words)


def read(path: str) -> str:
    return (ROOT / path).read_text(encoding="utf-8")


def page(name: str) -> str:
    return (DOCS / f"{name}.md").read_text(encoding="utf-8")


def found(pattern: str, text: str, what: str) -> str:
    m = re.search(pattern, text, re.S)
    if not m:
        sys.exit(f"check-dev-docs: can't find {what} in the code any more. Update this check.")
    return m[1]


def strings(text: str) -> list[str]:
    return re.findall(r'"([^"]+)"', text)


def without_code(text: str) -> str:
    return re.sub(r"^```.*?^```", "", text, flags=re.S | re.M)


def anchors(text: str) -> set[str]:
    """The headings' anchors, made the way GitHub makes them."""
    out = set()
    for title in re.findall(r"^#{1,6} (.+)$", without_code(text), re.M):
        title = re.sub(r"[^\w\- ]", "", title.lower())
        out.add(title.strip().replace(" ", "-"))
    return out


def number(text: str) -> int:
    value = 1
    for part in text.replace("_", "").split("*"):
        value *= int(part)
    return value


def section(text: str, title: str) -> str:
    return found(rf"^#+ {re.escape(title)}$(.*?)(?=^## |\Z)".replace("^#+", "(?m:^)#+").replace("$(", "\n(").replace("(?=^##", "(?=\n##"), text, f"the section {title}")


# Pages and links.
contents = json.loads((DOCS / "contents.json").read_text(encoding="utf-8"))
listed = [p for g in contents["groups"] for p in g["pages"]]
on_disk = {p.stem for p in DOCS.glob("*.md")}
check(len(listed) == len(set(listed)), "contents.json lists a page twice")
check(set(listed) == on_disk, f"contents.json and the folder differ: {sorted(set(listed) ^ on_disk)}")
check(set(contents["descriptions"]) == set(listed), "contents.json: every page needs one description")
for name in sorted(on_disk):
    text = page(name)
    check(len(re.findall(r"^# ", without_code(text), re.M)) == 1, f"{name}.md needs exactly one title")
    if name != "README":
        check(f"({name}.md)" in page("README"), f"README.md doesn't link to {name}.md")
    for target in re.findall(r"\]\(([^)\s]+)\)", without_code(text)):
        if re.match(r"[a-z]+:", target):
            continue
        path, _, anchor = target.partition("#")
        there = (DOCS / path).resolve() if path else DOCS / f"{name}.md"
        check(there.exists(), f"{name}.md links to {target}, which isn't there")
        if anchor and there.suffix == ".md" and there.exists():
            check(anchor in anchors(there.read_text(encoding="utf-8")), f"{name}.md links to {target}: no such heading")

# The words, in rules.rs.
rules = read("core/pikko-agent/src/computer/rules.rs")
limits, risky = page("limits-and-rules"), page("risky-actions")
words = set(found(r'const RISKY_WORDS: &str =\s*"([^"]+)"', rules, "RISKY_WORDS").split("|"))
block = set(found(r"### |## Words that make Plutos ask.*?```text\n(.*?)```", limits[limits.index("## Words that make"):], "the list of words").split())
check(block == words, f"limits-and-rules.md, words that make Plutos ask: {sorted(block ^ words)}")
table = set(re.findall(r"`([a-z]+)`", risky[risky.index("| About | Words |"):risky.index("They are whole words")]))
check(table == words, f"risky-actions.md, the table of words: {sorted(table ^ words)}")

longer = set(strings("".join(re.findall(r"const (?:SPEND|DELETE|SEND): &\[&str\] = &\[(.*?)\]", read("core/pap-tree/src/risk.rs"), re.S))))
newer = found(r"off by default, also asks about (.*?)\.\n", risky, "the newer words")
check(set(re.findall(r"`([a-z]+)`", newer)) == longer - words, "risky-actions.md: the words of the newer way of reading")

secret = found(r'const SECRET_NAMES: &str =\s*r"([^"]+)"', rules, "SECRET_NAMES").replace(r"\b", "").split("|")
titles = found(r'const SIGN_IN_TITLES: &str = r"([^"]+)"', rules, "SIGN_IN_TITLES").split("|")
for word in secret + titles:
    check(f"`{word}`" in limits, f"limits-and-rules.md doesn't have `{word}`, which hands over to the person")
    check(f'"{word}"' in page("private-data").lower(), f'private-data.md doesn\'t have "{word}"')

terminals = strings(found(r"const COMMAND_APP_WORDS: &\[&str\] = &\[(.*?)\]", rules, "COMMAND_APP_WORDS"))
block = found(r"```text\n(.*?)```", limits[limits.index("## Apps that run commands"):], "the list of terminals").split()
check(set(block) == set(terminals), f"limits-and-rules.md, apps that run commands: {sorted(set(block) ^ set(terminals))}")

keys = {k.replace("cmd+", "ctrl+") for k in strings(found(r"pub const ALLOWED_KEYS: &\[&str\] = &\[(.*?)\]", rules, "ALLOWED_KEYS"))}
block = found(r"```text\n(.*?)```", limits[limits.index("## Keys the assistant"):], "the list of keys").split()
check(set(block) == keys, f"limits-and-rules.md, keys: {sorted(set(block) ^ keys)}")

# The numbers.
NUMBERS = [
    ("core/pikko-input-helper/src/pikko/read_plan.rs", r"NODE_BUDGET: usize = ([\d_]+)", "limits-and-rules", "{:,}"),
    ("core/pikko-input-helper/src/pikko/read_plan.rs", r"READ_TIME: Duration = Duration::from_secs\((\d+)\)", "limits-and-rules", "{} seconds"),
    ("core/pikko-input-helper/src/pikko/read_plan.rs", r"MAX_DEPTH: usize = (\d+)", "limits-and-rules", "| {} |"),
    ("core/pikko-agent/src/computer/session.rs", r"OUTLINE_CAP: usize = (\d+)", "limits-and-rules", "| {} |"),
    ("core/pikko-agent/src/computer/consent.rs", r"QUESTION_TTL: Duration = Duration::from_secs\((\d+) \* 60\)", "limits-and-rules", "{} minutes"),
    ("desktop/shell-core/src/notify.rs", r"SUMMARY_MAX: usize = (\d+)", "limits-and-rules", "| Title | {} characters |"),
    ("desktop/shell-core/src/notify.rs", r"BODY_MAX: usize = (\d+)", "limits-and-rules", "| {:,} characters"),
    ("desktop/shell-core/src/notify.rs", r"BODY_LINES: usize = (\d+)", "limits-and-rules", "{} lines"),
    ("desktop/shell-core/src/notify.rs", r"LABEL_MAX: usize = (\d+)", "limits-and-rules", "| App name, button | {} characters |"),
    ("desktop/shell-core/src/notify.rs", r"MAX_ACTIONS: usize = (\d+)", "limits-and-rules", "| Buttons | {},"),
    ("desktop/shell-core/src/notify.rs", r"MAX_BANNERS: usize = (\d+)", "limits-and-rules", "| On screen at once | {} |"),
    ("desktop/shell-core/src/notify.rs", r"HISTORY_CAP: usize = (\d+)", "limits-and-rules", "| In the history | {} |"),
    ("desktop/shell-core/src/background.rs", r"MAX_MENU_ROWS: usize = (\d+)", "fit-the-desktop", "{} rows"),
    ("desktop/apps/madeapp/src/module.rs", r"MAX_NOTIFY_CHARS: usize = (\d+)", "made-apps", "1 to {} characters"),
    ("desktop/apps/madeapp/src/module.rs", r"NOTIFY_EVERY: Duration = Duration::from_secs\((\d+)\)", "made-apps", "every {} seconds"),
    ("desktop/apps/madeapp/src/runtime.rs", r"MAX_VALUE_BYTES: usize = (\d+) \* 1024", "made-apps", "{} KB"),
    ("desktop/apps/madeapp/src/runtime.rs", r"MAX_KEYS: usize = (\d+)", "made-apps", "| Keys in one app | {} |"),
    ("core/pap-schema/src/lib.rs", r"MAX_PART_BYTES: usize = (\d+) \* 1024", "protocol-messages", "{} KiB"),
    ("core/pap-schema/src/lib.rs", r"MAX_PART_NODES: usize = ([\d_]+)", "protocol-messages", "{:,} nodes"),
    ("core/pap-schema/src/strings.rs", r"MAX_STRINGS: usize = ([\d_]+)", "protocol-messages", "| {:,} |"),
    ("core/pap-schema/src/strings.rs", r"MAX_STRING_BYTES: usize = ([\d_]+)", "protocol-messages", "{:,} bytes"),
]
for path, pattern, name, form in NUMBERS:
    says = form.format(number(found(pattern, read(path), f"{pattern.split(':')[0]} ({path})")))
    check(says in page(name), f"{name}.md should say \"{says}\" ({path})")

# The commands, as clap names them.
cli = read("core/pikko-cli/src/main.rs")
enum = found(r"\nenum Cmd \{\n(.*?)\n\}", cli, "enum Cmd")
for variant in re.findall(r"^    ([A-Z]\w+)", enum, re.M):
    command = re.sub(r"(?<!^)([A-Z])", r"-\1", variant).lower()
    check(re.search(rf"`pikko {command}\b", page("pikko-command")) is not None, f"pikko-command.md doesn't have `pikko {command}`")
listed = set(re.findall(r"`pikko ([a-z][a-z-]*)", page("pikko-command")))
real = {re.sub(r"(?<!^)([A-Z])", r"-\1", v).lower() for v in re.findall(r"^    ([A-Z]\w+)", enum, re.M)}
check(listed <= real, f"pikko-command.md has commands that don't exist: {sorted(listed - real)}")

# The made app's manifest, and the tutorial's code.
manifest = found(r"pub struct Manifest \{(.*?)\n\}", read("core/pikko-genapp/src/manifest.rs"), "struct Manifest")
fields = set(re.findall(r"pub (\w+):", manifest))
example = json.loads(found(r"```json\n(.*?)```", page("made-apps"), "the example app.json"))
check(set(example) == fields, f"made-apps.md, app.json: {sorted(set(example) ^ fields)}")

source = {line.strip() for line in read("examples/shopping-list/shopping_list.py").splitlines()}
for code in re.findall(r"```python\n(.*?)```", page("tutorial"), re.S):
    for line in code.splitlines():
        check(not line.strip() or line.strip() in source, f"tutorial.md shows a line that isn't in the example: {line.strip()}")
launcher = found(r"```ini\n(.*?)```", page("fit-the-desktop"), "the example launcher")
check(launcher == read("examples/shopping-list/org.example.ShoppingList.desktop"), "fit-the-desktop.md: the launcher differs from the example's")

if problems:
    print("\n".join(f"- {p}" for p in problems), file=sys.stderr)
    sys.exit(f"{len(problems)} problem(s) in docs/developers")
print(f"docs/developers: {len(on_disk)} pages agree with each other and with the code")
