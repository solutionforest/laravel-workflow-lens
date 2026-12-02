(() => {
  const root = document.documentElement;
  const saved = localStorage.getItem("wl-theme");
  const prefersDark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  const applyTheme = (theme) => {
    root.setAttribute("data-theme", theme);
    const btn = document.getElementById("theme-toggle");
    if (btn) btn.textContent = theme === "dark" ? "Light" : "Dark";
  };
  applyTheme(saved || (prefersDark ? "dark" : "light"));

  const themeBtn = document.getElementById("theme-toggle");
  if (themeBtn) {
    themeBtn.addEventListener("click", () => {
      const next = root.getAttribute("data-theme") === "dark" ? "light" : "dark";
      localStorage.setItem("wl-theme", next);
      applyTheme(next);
    });
  }

  // Mobile sidebar drawer
  const sidebar = document.getElementById("sidebar");
  const menuBtn = document.getElementById("menu-toggle");
  if (menuBtn && sidebar) {
    menuBtn.addEventListener("click", () => {
      const open = sidebar.classList.toggle("open");
      menuBtn.setAttribute("aria-expanded", String(open));
    });
    sidebar.querySelectorAll("a").forEach((a) => {
      a.addEventListener("click", () => sidebar.classList.remove("open"));
    });
  }

  // Copy-to-clipboard for every code block
  document.querySelectorAll(".code-block").forEach((block) => {
    const btn = block.querySelector(".copy-btn");
    const code = block.querySelector("pre code");
    if (!btn || !code) return;
    btn.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(code.innerText);
        btn.textContent = "Copied";
        btn.classList.add("copied");
        setTimeout(() => {
          btn.textContent = "Copy";
          btn.classList.remove("copied");
        }, 1600);
      } catch {
        btn.textContent = "Failed";
      }
    });
  });

  // Quick filter for sidebar navigation + '/' shortcut
  const search = document.getElementById("doc-search");
  if (search && sidebar) {
    const groups = Array.from(sidebar.querySelectorAll(".nav-group"));
    search.addEventListener("input", () => {
      const q = search.value.trim().toLowerCase();
      groups.forEach((group) => {
        let visible = 0;
        group.querySelectorAll("li").forEach((li) => {
          const match = !q || li.textContent.toLowerCase().includes(q);
          li.style.display = match ? "" : "none";
          if (match) visible += 1;
        });
        group.style.display = visible > 0 ? "" : "none";
      });
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "/" && document.activeElement !== search && !/INPUT|TEXTAREA/.test(document.activeElement.tagName)) {
        e.preventDefault();
        search.focus();
      } else if (e.key === "Escape" && document.activeElement === search) {
        search.value = "";
        search.dispatchEvent(new Event("input"));
        search.blur();
      }
    });
  }

  // Active scrollspy for right TOC and left sidebar
  const headings = Array.from(document.querySelectorAll("article h2[id], article h3[id]"));
  const navLinks = Array.from(document.querySelectorAll(".sidebar a[href^='#'], .toc a[href^='#']"));
  if ("IntersectionObserver" in window && headings.length > 0) {
    const setActive = (id) => {
      navLinks.forEach((link) => {
        link.classList.toggle("active", link.getAttribute("href") === `#${id}`);
      });
    };
    const observer = new IntersectionObserver(
      (entries) => {
        const visible = entries.filter((e) => e.isIntersecting);
        if (visible.length > 0) setActive(visible[0].target.id);
      },
      { rootMargin: "-80px 0px -70% 0px", threshold: 0 }
    );
    headings.forEach((h) => observer.observe(h));
  }
})();
