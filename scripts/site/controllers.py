#!/usr/bin/env python3
"""Make docs/site/controllers.html from the controller mappings OpenCrate ships.

    controllers.py MAPPINGS_DIR... 

The directories are vendor/opendj/res/controllers and controllers/ (the app
bundles both). Run it again whenever the mappings change and commit the page.
The header and footer come from docs/site/faq.html.
"""

import html
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

SITE = Path(__file__).resolve().parents[2] / "docs" / "site"

# Not a DJ device (a generic keyboard) or not a device of its own.
SKIP = {"MIDI Keyboard", "Pioneer DDJ-FLX10 jog screens"}

# Name prefix -> brand it is listed under. Longest first.
BRANDS = {
    "Akai": "Akai", "Allen&Heath": "Allen & Heath", "AlphaTheta": "AlphaTheta",
    "American Audio": "American Audio", "Arturia": "Arturia",
    "Behringer": "Behringer", "DJ TechTools": "DJ TechTools",
    "DJ-Tech": "DJ-Tech", "Denon DJ": "Denon", "Denon": "Denon",
    "Electrix": "Electrix", "Evolution": "Evolution", "FaderFox": "Faderfox",
    "Gemini": "Gemini", "Hercules": "Hercules", "Icon": "Icon",
    "Intech": "Intech", "Ion": "Ion", "Keith McMillen Instruments": "Keith McMillen",
    "Klark Teknik": "Klark Teknik", "Kontrol DJ": "Kontrol DJ", "Korg": "Korg",
    "M-Audio": "M-Audio", "M-Vave": "M-Vave", "MidiTech": "MidiTech",
    "MIDI for light": "Other", "MixVibes": "MixVibes", "Mixman": "Mixman",
    "Native Instruments": "Native Instruments", "Traktor": "Native Instruments",
    "Novation": "Novation", "Numark": "Numark", "Pioneer DJ": "Pioneer DJ",
    "Pioneer": "Pioneer DJ", "Reloop": "Reloop", "Roland": "Roland",
    "Soundless": "Soundless", "Stanton": "Stanton", "Tascam": "Tascam",
    "TrakProDJ": "Other", "Vestax": "Vestax", "Wireless DJ App": "Other",
    "Yaeltex": "Yaeltex",
}


def model(name):
    """The name without mapping variants (deck halves, per-system files)."""
    name = re.sub(r" - Mixxx Mapping$| v\d+\.\d+$| MIDI 1$", "", name)
    name = re.sub(r" (CH[12]|[LR]|Advanced)$", "", name)
    return re.sub(r" \((Linux|OS X|Windows|alternate|unfinished|MixVibes 3DEX Editon)\)$", "", name)


def devices(directories):
    brands = {}
    for directory in directories:
        for path in Path(directory).iterdir():
            if not path.name.endswith((".midi.xml", ".hid.xml")):
                continue
            name = ET.parse(path).getroot().findtext("info/name")
            if not name or name in SKIP:
                continue
            name = model(name.strip())
            prefix = next((p for p in sorted(BRANDS, key=len, reverse=True)
                           if name.startswith(p)), None)
            if prefix is None:
                sys.exit(f"no brand for {name!r} ({path.name}): add it to BRANDS")
            brand = BRANDS[prefix]
            short = name if brand == "Other" else name[len(prefix):].strip()
            if prefix == "Traktor":
                short = name
            brands.setdefault(brand, set()).add(short)
    return brands


def natural(text):
    return [int(p) if p.isdigit() else p.lower() for p in re.split(r"(\d+)", text)]


def main(directories):
    brands = devices(directories)
    total = sum(map(len, brands.values()))
    groups = "\n".join(
        f'      <div class="ctl-brand" data-brand="{html.escape(b)}"><h2>{html.escape(b)}</h2><ul>'
        + "".join(f"<li>{html.escape(m)}</li>" for m in sorted(brands[b], key=natural))
        + "</ul></div>"
        for b in sorted(brands, key=lambda b: (b == "Other", b.lower())))

    title = "Supported DJ controllers – OpenCrate"
    description = f"The {total} DJ controllers, mixers and players OpenCrate has a mapping for."
    template = (SITE / "faq.html").read_text()
    head = template[:template.index("<main>")].replace(' aria-current="page"', "")
    foot = template[template.index("<footer"):]
    head = re.sub(r"<title>.*?</title>", f"<title>{title}</title>", head)
    for attr in ('name="description"', 'property="og:description"'):
        head = re.sub(rf'(<meta {attr} content=")[^"]*', rf"\g<1>{description}", head)
    head = re.sub(r'(<meta property="og:title" content=")[^"]*', rf"\g<1>{title}", head)
    head = head.replace('<a href="controllers.html">', '<a href="controllers.html" aria-current="page">', 1)

    page = f"""<main>
  <section class="page-head center">
    <div class="wrap">
      <span class="eyebrow">Controllers</span>
      <h1>Supported <span class="grad-text">DJ hardware</span></h1>
      <p>OpenCrate has a ready-made mapping for {total} controllers, mixers and players.</p>
    </div>
  </section>
  <section style="padding-top:8px">
    <div class="wrap">
      <div class="note">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 9v4M12 17h.01"/><path d="M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/></svg>
        <span><strong>Controller support arrives in the next version</strong> and isn't in the current download yet. It hasn't been tried on real hardware, so expect rough edges.</span>
      </div>
      <div class="ctl-search">
        <input type="search" id="ctl-filter" placeholder="Search for your device, e.g. DDJ-400" aria-label="Search supported devices" autocomplete="off">
        <p class="muted" id="ctl-none" hidden>No mapping with that name. You can still assign its controls yourself with MIDI learn.</p>
      </div>
      <div class="ctl-grid">
{groups}
      </div>
      <div class="ctl-about">
        <p>The mappings come from the <a href="https://mixxx.org">Mixxx</a> project (GPL), run with <a href="https://github.com/openwave-studio/opendj">openDJ</a>'s controller code; the Denon DN-X1700 mapping is OpenCrate's own. What works depends on the mapping: transport, cues, loops, tempo, jog wheels, mixer controls and browsing do; effects, samplers and decks C and D don't yet.</p>
        <p><strong>Not listed?</strong> Any device that sends MIDI can be set up with MIDI learn: pick an action, then press or turn the control.</p>
      </div>
    </div>
  </section>
</main>

"""
    (SITE / "controllers.html").write_text(head + page + foot)
    print(f"{total} devices, {len(brands)} brands")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv[1:])
