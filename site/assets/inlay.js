(() => {
  const DL_BASE = "https://dl.amazingboom.app/inlay";
  const GH_LATEST_API = "https://api.github.com/repos/boomytc/Inlay/releases/latest";
  const GH_RELEASES_PAGE = "https://github.com/boomytc/Inlay/releases";
  const LATEST = GH_RELEASES_PAGE + "/latest";

  const APPCAST_FEEDS = [
    "appcast-macos-arm64.xml",
    "appcast-macos-x86_64.xml",
    "appcast-windows.xml",
    "appcast-linux.xml",
  ];

  function buildCatalog(version) {
    return [
      { id: "macos-arm64", os: "macos", arch: "arm64", filename: `Inlay-${version}-macos-arm64.dmg` },
      { id: "macos-x64", os: "macos", arch: "x64", filename: `Inlay-${version}-macos-x64.dmg` },
      { id: "win-x64-setup", os: "windows", arch: "x64", filename: `Inlay-${version}-windows-x64-setup.exe` },
      { id: "linux-x64-appimage", os: "linux", arch: "x64", filename: `Inlay-${version}-linux-x64.AppImage` },
      { id: "linux-x64-deb", os: "linux", arch: "x64", filename: `Inlay-${version}-linux-x64.deb` },
    ];
  }

  function formatBytes(bytes) {
    const n = Number(bytes);
    if (!Number.isFinite(n) || n <= 0) return "";
    const mib = n / (1024 * 1024);
    return `${mib.toFixed(1)} MB`;
  }

  function parseAppcast(xmlText) {
    const doc = new DOMParser().parseFromString(xmlText, "application/xml");
    const items = Array.from(doc.querySelectorAll("channel > item"));
    const entries = [];
    let feedVersion = "";
    for (const item of items) {
      const ver =
        item.getElementsByTagName("sparkle:shortVersionString")[0]?.textContent?.trim() ||
        item.querySelector("title")?.textContent?.trim() ||
        "";
      if (!feedVersion && ver) feedVersion = ver;
      const enc = item.querySelector("enclosure");
      if (!enc) continue;
      const url = enc.getAttribute("url") || "";
      const length = enc.getAttribute("length") || "";
      if (!url) continue;
      const name = decodeURIComponent(url.split("/").pop() || "");
      entries.push({ name, url, size: formatBytes(length) });
    }
    return { version: feedVersion, entries };
  }

  function appendInlineMarkdown(parent, text) {
    const tokenRe = /(\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)|`([^`]+)`|\*\*([^*]+)\*\*)/g;
    let last = 0;
    let match;
    while ((match = tokenRe.exec(text)) !== null) {
      if (match.index > last) {
        parent.appendChild(document.createTextNode(text.slice(last, match.index)));
      }
      if (match[2] && match[3]) {
        const a = document.createElement("a");
        a.href = match[3];
        a.target = "_blank";
        a.rel = "noopener";
        a.textContent = match[2];
        parent.appendChild(a);
      } else if (match[4]) {
        const code = document.createElement("code");
        code.textContent = match[4];
        parent.appendChild(code);
      } else if (match[5]) {
        const strong = document.createElement("strong");
        strong.textContent = match[5];
        parent.appendChild(strong);
      }
      last = tokenRe.lastIndex;
    }
    if (last < text.length) {
      parent.appendChild(document.createTextNode(text.slice(last)));
    }
  }

  let notesExpanded = false;

  function renderSafeMarkdown(container, markdown) {
    container.replaceChildren();
    const lines = markdown.replaceAll("\r\n", "\n").split("\n");
    const blocks = [];
    let currentSection = [];

    for (const rawLine of lines) {
      if (/^#{1,3}\s+/.test(rawLine.trim()) && currentSection.length > 0) {
        blocks.push(currentSection);
        currentSection = [rawLine];
      } else {
        currentSection.push(rawLine);
      }
    }
    if (currentSection.length > 0) blocks.push(currentSection);

    const visibleLimit = 3;
    const renderLines = (subset) => {
      let listEl = null;
      let listType = "";
      let paragraph = [];

      const flushParagraph = () => {
        if (paragraph.length === 0) return;
        const p = document.createElement("p");
        appendInlineMarkdown(p, paragraph.join(" "));
        container.appendChild(p);
        paragraph = [];
      };

      const flushList = () => {
        if (!listEl) return;
        container.appendChild(listEl);
        listEl = null;
        listType = "";
      };

      for (const rawLine of subset) {
        const line = rawLine.trim();
        if (!line) {
          flushParagraph();
          flushList();
          continue;
        }
        const headingMatch = /^(#{1,3})\s+(.+)$/.exec(line);
        if (headingMatch) {
          flushParagraph();
          flushList();
          const level = Math.min(headingMatch[1].length + 1, 4);
          const h = document.createElement(`h${level}`);
          appendInlineMarkdown(h, headingMatch[2]);
          container.appendChild(h);
          continue;
        }
        const bulletMatch = /^[-*]\s+(.+)$/.exec(line);
        if (bulletMatch) {
          flushParagraph();
          if (listType !== "ul") {
            flushList();
            listEl = document.createElement("ul");
            listType = "ul";
          }
          const li = document.createElement("li");
          appendInlineMarkdown(li, bulletMatch[1]);
          listEl.appendChild(li);
          continue;
        }
        const orderedMatch = /^\d+\.\s+(.+)$/.exec(line);
        if (orderedMatch) {
          flushParagraph();
          if (listType !== "ol") {
            flushList();
            listEl = document.createElement("ol");
            listType = "ol";
          }
          const li = document.createElement("li");
          appendInlineMarkdown(li, orderedMatch[1]);
          listEl.appendChild(li);
          continue;
        }
        flushList();
        paragraph.push(line);
      }
      flushParagraph();
      flushList();
    };

    const shownBlocks = notesExpanded ? blocks : blocks.slice(0, visibleLimit);
    for (const section of shownBlocks) {
      renderLines(section);
    }

    if (blocks.length > visibleLimit) {
      const wrap = document.createElement("div");
      wrap.className = "notes-collapse-wrap";
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn-ink";
      const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
      btn.textContent = notesExpanded
        ? zh
          ? "收起历史版本"
          : "Show fewer releases"
        : zh
          ? `展开全部 ${blocks.length} 个版本记录`
          : `Show all ${blocks.length} release entries`;
      btn.addEventListener("click", () => {
        notesExpanded = !notesExpanded;
        renderSafeMarkdown(container, markdown);
      });
      wrap.appendChild(btn);
      container.appendChild(wrap);
    }
  }

  const releaseState = {
    version: "",
    source: "baseline",
    assetsByName: new Map(),
    githubBody: "",
    notesByLang: new Map(),
    client: { os: "macos", arch: "arm64" },
  };

  function resolveAssetHref(filename) {
    const hit = releaseState.assetsByName.get(filename);
    if (hit?.url) return hit.url;
    if (releaseState.source === "cdn") {
      return `${DL_BASE}/stable/${encodeURIComponent(filename)}`;
    }
    return LATEST;
  }

  function primaryDownloadForClient(client, version) {
    if (client.os === "macos") {
      const arch = client.arch === "x64" ? "x64" : "arm64";
      return {
        id: arch === "x64" ? "macos-x64" : "macos-arm64",
        filename: `Inlay-${version}-macos-${arch}.dmg`,
        zhLabel: `下载 Inlay macOS (${arch === "arm64" ? "Apple Silicon" : "Intel"})`,
        enLabel: `Download Inlay for macOS (${arch === "arm64" ? "Apple Silicon" : "Intel"})`,
      };
    }
    if (client.os === "windows") {
      return {
        id: "win-x64-setup",
        filename: `Inlay-${version}-windows-x64-setup.exe`,
        zhLabel: "下载 Inlay Windows (x64)",
        enLabel: "Download Inlay for Windows (x64)",
      };
    }
    return {
      id: "linux-x64-appimage",
      filename: `Inlay-${version}-linux-x64.AppImage`,
      zhLabel: "下载 Inlay Linux (x86_64 AppImage)",
      enLabel: "Download Inlay for Linux (x86_64 AppImage)",
    };
  }

  function applyReleaseUI() {
    const lang = window.AmazingBoomSite.currentLang();
    const ver = releaseState.version;
    if (!ver) {
      for (const el of document.querySelectorAll("[data-copy-asset]")) el.dataset.copyUrl = LATEST;
      return;
    }
    const primary = primaryDownloadForClient(releaseState.client, ver);

    for (const el of document.querySelectorAll("[data-inlay-version]")) {
      el.textContent = `v${ver}`;
    }

    const statusEl = document.querySelector("[data-dl-status]");
    if (statusEl) {
      if (releaseState.source === "cdn") {
        statusEl.textContent =
          lang === "zh-cn" ? `v${ver} · dl.amazingboom.app` : `v${ver} via dl.amazingboom.app`;
      } else if (releaseState.source === "github") {
        statusEl.textContent =
          lang === "zh-cn" ? `v${ver} · GitHub Releases` : `v${ver} via GitHub Releases`;
      } else {
        statusEl.textContent = `v${ver}`;
      }
    }

    const heroBtn = document.querySelector("[data-hero-download]");
    if (heroBtn) {
      const textSpan = heroBtn.querySelector("[data-hero-dl-label]") || heroBtn;
      textSpan.textContent = lang === "zh-cn" ? primary.zhLabel : primary.enLabel;
      heroBtn.setAttribute("href", resolveAssetHref(primary.filename));
    }

    const catalog = buildCatalog(ver);
    const verification = document.querySelector("[data-deb-verification]");
    if (verification) {
      const version = /^(\d+)\.(\d+)\.(\d+)$/.exec(ver);
      const signed = version && (+version[1] > 0 || +version[2] > 0 || +version[3] >= 42);
      verification.hidden = !signed;
      if (signed) {
        const deb = catalog.find((item) => item.id === "linux-x64-deb");
        verification.querySelector("[data-deb-signature]").href = DL_BASE + "/stable/" + deb.filename + ".sig";
        const guide = lang === "zh-cn" ? "README.md#debian-安装包验签" : "README.en.md#verify-debian-downloads";
        verification.querySelector("[data-deb-guide]").href = "https://github.com/boomytc/Inlay/blob/v" + ver + "/" + guide;
      }
    }
    for (const item of catalog) {
      const row = document.querySelector(`[data-asset-id="${item.id}"]`);
      if (!row) continue;
      const nameEl = row.querySelector("[data-asset-filename]");
      const sizeEl = row.querySelector("[data-asset-size]");
      const linkEl = row.querySelector("[data-asset-link]");
      const copyBtn = row.querySelector("[data-copy-asset]");
      const resolved = releaseState.assetsByName.get(item.filename);
      const href = resolveAssetHref(item.filename);

      row.dataset.recommended = String(item.id === primary.id);
      if (nameEl) nameEl.textContent = item.filename;
      if (sizeEl) sizeEl.textContent = resolved?.size ? resolved.size : "";
      if (linkEl) linkEl.setAttribute("href", href);
      if (copyBtn) copyBtn.dataset.copyUrl = href;
    }
  }

  async function refreshReleases() {
    let loadedCdn = false;
    try {
      const results = await Promise.allSettled(
        APPCAST_FEEDS.map(async (feed) => {
          const res = await fetch(`${DL_BASE}/stable/${feed}`, { mode: "cors" });
          if (!res.ok) throw new Error(`HTTP ${res.status}`);
          return parseAppcast(await res.text());
        })
      );
      const valid = results.filter((r) => r.status === "fulfilled" && r.value.entries.length > 0);
      // During cache rollover, avoid mixing signatures and installers from different releases.
      if (valid.length === APPCAST_FEEDS.length && valid.every((r) => r.value.version && r.value.version === valid[0].value.version)) {
        loadedCdn = true;
        releaseState.source = "cdn";
        for (const r of valid) {
          if (r.value.version) releaseState.version = r.value.version;
          for (const entry of r.value.entries) {
            releaseState.assetsByName.set(entry.name, entry);
          }
        }
      }
    } catch {
      loadedCdn = false;
    }

    if (!loadedCdn) {
      try {
        const res = await fetch(GH_LATEST_API, {
          headers: { Accept: "application/vnd.github+json" },
        });
        if (res.ok) {
          const data = await res.json();
          const ver = String(data.tag_name || "").replace(/^v/, "");
          if (ver) {
            releaseState.version = ver;
            releaseState.source = "github";
          }
          if (data.body) {
            releaseState.githubBody = String(data.body);
          }
          for (const asset of data.assets || []) {
            releaseState.assetsByName.set(asset.name, {
              name: asset.name,
              url: asset.browser_download_url,
              size: formatBytes(asset.size),
            });
          }
        }
      } catch {
        // Keep the latest release link available offline.
      }
    }

    applyReleaseUI();
    await loadNotes(window.AmazingBoomSite.currentLang());
  }

  async function loadNotes(lang) {
    const container = document.querySelector("[data-notes-content]");
    if (!container) return;

    const noteLang = lang === "zh-cn" ? "zh-cn" : "en";
    if (!releaseState.notesByLang.has(noteLang)) {
      try {
        const res = await fetch(`${DL_BASE}/notes/${noteLang}.md`, { mode: "cors" });
        if (res.ok) {
          const text = (await res.text()).trim();
          if (text) releaseState.notesByLang.set(noteLang, text);
        }
      } catch {
        // Fall through to GitHub release body or fallback note.
      }
    }

    const md = releaseState.notesByLang.get(noteLang) || releaseState.githubBody;
    if (md) {
      renderSafeMarkdown(container, md);
      return;
    }

    const fallback =
      noteLang === "zh-cn"
        ? `### ${releaseState.version ? "v" + releaseState.version : "Inlay"}\n\n- 已支持 macOS、Windows 与 Linux 的多架构原生构建与自动更新签名。\n- 完整发布记录可前往 [GitHub Releases](${GH_RELEASES_PAGE}) 查看。`
        : `### ${releaseState.version ? "v" + releaseState.version : "Inlay"}\n\n- Native builds and signed update channels across macOS, Windows, and Linux.\n- View full release artifacts on [GitHub Releases](${GH_RELEASES_PAGE}).`;
    renderSafeMarkdown(container, fallback);
  }

  /* Workbench live theme segmented control + interactive file tree + Vim + LSP + Hunks + Command blocks */
  const WB_THEMES = {
    paper: { zh: "Inlay 宣纸", en: "Inlay Paper" },
    day: { zh: "Inlay 晴昼", en: "Inlay Day" },
    night: { zh: "Inlay 夜航", en: "Inlay Night" },
    slate: { zh: "Inlay 远山", en: "Inlay Slate" },
  };
  let activeWbTheme = "paper";

  function wbThemeLabel(themeId) {
    const entry = WB_THEMES[themeId] || WB_THEMES.paper;
    return window.AmazingBoomSite.currentLang() === "zh-cn" ? entry.zh : entry.en;
  }

  function setWorkbenchTheme(themeId, notify) {
    const shell = document.querySelector(".workbench-shell");
    if (!shell || !WB_THEMES[themeId]) return;
    const prev = activeWbTheme;
    activeWbTheme = themeId;
    shell.setAttribute("data-wb-theme", themeId);

    const labelEl = document.querySelector("[data-wb-theme-status]");
    if (labelEl) labelEl.textContent = wbThemeLabel(themeId);

    const seg = shell.querySelector("[data-segmented]");
    for (const btn of shell.querySelectorAll("[data-wb-theme-choice]")) {
      const checked = btn.dataset.wbThemeChoice === themeId;
      btn.setAttribute("aria-checked", String(checked));
      btn.tabIndex = checked ? 0 : -1;
    }
    if (seg) window.AmazingBoomSite?.syncSegmentedThumb?.(seg);

    if (notify && prev !== themeId) {
      const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
      window.AmazingBoomSite.toast?.(
        zh
          ? `工作台已切换至「${wbThemeLabel(themeId)}」配色`
          : `Workbench theme: ${wbThemeLabel(themeId)}`,
        {
          actionLabel: zh ? "撤销" : "Undo",
          onAction: () => setWorkbenchTheme(prev, false),
        }
      );
    }
  }

  function initWorkbenchEnhancements() {
    const shell = document.querySelector(".workbench-shell");
    if (!shell) return;

    // Initialize default workbench theme matching page appearance
    const isDark =
      document.documentElement.getAttribute("data-theme") === "dark" ||
      (!document.documentElement.getAttribute("data-theme") &&
        window.matchMedia?.("(prefers-color-scheme: dark)").matches);
    setWorkbenchTheme(isDark ? "night" : "paper", false);

    // Keep workbench theme harmonized when visitor switches page light/dark paper
    document.addEventListener("ab:themechange", (event) => {
      const mode = event.detail?.mode;
      const darkNow =
        mode === "dark" ||
        (mode === "auto" && window.matchMedia?.("(prefers-color-scheme: dark)").matches);
      if (darkNow && (activeWbTheme === "paper" || activeWbTheme === "day")) {
        setWorkbenchTheme(activeWbTheme === "day" ? "slate" : "night", false);
      } else if (!darkNow && (activeWbTheme === "night" || activeWbTheme === "slate")) {
        setWorkbenchTheme(activeWbTheme === "slate" ? "day" : "paper", false);
      }
    });

    shell.addEventListener(
      "pointermove",
      (event) => {
        const rect = shell.getBoundingClientRect();
        shell.style.setProperty("--mx", `${event.clientX - rect.left}px`);
        shell.style.setProperty("--my", `${event.clientY - rect.top}px`);
      },
      { passive: true }
    );

    for (const btn of shell.querySelectorAll("[data-wb-theme-choice]")) {
      btn.addEventListener("click", () => {
        setWorkbenchTheme(btn.dataset.wbThemeChoice, true);
      });
    }

    // Clickable workspace file tree synced with tabs & status bar
    const fileButtons = Array.from(shell.querySelectorAll("[data-tree-file]"));
    const cursorEl = shell.querySelector("[data-wb-cursor]");
    const lspEl = shell.querySelector("[data-wb-lsp]");

    function selectTreeFile(targetKey) {
      for (const btn of fileButtons) {
        const active = btn.dataset.treeFile === targetKey;
        btn.setAttribute("aria-current", active ? "true" : "false");
      }
      const match = fileButtons.find((b) => b.dataset.treeFile === targetKey);
      if (!match) return;
      if (cursorEl && match.dataset.cursor) cursorEl.textContent = match.dataset.cursor;
      if (lspEl && match.dataset.lsp) lspEl.textContent = match.dataset.lsp;
      if (match.dataset.targetTab && typeof shell.__selectTabByKey === "function") {
        shell.__selectTabByKey(match.dataset.targetTab);
      }
      if (match.dataset.wbThemeAuto) {
        setWorkbenchTheme(match.dataset.wbThemeAuto, false);
      }
    }

    for (const btn of fileButtons) {
      btn.addEventListener("click", () => selectTreeFile(btn.dataset.treeFile));
    }

    // Keep workbench theme harmonized when visitor switches page light/dark paper
    document.addEventListener("ab:themechange", (event) => {
      const mode = event.detail?.mode;
      const darkNow =
        mode === "dark" ||
        (mode === "auto" && window.matchMedia?.("(prefers-color-scheme: dark)").matches);
      if (darkNow && (activeWbTheme === "paper" || activeWbTheme === "day")) {
        setWorkbenchTheme(activeWbTheme === "day" ? "slate" : "night", false);
      } else if (!darkNow && (activeWbTheme === "night" || activeWbTheme === "slate")) {
        setWorkbenchTheme(activeWbTheme === "slate" ? "day" : "paper", false);
      }
    });

    shell.addEventListener("ab:tabchange", (event) => {
      const key = event.detail?.key;
      const fileMap = { code: "release_notes.rs", markdown: "markdown.rs", git: "updates.rs" };
      const target = fileMap[key];
      if (!target) return;
      for (const btn of fileButtons) {
        btn.setAttribute("aria-current", btn.dataset.treeFile === target ? "true" : "false");
      }
      const match = fileButtons.find((b) => b.dataset.treeFile === target);
      if (match) {
        if (cursorEl && match.dataset.cursor) cursorEl.textContent = match.dataset.cursor;
        if (lspEl && match.dataset.lsp) lspEl.textContent = match.dataset.lsp;
      }
    });

    // Interactive Vim mode badge toggle
    const vimBtn = shell.querySelector("[data-vim-toggle]");
    if (vimBtn) {
      const modes = ["NORMAL", "INSERT", "VISUAL"];
      let idx = 0;
      vimBtn.addEventListener("click", () => {
        idx = (idx + 1) % modes.length;
        vimBtn.textContent = modes[idx];
      });
    }

    // Interactive LSP hover doc toggle (stays localized across language switches)
    const lspCard = shell.querySelector("[data-lsp-card]");
    const lspSig = shell.querySelector("[data-lsp-sig]");
    const lspDoc = shell.querySelector("[data-lsp-doc]");
    const lspSymbols = Array.from(shell.querySelectorAll("[data-lsp-symbol]"));
    let activeSym = lspSymbols[lspSymbols.length - 1] || null;

    const renderActiveLsp = () => {
      if (!activeSym || !lspCard || !lspSig || !lspDoc) return;
      lspSig.textContent = activeSym.dataset.lspSignature || "";
      lspDoc.textContent =
        window.AmazingBoomSite.currentLang() === "zh-cn"
          ? activeSym.dataset.lspDocZh || ""
          : activeSym.dataset.lspDocEn || "";
    };

    for (const sym of lspSymbols) {
      const showSym = () => {
        activeSym = sym;
        renderActiveLsp();
      };
      sym.addEventListener("click", showSym);
      sym.addEventListener("mouseenter", showSym);
    }
    renderActiveLsp();

    // Interactive Markdown Split / Focus toggle (stateful label synced on click & langchange)
    const mdSplit = shell.querySelector("[data-md-split]");
    const mdToggle = shell.querySelector("[data-md-view-toggle]");
    const syncMdToggle = () => {
      if (!mdSplit || !mdToggle) return;
      const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
      mdToggle.textContent =
        mdSplit.dataset.mdView === "preview"
          ? zh
            ? "恢复分栏对照"
            : "Show Split Source"
          : zh
            ? "专注阅读视图"
            : "Focus Preview";
    };
    if (mdSplit && mdToggle) {
      mdToggle.addEventListener("click", () => {
        mdSplit.dataset.mdView = mdSplit.dataset.mdView === "preview" ? "split" : "preview";
        syncMdToggle();
      });
      syncMdToggle();
    }

    document.addEventListener("ab:langchange", () => {
      const labelEl = document.querySelector("[data-wb-theme-status]");
      if (labelEl) labelEl.textContent = wbThemeLabel(activeWbTheme);
      renderActiveLsp();
      syncMdToggle();
    });

    // Interactive Git Hunk Stage checkbox
    const hunkCheck = shell.querySelector("[data-hunk-stage]");
    const hunkState = shell.querySelector("[data-hunk-state]");
    if (hunkCheck && hunkState) {
      const syncHunk = () => {
        const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
        hunkState.textContent = hunkCheck.checked
          ? zh
            ? "已暂存 1 个变更块 (+1 -1)"
            : "1 hunk staged (+1 -1)"
          : zh
            ? "工作区未暂存 (+1 -1)"
            : "Unstaged working tree (+1 -1)";
      };
      hunkCheck.addEventListener("change", syncHunk);
      document.addEventListener("ab:langchange", syncHunk);
      syncHunk();
    }

    // Interactive collapsible PTY command blocks
    for (const block of shell.querySelectorAll("[data-term-block]")) {
      const head = block.querySelector(".term-block-head");
      const foldLabel = block.querySelector("[data-term-fold]");
      if (!head) continue;
      head.addEventListener("click", () => {
        const collapsed = block.dataset.collapsed === "true";
        block.dataset.collapsed = collapsed ? "false" : "true";
        head.setAttribute("aria-expanded", collapsed ? "true" : "false");
        if (foldLabel) foldLabel.textContent = collapsed ? "▾" : "▸";
      });
    }
  }

  /* Draggable Light <-> Dark Comparison Curtain + Native Lightbox <dialog> */
  function initGalleryComparison() {
    const gallery = document.querySelector(".gallery-stage");
    if (!gallery) return;

    const stages = Array.from(gallery.querySelectorAll("[data-compare-stage]"));
    const modeSeg = gallery.querySelector("[data-gallery-mode]");
    let currentGalMode = "split";

    function syncModeRadios(mode) {
      currentGalMode = mode;
      if (!modeSeg) return;
      for (const opt of modeSeg.querySelectorAll('[role="radio"]')) {
        const checked = opt.dataset.galMode === mode;
        opt.setAttribute("aria-checked", String(checked));
        opt.tabIndex = checked ? 0 : -1;
      }
      window.AmazingBoomSite?.syncSegmentedThumb?.(modeSeg);
    }

    function setSplitOnStage(stage, pct, syncMode = false) {
      const clamped = Math.min(100, Math.max(0, pct));
      stage.style.setProperty("--split", `${clamped.toFixed(1)}%`);
      const knob = stage.querySelector(".compare-knob");
      if (knob) knob.setAttribute("aria-valuenow", String(Math.round(clamped)));
      if (syncMode) {
        const inferred = clamped >= 97 ? "light" : clamped <= 3 ? "dark" : "split";
        if (inferred !== currentGalMode) syncModeRadios(inferred);
      }
    }

    function applyMode(mode) {
      const map = { light: 100, split: 52, dark: 0 };
      const target = map[mode] ?? 52;
      for (const stage of stages) {
        setSplitOnStage(stage, target, false);
      }
      syncModeRadios(mode);
    }

    if (modeSeg) {
      for (const opt of modeSeg.querySelectorAll('[role="radio"]')) {
        opt.addEventListener("click", () => applyMode(opt.dataset.galMode));
      }
    }

    for (const stage of stages) {
      let dragging = false;
      const updateFromClientX = (clientX) => {
        const rect = stage.getBoundingClientRect();
        const pct = ((clientX - rect.left) / Math.max(1, rect.width)) * 100;
        setSplitOnStage(stage, pct, true);
      };

      stage.addEventListener("pointerdown", (event) => {
        if (event.button !== 0 && event.pointerType === "mouse") return;
        dragging = true;
        stage.setPointerCapture?.(event.pointerId);
        updateFromClientX(event.clientX);
      });

      stage.addEventListener("pointermove", (event) => {
        if (!dragging) return;
        updateFromClientX(event.clientX);
      });

      const stop = () => {
        dragging = false;
      };
      stage.addEventListener("pointerup", stop);
      stage.addEventListener("pointercancel", stop);
      stage.addEventListener("dblclick", () => setSplitOnStage(stage, 52, true));

      const knob = stage.querySelector(".compare-knob");
      if (knob) {
        knob.addEventListener("keydown", (event) => {
          const cur = Number(knob.getAttribute("aria-valuenow") || "52");
          if (event.key === "ArrowLeft") {
            event.preventDefault();
            setSplitOnStage(stage, cur - 6, true);
          } else if (event.key === "ArrowRight") {
            event.preventDefault();
            setSplitOnStage(stage, cur + 6, true);
          } else if (event.key === "Home") {
            event.preventDefault();
            setSplitOnStage(stage, 0, true);
          } else if (event.key === "End") {
            event.preventDefault();
            setSplitOnStage(stage, 100, true);
          }
        });
      }
    }

    // Native top-layer Lightbox dialog with live Light / Dark switcher
    const lightbox = document.createElement("dialog");
    lightbox.className = "lightbox-dialog";
    lightbox.setAttribute("aria-label", "Screenshot preview");
    window.AmazingBoomSite?.attachDialogBehavior?.(lightbox);

    const bar = document.createElement("div");
    bar.className = "lightbox-bar";
    const cap = document.createElement("span");
    const barActions = document.createElement("div");
    barActions.className = "lightbox-bar-actions";

    const modeToggle = document.createElement("button");
    modeToggle.type = "button";
    modeToggle.className = "ctrl-btn";

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "cmd-close-btn";
    closeBtn.textContent = "Esc";
    closeBtn.addEventListener("click", () => window.AmazingBoomSite?.closeTopLayer?.(lightbox));

    barActions.append(modeToggle, closeBtn);
    bar.append(cap, barActions);

    const media = document.createElement("div");
    media.className = "lightbox-media";
    let lightboxImg = null;
    let lightboxState = { lightSrc: "", darkSrc: "", isDark: false };

    function renderLightboxState() {
      const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
      if (lightboxImg) {
        lightboxImg.src =
          (lightboxState.isDark ? lightboxState.darkSrc : lightboxState.lightSrc) ||
          lightboxState.lightSrc ||
          "";
      }
      modeToggle.textContent = lightboxState.isDark
        ? zh
          ? "切至浅色实景"
          : "Switch to Light"
        : zh
          ? "切至深色实景"
          : "Switch to Dark";
    }

    modeToggle.addEventListener("click", () => {
      lightboxState.isDark = !lightboxState.isDark;
      renderLightboxState();
    });

    lightbox.append(bar, media);
    document.body.appendChild(lightbox);

    for (const btn of gallery.querySelectorAll("[data-lightbox-open]")) {
      btn.addEventListener("click", () => {
        const panel = btn.closest("[role='tabpanel']");
        if (!panel) return;
        const pageDark =
          document.documentElement.getAttribute("data-theme") === "dark" ||
          (!document.documentElement.getAttribute("data-theme") &&
            window.matchMedia?.("(prefers-color-scheme: dark)").matches);
        lightboxState = {
          lightSrc: panel.querySelector("[data-shot-light]")?.getAttribute("src") || "",
          darkSrc: panel.querySelector("[data-shot-dark]")?.getAttribute("src") || "",
          isDark:
            currentGalMode === "dark" ? true : currentGalMode === "light" ? false : Boolean(pageDark),
        };
        if (!lightboxImg) {
          lightboxImg = document.createElement("img");
          media.appendChild(lightboxImg);
        }
        lightboxImg.alt = panel.querySelector(".shot-caption")?.textContent || "Inlay screenshot";
        cap.textContent = panel.querySelector(".shot-caption")?.textContent || "";
        renderLightboxState();
        lightbox.showModal();
      });
    }

    applyMode("split");
  }

  /* Copy direct installer URL with clipboard -> checkmark SVG morph & localized labels */
  function initCopyButtons() {
    const buttons = Array.from(document.querySelectorAll("[data-copy-asset]"));
    const syncCopyA11y = () => {
      const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
      const label = zh ? "复制安装包直链" : "Copy direct download URL";
      for (const btn of buttons) {
        btn.setAttribute("aria-label", label);
        btn.setAttribute("title", label);
      }
    };
    syncCopyA11y();
    document.addEventListener("ab:langchange", syncCopyA11y);

    for (const btn of buttons) {
      btn.addEventListener("click", async () => {
        const url =
          btn.dataset.copyUrl ||
          btn.closest("[data-asset-id]")?.querySelector("[data-asset-link]")?.getAttribute("href") ||
          "";
        if (!url) return;
        try {
          await navigator.clipboard.writeText(url);
        } catch {
          const tmp = document.createElement("input");
          tmp.value = url;
          document.body.appendChild(tmp);
          tmp.select();
          document.execCommand("copy");
          tmp.remove();
        }
        btn.dataset.copied = "true";
        const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
        window.AmazingBoomSite.toast?.(
          zh ? "已复制安装包直链，可直接用终端下载" : "Copied direct installer URL to clipboard"
        );
        setTimeout(() => {
          btn.dataset.copied = "false";
        }, 1800);
      });
    }
  }

  window.__PAGE_COMMANDS = (zh) => {
    const wbTabs = document.querySelector(".workbench-shell");
    const dlTabs = document.querySelector("[data-download-tabs]");
    const dlGroup = zh ? "下载安装" : "Downloads";
    const wbGroup = zh ? "工作台交互预览" : "Workbench Preview";
    const navGroup = zh ? "页面章节" : "Sections";
    return [
      {
        group: dlGroup,
        label: zh ? "下载 Inlay（自动匹配当前系统）" : "Download Inlay for this OS",
        sub: releaseState.version ? `v${releaseState.version}` : "GitHub Releases",
        run: () => document.querySelector("[data-hero-download]")?.click(),
      },
      {
        group: dlGroup,
        label: zh ? "切换到 macOS 安装包" : "Show macOS Installers",
        sub: "DMG",
        run: () => {
          dlTabs?.__selectTabByKey?.("macos");
          document.querySelector("#downloads")?.scrollIntoView();
        },
      },
      {
        group: dlGroup,
        label: zh ? "切换到 Windows 安装包" : "Show Windows Installer",
        sub: "EXE",
        run: () => {
          dlTabs?.__selectTabByKey?.("windows");
          document.querySelector("#downloads")?.scrollIntoView();
        },
      },
      {
        group: dlGroup,
        label: zh ? "切换到 Linux 安装包" : "Show Linux Packages",
        sub: "AppImage / deb",
        run: () => {
          dlTabs?.__selectTabByKey?.("linux");
          document.querySelector("#downloads")?.scrollIntoView();
        },
      },
      {
        group: wbGroup,
        label: zh ? "预览：代码与 LSP 智能提示" : "Preview: Code & LSP",
        sub: "Workbench",
        run: () => wbTabs?.__selectTabByKey?.("code"),
      },
      {
        group: wbGroup,
        label: zh ? "预览：Markdown 分栏与数学排版" : "Preview: Markdown & Typeset",
        sub: "Workbench",
        run: () => wbTabs?.__selectTabByKey?.("markdown"),
      },
      {
        group: wbGroup,
        label: zh ? "预览：Git 变更块与分块终端" : "Preview: Git & Terminal",
        sub: "Workbench",
        run: () => wbTabs?.__selectTabByKey?.("git"),
      },
      {
        group: wbGroup,
        label: zh ? "工作台配色：Inlay 宣纸" : "Workbench Theme: Xuan Paper",
        sub: "Light",
        run: () => setWorkbenchTheme("paper", true),
      },
      {
        group: wbGroup,
        label: zh ? "工作台配色：Inlay 夜航" : "Workbench Theme: Nightfall",
        sub: "Dark",
        run: () => setWorkbenchTheme("night", true),
      },
      {
        group: navGroup,
        label: zh ? "查看核心能力与实机对比" : "Jump to Features & Showcase",
        sub: "#features",
        run: () => document.querySelector("#features")?.scrollIntoView(),
      },
      {
        group: navGroup,
        label: zh ? "查看更新日志" : "Read Release Notes",
        sub: "#changelog",
        run: () => document.querySelector("#changelog")?.scrollIntoView(),
      },
    ];
  };

  document.addEventListener("DOMContentLoaded", async () => {
    initWorkbenchEnhancements();
    initGalleryComparison();
    initCopyButtons();

    releaseState.client = await window.AmazingBoomSite.detectClientTarget();

    const dlTabs = document.querySelector("[data-download-tabs]");
    if (dlTabs && typeof dlTabs.__selectTabByKey === "function") {
      dlTabs.__selectTabByKey(releaseState.client.os);
    }

    for (const link of document.querySelectorAll("[data-asset-link], [data-hero-download]")) {
      link.addEventListener("click", () => {
        if (!releaseState.version) return;
        const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
        window.AmazingBoomSite.toast?.(
          zh ? "正在准备下载签名安装包..." : "Starting signed installer download..."
        );
      });
    }

    applyReleaseUI();
    refreshReleases();
  });

  document.addEventListener("ab:langchange", (event) => {
    applyReleaseUI();
    loadNotes(event.detail.lang);
  });
})();
