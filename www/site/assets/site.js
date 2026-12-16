/* TinyEditor site: the Light / Dark / Auto switch. Auto follows the system live
   (CSS media query), an explicit choice is stored in localStorage. */
(function () {
  var KEY = "te-theme";
  var root = document.documentElement;
  function stored() {
    try { var v = localStorage.getItem(KEY); return v === "light" || v === "dark" ? v : "auto"; } catch (e) { return "auto"; }
  }
  function apply(mode) {
    if (mode === "light" || mode === "dark") root.setAttribute("data-theme", mode);
    else root.removeAttribute("data-theme");
    var btns = document.querySelectorAll(".theme-switch button");
    for (var i = 0; i < btns.length; i++) {
      btns[i].setAttribute("aria-pressed", String(btns[i].getAttribute("data-mode") === mode));
    }
  }
  function save(mode) {
    try { if (mode === "auto") localStorage.removeItem(KEY); else localStorage.setItem(KEY, mode); } catch (e) { /* storage may be blocked */ }
  }
  document.addEventListener("DOMContentLoaded", function () {
    apply(stored());
    var btns = document.querySelectorAll(".theme-switch button");
    for (var i = 0; i < btns.length; i++) {
      btns[i].addEventListener("click", function (ev) {
        var mode = ev.currentTarget.getAttribute("data-mode");
        save(mode);
        apply(mode);
      });
    }
  });
})();
