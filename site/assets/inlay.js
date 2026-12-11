(() => {
  const DL_BASE = "https://dl.amazingboom.app/inlay";
  const GH_LATEST_API = "https://api.github.com/repos/boomytc/Inlay/releases/latest";
  const GH_RELEASES_PAGE = "https://github.com/boomytc/Inlay/releases";
  const FALLBACK_VERSION = "0.0.035";

  const APPCAST_FEEDS = [
    "appcast-macos-arm64.xml",
    "appcast-macos-x86_64.xml",
    "appcast-windows.xml",
    "appcast-windows-arm64.xml",
    "appcast-linux.xml",
    "appcast-linux-arm64.xml",
  ];

  function buildCatalog(version) {
    return [
      { id: "macos-arm64", os: "macos", filename: `Inlay-${version}-macos-arm64.dmg` },
      { id: "macos-x64", os: "macos", filename: `Inlay-${version}-macos-x64.dmg` },
      { id: "win-x64-setup", os: "windows", filename: `Inlay-${version}-windows-x64-setup.exe` },
      { id: "win-x64-msi", os: "windows", filename: `Inlay-${version}-windows-x64.msi` },
      { id: "win-x64-zip", os: "windows", filename: `Inlay-${version}-windows-x64-portable.zip` },
      { id: "win-arm64-setup", os: "windows", filename: `Inlay-${version}-windows-arm64-setup.exe` },
      { id: "win-arm64-msi", os: "windows", filename: `Inlay-${version}-windows-arm64.msi` },
      { id: "win-arm64-zip", os: "windows", filename: `Inlay-${version}-windows-arm64-portable.zip` },
      { id: "linux-x64-appimage", os: "linux", filename: `Inlay-${version}-linux-x64.AppImage` },
      { id: "linux-x64-deb", os: "linux", filename: `Inlay-${version}-linux-x64.deb` },
      { id: "linux-x64-rpm", os: "linux", filename: `Inlay-${version}-linux-x64.rpm` },
      { id: "linux-x64-arch", os: "linux", filename: `inlay-${version}-1-x86_64.pkg.tar.zst` },
      { id: "linux-arm64-appimage", os: "linux", filename: `Inlay-${version}-linux-arm64.AppImage` },
      { id: "linux-arm64-deb", os: "linux", filename: `Inlay-${version}-linux-arm64.deb` },
      { id: "linux-arm64-rpm", os: "linux", filename: `Inlay-${version}-linux-arm64.rpm` },
      { id: "linux-arm64-arch", os: "linux", filename: `inlay-${version}-1-aarch64.pkg.tar.zst` },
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

  function renderSafeMarkdown(container, markdown) {
    container.replaceChildren();
    const lines = markdown.replaceAll("\r\n", "\n").split("\n");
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

    for (const rawLine of lines) {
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
  }

  const releaseState = {
    version: FALLBACK_VERSION,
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
    return `${GH_RELEASES_PAGE}/download/v${releaseState.version}/${encodeURIComponent(filename)}`;
  }

  function primaryDownloadForClient(client, version) {
    if (client.os === "macos") {
      const arch = client.arch === "x64" ? "x64" : "arm64";
      return {
        filename: `Inlay-${version}-macos-${arch}.dmg`,
        zhLabel: `下载 Inlay macOS (${arch === "arm64" ? "Apple Silicon" : "Intel"})`,
        enLabel: `Download Inlay for macOS (${arch === "arm64" ? "Apple Silicon" : "Intel"})`,
      };
    }
    if (client.os === "windows") {
      const arch = client.arch === "arm64" ? "arm64" : "x64";
      return {
        filename: `Inlay-${version}-windows-${arch}-setup.exe`,
        zhLabel: `下载 Inlay Windows (${arch})`,
        enLabel: `Download Inlay for Windows (${arch})`,
      };
    }
    const arch = client.arch === "arm64" ? "arm64" : "x64";
    return {
      filename: `Inlay-${version}-linux-${arch}.AppImage`,
      zhLabel: `下载 Inlay Linux (${arch} AppImage)`,
      enLabel: `Download Inlay for Linux (${arch} AppImage)`,
    };
  }

  function applyReleaseUI() {
    const lang = window.AmazingBoomSite.currentLang();
    const ver = releaseState.version;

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
      const primary = primaryDownloadForClient(releaseState.client, ver);
      heroBtn.textContent = lang === "zh-cn" ? primary.zhLabel : primary.enLabel;
      heroBtn.setAttribute("href", resolveAssetHref(primary.filename));
    }

    const catalog = buildCatalog(ver);
    for (const item of catalog) {
      const row = document.querySelector(`[data-asset-id="${item.id}"]`);
      if (!row) continue;
      const nameEl = row.querySelector("[data-asset-filename]");
      const sizeEl = row.querySelector("[data-asset-size]");
      const linkEl = row.querySelector("[data-asset-link]");
      const resolved = releaseState.assetsByName.get(item.filename);

      if (nameEl) nameEl.textContent = item.filename;
      if (sizeEl) {
        sizeEl.textContent = resolved?.size ? resolved.size : "";
      }
      if (linkEl) {
        linkEl.setAttribute("href", resolveAssetHref(item.filename));
      }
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
      if (valid.length > 0) {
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
        // Keep baseline fallback catalog.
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
        ? `### v${releaseState.version}\n\n- 已支持 macOS、Windows 与 Linux 的多架构原生构建与自动更新签名。\n- 完整发布记录可前往 [GitHub Releases](${GH_RELEASES_PAGE}) 查看。`
        : `### v${releaseState.version}\n\n- Native builds and signed update channels across macOS, Windows, and Linux.\n- View full release artifacts on [GitHub Releases](${GH_RELEASES_PAGE}).`;
    renderSafeMarkdown(container, fallback);
  }

  function setWorkbenchTheme(themeId, notify) {
    const shell = document.querySelector(".workbench-shell");
    if (!shell) return;
    shell.setAttribute("data-wb-theme", themeId);
    const labelMap = {
      paper: "Inlay 宣纸",
      day: "Inlay 晴昼",
      night: "Inlay 夜航",
      slate: "Inlay 远山",
    };
    const labelEl = document.querySelector("[data-wb-theme-status]");
    if (labelEl) labelEl.textContent = labelMap[themeId] || labelMap.paper;
    for (const btn of document.querySelectorAll("[data-wb-theme-choice]")) {
      const checked = btn.dataset.wbThemeChoice === themeId;
      btn.setAttribute("aria-checked", String(checked));
    }
    if (notify) {
      const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
      window.AmazingBoomSite.toast?.(
        zh ? `工作台已切换至「${labelMap[themeId]}」配色` : `Workbench theme: ${labelMap[themeId]}`
      );
    }
  }

  function initWorkbenchEnhancements() {
    const shell = document.querySelector(".workbench-shell");
    if (!shell) return;

    shell.addEventListener(
      "pointermove",
      (event) => {
        const rect = shell.getBoundingClientRect();
        shell.style.setProperty("--mx", `${event.clientX - rect.left}px`);
        shell.style.setProperty("--my", `${event.clientY - rect.top}px`);
      },
      { passive: true }
    );

    for (const btn of document.querySelectorAll("[data-wb-theme-choice]")) {
      btn.addEventListener("click", () => {
        setWorkbenchTheme(btn.dataset.wbThemeChoice, true);
      });
    }
  }

  window.__PAGE_COMMANDS = (zh) => {
    const wbTabs = document.querySelector(".workbench-shell");
    const dlTabs = document.querySelector("[data-download-tabs]");
    return [
      {
        label: zh ? "下载 Inlay（自动匹配当前系统）" : "Download Inlay for this OS",
        sub: `v${releaseState.version}`,
        run: () => document.querySelector("[data-hero-download]")?.click(),
      },
      {
        label: zh ? "跳转到下载中心" : "Jump to Downloads",
        sub: "#downloads",
        run: () => document.querySelector("#downloads")?.scrollIntoView(),
      },
      {
        label: zh ? "切换到 macOS 下载" : "Show macOS Installers",
        sub: "DMG",
        run: () => {
          dlTabs?.__selectTabByKey?.("macos");
          document.querySelector("#downloads")?.scrollIntoView();
        },
      },
      {
        label: zh ? "切换到 Windows 下载" : "Show Windows Installers",
        sub: "EXE / MSI",
        run: () => {
          dlTabs?.__selectTabByKey?.("windows");
          document.querySelector("#downloads")?.scrollIntoView();
        },
      },
      {
        label: zh ? "切换到 Linux 下载" : "Show Linux Packages",
        sub: "AppImage / deb / rpm / Arch",
        run: () => {
          dlTabs?.__selectTabByKey?.("linux");
          document.querySelector("#downloads")?.scrollIntoView();
        },
      },
      {
        label: zh ? "预览：代码与 LSP" : "Preview: Code & LSP",
        sub: "Workbench",
        run: () => wbTabs?.__selectTabByKey?.("code"),
      },
      {
        label: zh ? "预览：Markdown 与排版" : "Preview: Markdown & Typeset",
        sub: "Workbench",
        run: () => wbTabs?.__selectTabByKey?.("markdown"),
      },
      {
        label: zh ? "预览：Git 与终端" : "Preview: Git & Terminal",
        sub: "Workbench",
        run: () => wbTabs?.__selectTabByKey?.("git"),
      },
      {
        label: zh ? "工作台主题：Inlay 宣纸" : "Workbench Theme: Xuan Paper",
        sub: "Light",
        run: () => setWorkbenchTheme("paper", true),
      },
      {
        label: zh ? "工作台主题：Inlay 夜航" : "Workbench Theme: Nightfall",
        sub: "Dark",
        run: () => setWorkbenchTheme("night", true),
      },
      {
        label: zh ? "查看更新日志" : "Read Release Notes",
        sub: "#changelog",
        run: () => document.querySelector("#changelog")?.scrollIntoView(),
      },
    ];
  };

  document.addEventListener("DOMContentLoaded", async () => {
    initWorkbenchEnhancements();

    releaseState.client = await window.AmazingBoomSite.detectClientTarget();

    const dlTabs = document.querySelector("[data-download-tabs]");
    if (dlTabs && typeof dlTabs.__selectTabByKey === "function") {
      dlTabs.__selectTabByKey(releaseState.client.os);
    }

    for (const link of document.querySelectorAll("[data-asset-link], [data-hero-download]")) {
      link.addEventListener("click", () => {
        const zh = window.AmazingBoomSite.currentLang() === "zh-cn";
        window.AmazingBoomSite.toast?.(
          zh ? "正在准备下载安装包..." : "Starting installer download..."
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
