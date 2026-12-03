// Per-browser display preferences and keyboard shortcuts. Nothing here talks to the server.
(function () {
  "use strict";
  var root = document.documentElement;
  var dark = window.matchMedia("(prefers-color-scheme: dark)");

  // Storage can be blocked; preferences then last for one page.
  function read(key, fallback) {
    try { return localStorage.getItem(key) || fallback; } catch (e) { return fallback; }
  }
  function write(key, value) {
    try { localStorage.setItem(key, value); } catch (e) {}
  }
  var theme = read("lens-theme", "auto");
  var zone = read("lens-zone", "utc");
  var selected = null;

  function applyTheme() {
    root.dataset.theme = theme === "auto" ? (dark.matches ? "dark" : "light") : theme;
  }
  applyTheme();
  dark.addEventListener("change", applyTheme);

  function pad(n) { return String(n).padStart(2, "0"); }
  function local(date) {
    return date.getFullYear() + "-" + pad(date.getMonth() + 1) + "-" + pad(date.getDate()) +
      " " + pad(date.getHours()) + ":" + pad(date.getMinutes()) + ":" + pad(date.getSeconds());
  }
  function applyZone() {
    var name = Intl.DateTimeFormat().resolvedOptions().timeZone || "local";
    document.querySelectorAll("time[datetime]").forEach(function (el) {
      var iso = el.getAttribute("datetime");
      var date = new Date(iso);
      if (isNaN(date)) return;
      var utc = iso.slice(0, 19).replace("T", " ");
      el.textContent = zone === "local" ? local(date) : utc;
      el.title = utc + " UTC";
    });
    document.querySelectorAll("[data-tz]").forEach(function (el) {
      el.textContent = zone === "local" ? name : "UTC";
    });
  }

  function rows() {
    return Array.prototype.slice.call(document.querySelectorAll("main tbody tr"))
      .filter(function (tr) { return tr.querySelector("a.table-link"); });
  }
  function href(tr) { return tr.querySelector("a.table-link").getAttribute("href"); }
  function mark() {
    rows().forEach(function (tr) { tr.classList.toggle("selected", href(tr) === selected); });
  }
  function move(step) {
    var all = rows();
    if (!all.length) return;
    var at = all.findIndex(function (tr) { return href(tr) === selected; });
    var next = at < 0 ? (step > 0 ? 0 : all.length - 1) : Math.min(all.length - 1, Math.max(0, at + step));
    selected = href(all[next]);
    // A button clicked earlier keeps focus, and would take the Enter meant for this row.
    if (document.activeElement && document.activeElement.blur) document.activeElement.blur();
    mark();
    all[next].scrollIntoView({ block: "nearest" });
  }

  function label() {
    var t = document.querySelector("[data-pref=theme]");
    var z = document.querySelector("[data-pref=zone]");
    if (t) t.textContent = "Theme: " + theme;
    if (z) z.textContent = "Time: " + (zone === "local" ? "local" : "UTC");
  }
  // Run after every load and every htmx swap, which brings back server-rendered text.
  function refresh() { applyZone(); label(); mark(); }

  document.addEventListener("DOMContentLoaded", function () {
    refresh();
    if (location.hash === "#search") focusSearch();
  });
  document.addEventListener("htmx:afterSettle", refresh);

  document.addEventListener("click", function (event) {
    var button = event.target.closest("[data-pref]");
    if (!button) return;
    if (button.dataset.pref === "theme") {
      theme = theme === "auto" ? "light" : theme === "light" ? "dark" : "auto";
      write("lens-theme", theme);
      applyTheme();
    } else {
      zone = zone === "utc" ? "local" : "utc";
      write("lens-zone", zone);
    }
    refresh();
  });

  function focusSearch() {
    var box = document.querySelector("input[name=search]:not([type=hidden])");
    if (box) { box.focus(); box.select(); }
    return !!box;
  }
  document.addEventListener("keydown", function (event) {
    if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
    var target = event.target;
    // Typing in a field is typing, not a shortcut.
    if (target.closest("input, textarea, select, [contenteditable]")) {
      if (event.key === "Escape") target.blur();
      return;
    }
    if (event.key === "/") {
      event.preventDefault();
      if (!focusSearch()) {
        var runs = document.querySelector("header a[href$='/runs']");
        if (runs) location.href = runs.getAttribute("href") + "#search";
      }
    } else if (event.key === "j" || event.key === "k") {
      move(event.key === "j" ? 1 : -1);
    } else if (event.key === "Enter" && selected && !target.closest("a, button, summary")) {
      var row = rows().find(function (tr) { return href(tr) === selected; });
      if (row) location.href = selected;
    }
  });
})();
