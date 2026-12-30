"""Licence check over an SPDX JSON SBOM (made by syft in security.yml).

Fails when a package that ships (server, mobile or desktop app) carries a
strong copyleft licence, which would oblige AQRGO to publish its own source.
Packages used only by the e2e tests are reported but not failed, since they
never ship. Run: python3 scripts/licence_check.py sbom.spdx.json
"""

import json
import re
import sys

# Strong copyleft: using these in a shipped product forces source release.
DENY = re.compile(r"\b(A?GPL|SSPL)-", re.IGNORECASE)
# Packages found only under these folders never ship.
NOT_SHIPPED = ("/e2e/",)


def licences(pkg):
    found = []
    for key in ("licenseConcluded", "licenseDeclared"):
        value = pkg.get(key) or ""
        if value and value not in ("NOASSERTION", "NONE"):
            found.append(value)
    return found


def allowed_by_choice(expr):
    """`MIT OR GPL-3.0` lets us pick MIT, so it is fine."""
    return any(not DENY.search(part) for part in re.split(r"\s+OR\s+", expr))


def main(path):
    with open(path, encoding="utf-8") as f:
        sbom = json.load(f)
    failures, notes = [], []
    for pkg in sbom.get("packages", []):
        for expr in licences(pkg):
            if not DENY.search(expr) or allowed_by_choice(expr):
                continue
            where = pkg.get("sourceInfo", "")
            line = f"{pkg.get('name')} {pkg.get('versionInfo', '')}: {expr} ({where})"
            if any(folder in where for folder in NOT_SHIPPED):
                notes.append(line)
            else:
                failures.append(line)
    total = len(sbom.get("packages", []))
    print(f"{total} packages checked")
    for line in notes:
        print(f"note (test-only, not shipped): {line}")
    for line in failures:
        print(f"FAIL copyleft licence in a shipped package: {line}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
