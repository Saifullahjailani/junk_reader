"""Turns the failures in a pytest JUnit report into GitHub annotations, which anyone
can read on the checks page, signed in or not."""

import sys
import xml.etree.ElementTree as ET

failed = [
    (case, problem)
    for case in ET.parse(sys.argv[1]).iter("testcase")
    for problem in case
    if problem.tag in ("failure", "error")
]
for case, problem in failed[:10]:  # GitHub shows at most 10 errors a step
    text = (problem.get("message") or "")[:900].replace("%", "%25")
    text = text.replace("\r", "%0D").replace("\n", "%0A")
    print(f"::error title={case.get('name', '')[:200]}::{text}")
print(f"{len(failed)} failed")
