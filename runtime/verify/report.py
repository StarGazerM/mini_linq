#!/usr/bin/env python3
"""Helpers of runtime/verify.sh.

    report.py transcription ROOT    check the Verus copies of production code
    report.py kani LOG              per-harness rows from a `cargo kani -j` log

`transcription`: a Verus file that verifies a production function verbatim
names it in TRANSCRIBED below. Its copy, without the lines marked `// ghost`
and without its `requires`/`ensures` clauses, must equal the production body
up to whitespace, so the proof cannot drift from the code.

`kani`: prints `kani<TAB>harness<TAB>result<TAB>seconds`, seconds being CBMC's
verification time (absent when CBMC itself failed or timed out).
"""

import re
import sys
from pathlib import Path

# (production file, Verus file, function name)
TRANSCRIBED = [
    ("runtime/cq-storage/src/sorted_run.rs", "runtime/verify/verus/merge_path.rs", "merge_path"),
]


def function_body(text, name):
    """Lines strictly inside `fn name`'s outermost braces, from the line after
    the one that ends the signature (the first line ending in `{` that is the
    signature or a lone `{`), to the closing `}` at the signature's indent."""
    lines = text.splitlines()
    start = next(i for i, line in enumerate(lines) if re.match(rf"\s*(pub(\(\w+\))? )?fn {name}\b", line))
    indent = len(lines[start]) - len(lines[start].lstrip())
    open_line = next(i for i in range(start, len(lines))
                     if lines[i].rstrip().endswith("{")
                     and (i == start or lines[i].strip() == "{"))
    end = next(i for i in range(open_line + 1, len(lines))
               if lines[i].rstrip() == " " * indent + "}")
    return lines[open_line + 1:end]


def squash(lines):
    return "".join("".join(line.split()) for line in lines)


def transcription(root):
    root = Path(root)
    failed = 0
    for production, proof, name in TRANSCRIBED:
        code = function_body((root / production).read_text(), name)
        copy = [line for line in function_body((root / proof).read_text(), name)
                if not line.rstrip().endswith("// ghost")]
        same = squash(code) == squash(copy)
        failed += not same
        print(f"transcription\t{name} ({production} = {proof})\t{'SAME' if same else 'DIFFERENT'}\t-")
    return 1 if failed else 0


def kani(log):
    current = {}
    rows = {}
    thread = None
    for line in Path(log).read_text(errors="replace").splitlines():
        match = re.match(r"Thread (\d+): (?:Checking harness (\S+?)\.\.\.)?\s*$", line)
        if match:
            thread = match.group(1)
            if match.group(2):
                current[thread] = match.group(2)
                rows[match.group(2)] = ["RUNNING", "-"]
            continue
        match = re.match(r"Checking harness (\S+?)\.\.\.", line)
        if match:  # sequential (-j 1) output
            thread = "0"
            current[thread] = match.group(1)
            rows[match.group(1)] = ["RUNNING", "-"]
            continue
        harness = current.get(thread)
        if harness is None:
            continue
        if line.startswith("VERIFICATION:- "):
            rows[harness][0] = line.split("- ", 1)[1].strip()
        elif "appears to have run out of memory" in line:
            rows[harness][0] = "OUT OF MEMORY"
        elif "timed out" in line.lower():
            rows[harness][0] = "TIMEOUT"
        elif line.startswith("Verification Time: "):
            rows[harness][1] = f"{float(line.split(': ')[1].rstrip('s')):.2f}"
    for harness, (result, seconds) in sorted(rows.items()):
        print(f"kani\t{harness}\t{result}\t{seconds}")
    return 0 if rows and all(r == "SUCCESSFUL" for r, _ in rows.values()) else 1


if __name__ == "__main__":
    command, argument = sys.argv[1:3]
    sys.exit({"transcription": transcription, "kani": kani}[command](argument))
