/* Guide search. The index is fetched only when a search box is used.
   Pages work without this script; search is the only part that needs it. */
(function () {
  "use strict";

  var indexPromise = null;

  function loadIndex(form) {
    if (!indexPromise) {
      indexPromise = fetch(form.dataset.index)
        .then(function (r) {
          if (!r.ok) throw new Error("search index: " + r.status);
          return r.json();
        })
        .catch(function (err) {
          indexPromise = null;
          throw err;
        });
    }
    return indexPromise;
  }

  function tokensOf(text) {
    return (text.toLowerCase().match(/[\p{L}\p{N}]+/gu) || []);
  }

  function searchEntries(entries, query) {
    var tokens = tokensOf(query);
    if (!tokens.length) return [];
    var results = [];
    entries.forEach(function (entry) {
      var title = entry.title.toLowerCase();
      var headings = (entry.headings || []).join("\n").toLowerCase();
      var text = (entry.text || "").toLowerCase();
      var score = 0;
      var matched = true;
      tokens.forEach(function (token) {
        var t = title.indexOf(token) !== -1;
        var h = headings.indexOf(token) !== -1;
        var b = text.indexOf(token) !== -1;
        if (!t && !h && !b) matched = false;
        if (t) score += 10;
        if (h) score += 5;
        if (b) score += 1;
      });
      if (matched) results.push({ entry: entry, score: score });
    });
    results.sort(function (a, b) {
      return b.score - a.score || a.entry.title.localeCompare(b.entry.title);
    });
    return results;
  }

  function snippetFor(entry, query) {
    var tokens = tokensOf(query);
    var text = entry.text || "";
    var lower = text.toLowerCase();
    var at = -1;
    for (var i = 0; i < tokens.length; i++) {
      var pos = lower.indexOf(tokens[i]);
      if (pos !== -1 && (at === -1 || pos < at)) at = pos;
    }
    if (at === -1) return entry.headings && entry.headings[0] ? entry.headings[0] : "";
    var start = Math.max(0, at - 60);
    var end = Math.min(text.length, at + 110);
    return (start > 0 ? "…" : "") + text.slice(start, end).trim() + (end < text.length ? "…" : "");
  }

  function runSearch(form) {
    var input = form.querySelector('input[name="q"]');
    var status = form.querySelector(".gsearch-status");
    var list = form.querySelector(".gsearch-results");
    var query = input.value.trim();
    list.textContent = "";
    if (!query) {
      status.textContent = "";
      return;
    }
    loadIndex(form).then(function (entries) {
      var results = searchEntries(entries, query);
      if (!results.length) {
        status.textContent = "No results for " + query + ".";
        return;
      }
      status.textContent = results.length === 1 ? "1 result" : results.length + " results";
      var base = form.dataset.base || "";
      results.slice(0, 20).forEach(function (r) {
        var li = document.createElement("li");
        var a = document.createElement("a");
        a.href = base + r.entry.url;
        a.textContent = r.entry.title;
        var snippet = snippetFor(r.entry, query);
        if (snippet) {
          var span = document.createElement("span");
          span.className = "gsearch-snippet";
          span.textContent = snippet;
          a.appendChild(span);
        }
        li.appendChild(a);
        list.appendChild(li);
      });
    }).catch(function () {
      status.textContent = "Search could not load. Try again in a moment.";
    });
  }

  document.querySelectorAll("form.gsearch").forEach(function (form) {
    var input = form.querySelector('input[name="q"]');
    var timer = null;
    form.addEventListener("submit", function (event) {
      event.preventDefault();
      runSearch(form);
    });
    form.addEventListener("input", function () {
      clearTimeout(timer);
      timer = setTimeout(function () { runSearch(form); }, 250);
    });
    form.addEventListener("keydown", function (event) {
      if (event.key === "Escape") {
        input.value = "";
        runSearch(form);
      }
    });
    var params = new URLSearchParams(window.location.search);
    var q = params.get("q");
    if (q) {
      input.value = q;
      runSearch(form);
    }
  });
})();
