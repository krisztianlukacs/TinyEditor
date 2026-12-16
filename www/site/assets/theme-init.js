/* Runs in <head> before paint so an explicit choice never flashes. */
try {
  var t = localStorage.getItem("te-theme");
  if (t === "light" || t === "dark") document.documentElement.setAttribute("data-theme", t);
} catch (e) { /* storage may be blocked: stay on Auto */ }
