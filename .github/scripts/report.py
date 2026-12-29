"""Shows a pytest JUnit report on GitHub: the scenarios by feature in the job summary,
and each failure as an annotation, which anyone can read, signed in or not."""

import os
import re
import sys
import xml.etree.ElementTree as ET
from collections import Counter, defaultdict


def scenario(case: ET.Element) -> str:
    if not case.get("classname"):
        return "collecting the module"
    name = case.get("name", "").removeprefix("test_")
    name, _, example = name.partition("[")
    return name.replace("_", " ") + (f" [{example}" if example else "")


# Colour codes; pytest writes ESC in the report as the text "#x1B"
COLOR = re.compile(r"(?:\x1b|#x1B)\[[0-9;]*m")


def ending(problem: ET.Element, lines: int = 12) -> str:
    text = COLOR.sub("", problem.text or problem.get("message") or "").strip()
    return "\n".join(text.splitlines()[-lines:])


# Windows writes cp1252 before Python 3.15, which can't hold every name
sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[union-attr]

by_feature: defaultdict[str, Counter[str]] = defaultdict(Counter)
failed, skipped = [], []
for case in ET.parse(sys.argv[1]).iter("testcase"):
    # A module that fails to collect has no classname, and its name is the module
    module = case.get("classname") or case.get("name", "")
    feature = module.rpartition(".")[2].removeprefix("test_")
    outcome = "passed"
    for problem in case:
        if problem.tag in ("failure", "error"):
            outcome = "failed"
            failed.append((feature, case, problem))
        elif problem.tag == "skipped":
            outcome = "skipped"
            skipped.append((feature, case, problem.get("message", "")))
    by_feature[feature][outcome] += 1

total = Counter()
rows = []
for feature, counts in sorted(by_feature.items()):
    total += counts
    mark = "❌" if counts["failed"] else "✅"
    rows.append(
        f"| {mark} {feature} | {counts['passed']} | {counts['failed']} |"
        f" {counts['skipped']} |"
    )
out = [
    f"### Scenarios: {total['passed']} passed, {total['failed']} failed,"
    f" {total['skipped']} skipped",
    "",
    "| feature | passed | failed | skipped |",
    "|---|---|---|---|",
    *rows,
]
for feature, case, problem in failed:
    out += ["", f"<details><summary>❌ {feature}: {scenario(case)}</summary>", ""]
    out += ["```", ending(problem), "```", "</details>"]
if skipped:
    reasons = Counter(reason for _, _, reason in skipped)
    out += ["", "<details><summary>Why scenarios were skipped</summary>", ""]
    out += [f"- {count}: {reason}" for reason, count in reasons.most_common()]
    out += ["</details>"]

summary = os.environ.get("GITHUB_STEP_SUMMARY")
if summary:
    with open(summary, "a", encoding="utf-8") as file:
        file.write("\n".join(out) + "\n")
else:
    print("\n".join(out))

for feature, case, problem in failed[:10]:  # GitHub shows at most 10 a step
    text = ending(problem, 6).replace("%", "%25").replace("\r", "%0D")
    print(
        f"::error title={feature}: {scenario(case)[:150]}::{text.replace(chr(10), '%0A')}"
    )
