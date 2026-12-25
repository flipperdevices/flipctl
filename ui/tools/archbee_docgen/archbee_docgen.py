#!/usr/bin/env python3
"""Writes the guide into a checkout of flipperone-docs, the repository of the Flipper One docs site.
Changes nothing in this repository.

    python3 ui/tools/archbee_docgen/archbee_docgen.py <flipperone-docs>

Run from the root of this repository. A component's page is written like the other pages of the
site: the description and the picture, then sections split by `***`, lists as "- **Key:** text".
Properties come first, as a table; the type is read from the code. A block that says only "None."
is left out. Do and Don't are callouts. See docs/ui/tools/archbee_docgen.md.
"""

import os
import re
import sys
from pathlib import Path

GITHUB = "https://github.com/flipperdevices/flipctl"  # where a file of the repository is linked to
# Slint's own properties a component of ours may keep, and their types
SLINT_TYPES = {
    "text": "string", "color": "color", "font-size": "length", "letter-spacing": "length",
    "wrap": "TextWrap", "horizontal-alignment": "TextHorizontalAlignment",
    "vertical-alignment": "TextVerticalAlignment", "overflow": "TextOverflow",
}
ENUMS = {"TextWrap", "TextHorizontalAlignment", "TextVerticalAlignment", "TextOverflow"}
GUIDE_PAGES = [Path("docs/ui/design_guide/basics.md"), Path("docs/ui/design_guide/typography.md"), Path("docs/ui/design_guide/components.md")]  # on the site, in this order
DESIGN_PAGE = Path("docs/ui/design_guide.md")  # the Design guide page itself, its pages under it
INDEX_PAGE = Path("docs/ui/ui_index.md")  # the Components page, the components under it
TOOLS_PAGE = Path("docs/ui/tools.md")
TOOL_PAGES = [Path(f"docs/ui/tools/{n}.md") for n in ("render", "component_check", "catalog", "archbee_docgen")]


def site_path(page):
    """Where a page of docs/ui/ is on the site, from docs/ of flipperone-docs. Named by its file,
    as the links to it are: docs/ui/design_guide/components.md is Components.md."""
    if page == TOOLS_PAGE:
        return "user-interface/Tools.md"
    if page == DESIGN_PAGE:
        return "user-interface/Design-guide.md"
    if page == INDEX_PAGE:
        return "user-interface/Components.md"
    folder = "design-guide" if page in GUIDE_PAGES else "tools"
    return f"user-interface/{folder}/{page.stem.capitalize()}.md"


def top_comment(text):
    """The comment at the top of the file, without the "//"."""
    lines = []
    for line in text.splitlines():
        if not line.startswith("//"):
            break
        lines.append(line[2:])
    return lines


def blocks(lines):
    """[(name, text after the name, [the lines under it])], in order."""
    out = []
    for line in lines:
        m = re.match(r"^ ([A-Z][A-Za-z' ]*):(.*)$", line)
        if m:
            out.append((m.group(1), m.group(2).strip(), []))
        elif out:
            out[-1][2].append(line)
    for i, (name, first, body) in enumerate(out):
        while body and not body[-1].strip():
            body.pop()
        # The text after the name goes on until its sentence ends
        while first and first[-1] not in ".:" and body and not re.search(r"\S\s{2,}\S", body[0].strip()):
            first += " " + body.pop(0).strip()
        out[i] = (name, first, body)
    return out


def entries(body):
    """Key and value lines: [(key, value)]. A key alone on its line takes the next line as its value."""
    out = []
    for line in body:
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip())
        text = line.strip()
        parts = re.split(r"\s{2,}", text, maxsplit=1)
        if indent == 3 and len(parts) == 2:
            out.append([parts[0], parts[1]])
        elif indent == 3 and not text.startswith("- "):
            out.append([text, ""])
        elif out:
            # A "- " line in a value starts a line of its own
            out[-1][1] = (out[-1][1] + ("\n" if text.startswith("- ") else " ") + text).strip()
        else:
            out.append(["", text])
    return out


def declared(text, component):
    """{name: type} of the component's own `in property` lines."""
    body = text.split(f"export component {component} ", 1)[1]
    found = {}
    for m in re.finditer(r"^    in(?:-out)? property <([^>]+)> ([a-z-]+)", body, re.M):
        found[m.group(2)] = m.group(1)
        if body[m.end():].lstrip().startswith("}"):
            break
    return found


def key(text):
    """A key as a label in the docs: "fixed" to "Fixed"."""
    return text[:1].upper() + text[1:]


def prose(body):
    """A block's lines as Markdown. "- " lines and "key  value" lines become list items; a
    deeper line goes on with the item above it, or is an item under it when that one ends with
    ":"; a line at the left edge with no key is a paragraph of its own."""
    out = []  # [prefix, text, indent of its text]
    for line in body:
        text = line.strip()
        if not text:
            continue
        indent = len(line) - len(line.lstrip())
        parts = re.split(r"\s{2,}", text, maxsplit=1)
        last = out[-1] if out else None
        if text.startswith("- "):
            out.append(["- ", text[2:], indent + 2])
        elif last and len(parts) == 2 and (
            last[0] == "- " and last[1].endswith(":") and indent > 3 or last[0] == "    - " and indent == last[2]
        ):
            out.append(["    - ", f"**{key(parts[0])}:** {parts[1]}", indent])
        elif last and indent >= last[2] and last[0]:
            last[1] += " " + text
        elif indent == 3 and len(parts) == 2:
            out.append(["- ", f"**{key(parts[0])}:** {parts[1]}", indent + len(parts[0]) + 2])
        elif last and not last[0] and indent == 3:
            last[1] += " " + text
        else:
            out.append(["", text, indent])
    lines = []
    for prefix, text, _ in out:
        if not prefix and lines:
            lines.append("")
        lines.append(prefix + text)
    return "\n".join(lines)


PAGE_WIDTH = 560  # a table on a 1280 px screen gets 569 px; wider scrolls sideways


def widths(rows):
    """Column widths, so that no word is cut: each column as wide as its longest word, the
    last one takes what is left of the page."""
    def word(v):
        # Code is not broken across lines, so a whole code span counts as one word
        texts = v if isinstance(v, list) else [v]
        plain = lambda t: re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", t).replace("**", "")
        words = lambda t: re.findall(r"`[^`]*`|\S+", plain(t))
        return max((len(w.strip("`")) for t in texts for w in words(t)), default=0)
    def line(v):
        texts = v if isinstance(v, list) else [v]
        return max((len(re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", t).replace("`", "").replace("**", "")) for t in texts), default=0)
    cols = range(len(rows[0]))
    need = [max(word(r[j]) for r in rows) * 8 + 24 for j in cols]
    want = [max(need[j], max(line(r[j]) for r in rows) * 8 + 24) for j in cols]
    # What is left of the page goes to the columns that would wrap, by how much they would
    extra = max(PAGE_WIDTH - sum(need), 0)
    wrap = sum(want) - sum(need)
    out = [need[j] + (want[j] - need[j]) * extra // wrap if wrap else need[j] for j in cols]
    out[-1] = max(out[-1], PAGE_WIDTH - sum(out[:-1]))
    return ",".join(str(n) for n in out)


def table(rows, widths=None):
    """An Archbee table, as the other pages write them: the first row a header, one <p> per
    line in a cell, a list of names one per line."""
    cell = lambda v, bold=False: "".join(
        f"<p>{'<strong>' if bold and '](' not in x else ''}{html_text(x)}{'</strong>' if bold and '](' not in x else ''}</p>"
        for x in (v if isinstance(v, list) else [v])
    )
    # Names are bold, as the other tables of the docs write them; sentences are not
    first = [x for r in rows[1:] for x in (r[0] if isinstance(r[0], list) else [r[0]])]
    bold_names = all(len(x.split()) <= 3 for x in first)
    out = [f'<table isTableHeaderOn="true" columnWidths="{widths or globals()["widths"](rows)}">']
    for i, row in enumerate(rows):
        out.append("  <tr>")
        for j, v in enumerate(row):
            if i > 0 and j == 0 and bold_names:
                # Names bold, as the other tables of the docs write them
                out.append(f"    <td>\n      {cell(v, True)}\n    </td>")
                continue
            out.append(f"    <td>\n      {cell(v, i == 0)}\n    </td>")
        out.append("  </tr>")
    out.append("</table>\n")
    return "\n".join(out)


def html_text(text):
    """Markdown code, bold and links in a table cell, as HTML."""
    text = text.replace("&", "&amp;").replace("<", "&lt;")
    # Archbee drops <code> and styled tags in a table cell, so code is plain text. No-break spaces
    # keep it on one line, and a zero-width space keeps its --> from turning into an arrow
    text = re.sub(r"`([^`]+)`", lambda m: m.group(1).replace(" ", "\u00a0").replace("--&gt;", "--\u200b&gt;").replace("-->", "--\u200b>"), text)
    # As the site's own tables write it: <a href="Page.md">, no ./ and no bold around it
    text = re.sub(r"\[([^\]]*)\]\((?:\./)?([^)]*)\)", r'<a href="\2">\1</a>', text)
    return re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", text)


def example(text, name):
    """What NAMEExample puts on its canvas: its body without its own size, one tab less."""
    m = re.search(rf"^export component {name}Example\b[^{{]*{{\n(.*?)^}}", text, re.S | re.M)
    if not m:
        return ""
    lines = [l[4:] for l in m.group(1).splitlines() if not re.match(r"    (width|height):", l)]  # the canvas's own size only
    return "\n".join(lines).strip("\n")


def columns(body):
    """Rows of a table, when each line is "key   Name value, name value.", the same names in
    each: [["Variant", Name, ...], [key, value, ...]]. None when the lines are not like that."""
    rows = []
    for k, value in ((k, v.replace("\n", " ")) for k, v in entries(body)):
        parts = [p.strip() for p in value.rstrip(".").split(", ")]
        named = [re.match(r"([A-Za-z][a-z ]*?) (`.+`|\d.*)$", p) for p in parts]
        if len(parts) < 2 or not all(named):
            return None
        names = [m.group(1).capitalize() for m in named]
        if rows and names != rows[0][1:]:
            return None
        if not rows:
            rows.append(["Variant"] + names)
        # No backticks: Archbee drops <code> in a table cell
        rows.append([[key(k)]] + [m.group(2).strip("`") for m in named])
    return rows or None


def page(path, up="./"):
    text = Path(path).read_text()
    name = re.search(r"^export component (\w+)", text, re.M).group(1)
    own = declared(text, name)
    found = blocks(top_comment(text))
    by_name = {b[0]: b for b in found}

    group = Path(path).parent.name
    out = [f"---\ntitle: {name}\nslug: user-interface/components/{group}/{Path(path).stem.replace('_', '-')}\ndocTags: \n---\n"]
    _, first, body = by_name["Description"]
    out.append(" ".join([first] + [l.strip() for l in body]).strip() + "\n")
    out.append(f"![{name}](/files/pics/ui/design-guide/{Path(path).stem}.png)\n")
    code = example(text, name)
    if code:
        # As another component of the guide imports it
        where = Path(path).resolve()
        code = f'import {{ {name} }} from "../{where.parent.name}/{where.name}";\n\n{code}'
        # The code of the picture, right under it
        out.append(f"```slint\n{code}\n```\n")

    if "Properties" in by_name:
        _, first, body = by_name["Properties"]
        out.append("***\n\n## Properties\n")
        if first:
            out.append(first + "\n")
        rows = [["Property", "Type", "Default", "Description"]]
        for k, value in entries(body):
            names = [n.strip() for n in k.split(",")]
            kind = own.get(names[0], SLINT_TYPES.get(names[0], ""))
            # As Slint writes it. An enum by its kind only, as Qt does: its long name would not
            # fit, and its values are in the description
            shown = "enum" if kind in ENUMS or kind[:1].isupper() else kind
            m = re.match(r"Default (.*?)\.(?:\s+|$)(.*)", value, re.S)
            default, rest = (m.group(1), m.group(2)) if m else ("", value)
            # Each "- " line a paragraph of its own in the cell
            # and the value it names, `word-wrap`, in bold
            lines = [re.sub(r"^`([^`]+)`", r"**\1**", x.strip().removeprefix("- ")) for x in rest.split("\n") if x.strip()]
            rows.append([names, shown, default, lines if len(lines) > 1 else rest])
        out.append(table(rows))

    hints = {"Do": "success", "Don't": "danger"}
    for i, (block, first, body) in enumerate(found):
        rows = columns(body) if block == "Variants" else None
        if rows:
            out_variants = (first + "\n\n" if first else "") + table(rows)
            found[i] = (block, out_variants, [])
    for block, first, body in found:
        if block in ("Description", "Properties") or first == "None." and not body:
            continue
        words = "\n\n".join(t for t in [first, prose(body) if body else ""] if t)
        out.append(f"***\n\n## {block}\n")
        out.append(f":::hint{{type=\"{hints[block]}\"}}\n{words}\n:::\n" if block in hints else words + "\n")
    md = "\n".join(out)
    # A page of the guide becomes a link to its page in Archbee
    md = re.sub(r"(?<![\[(/])docs/ui/design_guide/(\w+)\.md", lambda m: f"[{m.group(1).capitalize()}]({up}{m.group(1).capitalize()}.md)", md)
    # A component's file becomes a link to its page
    here = f"user-interface/components/{group}"
    md = re.sub(r"(?<![\[(/])ui/components/(\w+)/(\w+)\.slint", lambda m: (lambda n: f"[{n}]({relative(f'user-interface/components/{m.group(1)}/{n}.md', here)})")(
        "".join(w.capitalize() for w in m.group(2).split("_"))), md)
    return name, md


def guide_page(md_path):
    """A page of docs/ui/ as an Archbee page: its title in the front matter, `***` before each section."""
    md_path = Path(md_path)
    text = re.sub(r"^<!--.*?-->\n+", "", Path(md_path).read_text())  # "Generated by render.sh"
    if md_path == INDEX_PAGE:
        # Its icons are not on the site yet: a heading with nothing under it is left out
        text = re.sub(r"\n(\*\*\*\n\n)?## Icons\n\n[^\n]*\n*$", "\n", text)
    title = re.match(r"# (.+)\n", text).group(1)
    body = re.sub(r"^# .+\n+", "", text)
    body = re.sub(r"^(?<!\*\*\*\n\n)## ", "***\n\n## ", body, flags=re.M)  # the sources have it, but in case one does not
    body = re.sub(r"^<!-- steps -->\n((?:\d+\. .*\n)+)", steps, body, flags=re.M)
    body = fences(body)
    body = comments(body)
    # A render, at the place site() copies it to
    body = re.sub(r"\]\((\.\./)?renders/", "](/files/pics/ui/design-guide/", body)
    body = re.sub(r"\[([^\]]*)\]\(([^)#:]+)\)", lambda m: link_text(md_path, m.group(1), m.group(2)) + "(" + site_link(md_path, m.group(2)) + ")", body)
    if md_path == INDEX_PAGE:
        # The Components page: its sections one level up, and a component's name links to its page
        title = "Components"
        body = re.sub(r"^\*\*\*\n\n## Components\n\n", "", body, flags=re.M)
        body = re.sub(r"^#### (.+)\n\n((?:(?!#).*\n)*?)\nSource: \[[^\]]*\]\(([^)]*)\)\n", r"### [\1](\3)\n\n\2", body, flags=re.M)
        # The list at the top is for the .md file: on the site the menu and the page outline do its work
        body = re.sub(r"\A(?:- .*\n(?:  - .*\n)*)+\n*", "", body)
        body = re.sub(r"^### (?!\[)", "## ", body, flags=re.M)
        body = re.sub(r"^(?<!\*\*\*\n\n)## ", "***\n\n## ", body, flags=re.M)
    body = re.sub(r"^\|.*\|\n\|[\s|:-]+\|\n(?:\|.*\|\n)*", markdown_table, body, flags=re.M)
    slug = site_path(md_path).removesuffix(".md").lower().replace("_", "-")
    return title, f"---\ntitle: {title}\nslug: {slug}\ndocTags: \n---\n\n{body}"


def comments(body):
    """Leaves out the lines that are only a comment, such as render lines. A comment shown as code
    is kept, with a zero-width space after its < : the site drops a comment even inside code."""
    out, inside = [], False
    for line in body.split("\n"):
        if line.strip().startswith("```"):
            inside = not inside
        elif inside:
            line = line.replace("<!--", "<\u200b!--")
        elif re.fullmatch(r"[ \t]*<!-- .*-->", line):
            continue
        else:
            line = re.sub(r"`[^`]*<!--[^`]*`", lambda m: m.group(0).replace("<!--", "<\u200b!--"), line)
        out.append(line)
    return "\n".join(out)


def fences(body):
    """A code block with no language gets `none`: without one the site shows it as JavaScript, in its colors."""
    out, inside = [], False
    for line in body.split("\n"):
        if line.strip().startswith("```"):
            if not inside and line.strip() == "```":
                line = line.replace("```", "```none")
            inside = not inside
        out.append(line)
    return "\n".join(out)


def steps(m):
    """A numbered list marked with `<!-- steps -->` as Archbee steps, one item a step."""
    items = [re.sub(r"^\d+\. ", "", line) for line in m.group(1).splitlines()]
    return "::::WorkflowBlock\n" + "".join(f":::WorkflowBlockItem\n{i}\n:::\n\n" for i in items) + "::::\n"


def relative(target, here):
    """A link from a page in folder `here` of the site to `target`, which Archbee follows only
    when it starts with ./ or ../, as the other pages of the site write it."""
    link = os.path.relpath(target, here)
    return link if link.startswith("../") else f"./{link}"


def markdown_table(m):
    """A Markdown table as an Archbee table, each column as wide as its words: in Markdown the
    site makes the columns equal. In a table of properties the names go one per line."""
    lines = [l for l in m.group(0).splitlines() if not re.match(r"^\|[\s|:-]+\|$", l)]
    rows = [[c.strip() for c in l.strip("|").split("|")] for l in lines]
    if rows[0][0] == "Property":
        for r in rows[1:]:
            r[0] = [n.strip().strip("*") for n in r[0].split(",")]
    return table(rows)


def link_text(md_path, text, link):
    """A link written as a file name, [tools.md](tools.md), shows the title of that page on the site,
    and a component's file its name."""
    if text != link and not text.endswith((".md", ".slint")):
        return f"[{text}]"
    path = Path(os.path.normpath(Path(md_path).parent / link))
    if path.suffix == ".slint" and path.parts[:2] == ("ui", "components"):
        return "[" + "".join(w.capitalize() for w in path.stem.split("_")) + "]"
    if path.suffix != ".md" or not path.exists():
        return f"[{text}]"
    title = re.search(r"^# (.+)$", path.read_text(), re.M)
    return f"[{title.group(1) if title else text}]"


def site_link(md_path, link):
    """Where a link of a page goes on the site: a page of the guide or a component to its page,
    any other file of the repository to GitHub."""
    if link.startswith("/"):
        return link  # already a place on the site, such as a picture
    path = Path(os.path.normpath(Path(md_path).parent / link))
    here = Path(site_path(Path(md_path))).parent
    if path in [DESIGN_PAGE, *GUIDE_PAGES, INDEX_PAGE, TOOLS_PAGE, *TOOL_PAGES]:
        return relative(site_path(path), here)
    if path.suffix == ".slint" and path.parts[:2] == ("ui", "components"):
        name = "".join(w.capitalize() for w in path.stem.split("_"))
        return relative(f"user-interface/components/{path.parent.name}/{name}.md", here)
    return f"{GITHUB}/{'tree' if link.endswith('/') else 'blob'}/dev/{path.as_posix()}{'/' if link.endswith('/') else ''}"


def site(root):
    """Writes the design guide into a copy of flipperone-docs at root, and its menu.

    The menu has Design guide with the pages of the guide in it, and next to it Components:
    one category per folder of ui/components/, one page per component in it.
    """
    import json, shutil
    root = Path(root)
    base = "user-interface/design-guide"
    out = root / "docs" / base
    parts = root / "docs/user-interface/components"
    tools = root / "docs/user-interface/tools"
    for d in (out, parts, tools):
        shutil.rmtree(d, ignore_errors=True)
        d.mkdir(parents=True)
    pics = root / "docs/files/pics/ui/design-guide"
    pics.mkdir(parents=True, exist_ok=True)

    def node(title, path=None, children=()):
        n = {"categoryName": title, "isCategory": path is None, "children": list(children)}
        if path:
            n["path"] = path
        return n

    folders = []
    # Core first, the others are built from it
    for folder in sorted((p for p in Path("ui/components").iterdir() if p.is_dir()), key=lambda p: (p.name != "core", p.name)):
        pages = []
        for slint in sorted(folder.glob("*.slint")):
            name, md = page(slint, up="../../design-guide/")
            (parts / folder.name).mkdir(parents=True, exist_ok=True)
            (parts / folder.name / f"{name}.md").write_text(md)
            render = Path("docs/ui/renders") / f"{slint.stem}.png"
            if render.exists():
                shutil.copy(render, pics / render.name)
            pages.append(node(name, f"user-interface/components/{folder.name}/{name}.md"))
        folders.append(node(folder.name.capitalize(), None, pages))

    for render in Path("docs/ui/renders").glob("*.png"):
        shutil.copy(render, pics / render.name)

    def write(md_path):
        title, md = guide_page(md_path)
        (root / "docs" / site_path(md_path)).write_text(md)
        return title

    write(DESIGN_PAGE)
    guide = [node(write(p), site_path(p)) for p in GUIDE_PAGES]
    write(INDEX_PAGE)
    components = node("Components", site_path(INDEX_PAGE), folders)
    tool_pages = [node(write(p), site_path(p)) for p in TOOL_PAGES]
    tools_node = node(write(TOOLS_PAGE), site_path(TOOLS_PAGE), tool_pages)

    config = root / "archbee.json"
    data = json.loads(config.read_text())

    def put(nodes):
        for i, n in enumerate(nodes):
            if n.get("path") == "user-interface/Design-guide.md":
                n["children"] = guide
                # Components and Tools right after Design guide, in place of the ones there were
                nodes[:] = [m for m in nodes if m.get("categoryName") not in ("Components", "Tools")]
                nodes.insert(nodes.index(n) + 1, components)
                nodes.insert(nodes.index(n) + 2, tools_node)
                return True
            if put(n.get("children", [])):
                return True
        return False

    assert put(data["structure"]["docsTree"]), "no Design guide page in archbee.json"
    config.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")
    return [*guide, components, tools_node]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    for n in site(sys.argv[1]):
        print(n["categoryName"], [c["categoryName"] for c in n["children"]])
