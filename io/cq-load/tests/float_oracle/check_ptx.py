"""Check the ql_float integration test's fresh cuda-oxide .ptx, not a linked cubin.

    python3 check_ptx.py <unit>/ql_float.ptx

The multiply can reside in a device helper (integer-returning rounding barrier).
Check the entire probe compilation unit, not just the entry's local instructions.
"""
import re
import sys
from pathlib import Path

ptx_path = Path(sys.argv[1])
ptx = re.sub(r"//[^\n]*|/\*.*?\*/", "", ptx_path.read_text(), flags=re.S)
if not re.search(r"\.entry\s+\w*ql_float_mul_then_add\w*\s*\(", ptx):
    sys.exit(f"{ptx_path}: missing ql_float_mul_then_add entry")
ops = re.findall(r"\b(add|mul|fma|mad)(?:\.[a-z0-9]+)*\.f64\b", ptx)
if "fma" in ops or "mad" in ops or "add" not in ops or "mul" not in ops:
    sys.exit(f"{ptx_path}: expected separate binary64 multiply/add; observed {ops}")
print(f"{ptx_path}: ql_float_mul_then_add present; "
      f"{ops.count('mul')} mul.f64, {ops.count('add')} add.f64, no fma.f64/mad.f64")
