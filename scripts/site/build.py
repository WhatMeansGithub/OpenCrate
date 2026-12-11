#!/usr/bin/env python3
"""Make manual.html and whats-new.html for the website.

    build.py SITE_DIR MANUAL.md CHANGELOG.md

SITE_DIR is a copy of docs/site; the two pages are written into it, using the
header and footer of its faq.html. Markdown is rendered by GitHub's own API
(through `gh`), so the pages read like the files do on GitHub. Only versions
that have a release are listed under "What's new".
"""

import html
import json
import re
import subprocess
import sys
from datetime import datetime
from pathlib import Path

REPO = "WhatMeansGithub/OpenCrate-releases"


def gh(*args, stdin=None):
    return subprocess.run(["gh", "api", *args], input=stdin, check=True,
                          capture_output=True, text=True).stdout


def render(markdown):
    out = gh("markdown", "--input", "-",
             stdin=json.dumps({"text": markdown, "mode": "markdown"}))
    # GitHub's own heading wrappers and link icons aren't needed.
    out = re.sub(r'<a[^>]*class="anchor"[^>]*>.*?</a>', "", out, flags=re.S)
    out = re.sub(r'<div class="markdown-heading"[^>]*>(.*?)</div>', r"\1", out, flags=re.S)
    out = re.sub(r'<(h[1-6])[^>]*>', r"<\1>", out)
    out = out.replace('<table>', '<div class="table"><table>').replace('</table>', '</table></div>')
    return out


def slug(text):
    text = html.unescape(re.sub(r"<[^>]+>", "", text)).lower()
    return re.sub(r"[^\w\- ]", "", text).strip().replace(" ", "-")


def add_ids(body):
    """Give h2/h3 the ids GitHub would, and list them for the side bar."""
    toc, seen = [], {}

    def one(m):
        level, text = int(m[1]), m[2]
        base = slug(text)
        n = seen.get(base, 0)
        seen[base] = n + 1
        ident = f"{base}-{n}" if n else base
        toc.append((level, ident, re.sub(r"<[^>]+>", "", text)))
        return f'<h{level} id="{ident}">{text}</h{level}>'

    return re.sub(r"<h([23])>(.*?)</h\1>", one, body, flags=re.S), toc


def page(site, name, title, description, eyebrow, heading, intro, body, toc):
    template = (site / "faq.html").read_text()
    head = template[:template.index("<main>")].replace(' aria-current="page"', "")
    foot = template[template.index("<footer"):]
    head = re.sub(r"<title>.*?</title>", f"<title>{title}</title>", head)
    for attr in ('name="description"', 'property="og:description"'):
        head = re.sub(rf'(<meta {attr} content=")[^"]*', rf"\g<1>{description}", head)
    head = re.sub(r'(<meta property="og:title" content=")[^"]*', rf"\g<1>{title}", head)
    head = head.replace(f'<a href="{name}">', f'<a href="{name}" aria-current="page">', 1)
    links = "".join(f'<a class="l{lv}" href="#{i}">{t}</a>' for lv, i, t in toc)
    main = f"""<main>
  <section class="page-head">
    <div class="wrap">
      <span class="eyebrow">{eyebrow}</span>
      <h1>{heading}</h1>
      <p>{intro}</p>
    </div>
  </section>
  <section style="padding-top:8px">
    <div class="wrap doc-layout">
      <details class="doc-nav" open><summary>Contents</summary><nav>{links}</nav></details>
      <article class="prose doc">
{body}
      </article>
    </div>
  </section>
  <script>if (matchMedia("(max-width: 900px)").matches) document.querySelector(".doc-nav").open = false;</script>
</main>

"""
    (site / name).write_text(head + main + foot)


def manual(site, source):
    text = source.read_text()
    # The page has its own title and contents list.
    text = re.sub(r"\A# .*\n", "", text)
    text = re.sub(r"^## Contents\n.*?(?=^## )", "", text, flags=re.S | re.M)
    text = re.sub(r"^---\n", "", text, flags=re.M)
    text = text.replace(f"https://github.com/{REPO}/releases)", "download.html)")
    # The manual still has a few links from when the app was called Krate.
    text = re.sub(r"\(#([\w-]*)krate([\w-]*)\)", r"(#\1opencrate\2)", text)
    body, toc = add_ids(render(text))
    page(site, "manual.html", "OpenCrate user manual",
         "How to install and use OpenCrate: libraries, sync, Tidy, USB sticks, backups and settings.",
         "Manual", "User manual", "Everything OpenCrate does, and how to use it.", body, toc)


def changelog(site, source):
    releases = json.loads(gh(f"repos/{REPO}/releases?per_page=100"))
    dates = {}
    for r in releases:
        m = re.match(r"v(\d+\.\d+\.\d+)", r["tag_name"])
        if m and not r["draft"]:
            dates[m[1]] = datetime.fromisoformat(r["published_at"].replace("Z", "+00:00"))
    # Links into the app (`app:…`) only work in the app.
    text = re.sub(r" *\[[^\]]*\]\(app:[^)]*\)", "", source.read_text())
    parts = re.split(r"^## (\d+\.\d+\.\d+).*$", text, flags=re.M)[1:]
    body, toc = [], []
    for version, notes in zip(parts[::2], parts[1::2]):
        if version not in dates:
            continue
        ident = "v" + version.replace(".", "-")
        d = dates[version]
        body.append(f'<section class="release" id="{ident}"><h2>{version}</h2>'
                    f'<time datetime="{d:%Y-%m-%d}">{d.day} {d:%B %Y}</time>\n'
                    f"{render(notes.strip())}</section>")
        toc.append((2, ident, version))
    if not body:
        sys.exit("no released version found in the changelog")
    page(site, "whats-new.html", "What's new in OpenCrate",
         "What changed in each version of OpenCrate.",
         "What's new", "What's new", "The changes in each version, newest first.",
         "\n".join(body), toc)


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    site, manual_md, changelog_md = map(Path, sys.argv[1:])
    manual(site, manual_md)
    changelog(site, changelog_md)
