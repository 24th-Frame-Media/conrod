/* Guide search. The index is fetched only when a search box is used.
   Pages work without this script; search is the only part that needs it.
   The matching helpers are exported so they can be tried in node. */
(function () {
  "use strict";

  var MAX_RESULTS = 12;

  function wordsOf(text) {
    return (String(text || "").toLowerCase().match(/[\p{L}\p{N}]+/gu) || []);
  }

  function cleanWord(word) {
    return String(word || "").toLowerCase().replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
  }

  function tokenInWords(token, words) {
    return words.some(function (w) { return w.indexOf(token) === 0; });
  }

  /* Every typed word must match, from the start of a word, in the title,
     the heading or the text. Title matches rank first, then headings, then text. */
  function scoreEntry(entry, tokens) {
    var titleWords = wordsOf(entry.title);
    var headingWords = wordsOf(entry.heading || "");
    var textWords = wordsOf(entry.text || "");
    var score = 0;
    for (var i = 0; i < tokens.length; i++) {
      var token = tokens[i];
      if (tokenInWords(token, titleWords)) score += 10;
      else if (tokenInWords(token, headingWords)) score += 5;
      else if (tokenInWords(token, textWords)) score += 1;
      else return -1;
    }
    return score;
  }

  function searchEntries(entries, query) {
    var tokens = wordsOf(query);
    if (!tokens.length) return { total: 0, shown: [] };
    var results = [];
    entries.forEach(function (entry) {
      var score = scoreEntry(entry, tokens);
      if (score >= 0) results.push({ entry: entry, score: score });
    });
    function occurrences(entry) {
      var words = wordsOf(entry.text || "");
      var headingWords = wordsOf(entry.heading || "");
      var n = 0;
      words.forEach(function (w) {
        if (tokens.some(function (t) { return w.indexOf(t) === 0; })) n += 1;
      });
      headingWords.forEach(function (w) {
        if (tokens.some(function (t) { return w.indexOf(t) === 0; })) n += 3;
      });
      return n;
    }
    results.forEach(function (r) { r.occurrences = occurrences(r.entry); });
    results.sort(function (a, b) {
      if (b.score !== a.score) return b.score - a.score;
      if (a.score >= 10 && !a.entry.heading !== !b.entry.heading) return a.entry.heading ? 1 : -1;
      if (b.occurrences !== a.occurrences) return b.occurrences - a.occurrences;
      var byTitle = a.entry.title.localeCompare(b.entry.title);
      if (byTitle) return byTitle;
      return (a.entry.heading || "").localeCompare(b.entry.heading || "");
    });
    return { total: results.length, shown: results.slice(0, MAX_RESULTS) };
  }

  function displayTitle(entry) {
    return entry.heading ? entry.title + ": " + entry.heading : entry.title;
  }

  function escapeHtml(text) {
    return String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;")
      .replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  }

  /* A snippet starting and ending at whole words, with the matches marked. */
  function snippetHtml(entry, query) {
    var tokens = wordsOf(query);
    var words = String(entry.text || "").split(/\s+/).filter(Boolean);
    if (!words.length) return "";
    var at = -1;
    for (var i = 0; i < words.length; i++) {
      var cleaned = cleanWord(words[i]);
      if (tokens.some(function (t) { return cleaned.indexOf(t) === 0; })) { at = i; break; }
    }
    if (at === -1) {
      return escapeHtml(words.slice(0, 18).join(" "));
    }
    var start = Math.max(0, at - 7);
    var end = Math.min(words.length, at + 13);
    var parts = words.slice(start, end).map(function (word) {
      var m = /^([^\p{L}\p{N}]*)(.*?)([^\p{L}\p{N}]*)$/u.exec(word);
      var core = m[2];
      var hit = core && tokens.some(function (t) { return core.toLowerCase().indexOf(t) === 0; });
      return hit
        ? escapeHtml(m[1]) + "<mark>" + escapeHtml(core) + "</mark>" + escapeHtml(m[3])
        : escapeHtml(word);
    });
    return (start > 0 ? "… " : "") + parts.join(" ") + (end < words.length ? " …" : "");
  }

  if (typeof module !== "undefined" && module.exports) {
    module.exports = {
      wordsOf: wordsOf,
      scoreEntry: scoreEntry,
      searchEntries: searchEntries,
      displayTitle: displayTitle,
      snippetHtml: snippetHtml,
      MAX_RESULTS: MAX_RESULTS
    };
  }
  if (typeof document === "undefined") return;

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

  var panel = document.querySelector(".gsearch-panel");
  var statusEl = panel ? panel.querySelector(".gsearch-status") : null;
  var listEl = panel ? panel.querySelector(".gsearch-results") : null;
  var mainCol = document.querySelector(".gmaincol");
  var inputs = document.querySelectorAll('form.gsearch input[name="q"]');
  var latest = 0;

  function restoreArticle() {
    latest += 1;
    if (panel) panel.hidden = true;
    if (mainCol) mainCol.classList.remove("searching");
    if (listEl) listEl.textContent = "";
    if (statusEl) statusEl.textContent = "";
  }

  function clearSearch() {
    inputs.forEach(function (i) { i.value = ""; });
    restoreArticle();
  }

  function showResults(entries, query, base) {
    var found = searchEntries(entries, query);
    listEl.textContent = "";
    if (!found.total) {
      statusEl.textContent = "No results for \u201c" + query + "\u201d. Try a shorter word.";
    } else {
      statusEl.textContent = found.total === 1 ? "1 result"
        : found.total > found.shown.length
          ? "Showing the best " + found.shown.length + " of " + found.total + " results"
          : found.total + " results";
    }
    found.shown.forEach(function (r) {
      var li = document.createElement("li");
      var a = document.createElement("a");
      a.href = base + r.entry.url;
      var title = document.createElement("span");
      title.className = "gsearch-result-title";
      title.textContent = displayTitle(r.entry);
      var snippet = document.createElement("span");
      snippet.className = "gsearch-snippet";
      snippet.innerHTML = snippetHtml(r.entry, query);
      a.appendChild(title);
      a.appendChild(snippet);
      li.appendChild(a);
      listEl.appendChild(li);
    });
    panel.hidden = false;
    mainCol.classList.add("searching");
  }

  function runSearch(form) {
    var query = form.querySelector('input[name="q"]').value.trim();
    inputs.forEach(function (other) { other.value = query; });
    if (!query || !panel) {
      restoreArticle();
      return;
    }
    var mine = ++latest;
    loadIndex(form).then(function (entries) {
      if (mine === latest) showResults(entries, query, form.dataset.base || "");
    }).catch(function () {
      if (mine !== latest) return;
      statusEl.textContent = "Search could not load. Try again in a moment.";
      panel.hidden = false;
      mainCol.classList.add("searching");
    });
  }

  document.querySelectorAll("form.gsearch").forEach(function (form) {
    var timer = null;
    form.addEventListener("submit", function (event) {
      event.preventDefault();
      clearTimeout(timer);
      runSearch(form);
    });
    form.addEventListener("input", function () {
      clearTimeout(timer);
      timer = setTimeout(function () { runSearch(form); }, 250);
    });
    form.addEventListener("keydown", function (event) {
      if (event.key === "Escape") clearSearch();
    });
  });

  if (panel) {
    panel.addEventListener("keydown", function (event) {
      if (event.key === "Escape") clearSearch();
    });
    // A result on the page already open only changes the address bar's
    // anchor, so bring the article back before the browser jumps to it.
    panel.addEventListener("click", function (event) {
      var a = event.target.closest("a");
      if (a && a.pathname === window.location.pathname) clearSearch();
    });
  }

  var firstQuery = new URLSearchParams(window.location.search).get("q");
  var firstForm = document.querySelector("form.gsearch");
  if (firstQuery && firstForm) {
    firstForm.querySelector('input[name="q"]').value = firstQuery;
    runSearch(firstForm);
  }
})();
