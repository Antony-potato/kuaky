#!/usr/bin/env python3
"""`gh` de mentira para las capturas: los pull requests del proyecto inventado, sin red."""
import json
import subprocess
import sys

import proyecto as p

args = sys.argv[1:]


def files(pr):
    """Lo que cambia de verdad en la rama: (sumadas, quitadas) por archivo."""
    out = subprocess.run(["git", "diff", "--numstat", f"{pr['baseRefName']}...{pr['headRefName']}"], check=True, capture_output=True, text=True).stdout
    return [tuple(map(int, line.split()[:2])) for line in out.splitlines()]


prs = [{**pr, "additions": sum(a for a, _ in files(pr)), "deletions": sum(d for _, d in files(pr)), "changedFiles": len(files(pr))} for pr in p.PRS]
if args[:2] == ["pr", "list"]:
    print(json.dumps(prs))
elif args[:2] in (["pr", "view"], ["pr", "diff"]):
    pr = next(x for x in prs if str(x["number"]) == args[2])
    if args[1] == "view":
        print(json.dumps({**pr, "state": "OPEN", "commits": [], "comments": [], "reviews": [], "headRefOid": "0" * 40,
                          "statusCheckRollup": [{"__typename": "CheckRun", "name": n, "status": "COMPLETED", "conclusion": "SUCCESS"} for n in ("build", "test")]}))
    else:
        subprocess.run(["git", "diff", f"{pr['baseRefName']}...{pr['headRefName']}"], check=True)
elif args[:1] == ["api"]:
    print("[]")
else:
    sys.exit("gh de mentira: no conoce " + " ".join(args))
