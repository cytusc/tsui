#!/usr/bin/env python3
"""Prepare a trial node without changing subscription ownership or lane choices."""
import json
import os
import re
import sys
import tomllib
from pathlib import Path

NAME = "SG-DigitalFyre-perf9"


def configure(text, endpoint, password):
    original = tomllib.loads(text)
    if not re.fullmatch(r"[a-zA-Z0-9.-]+:35431", endpoint) or not re.fullmatch(r"[a-f0-9]{64}", password):
        raise ValueError("invalid trial endpoint or password")
    nodes = original["nodes"]
    if any(n.endswith("#" + NAME) for n in nodes):
        raise ValueError("trial node already exists")
    trial = f"tsubasa://{password}@{endpoint}#{NAME}"
    lines = text.splitlines(keepends=True)
    for i, line in enumerate(lines):
        if line.lstrip().startswith("["):
            break
        if re.match(r"^nodes\s*=\s*\[", line):
            lines[i] = "nodes = " + json.dumps(nodes + [trial], ensure_ascii=False) + "\n"
        if re.match(r"^active\s*=", line):
            lines[i] = f'active = "{NAME}"\n'
    result = "".join(lines)
    if tomllib.loads(result) != dict(original, nodes=nodes + [trial], active=NAME):
        raise ValueError("unexpected config changes")
    return result


if __name__ == "__main__":
    os.umask(0o077)
    try:
        path, endpoint, envfile, output = sys.argv[1:]
        password = Path(envfile).read_text().strip().removeprefix("TSUBASA_PASSWORD=")
        result = configure(Path(path).read_text(), endpoint, password)
        with open(output, "x") as f:
            f.write(result)
    except (OSError, KeyError, ValueError) as exc:
        sys.exit(f"Cannot prepare trial configuration ({type(exc).__name__})")
