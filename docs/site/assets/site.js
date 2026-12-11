// OpenCrate website: menu, feature tabs, year, and the download buttons.
//
// Download buttons: the visitor's system is detected (Windows / Apple Silicon
// Mac / Intel Mac / Linux / other), and OpenCrate's releases on GitHub are
// asked for installer files. Each system gets the newest release that has a
// file for it; if that isn't the newest version, the page says so.
// If GitHub can't be reached, buttons fall back to the releases page.

(() => {
  const REPO = "WhatMeansGithub/OpenCrate-releases";
  const RELEASES_PAGE = `https://github.com/${REPO}/releases`;
  const CACHE_KEY = "oc-release-v2";

  /* ---------- Small page helpers ---------- */
  const menuBtn = document.querySelector(".menu-btn");
  const nav = document.querySelector(".nav");
  if (menuBtn && nav) {
    menuBtn.addEventListener("click", () => {
      const open = nav.classList.toggle("open");
      menuBtn.setAttribute("aria-expanded", String(open));
    });
    nav.addEventListener("click", (e) => {
      if (e.target.closest("a")) { nav.classList.remove("open"); menuBtn.setAttribute("aria-expanded", "false"); }
    });
  }
  document.querySelectorAll("[data-year]").forEach((el) => (el.textContent = new Date().getFullYear()));

  // Feature switcher: tabs swap one text panel and one screenshot.
  document.querySelectorAll("[data-switcher]").forEach((root) => {
    const tabs = [...root.querySelectorAll('[role="tab"]')];
    const select = (tab, focus) => {
      tabs.forEach((t) => {
        const on = t === tab;
        t.setAttribute("aria-selected", String(on));
        t.tabIndex = on ? 0 : -1;
        const id = t.getAttribute("aria-controls");
        root.querySelector(`#${id}`).hidden = !on;
        root.querySelector(`[data-shot="${id}"]`)?.classList.toggle("on", on);
      });
      if (focus) tab.focus();
    };
    tabs.forEach((t, i) => {
      t.addEventListener("click", () => select(t));
      t.addEventListener("keydown", (e) => {
        const d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
        if (d) { e.preventDefault(); select(tabs[(i + d + tabs.length) % tabs.length], true); }
      });
    });
  });

  // Controller list: hide the devices (and brands) that don't match.
  const filter = document.querySelector("#ctl-filter");
  if (filter) {
    const plain = (s) => s.toLowerCase().replace(/[^a-z0-9]/g, "");
    filter.addEventListener("input", () => {
      const words = filter.value.split(/\s+/).map(plain).filter(Boolean);
      let any = false;
      document.querySelectorAll(".ctl-brand").forEach((group) => {
        let shown = false;
        group.querySelectorAll("li").forEach((li) => {
          const text = plain(`${group.dataset.brand} ${li.textContent}`);
          li.hidden = !words.every((w) => text.includes(w));
          shown ||= !li.hidden;
        });
        group.hidden = !shown;
        any ||= shown;
      });
      document.querySelector("#ctl-none").hidden = any;
    });
  }

  /* ---------- System detection ---------- */
  async function detectSystem() {
    const ua = navigator.userAgent;
    const platform = navigator.userAgentData?.platform || navigator.platform || "";
    const touch = navigator.maxTouchPoints > 1;
    if (/Android|iPhone|iPad|iPod/i.test(ua) || (/Mac/.test(platform) && touch)) return { os: "mobile" };
    if (/Win/i.test(platform) || /Windows/i.test(ua)) return { os: "windows" };
    if (/Mac/i.test(platform) || /Macintosh/i.test(ua)) {
      // Chrome and Edge can tell the chip; Safari and Firefox can't, so
      // assume Apple Silicon there (every Mac sold since 2023) and offer Intel.
      let arch = null;
      try {
        const v = await navigator.userAgentData?.getHighEntropyValues?.(["architecture"]);
        if (v?.architecture === "arm") arch = "arm";
        if (v?.architecture === "x86") arch = "intel";
      } catch { /* not available */ }
      if (!arch) {
        try {
          const gl = document.createElement("canvas").getContext("webgl");
          const ext = gl?.getExtension("WEBGL_debug_renderer_info");
          const renderer = ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : "";
          if (/Apple M\d/i.test(renderer)) arch = "arm";
          else if (/Intel|AMD|Radeon/i.test(renderer)) arch = "intel";
        } catch { /* ignore */ }
      }
      return { os: "mac", arch: arch || "arm", sure: !!arch };
    }
    if (/Linux/i.test(ua) && !/CrOS|aarch64|armv\d/i.test(`${ua} ${platform}`)) {
      return { os: "linux", fmt: /Fedora|Red Hat|SUSE/i.test(ua) ? "rpm" : "deb" };
    }
    return { os: "other" };
  }

  /* ---------- Latest release ---------- */
  const PATTERNS = {
    arm: /_aarch64\.dmg$/i,
    intel: /_x64\.dmg$/i,
    windows: /_x64-setup\.exe$|_x64_.*\.msi$/i,
    deb: /_amd64\.deb$/i,
    rpm: /\.x86_64\.rpm$/i,
  };

  async function latestRelease() {
    try {
      const cached = JSON.parse(sessionStorage.getItem(CACHE_KEY) || "null");
      if (cached && Date.now() - cached.at < 30 * 60 * 1000) return cached.data;
    } catch { /* ignore */ }
    const res = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=20`, {
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!res.ok) throw new Error(`GitHub ${res.status}`);
    const list = await res.json();
    // App releases are tagged v1.2.3-alpha; add-on modules have other tags.
    const apps = list.filter((r) => !r.draft && /^v\d+\.\d+\.\d+/.test(r.tag_name) && r.assets.some((a) => /\.(dmg|exe|msi|deb|rpm)$/i.test(a.name)));
    if (!apps.length) throw new Error("no release");
    const version = (r) => r.tag_name.replace(/^v/, "");
    const files = {};
    for (const [key, re] of Object.entries(PATTERNS)) {
      for (const rel of apps) {
        const a = rel.assets.find((x) => re.test(x.name));
        if (!a) continue;
        files[key] = { url: a.browser_download_url, name: a.name, size: a.size, version: version(rel) };
        break;
      }
    }
    const data = { version: version(apps[0]), date: apps[0].published_at, files };
    try { sessionStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), data })); } catch { /* ignore */ }
    return data;
  }

  const LABEL = { arm: "Mac (Apple Silicon)", intel: "Mac (Intel)", windows: "Windows", deb: "Linux (.deb)", rpm: "Linux (.rpm)" };
  const OS_NAME = { mac: "Mac", windows: "Windows", linux: "Linux" };
  const mb = (n) => `${Math.round(n / 1048576)} MB`;
  const fmtDate = (s) => new Date(s).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" });

  function keyFor(sys) {
    if (sys.os === "windows") return "windows";
    if (sys.os === "mac") return sys.arch;
    if (sys.os === "linux") return sys.fmt;
    return null;
  }

  /* ---------- Fill in the page ---------- */
  async function init() {
    const smart = document.querySelectorAll("[data-download]");
    const cards = document.querySelectorAll("[data-dl-card]");
    const versionEls = document.querySelectorAll("[data-version]");
    const hints = document.querySelectorAll("[data-dl-hint]");
    if (!smart.length && !cards.length && !versionEls.length) return;

    const sys = await detectSystem();
    const key = keyFor(sys);
    document.documentElement.dataset.os = sys.os;

    // Before the release is known, buttons already say the right system and
    // point at the download page / releases page.
    smart.forEach((btn) => {
      const label = btn.querySelector("[data-label]");
      if (key && label) label.textContent = `Download for ${OS_NAME[sys.os]}`;
    });
    cards.forEach((c) => c.classList.toggle("rec", c.dataset.dlCard === (sys.os === "linux" ? "linux" : key)));

    let rel = null;
    try { rel = await latestRelease(); } catch { /* fall back to links already in the HTML */ }

    versionEls.forEach((el) => { if (rel) el.textContent = rel.version; });

    smart.forEach((btn) => {
      const label = btn.querySelector("[data-label]");
      const file = rel && key ? rel.files[key] : null;
      if (file) {
        btn.href = file.url;
        if (label) label.textContent = `Download for ${OS_NAME[sys.os]}`;
      } else if (key && rel) {
        // No release has a build for the detected system: the hint below
        // the button says so; the button goes to the download page.
        btn.href = btn.dataset.fallback || "download.html";
        if (label) label.textContent = "See downloads";
      } else {
        btn.href = btn.dataset.fallback || "download.html";
        if (label && !key) label.textContent = "Download";
      }
    });

    hints.forEach((el) => {
      const file = rel && key ? rel.files[key] : null;
      if (sys.os === "mobile") el.textContent = "OpenCrate is a desktop app for Mac, Windows and Linux. Open this page on your computer to download it.";
      else if (sys.os === "other") el.textContent = "OpenCrate is made for Mac, Windows and 64-bit Linux.";
      else if (file) {
        el.innerHTML = `Version ${file.version} for ${LABEL[key]} · ${mb(file.size)}`;
        if (sys.os === "mac") {
          const other = sys.arch === "arm" ? "intel" : "arm";
          const a = document.createElement("a");
          a.href = "download.html";
          a.textContent = other === "intel" ? "Intel Mac?" : "Apple Silicon Mac?";
          el.append(" · ", a);
        }
      } else if (key && rel) el.innerHTML = `There's no ${LABEL[key]} build yet. <a href="download.html">See all downloads</a>`;
    });

    cards.forEach((card) => {
      const fileEl = card.querySelector(".file");
      const shown = [];
      card.querySelectorAll("[data-file]").forEach((btn) => {
        const k = btn.dataset.file;
        const label = btn.querySelector("[data-label]");
        const file = rel?.files[k];
        // On Linux, the package for this distribution is the main button.
        btn.classList.toggle("other", card.dataset.dlCard === "linux" && key !== null && sys.os === "linux" && k !== key);
        if (file) {
          btn.href = file.url;
          btn.removeAttribute("aria-disabled");
          label.textContent = `Download ${file.name.slice(file.name.lastIndexOf("."))}`;
          const older = file.version === rel.version ? "" : `Version ${file.version} · `;
          shown.push(`${older}${file.name} · ${mb(file.size)}`);
        } else {
          btn.href = RELEASES_PAGE;
          if (rel) {
            btn.setAttribute("aria-disabled", "true");
            label.textContent = "Coming soon";
          }
        }
      });
      if (fileEl) fileEl.textContent = shown.join("\n") || (rel ? "Not released yet" : "Pick the file on GitHub");
    });

    document.querySelectorAll("[data-release-date]").forEach((el) => { if (rel) el.textContent = fmtDate(rel.date); });
  }

  init();
})();
