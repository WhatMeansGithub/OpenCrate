// OpenCrate website: menu, feature tabs, year, and the download buttons.
//
// Download buttons: the visitor's system is detected (Windows / Apple Silicon
// Mac / Intel Mac / other), and the newest OpenCrate release on GitHub is
// asked for its installer files. A system only gets a direct link when the
// newest release has a file for it; older builds are never offered silently.
// If GitHub can't be reached, buttons fall back to the releases page.

(() => {
  const REPO = "WhatMeansGithub/OpenCrate-releases";
  const RELEASES_PAGE = `https://github.com/${REPO}/releases`;
  const CACHE_KEY = "oc-release-v1";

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
    if (/Linux|CrOS/i.test(ua)) return { os: "linux" };
    return { os: "other" };
  }

  /* ---------- Latest release ---------- */
  const PATTERNS = {
    arm: /_aarch64\.dmg$/i,
    intel: /_x64\.dmg$/i,
    windows: /_x64-setup\.exe$|_x64_.*\.msi$/i,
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
    const rel = list.find((r) => !r.draft && /^v\d+\.\d+\.\d+/.test(r.tag_name) && r.assets.some((a) => /\.(dmg|exe|msi)$/i.test(a.name)));
    if (!rel) throw new Error("no release");
    const files = {};
    for (const [key, re] of Object.entries(PATTERNS)) {
      const a = rel.assets.find((x) => re.test(x.name));
      if (a) files[key] = { url: a.browser_download_url, name: a.name, size: a.size };
    }
    const data = {
      version: rel.tag_name.replace(/^v/, ""),
      date: rel.published_at,
      page: rel.html_url,
      files,
    };
    try { sessionStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), data })); } catch { /* ignore */ }
    return data;
  }

  const LABEL = { arm: "Mac (Apple Silicon)", intel: "Mac (Intel)", windows: "Windows" };
  const mb = (n) => `${Math.round(n / 1048576)} MB`;
  const fmtDate = (s) => new Date(s).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" });

  function keyFor(sys) {
    if (sys.os === "windows") return "windows";
    if (sys.os === "mac") return sys.arch;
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
      if (key && label) label.textContent = `Download for ${sys.os === "mac" ? "Mac" : "Windows"}`;
    });
    cards.forEach((c) => c.classList.toggle("rec", c.dataset.dlCard === key));

    let rel = null;
    try { rel = await latestRelease(); } catch { /* fall back to links already in the HTML */ }

    versionEls.forEach((el) => { if (rel) el.textContent = rel.version; });

    smart.forEach((btn) => {
      const label = btn.querySelector("[data-label]");
      const file = rel && key ? rel.files[key] : null;
      if (file) {
        btn.href = file.url;
        if (label) label.textContent = `Download for ${sys.os === "mac" ? "Mac" : "Windows"}`;
      } else if (key && rel) {
        // Detected system has no build in the newest release.
        // Detected system has no build in the newest release: the hint below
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
      if (sys.os === "mobile") el.textContent = "OpenCrate is a desktop app for Mac and Windows. Open this page on your computer to download it.";
      else if (sys.os === "linux" || sys.os === "other") el.textContent = "OpenCrate is made for Mac and Windows. There's no Linux version yet.";
      else if (file) {
        el.innerHTML = `Version ${rel.version} for ${LABEL[key]} · ${mb(file.size)}`;
        if (sys.os === "mac") {
          const other = sys.arch === "arm" ? "intel" : "arm";
          const a = document.createElement("a");
          a.href = "download.html";
          a.textContent = other === "intel" ? "Intel Mac?" : "Apple Silicon Mac?";
          el.append(" · ", a);
        }
      } else if (key && rel) el.innerHTML = `There's no ${LABEL[key]} build of version ${rel.version} yet. <a href="download.html">See all downloads</a>`;
    });

    cards.forEach((card) => {
      const k = card.dataset.dlCard;
      const btn = card.querySelector(".btn");
      const fileEl = card.querySelector(".file");
      const file = rel?.files[k];
      if (file) {
        btn.href = file.url;
        btn.removeAttribute("aria-disabled");
        btn.querySelector("[data-label]").textContent = `Download ${file.name.endsWith(".exe") ? ".exe" : ".dmg"}`;
        if (fileEl) fileEl.textContent = `${file.name} · ${mb(file.size)}`;
      } else if (rel) {
        btn.href = RELEASES_PAGE;
        btn.setAttribute("aria-disabled", "true");
        btn.querySelector("[data-label]").textContent = "Coming soon";
        if (fileEl) fileEl.textContent = `Not in version ${rel.version} yet`;
      } else {
        btn.href = RELEASES_PAGE;
        if (fileEl) fileEl.textContent = "Pick the file on GitHub";
      }
    });

    document.querySelectorAll("[data-release-date]").forEach((el) => { if (rel) el.textContent = fmtDate(rel.date); });
    document.querySelectorAll("[data-release-page]").forEach((el) => { if (rel) el.href = rel.page; });
  }

  init();
})();
