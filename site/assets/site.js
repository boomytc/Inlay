(() => {
  const THEME_KEY = "amazingboom-theme";
  const LANG_KEY = "amazingboom-lang";
  const URL_PARAMS = new URLSearchParams(window.location.search);
  const FORCE_REDUCED_MOTION = URL_PARAMS.get("reducedMotion") === "1";

  function prefersReducedMotion() {
    return (
      FORCE_REDUCED_MOTION ||
      Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches)
    );
  }

  function preferredTheme() {
    try {
      const saved = localStorage.getItem(THEME_KEY);
      if (saved === "light" || saved === "dark") return saved;
    } catch {
      // Ignore storage errors in private browsing.
    }
    return "auto";
  }

  function persistTheme(mode) {
    try {
      if (mode === "auto") localStorage.removeItem(THEME_KEY);
      else localStorage.setItem(THEME_KEY, mode);
    } catch {
      // Ignore storage errors.
    }
  }

  function applyTheme(mode) {
    const root = document.documentElement;
    if (mode === "light" || mode === "dark") {
      root.setAttribute("data-theme", mode);
    } else {
      root.removeAttribute("data-theme");
    }
    updateThemeButtons(mode);
    document.dispatchEvent(new CustomEvent("ab:themechange", { detail: { mode } }));
  }

  function nextTheme(current) {
    if (current === "auto") {
      const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches;
      return prefersDark ? "light" : "dark";
    }
    return current === "light" ? "dark" : "auto";
  }

  function preferredLang() {
    const fromQuery = URL_PARAMS.get("lang")?.toLowerCase();
    if (fromQuery === "zh" || fromQuery === "zh-cn" || fromQuery === "zh_cn") return "zh-cn";
    if (fromQuery === "en" || fromQuery === "en-us" || fromQuery === "en_us") return "en";
    try {
      const saved = localStorage.getItem(LANG_KEY);
      if (saved === "zh-cn" || saved === "en") return saved;
    } catch {
      // Ignore storage errors.
    }
    const nav = (navigator.language || "en").toLowerCase();
    return nav.startsWith("zh") ? "zh-cn" : "en";
  }

  let activeLang = preferredLang();

  function currentLang() {
    return activeLang;
  }

  function updateThemeButtons(mode) {
    const lang = currentLang();
    const labels =
      lang === "zh-cn"
        ? { auto: "纸色：跟随系统", light: "纸色：宣纸浅", dark: "纸色：乌墨深" }
        : { auto: "Paper: Auto", light: "Paper: Xuan Light", dark: "Paper: Ink Dark" };
    for (const btn of document.querySelectorAll("[data-theme-toggle]")) {
      const textTarget = btn.querySelector("[data-theme-label]") || btn;
      textTarget.textContent = labels[mode] || labels.auto;
      btn.dataset.themeMode = mode;
    }
  }

  /* Modern Web Guidance: discrete display + top-layer dialog exit fallback */
  let cachedDisplayTransition;
  function canTransitionDisplay() {
    if (cachedDisplayTransition !== undefined) return cachedDisplayTransition;
    if (!window.CSS?.supports?.("transition-behavior", "allow-discrete") || !document.body) {
      return false;
    }
    const probe = document.createElement("div");
    probe.style.cssText = "transition: display 1s allow-discrete !important; display: block;";
    document.body.appendChild(probe);
    getComputedStyle(probe).display;
    probe.style.display = "none";
    cachedDisplayTransition = getComputedStyle(probe).display === "block";
    probe.remove();
    return cachedDisplayTransition;
  }

  function supportsTopLayerExit() {
    return Boolean(window.CSS?.supports?.("overlay", "auto") && canTransitionDisplay());
  }

  async function closeTopLayer(dialog) {
    if (!dialog || !dialog.open) return;
    if (!prefersReducedMotion() && !supportsTopLayerExit()) {
      dialog.setAttribute("data-closing", "");
      const anims = dialog.getAnimations ? dialog.getAnimations({ subtree: true }) : [];
      if (anims.length > 0) {
        await Promise.race([
          Promise.allSettled(anims.map((a) => a.finished)),
          new Promise((r) => setTimeout(r, 420)),
        ]);
      }
      if (!dialog.hasAttribute("data-closing")) return;
      dialog.removeAttribute("data-closing");
    }
    if (dialog.open) dialog.close();
  }

  function attachDialogBehavior(dialog) {
    dialog.setAttribute("closedby", "any");

    // Route Esc / native cancel through top-layer exit animation.
    dialog.addEventListener("cancel", (event) => {
      if (!supportsTopLayerExit() && !prefersReducedMotion()) {
        event.preventDefault();
        closeTopLayer(dialog);
      }
    });

    // Fallback for browsers without closedby support (Safari).
    if (!("closedBy" in HTMLDialogElement.prototype)) {
      dialog.addEventListener("click", (event) => {
        if (event.target !== dialog) return;
        const rect = dialog.getBoundingClientRect();
        const inside =
          rect.top <= event.clientY &&
          event.clientY <= rect.top + rect.height &&
          rect.left <= event.clientX &&
          event.clientX <= rect.left + rect.width;
        if (!inside) closeTopLayer(dialog);
      });
    }
  }

  /* Sonner-style stacked paper toasts with optional Undo action & pause-on-hover */
  let toastHost = null;
  const activeToasts = [];

  function syncToastStack() {
    // Newest toast sits at index 0 (visual front).
    const count = activeToasts.length;
    activeToasts.forEach((entry, i) => {
      const stackIdx = count - 1 - i;
      entry.el.dataset.stackIndex = String(Math.min(stackIdx, 2));
      entry.el.hidden = stackIdx > 2;
    });
  }

  function dismissToast(entry) {
    if (entry.dismissed) return;
    entry.dismissed = true;
    clearTimeout(entry.timer);
    entry.el.classList.add("is-leaving");
    const idx = activeToasts.indexOf(entry);
    if (idx >= 0) activeToasts.splice(idx, 1);
    syncToastStack();
    setTimeout(() => entry.el.remove(), 220);
  }

  function showToast(message, options = {}) {
    if (!message) return;
    if (!toastHost) {
      toastHost = document.createElement("div");
      toastHost.className = "toast-region";
      toastHost.setAttribute("aria-live", "polite");
      toastHost.setAttribute("aria-atomic", "false");
      document.body.appendChild(toastHost);
    }

    const { actionLabel, onAction, durationMs } = options;
    const lifetime = durationMs ?? (actionLabel ? 4800 : 2800);

    const item = document.createElement("div");
    item.className = "toast-item";
    item.setAttribute("role", "status");

    const msgSpan = document.createElement("span");
    msgSpan.className = "toast-msg";
    msgSpan.textContent = message;
    item.appendChild(msgSpan);

    const actions = document.createElement("div");
    actions.className = "toast-actions";

    const entry = {
      el: item,
      timer: 0,
      remaining: lifetime,
      startedAt: Date.now(),
      dismissed: false,
    };

    if (actionLabel && typeof onAction === "function") {
      const actBtn = document.createElement("button");
      actBtn.type = "button";
      actBtn.className = "toast-action-btn";
      actBtn.textContent = actionLabel;
      actBtn.addEventListener("click", () => {
        onAction();
        dismissToast(entry);
      });
      actions.appendChild(actBtn);
    }

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "toast-dismiss";
    closeBtn.setAttribute("aria-label", currentLang() === "zh-cn" ? "关闭提示" : "Dismiss");
    closeBtn.textContent = "×";
    closeBtn.addEventListener("click", () => dismissToast(entry));
    actions.appendChild(closeBtn);

    item.appendChild(actions);

    const startTimer = () => {
      entry.startedAt = Date.now();
      entry.timer = window.setTimeout(() => dismissToast(entry), entry.remaining);
    };

    const pauseTimer = () => {
      clearTimeout(entry.timer);
      entry.remaining = Math.max(400, entry.remaining - (Date.now() - entry.startedAt));
    };

    item.addEventListener("mouseenter", pauseTimer);
    item.addEventListener("mouseleave", startTimer);
    item.addEventListener("focusin", pauseTimer);
    item.addEventListener("focusout", startTimer);

    toastHost.appendChild(item);
    activeToasts.push(entry);
    while (activeToasts.length > 4) {
      dismissToast(activeToasts[0]);
    }
    syncToastStack();
    startTimer();
  }

  /* Sliding ink underline for linear tabs */
  function syncTabSlider(tablist) {
    const bar = tablist.querySelector(".tab-ink-bar");
    const active = tablist.querySelector('[role="tab"][aria-selected="true"]');
    if (!bar || !active) return;
    const inset = 10;
    const left = active.offsetLeft + inset;
    const width = Math.max(active.offsetWidth - inset * 2, 16);
    bar.style.width = `${width}px`;
    bar.style.transform = `translateX(${left}px)`;
  }

  /* Sliding pill thumb for LightUI segmented controls */
  function syncSegmentedThumb(group) {
    const thumb = group.querySelector(".segmented-thumb");
    const active = group.querySelector('[role="radio"][aria-checked="true"]');
    if (!thumb || !active) return;
    thumb.style.width = `${active.offsetWidth}px`;
    thumb.style.transform = `translateX(${active.offsetLeft}px)`;
  }

  function syncAllTrackIndicators() {
    for (const list of document.querySelectorAll('[role="tablist"][data-has-slider="true"]')) {
      syncTabSlider(list);
    }
    for (const seg of document.querySelectorAll('[data-segmented]')) {
      syncSegmentedThumb(seg);
    }
  }

  function applyLanguage(lang) {
    activeLang = lang === "en" ? "en" : "zh-cn";
    document.documentElement.lang = activeLang === "zh-cn" ? "zh-CN" : "en";
    const dict = window.__PAGE_I18N?.[activeLang] || {};
    if (dict.__title) {
      document.title = dict.__title;
    }
    for (const el of document.querySelectorAll("[data-i18n]")) {
      const key = el.dataset.i18n;
      if (Object.prototype.hasOwnProperty.call(dict, key)) {
        el.textContent = dict[key];
      }
    }
    for (const btn of document.querySelectorAll("[data-lang-toggle]")) {
      btn.textContent = activeLang === "zh-cn" ? "EN" : "中文";
      btn.setAttribute(
        "aria-label",
        activeLang === "zh-cn" ? "Switch to English" : "切换为简体中文"
      );
    }
    updateThemeButtons(preferredTheme());
    requestAnimationFrame(syncAllTrackIndicators);
    document.dispatchEvent(new CustomEvent("ab:langchange", { detail: { lang: activeLang } }));
  }

  /* Sticky header + pure CSS scroll-progress fallback + lock-free ScrollSpy */
  function initHeaderAndScrollSpy() {
    const header = document.querySelector(".site-header");
    if (!header) return;

    let progressBar = header.querySelector(".scroll-progress");
    if (!progressBar) {
      progressBar = document.createElement("div");
      progressBar.className = "scroll-progress";
      progressBar.setAttribute("aria-hidden", "true");
      header.appendChild(progressBar);
    }

    const supportsScrollTimeline = window.CSS?.supports?.("animation-timeline", "scroll()");
    let rafPending = false;

    const syncHeader = () => {
      rafPending = false;
      header.classList.toggle("is-scrolled", window.scrollY > 12);
      if (!supportsScrollTimeline && !prefersReducedMotion()) {
        const scrollable = document.documentElement.scrollHeight - window.innerHeight;
        const pct = scrollable > 0 ? Math.min(1, Math.max(0, window.scrollY / scrollable)) : 0;
        progressBar.style.transform = `scaleX(${pct})`;
      }
    };

    const onScroll = () => {
      if (rafPending) return;
      rafPending = true;
      requestAnimationFrame(syncHeader);
    };

    syncHeader();
    window.addEventListener("scroll", onScroll, { passive: true });

    // Anchor ScrollSpy (LightUI nav-taxonomy: highlight follows reading section without jumping on click)
    const navAnchorLinks = Array.from(header.querySelectorAll('.nav-item[href^="#"]'));
    const sections = navAnchorLinks
      .map((link) => {
        const id = link.getAttribute("href")?.slice(1);
        const target = id ? document.getElementById(id) : null;
        return target ? { link, target } : null;
      })
      .filter(Boolean);

    if (sections.length === 0) return;

    let lockUntil = 0;
    const setActiveLink = (activeLink) => {
      for (const { link } of sections) {
        if (link === activeLink) link.setAttribute("aria-current", "location");
        else link.removeAttribute("aria-current");
      }
    };

    for (const { link } of sections) {
      link.addEventListener("click", () => {
        lockUntil = Date.now() + 700;
        setActiveLink(link);
      });
    }

    const updateSpy = () => {
      if (Date.now() < lockUntil) return;
      if (window.scrollY < 160) {
        setActiveLink(null);
        return;
      }
      const probeY = window.scrollY + header.offsetHeight + 110;
      let current = null;
      for (const item of sections) {
        if (item.target.offsetTop <= probeY) {
          current = item.link;
        }
      }
      setActiveLink(current);
    };

    window.addEventListener("scroll", updateSpy, { passive: true });
    updateSpy();
  }

  function initTabs() {
    for (const root of document.querySelectorAll("[data-tabs]")) {
      const tablist = root.querySelector('[role="tablist"]');
      const tabs = Array.from(root.querySelectorAll('[role="tab"]'));
      const panels = Array.from(root.querySelectorAll('[role="tabpanel"]'));
      if (!tablist || tabs.length === 0) continue;

      const slider = document.createElement("span");
      slider.className = "tab-ink-bar";
      slider.setAttribute("aria-hidden", "true");
      tablist.dataset.hasSlider = "true";
      tablist.appendChild(slider);

      const selectTab = (tab, moveFocus, animate = true) => {
        const targetId = tab.getAttribute("aria-controls");
        for (const t of tabs) {
          const isCurrent = t === tab;
          t.setAttribute("aria-selected", String(isCurrent));
          t.tabIndex = isCurrent ? 0 : -1;
        }
        for (const p of panels) {
          if (p.id === targetId) {
            p.removeAttribute("hidden");
            const inner = p.firstElementChild || p;
            if (animate && !prefersReducedMotion()) {
              inner.classList.remove("panel-enter");
              void inner.offsetWidth;
              inner.classList.add("panel-enter");
            }
          } else {
            p.setAttribute("hidden", "until-found");
          }
        }
        syncTabSlider(tablist);
        if (typeof tab.scrollIntoView === "function") {
          try {
            tab.scrollIntoView({ block: "nearest", inline: "nearest", container: "nearest" });
          } catch {
            // Older browsers ignore unknown scrollIntoView option keys.
          }
        }
        if (moveFocus) tab.focus();
        root.dispatchEvent(
          new CustomEvent("ab:tabchange", { detail: { key: tab.dataset.tabKey || tab.id } })
        );
      };

      for (const tab of tabs) {
        tab.addEventListener("click", () => selectTab(tab, false, true));
        tab.addEventListener("keydown", (event) => {
          const index = tabs.indexOf(tab);
          let nextIndex = -1;
          if (event.key === "ArrowRight") nextIndex = (index + 1) % tabs.length;
          else if (event.key === "ArrowLeft") nextIndex = (index - 1 + tabs.length) % tabs.length;
          else if (event.key === "Home") nextIndex = 0;
          else if (event.key === "End") nextIndex = tabs.length - 1;
          if (nextIndex >= 0) {
            event.preventDefault();
            selectTab(tabs[nextIndex], true, true);
          }
        });
      }

      for (const panel of panels) {
        panel.addEventListener("beforematch", () => {
          const owner = tabs.find((t) => t.getAttribute("aria-controls") === panel.id);
          if (owner) selectTab(owner, false, false);
        });
      }

      root.__selectTabByKey = (key) => {
        const match = tabs.find((t) => t.dataset.tabKey === key);
        if (match) selectTab(match, false, true);
      };

      requestAnimationFrame(() => syncTabSlider(tablist));
    }

    for (const seg of document.querySelectorAll("[data-segmented]")) {
      const radios = Array.from(seg.querySelectorAll('[role="radio"]'));
      if (radios.length === 0) continue;
      if (!seg.querySelector(".segmented-thumb")) {
        const thumb = document.createElement("span");
        thumb.className = "segmented-thumb";
        thumb.setAttribute("aria-hidden", "true");
        seg.prepend(thumb);
      }
      radios.forEach((radio, idx) => {
        radio.addEventListener("keydown", (event) => {
          let next = -1;
          if (event.key === "ArrowRight") next = (idx + 1) % radios.length;
          else if (event.key === "ArrowLeft") next = (idx - 1 + radios.length) % radios.length;
          if (next >= 0) {
            event.preventDefault();
            radios[next].click();
            radios[next].focus();
          }
        });
      });
      requestAnimationFrame(() => syncSegmentedThumb(seg));
    }

    window.addEventListener("resize", () => requestAnimationFrame(syncAllTrackIndicators), {
      passive: true,
    });
    document.fonts?.ready?.then(() => requestAnimationFrame(syncAllTrackIndicators));
  }

  /* Safe text highlighting without innerHTML */
  function appendHighlightedText(parent, text, query) {
    if (!query) {
      parent.textContent = text;
      return;
    }
    const lower = text.toLowerCase();
    const q = query.toLowerCase();
    const pos = lower.indexOf(q);
    if (pos < 0) {
      parent.textContent = text;
      return;
    }
    if (pos > 0) parent.appendChild(document.createTextNode(text.slice(0, pos)));
    const mark = document.createElement("mark");
    mark.textContent = text.slice(pos, pos + q.length);
    parent.appendChild(mark);
    if (pos + q.length < text.length) {
      parent.appendChild(document.createTextNode(text.slice(pos + q.length)));
    }
  }

  /* cmdk-inspired grouped Command Palette backed by native top-layer <dialog> */
  function initCommandPalette() {
    const dialog = document.createElement("dialog");
    dialog.className = "cmd-dialog";
    dialog.setAttribute("aria-label", "Command Palette");
    attachDialogBehavior(dialog);

    const searchBar = document.createElement("div");
    searchBar.className = "cmd-search-bar";

    const searchIcon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    searchIcon.setAttribute("viewBox", "0 0 24 24");
    searchIcon.setAttribute("fill", "none");
    searchIcon.setAttribute("stroke", "currentColor");
    searchIcon.setAttribute("stroke-width", "1.8");
    searchIcon.setAttribute("aria-hidden", "true");
    searchIcon.classList.add("cmd-search-icon");
    const circle = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    circle.setAttribute("cx", "11");
    circle.setAttribute("cy", "11");
    circle.setAttribute("r", "7");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", "m20 20-3.5-3.5");
    path.setAttribute("stroke-linecap", "round");
    searchIcon.append(circle, path);

    const input = document.createElement("input");
    input.className = "cmd-input";
    input.type = "text";
    input.setAttribute("autocomplete", "off");
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-expanded", "true");
    input.setAttribute("aria-autocomplete", "list");

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "cmd-close-btn";
    closeBtn.textContent = "Esc";
    closeBtn.setAttribute("aria-label", "Close command palette");
    closeBtn.addEventListener("click", () => closeTopLayer(dialog));

    searchBar.append(searchIcon, input, closeBtn);

    const list = document.createElement("div");
    list.className = "cmd-list";
    list.setAttribute("role", "listbox");

    const footer = document.createElement("div");
    footer.className = "cmd-footer";
    const hints = document.createElement("div");
    hints.className = "cmd-hints";
    const footerBrand = document.createElement("span");
    footerBrand.textContent = `${document.body.dataset.brand || "AmazingBoom"} · ⌘K`;
    footer.append(hints, footerBrand);

    dialog.append(searchBar, list, footer);
    document.body.appendChild(dialog);

    let selectedIdx = 0;
    let visibleItems = [];
    let renderedButtons = [];

    function updateFooterHints() {
      const zh = currentLang() === "zh-cn";
      hints.replaceChildren();
      const pairs = zh
        ? [
            ["↑↓", "选择"],
            ["↵", "执行"],
            ["Esc", "关闭"],
          ]
        : [
            ["↑↓", "Navigate"],
            ["↵", "Run"],
            ["Esc", "Close"],
          ];
      for (const [key, label] of pairs) {
        const span = document.createElement("span");
        const kbd = document.createElement("kbd");
        kbd.textContent = key;
        span.append(kbd, document.createTextNode(label));
        hints.appendChild(span);
      }
    }

    function defaultCommands() {
      const zh = currentLang() === "zh-cn";
      const custom = typeof window.__PAGE_COMMANDS === "function" ? window.__PAGE_COMMANDS(zh) : [];
      const appearanceGroup = zh ? "外观与全局" : "Appearance & Global";
      const base = [
        {
          group: appearanceGroup,
          label: zh ? "切换纸色外观（宣纸 / 乌墨 / 系统）" : "Cycle Paper Theme (Light / Dark / Auto)",
          sub: "Theme",
          run: () => document.querySelector("[data-theme-toggle]")?.click(),
        },
        {
          group: appearanceGroup,
          label: zh ? "切换界面语言（中文 / English）" : "Switch Language (EN / 中文)",
          sub: "Locale",
          run: () => document.querySelector("[data-lang-toggle]")?.click(),
        },
        {
          group: appearanceGroup,
          label: zh ? "前往 AmazingBoom 首页" : "Open AmazingBoom Home",
          sub: "/",
          run: () => {
            window.location.href = "/";
          },
        },
        {
          group: appearanceGroup,
          label: zh ? "打开 GitHub 源码仓库" : "Open GitHub Repository",
          sub: "boomytc/Inlay",
          run: () => window.open("https://github.com/boomytc/Inlay", "_blank", "noopener"),
        },
      ];
      return [...custom, ...base];
    }

    function updateSelectionDOM() {
      renderedButtons.forEach((btn, idx) => {
        const active = idx === selectedIdx;
        btn.setAttribute("aria-selected", String(active));
        if (active) {
          btn.scrollIntoView({ block: "nearest" });
        }
      });
    }

    function renderList() {
      const q = input.value.trim().toLowerCase();
      const all = defaultCommands();
      visibleItems = q
        ? all.filter(
            (item) =>
              item.label.toLowerCase().includes(q) ||
              (item.sub && item.sub.toLowerCase().includes(q)) ||
              (item.group && item.group.toLowerCase().includes(q))
          )
        : all;

      if (selectedIdx >= visibleItems.length) selectedIdx = 0;
      list.replaceChildren();
      renderedButtons = [];

      if (visibleItems.length === 0) {
        const empty = document.createElement("div");
        empty.className = "cmd-empty";
        empty.textContent = currentLang() === "zh-cn" ? "无匹配的命令" : "No matching commands";
        list.appendChild(empty);
        return;
      }

      const grouped = new Map();
      visibleItems.forEach((item, idx) => {
        const key = item.group || (currentLang() === "zh-cn" ? "常用操作" : "Actions");
        if (!grouped.has(key)) grouped.set(key, []);
        grouped.get(key).push({ item, idx });
      });

      for (const [groupName, entries] of grouped) {
        const heading = document.createElement("div");
        heading.className = "cmd-group-label";
        heading.textContent = groupName;
        list.appendChild(heading);

        for (const { item, idx } of entries) {
          const btn = document.createElement("button");
          btn.type = "button";
          btn.className = "cmd-item";
          btn.setAttribute("role", "option");
          btn.setAttribute("aria-selected", String(idx === selectedIdx));

          const title = document.createElement("span");
          appendHighlightedText(title, item.label, q);

          const sub = document.createElement("span");
          sub.className = "cmd-item-sub";
          sub.textContent = item.sub || "";

          btn.append(title, sub);
          btn.addEventListener("pointerenter", () => {
            selectedIdx = idx;
            updateSelectionDOM();
          });
          btn.addEventListener("click", async () => {
            await closeTopLayer(dialog);
            item.run();
          });
          list.appendChild(btn);
          renderedButtons[idx] = btn;
        }
      }
    }

    function openPalette() {
      input.value = "";
      input.placeholder =
        currentLang() === "zh-cn"
          ? "搜索命令、平台安装包、主题或章节..."
          : "Search commands, installers, themes, or sections...";
      selectedIdx = 0;
      updateFooterHints();
      renderList();
      dialog.showModal();
      input.focus();
    }

    input.addEventListener("input", () => {
      selectedIdx = 0;
      renderList();
    });

    input.addEventListener("keydown", (event) => {
      if (visibleItems.length === 0) return;
      if (event.key === "ArrowDown") {
        event.preventDefault();
        selectedIdx = (selectedIdx + 1) % visibleItems.length;
        updateSelectionDOM();
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        selectedIdx = (selectedIdx - 1 + visibleItems.length) % visibleItems.length;
        updateSelectionDOM();
      } else if (event.key === "Enter") {
        event.preventDefault();
        const chosen = visibleItems[selectedIdx];
        if (chosen) {
          closeTopLayer(dialog).then(() => chosen.run());
        }
      }
    });

    document.addEventListener("keydown", (event) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (dialog.open) closeTopLayer(dialog);
        else openPalette();
      }
    });

    for (const btn of document.querySelectorAll("[data-cmd-open]")) {
      btn.addEventListener("click", openPalette);
    }

    window.AmazingBoomSite = window.AmazingBoomSite || {};
    window.AmazingBoomSite.openCommandPalette = openPalette;
  }

  /* Vaul + LightUI sheet-snap mobile bottom drawer (pointer velocity + 0.20 overdrag damping) */
  function initMobileSheet() {
    const triggers = document.querySelectorAll("[data-mobile-sheet-open]");
    if (triggers.length === 0) return;

    const dialog = document.createElement("dialog");
    dialog.className = "sheet-dialog";
    dialog.setAttribute("aria-label", "Navigation menu");
    attachDialogBehavior(dialog);

    const handleZone = document.createElement("div");
    handleZone.className = "sheet-handle-zone";
    const handleBar = document.createElement("span");
    handleBar.className = "sheet-handle";
    handleBar.setAttribute("aria-hidden", "true");
    handleZone.appendChild(handleBar);

    const header = document.createElement("div");
    header.className = "sheet-header";
    const title = document.createElement("h2");
    title.className = "sheet-title";
    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "cmd-close-btn";
    closeBtn.textContent = "×";
    closeBtn.setAttribute("aria-label", "Close menu");
    closeBtn.addEventListener("click", () => closeTopLayer(dialog));
    header.append(title, closeBtn);

    const body = document.createElement("div");
    body.className = "sheet-body";

    dialog.append(handleZone, header, body);
    document.body.appendChild(dialog);

    function populateSheet() {
      const zh = currentLang() === "zh-cn";
      title.textContent = zh ? "页面导览与快捷操作" : "Navigation & Quick Actions";
      body.replaceChildren();

      const navLinks = Array.from(document.querySelectorAll(".site-header .nav-item"));
      for (const link of navLinks) {
        const a = document.createElement("a");
        a.className = "sheet-link";
        a.href = link.getAttribute("href") || "#";
        if (link.target) {
          a.target = link.target;
          a.rel = link.rel || "noopener";
        }
        const label = document.createElement("span");
        label.textContent = link.textContent.trim();
        const sub = document.createElement("span");
        sub.className = "sheet-link-sub";
        sub.textContent = link.target === "_blank" ? "↗" : "→";
        a.append(label, sub);
        a.addEventListener("click", () => {
          closeTopLayer(dialog);
        });
        body.appendChild(a);
      }

      const divider = document.createElement("div");
      divider.className = "sheet-divider";
      body.appendChild(divider);

      const cmdAction = document.createElement("button");
      cmdAction.type = "button";
      cmdAction.className = "sheet-link";
      const cmdLabel = document.createElement("span");
      cmdLabel.textContent = zh ? "打开命令面板" : "Open Command Palette";
      const cmdKey = document.createElement("span");
      cmdKey.className = "sheet-link-sub";
      cmdKey.textContent = "⌘K";
      cmdAction.append(cmdLabel, cmdKey);
      cmdAction.addEventListener("click", async () => {
        await closeTopLayer(dialog);
        window.AmazingBoomSite?.openCommandPalette?.();
      });
      body.appendChild(cmdAction);
    }

    // LightUI sheet-snap physics: 1:1 downward drag, 0.20 upward overdrag damping, 0.45 px/ms flick dismiss
    let dragging = false;
    let startY = 0;
    let currentDragY = 0;
    let samples = [];

    handleZone.addEventListener("pointerdown", (event) => {
      if (event.button !== 0 && event.pointerType === "mouse") return;
      dragging = true;
      startY = event.clientY;
      currentDragY = 0;
      samples = [{ y: event.clientY, t: performance.now() }];
      dialog.classList.add("is-dragging");
      handleZone.setPointerCapture?.(event.pointerId);
    });

    handleZone.addEventListener("pointermove", (event) => {
      if (!dragging) return;
      const dy = event.clientY - startY;
      const now = performance.now();
      samples.push({ y: event.clientY, t: now });
      if (samples.length > 6) samples.shift();

      currentDragY = dy >= 0 ? dy : dy * 0.2;
      dialog.style.setProperty("--sheet-drag-y", `${currentDragY.toFixed(1)}px`);
    });

    const endDrag = () => {
      if (!dragging) return;
      dragging = false;
      dialog.classList.remove("is-dragging");

      let vy = 0;
      if (samples.length >= 2) {
        const first = samples[0];
        const last = samples[samples.length - 1];
        const dt = Math.max(1, last.t - first.t);
        vy = (last.y - first.y) / dt;
      }

      dialog.style.removeProperty("--sheet-drag-y");
      if (vy > 0.45 || currentDragY > 96) {
        closeTopLayer(dialog);
      }
    };

    handleZone.addEventListener("pointerup", endDrag);
    handleZone.addEventListener("pointercancel", endDrag);

    for (const btn of triggers) {
      btn.addEventListener("click", () => {
        populateSheet();
        dialog.showModal();
      });
    }
  }

  /* 2.5D multi-plane parallax engine (scroll progress + fine pointer opposition) */
  function initParallaxStages() {
    const stages = Array.from(document.querySelectorAll("[data-parallax-stage]"));
    if (stages.length === 0) return;

    const reduced = prefersReducedMotion();
    const finePointer = Boolean(window.matchMedia?.("(pointer: fine)").matches) && !reduced;

    for (const stage of stages) {
      const planes = Array.from(stage.querySelectorAll("[data-parallax-plane]"));
      if (planes.length === 0) continue;

      let targetPx = 0;
      let targetPy = 0;
      let smoothPx = 0;
      let smoothPy = 0;
      let rafId = 0;

      const render = () => {
        rafId = 0;
        const rect = stage.getBoundingClientRect();
        const vh = window.innerHeight || 900;
        // Progress 0 when stage top hits viewport top, 1 when stage bottom leaves viewport top
        const span = Math.max(rect.height, vh);
        const scrollP = Math.min(1.2, Math.max(-0.4, -rect.top / span));

        smoothPx += (targetPx - smoothPx) * 0.12;
        smoothPy += (targetPy - smoothPy) * 0.12;

        for (const el of planes) {
          const depth = Number(el.dataset.parallaxDepth || "0");
          const ptr = Number(el.dataset.parallaxPointer || "0");
          const baseScale = Number(el.dataset.parallaxScale || "1.06");
          const offsetX = Number(el.dataset.parallaxOffsetX || "0");

          if (reduced) {
            el.style.transform = `translate3d(${offsetX}px, 0, 0) scale(${baseScale})`;
            continue;
          }

          const ty = scrollP * depth;
          const px = offsetX + smoothPx * ptr;
          const py = smoothPy * ptr * 0.65;
          el.style.transform = `translate3d(${px.toFixed(2)}px, ${(ty + py).toFixed(2)}px, 0) scale(${baseScale})`;
        }

        if (
          finePointer &&
          (Math.abs(targetPx - smoothPx) > 0.002 || Math.abs(targetPy - smoothPy) > 0.002)
        ) {
          rafId = requestAnimationFrame(render);
        }
      };

      const schedule = () => {
        if (!rafId) rafId = requestAnimationFrame(render);
      };

      if (finePointer) {
        stage.addEventListener(
          "pointermove",
          (event) => {
            const rect = stage.getBoundingClientRect();
            targetPx = ((event.clientX - rect.left) / Math.max(1, rect.width) - 0.5) * 2;
            targetPy = ((event.clientY - rect.top) / Math.max(1, rect.height) - 0.5) * 2;
            schedule();
          },
          { passive: true }
        );

        stage.addEventListener("pointerleave", () => {
          targetPx = 0;
          targetPy = 0;
          schedule();
        });
      }

      if (!reduced) {
        window.addEventListener("scroll", schedule, { passive: true });
        window.addEventListener("resize", schedule, { passive: true });
      }
      render();
    }
  }

  /* Glyph Sweep + GSAP ScrollTrigger choreography (always visible at rest) */
  function initMotionChoreography() {
    if (prefersReducedMotion()) return;

    // LightUI glyph-sweep on display headlines: duration scales strictly with character count
    for (const el of document.querySelectorAll(".glyph-sweep")) {
      const charCount = Math.max(6, (el.textContent || "").trim().length);
      el.style.setProperty("--sweep-chars", String(charCount));
      el.classList.add("is-sweeping");
      el.addEventListener(
        "animationend",
        () => {
          el.classList.remove("is-sweeping");
        },
        { once: true }
      );
    }

    if (typeof window.gsap === "undefined") return;
    const { gsap, ScrollTrigger } = window;
    if (ScrollTrigger) gsap.registerPlugin(ScrollTrigger);

    const brush = document.querySelector(".hero-brush-stroke, .brush-divider-ink");
    if (brush) {
      gsap.from(brush, {
        clipPath: "inset(0 100% 0 0)",
        duration: 0.72,
        ease: "power3.out",
        clearProps: "clipPath",
      });
    }

    const mark = document.querySelector(".inline-mark-wrap");
    if (mark) {
      gsap.from(mark, {
        scale: 0.9,
        duration: 0.52,
        ease: "back.out(1.5)",
        clearProps: "transform",
      });
    }

    if (ScrollTrigger) {
      for (const el of document.querySelectorAll(".cap-item, .folio-col, .product-sheet")) {
        gsap.from(el, {
          y: 14,
          duration: 0.48,
          ease: "power2.out",
          clearProps: "transform",
          scrollTrigger: {
            trigger: el,
            start: "top 90%",
            once: true,
          },
        });
      }
    }
  }

  async function detectClientTarget() {
    const ua = navigator.userAgent || "";
    const plat = (navigator.platform || "").toLowerCase();
    let os = "macos";
    if (/win/i.test(plat) || /windows/i.test(ua)) os = "windows";
    else if (/linux/i.test(plat) || (/linux/i.test(ua) && !/android/i.test(ua))) os = "linux";

    let arch = /arm64|aarch64/i.test(ua) ? "arm64" : "x64";
    if (os === "macos" && /mac/i.test(plat) && arch === "x64") {
      try {
        if (navigator.userAgentData?.getHighEntropyValues) {
          const info = await navigator.userAgentData.getHighEntropyValues(["architecture"]);
          if (info.architecture === "arm") arch = "arm64";
        } else {
          arch = "arm64";
        }
      } catch {
        arch = "arm64";
      }
    }
    return { os, arch };
  }

  window.AmazingBoomSite = Object.assign(window.AmazingBoomSite || {}, {
    currentLang,
    applyLanguage,
    detectClientTarget,
    toast: showToast,
    closeTopLayer,
    attachDialogBehavior,
    syncSegmentedThumb,
    syncAllTrackIndicators,
    prefersReducedMotion,
  });

  document.addEventListener("DOMContentLoaded", () => {
    applyTheme(preferredTheme());
    initHeaderAndScrollSpy();
    initTabs();
    initCommandPalette();
    initMobileSheet();
    initParallaxStages();
    applyLanguage(activeLang);
    requestAnimationFrame(initMotionChoreography);

    for (const btn of document.querySelectorAll("[data-theme-toggle]")) {
      btn.addEventListener("click", () => {
        const previous = preferredTheme();
        const next = nextTheme(previous);
        persistTheme(next);
        applyTheme(next);
        const zh = currentLang() === "zh-cn";
        const msgMap = zh
          ? { auto: "纸色已恢复跟随系统", light: "已切换至宣纸浅色", dark: "已切换至乌墨深色" }
          : {
              auto: "Following system paper appearance",
              light: "Switched to Xuan Light",
              dark: "Switched to Ink Dark",
            };
        showToast(msgMap[next], {
          actionLabel: zh ? "撤销" : "Undo",
          onAction: () => {
            persistTheme(previous);
            applyTheme(previous);
          },
        });
      });
    }

    for (const btn of document.querySelectorAll("[data-lang-toggle]")) {
      btn.addEventListener("click", () => {
        const next = currentLang() === "zh-cn" ? "en" : "zh-cn";
        try {
          localStorage.setItem(LANG_KEY, next);
        } catch {
          // Ignore storage errors.
        }
        applyLanguage(next);
      });
    }
  });
})();
