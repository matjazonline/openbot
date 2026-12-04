"""Backport upstream Doop 3f1bd4e6's Chrome 158 alignment hunks to the pinned src/lib/frameRuntime.ts layout."""
import sys
from pathlib import Path
root = Path(sys.argv[1])
runtime = root / "src/lib/frameRuntime.ts"
s = runtime.read_text()
anchor = "  function imageFill(el, cs) {\n"
helper = ("  /* Chrome 158 computes flex-start and flex-end as flow-start and flow-end; the\n"
          "     panel, and the CSS it writes, keep the names every engine reads */\n"
          "  function flexAlignment(value) {\n"
          "    return value.replace(/flow-(start|end)/, 'flex-$1')\n"
          "  }\n\n")
assert s.count(anchor) == 1 and "flexAlignment" not in s
s = s.replace(anchor, helper + anchor)
for field in ("justifyContent", "alignItems"):
    old = f"      {field}: cs.{field},\n"
    assert s.count(old) == 1, field
    s = s.replace(old, f"      {field}: flexAlignment(cs.{field}),\n")
runtime.write_text(s)
test = root / "tests/elementPanelBrowser.test.ts"
t = test.read_text()
old = "    await frame.waitForFunction(() => getComputedStyle(document.querySelector('#flex')!).alignItems === 'flex-end')\n"
new = ("    /* Chrome 158 computes flex-end as flow-end */\n"
       "    await frame.waitForFunction(() =>\n"
       "      /^fl(ex|ow)-end$/.test(getComputedStyle(document.querySelector('#flex')!).alignItems),\n"
       "    )\n")
assert t.count(old) == 1
test.write_text(t.replace(old, new))
print("backported in", root)
