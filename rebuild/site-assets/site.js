"use strict";
(() => {
  const root = document.body;
  const links = [...document.querySelectorAll("[data-language]")];
  const available = links.map(link => link.dataset.language);
  const store = "panelnest.language";
  let saved;
  try { saved = localStorage.getItem(store); } catch (_) { /* Storage is optional. */ }
  if (root.dataset.autoLanguage === "true") {
    const preferred = available.includes(saved) ? saved : "en";
    if (preferred && preferred !== "en") location.replace(root.dataset.base + preferred + "/" + location.hash);
  }
  links.forEach(link => link.addEventListener("click", () => {
    try { localStorage.setItem(store, link.dataset.language); } catch (_) { /* Links still work. */ }
  }));
  const menu = document.querySelector(".languages");
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && menu.open) {
      menu.open = false;
      menu.querySelector("summary").focus();
    }
  });
  document.addEventListener("click", event => {
    if (!menu.contains(event.target)) menu.open = false;
  });
  const toggle = document.getElementById("theme-toggle");
  const updateTheme = () => {
    const dark = document.documentElement.dataset.theme === "dark";
    const label = dark ? toggle.dataset.light : toggle.dataset.dark;
    toggle.querySelector("span").textContent = label;
    toggle.querySelector("use").setAttribute("href", dark ? "#sun" : "#moon");
    toggle.setAttribute("aria-label", label);
    document.querySelector('meta[name="theme-color"]').content = dark ? "#101723" : "#f6f8fc";
  };
  toggle.hidden = false;
  updateTheme();
  toggle.addEventListener("click", () => {
    const theme = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = theme;
    try { localStorage.setItem("panelnest.theme", theme); } catch (_) { /* Optional storage. */ }
    updateTheme();
  });
  const filters = document.querySelector(".switch");
  if (!filters) return;
  const cards = [...document.querySelectorAll(".source-card")];
  const buttons = [...filters.querySelectorAll("button")];
  function filter(key) {
    for (const card of cards) {
      card.hidden = key !== "all" && !card.dataset.langs.split(" ").includes(key);
    }
    for (const button of buttons) {
      button.setAttribute("aria-pressed", String(button.dataset.filter === key));
    }
    document.getElementById("count").textContent = cards.filter(card => !card.hidden).length;
  }
  filters.hidden = false;
  for (const button of buttons) button.onclick = () => filter(button.dataset.filter);
  window.addEventListener("hashchange", () => {
    const target = document.getElementById(location.hash.slice(1));
    if (target?.hidden && cards.includes(target)) {
      filter("all");
      target.scrollIntoView();
    }
  });
  const dialog = document.querySelector("dialog");
  if (dialog?.showModal) {
    for (const card of cards) {
      const link = card.querySelector("a.card");
      link.setAttribute("aria-haspopup", "dialog");
      link.onclick = event => {
        if (event.ctrlKey || event.shiftKey || event.metaKey || event.altKey) return;
        event.preventDefault();
        dialog.querySelector("#detail").replaceChildren(card.querySelector("template").content.cloneNode(true));
        dialog.showModal();
        dialog.scrollTop = 0;
      };
    }
    document.getElementById("dismiss").onclick = () => dialog.close();
    dialog.onclick = event => { if (event.target === dialog) dialog.close(); };
  }
  let clearStatus;
  for (const copy of document.querySelectorAll("#copy-url,#copy2")) {
    copy.hidden = false;
    copy.addEventListener("click", async () => {
      const code = document.getElementById("list-url");
      const status = document.getElementById("copy-status");
      try {
        await navigator.clipboard.writeText(code.textContent);
        status.textContent = status.dataset.success;
      } catch (_) {
        const range = document.createRange(); range.selectNodeContents(code);
        const selection = window.getSelection(); selection.removeAllRanges(); selection.addRange(range);
        code.focus(); status.textContent = status.dataset.failure;
      }
      clearTimeout(clearStatus);
      clearStatus = setTimeout(() => { status.textContent = ""; }, 4200);
    });
  }
})();
