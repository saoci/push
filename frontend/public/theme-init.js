(() => {
  let selected = "system"
  try { selected = localStorage.getItem("gateway.theme") || "system" } catch {}
  const dark = selected === "dark" || (selected !== "light" && window.matchMedia?.("(prefers-color-scheme: dark)").matches)
  document.documentElement.dataset.mode = dark ? "dark" : "light"
})()
