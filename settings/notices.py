"""Writes ../THIRD-PARTY-NOTICES.md for the crates linked into sundown-settings.exe.
Run after a dependency change:  python notices.py"""
import collections, json, pathlib, re, subprocess

TARGET = "x86_64-pc-windows-msvc"
run = lambda *a: subprocess.run(a, capture_output=True, text=True, encoding="utf-8", check=True).stdout
linked = {
    tuple(line.split()[:2])
    for line in run("cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--target", TARGET, "--prefix", "none").splitlines()
}
packages = [
    p for p in json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    if (p["name"], "v" + p["version"]) in linked and p["name"] != "sundown-settings"
]
texts = collections.OrderedDict()
rows = []
for p in sorted(packages, key=lambda p: p["name"]):
    name = f'{p["name"]} {p["version"]}'
    url = p["repository"] or f'https://crates.io/crates/{p["name"]}'
    rows.append(f'| {name} | {p["license"] or "see license text"} | {url} |')
    root = pathlib.Path(p["manifest_path"]).parent
    mit = "MIT" in (p["license"] or "")
    for f in sorted(root.iterdir()):
        if mit and re.search(r"(?i)apache|unlicense|zlib|bsl|boost", f.name):
            continue  # used under MIT
        if f.is_file() and re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", f.name):
            text = f.read_text("utf-8", "replace").strip()
            key = re.sub(r"\s+", " ", text)
            if key:
                texts.setdefault(key, (text, []))[1].append(name)
out = [
    "# Third-party notices", "",
    "`sundown-settings.exe` contains the open-source libraries below. `sundown.exe` contains only `windows` and "
    "`windows-core` (MIT OR Apache-2.0). Where a library offers a choice of licenses that includes MIT, Sundown uses it under MIT.",
    "", "The icons are from [Lucide](https://lucide.dev) (ISC), partly derived from Feather (MIT). "
    "`settings/notices.py` writes this file.", "",
    "| Library | License | Source |", "| --- | --- | --- |", *rows, "", "## License texts", "",
]
for text, names in texts.values():
    out += [", ".join(dict.fromkeys(names)), "", "```text", text.replace("```", "'''"), "```", ""]
pathlib.Path("../THIRD-PARTY-NOTICES.md").write_text("\n".join(out), "utf-8", newline="\n")
missing = [p["name"] for p in packages if not any(f'{p["name"]} {p["version"]}' in n for _, n in texts.values())]
print(len(packages), "crates,", len(texts), "texts; no text in package:", missing)
print("unusual:", [(p["name"], p["license"]) for p in packages if not re.search("MIT|Apache|Zlib|BSD|Unicode|BSL|0BSD|ISC", p["license"] or "")])
