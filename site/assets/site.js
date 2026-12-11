(() => {
  const THEME_KEY = "amazingboom-theme";
  const LANG_KEY = "amazingboom-lang";

  function preferredTheme() {
    try {
      const saved = localStorage.getItem(THEME_KEY);
      if (saved === "light" || saved === "dark") return saved;
    } catch {
      // Ignore storage errors in private browsing.
    }
    return "auto";
  }

  function applyTheme(mode) {
    const root = document.documentElement;
    if (mode === "light" || mode === "dark") {
      root.setAttribute("data-theme", mode);
    } else {
      root.removeAttribute("data-theme");
    }
    updateThemeButtons(mode);
  }

  function nextTheme(current) {
    if (current === "auto") {
      const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches;
      return prefersDark ? "light" : "dark";
    }
    return current === "light" ? "dark" : "auto";
  }

  function preferredLang() {
    const params = new URLSearchParams(window.location.search);
    const fromQuery = params.get("lang")?.toLowerCase();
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
      btn.textContent = labels[mode] || labels.auto;
      btn.dataset.themeMode = mode;
    }
  }

  let toastHost = null;
  function showToast(message) {
    if (!message) return;
    if (!toastHost) {
      toastHost = document.createElement("div");
      toastHost.className = "toast-region";
      toastHost.setAttribute("aria-live", "polite");
      document.body.appendChild(toastHost);
    }
    const item = document.createElement("div");
    item.className = "toast-item";
    item.textContent = message;
    toastHost.appendChild(item);

    setTimeout(() => {
      item.classList.add("is-leaving");
      setTimeout(() => item.remove(), 220);
    }, 2600);
  }

  function syncTabSlider(tablist) {
    const bar = tablist.querySelector(".tab-ink-bar");
    const active = tablist.querySelector('[role="tab"][aria-selected="true"]');
    if (!bar || !active) return;
    const inset = 8;
    const left = active.offsetLeft + inset;
    const width = Math.max(active.offsetWidth - inset * 2, 16);
    bar.style.width = `${width}px`;
    bar.style.transform = `translateX(${left}px)`;
  }

  function syncAllSliders() {
    for (const list of document.querySelectorAll('[role="tablist"][data-has-slider="true"]')) {
      syncTabSlider(list);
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
    requestAnimationFrame(syncAllSliders);
    document.dispatchEvent(new CustomEvent("ab:langchange", { detail: { lang: activeLang } }));
  }

  function initHeaderScroll() {
    const header = document.querySelector(".site-header");
    if (!header) return;
    const sync = () => {
      header.classList.toggle("is-scrolled", window.scrollY > 10);
    };
    sync();
    window.addEventListener("scroll", sync, { passive: true });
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

      const selectTab = (tab, moveFocus) => {
        const targetId = tab.getAttribute("aria-controls");
        for (const t of tabs) {
          const isCurrent = t === tab;
          t.setAttribute("aria-selected", String(isCurrent));
          t.tabIndex = isCurrent ? 0 : -1;
        }
        for (const p of panels) {
          if (p.id === targetId) {
            p.removeAttribute("hidden");
          } else {
            p.setAttribute("hidden", "until-found");
          }
        }
        syncTabSlider(tablist);
        if (moveFocus) tab.focus();
      };

      for (const tab of tabs) {
        tab.addEventListener("click", () => selectTab(tab, false));
        tab.addEventListener("keydown", (event) => {
          const index = tabs.indexOf(tab);
          let nextIndex = -1;
          if (event.key === "ArrowRight") nextIndex = (index + 1) % tabs.length;
          else if (event.key === "ArrowLeft") nextIndex = (index - 1 + tabs.length) % tabs.length;
          else if (event.key === "Home") nextIndex = 0;
          else if (event.key === "End") nextIndex = tabs.length - 1;
          if (nextIndex >= 0) {
            event.preventDefault();
            selectTab(tabs[nextIndex], true);
          }
        });
      }

      for (const panel of panels) {
        panel.addEventListener("beforematch", () => {
          const owner = tabs.find((t) => t.getAttribute("aria-controls") === panel.id);
          if (owner) selectTab(owner, false);
        });
      }

      root.__selectTabByKey = (key) => {
        const match = tabs.find((t) => t.dataset.tabKey === key);
        if (match) selectTab(match, false);
      };

      requestAnimationFrame(() => syncTabSlider(tablist));
    }

    window.addEventListener("resize", () => requestAnimationFrame(syncAllSliders), {
      passive: true,
    });
  }

  function initCommandPalette() {
    const dialog = document.createElement("dialog");
    dialog.className = "cmd-dialog";
    dialog.setAttribute("aria-label", "Command Palette");

    const searchBar = document.createElement("div");
    searchBar.className = "cmd-search-bar";

    const input = document.createElement("input");
    input.className = "cmd-input";
    input.type = "text";
    input.setAttribute("autocomplete", "off");

    const esc = document.createElement("span");
    esc.className = "cmd-esc";
    esc.textContent = "Esc";

    searchBar.append(input, esc);

    const list = document.createElement("div");
    list.className = "cmd-list";
    list.setAttribute("role", "listbox");

    dialog.append(searchBar, list);
    document.body.appendChild(dialog);

    let selectedIdx = 0;
    let visibleItems = [];

    function defaultCommands() {
      const zh = currentLang() === "zh-cn";
      const custom = typeof window.__PAGE_COMMANDS === "function" ? window.__PAGE_COMMANDS(zh) : [];
      const base = [
        {
          label: zh ? "切换纸色外观（宣纸 / 乌墨 / 系统）" : "Cycle Paper Theme (Light / Dark / Auto)",
          sub: "Theme",
          run: () => document.querySelector("[data-theme-toggle]")?.click(),
        },
        {
          label: zh ? "切换界面语言（中文 / English）" : "Switch Language (EN / 中文)",
          sub: "Locale",
          run: () => document.querySelector("[data-lang-toggle]")?.click(),
        },
        {
          label: zh ? "前往 AmazingBoom 首页" : "Open AmazingBoom Home",
          sub: "/",
          run: () => {
            window.location.href = "/";
          },
        },
        {
          label: zh ? "打开 GitHub 源码仓库" : "Open GitHub Repository",
          sub: "boomytc/Inlay",
          run: () => window.open("https://github.com/boomytc/Inlay", "_blank", "noopener"),
        },
      ];
      return [...custom, ...base];
    }

    function renderList() {
      const q = input.value.trim().toLowerCase();
      const all = defaultCommands();
      visibleItems = q
        ? all.filter(
            (item) =>
              item.label.toLowerCase().includes(q) ||
              (item.sub && item.sub.toLowerCase().includes(q))
          )
        : all;

      if (selectedIdx >= visibleItems.length) selectedIdx = 0;
      list.replaceChildren();

      if (visibleItems.length === 0) {
        const empty = document.createElement("div");
        empty.className = "cmd-empty";
        empty.textContent = currentLang() === "zh-cn" ? "无匹配的命令" : "No matching commands";
        list.appendChild(empty);
        return;
      }

      visibleItems.forEach((item, idx) => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "cmd-item";
        btn.setAttribute("role", "option");
        btn.setAttribute("aria-selected", String(idx === selectedIdx));

        const title = document.createElement("span");
        title.textContent = item.label;

        const sub = document.createElement("span");
        sub.className = "cmd-item-sub";
        sub.textContent = item.sub || "";

        btn.append(title, sub);
        btn.addEventListener("click", () => {
          dialog.close();
          item.run();
        });
        list.appendChild(btn);
      });
    }

    function openPalette() {
      input.value = "";
      input.placeholder =
        currentLang() === "zh-cn" ? "输入命令、平台或操作..." : "Type a command or download target...";
      selectedIdx = 0;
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
        renderList();
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        selectedIdx = (selectedIdx - 1 + visibleItems.length) % visibleItems.length;
        renderList();
      } else if (event.key === "Enter") {
        event.preventDefault();
        const chosen = visibleItems[selectedIdx];
        if (chosen) {
          dialog.close();
          chosen.run();
        }
      }
    });

    dialog.addEventListener("click", (event) => {
      if (event.target === dialog) dialog.close();
    });

    document.addEventListener("keydown", (event) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (dialog.open) dialog.close();
        else openPalette();
      }
    });

    for (const btn of document.querySelectorAll("[data-cmd-open]")) {
      btn.addEventListener("click", openPalette);
    }
  }

  function initMotionChoreography() {
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    if (typeof window.gsap === "undefined") return;

    const { gsap, ScrollTrigger } = window;
    if (ScrollTrigger) gsap.registerPlugin(ScrollTrigger);

    // Subtle paper & ink brushstroke reveal matching Inlay's startup rhythm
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
        duration: 0.55,
        ease: "back.out(1.4)",
        clearProps: "transform",
      });
    }

    if (ScrollTrigger) {
      for (const el of document.querySelectorAll(".cap-item, .folio-col, .product-sheet")) {
        gsap.from(el, {
          y: 16,
          duration: 0.5,
          ease: "power2.out",
          clearProps: "transform",
          scrollTrigger: {
            trigger: el,
            start: "top 88%",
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

  window.AmazingBoomSite = {
    currentLang,
    applyLanguage,
    detectClientTarget,
    toast: showToast,
  };

  document.addEventListener("DOMContentLoaded", () => {
    applyTheme(preferredTheme());
    initHeaderScroll();
    initTabs();
    initCommandPalette();
    applyLanguage(activeLang);
    requestAnimationFrame(initMotionChoreography);

    for (const btn of document.querySelectorAll("[data-theme-toggle]")) {
      btn.addEventListener("click", () => {
        const next = nextTheme(preferredTheme());
        try {
          if (next === "auto") localStorage.removeItem(THEME_KEY);
          else localStorage.setItem(THEME_KEY, next);
        } catch {
          // Ignore storage errors.
        }
        applyTheme(next);
        const zh = currentLang() === "zh-cn";
        const msgMap = zh
          ? { auto: "纸色已恢复跟随系统", light: "已切换至宣纸浅色", dark: "已切换至乌墨深色" }
          : { auto: "Following system paper appearance", light: "Switched to Xuan Light", dark: "Switched to Ink Dark" };
        showToast(msgMap[next]);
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
