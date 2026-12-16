/* Reads /download/files/latest.json (same origin, nothing third-party) and fills
   the download page and the home page button. The shape is validated strictly:
   anything unexpected counts as "no release has been published yet".
   File links are the manifest's `url`, used as is, but only same-site paths
   under /download/files/ are accepted. */
(function () {
  var MANIFEST = "/download/files/latest.json";
  var ARCH = { arm64: "Apple Silicon", x86_64: "Intel", universal: "Apple Silicon and Intel" };

  function isStr(v) { return typeof v === "string"; }
  function isTime(v) { return isStr(v) && /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/.test(v) && !isNaN(Date.parse(v)); }
  function validFile(f) {
    return !!f && typeof f === "object" &&
      f.platform === "macos" &&
      isStr(f.arch) && /^[a-z0-9_]+$/.test(f.arch) &&
      isStr(f.name) && /^[A-Za-z0-9._-]+$/.test(f.name) &&
      isStr(f.url) && /^\/download\/files\/[A-Za-z0-9._\/-]+$/.test(f.url) && f.url.indexOf("..") < 0 &&
      typeof f.size === "number" && isFinite(f.size) && f.size > 0 && Math.floor(f.size) === f.size &&
      isStr(f.sha256) && /^[0-9a-f]{64}$/.test(f.sha256);
  }
  function validFiles(a) { return Array.isArray(a) && a.length > 0 && a.every(validFile); }
  function validRelease(r) {
    return !!r && typeof r === "object" && isStr(r.version) && /^\d+\.\d+\.\d+$/.test(r.version) &&
      isTime(r.released_at) && validFiles(r.files);
  }
  function valid(m) {
    return validRelease(m) && m.product === "TinyEditor" &&
      isStr(m.commit) && /^[0-9a-f]{40}$/.test(m.commit) &&
      isStr(m.min_macos) && /^\d+(\.\d+){0,2}$/.test(m.min_macos) &&
      Array.isArray(m.previous) && m.previous.every(validRelease);
  }

  function p2(n) { return (n < 10 ? "0" : "") + n; }
  function utc(iso) {
    var d = new Date(iso);
    return d.getUTCFullYear() + "-" + p2(d.getUTCMonth() + 1) + "-" + p2(d.getUTCDate()) + " " + p2(d.getUTCHours()) + ":" + p2(d.getUTCMinutes()) + " UTC";
  }
  function size(n) { return n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : Math.max(1, Math.round(n / 1024)) + " KB"; }
  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }
  function field(root, name, text) {
    var n = root.querySelector('[data-field="' + name + '"]');
    if (n) n.textContent = text;
  }
  function macos(min) { return "macOS " + min.replace(/\.0(\.0)?$/, "") + " or later"; }

  function fileRow(f, version, released) {
    var row = el("div", "dl-file");
    var a = el("a", "btn", "Download for macOS");
    a.href = f.url;
    a.setAttribute("download", "");
    row.appendChild(a);
    var meta = el("div", "dl-meta-list");
    meta.appendChild(el("span", "", f.name + " \u00b7 " + size(f.size)));
    meta.appendChild(el("span", "", (ARCH[f.arch] || f.arch) + " (" + f.arch + ")"));
    var sum = el("span", "dl-sha");
    sum.appendChild(document.createTextNode("SHA-256: "));
    sum.appendChild(el("code", "", f.sha256));
    meta.appendChild(sum);
    row.appendChild(meta);
    return row;
  }

  function renderHome(m) {
    var v = document.querySelector("[data-dl-version]");
    if (v) v.textContent = "Version " + m.version + " \u00b7 " + macos(m.min_macos);
  }

  function renderPage(m) {
    var status = document.getElementById("dl-status");
    status.textContent = "Latest version: " + m.version + ", released " + utc(m.released_at) + ".";
    status.removeAttribute("data-state");
    var card = document.getElementById("dl-release");
    field(card, "version", m.version);
    field(card, "released", utc(m.released_at));
    var arches = m.files.map(function (f) { return ARCH[f.arch] || f.arch; }).join(", ");
    field(card, "requirements", macos(m.min_macos) + ", " + arches);
    var box = card.querySelector("[data-files]");
    m.files.forEach(function (f) { box.appendChild(fileRow(f, m.version, m.released_at)); });
    card.hidden = false;
    document.getElementById("first-open").hidden = false;
    document.getElementById("verify").hidden = false;
    if (m.previous.length) {
      var list = document.querySelector("[data-previous]");
      m.previous.forEach(function (r) {
        var li = el("li");
        li.appendChild(el("strong", "", r.version));
        li.appendChild(el("span", "", utc(r.released_at)));
        r.files.forEach(function (f) {
          var a = el("a", "", f.name + " (" + size(f.size) + ")");
          a.href = f.url;
          li.appendChild(a);
        });
        list.appendChild(li);
      });
      document.getElementById("previous").hidden = false;
    }
  }

  function none() {
    var status = document.getElementById("dl-status");
    if (status) {
      status.textContent = "No release has been published yet. You can build TinyEditor from source, see below.";
      status.setAttribute("data-state", "none");
    }
  }

  var onPage = !!document.getElementById("dl-status");
  var ctl = typeof AbortController === "function" ? new AbortController() : null;
  var timer = setTimeout(function () { if (ctl) ctl.abort(); }, 8000);
  fetch(MANIFEST, { cache: "no-store", credentials: "omit", signal: ctl ? ctl.signal : undefined })
    .then(function (r) { if (!r.ok) throw new Error("status " + r.status); return r.json(); })
    .then(function (m) {
      clearTimeout(timer);
      if (!valid(m)) { none(); return; }
      if (onPage) renderPage(m); else renderHome(m);
    })
    .catch(function () { clearTimeout(timer); none(); });
})();
