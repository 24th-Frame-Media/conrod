/* Platform detection for the Download section.
   Highlights the visitor's platform card and retitles the hero CTA.
   No network, no analytics. Without JS every card stays equal. */
(function () {
  "use strict";
  var ua = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || navigator.userAgent || "";
  var platform = null;
  /* Android reports itself as Linux; phones get the plain page. */
  if (/android|iphone|ipad/i.test(navigator.userAgent)) return;
  if (/win/i.test(ua)) platform = "windows";
  else if (/mac/i.test(ua)) platform = "macos";
  else if (/linux|x11|cros/i.test(ua)) platform = "linux";
  if (!platform) return;

  var names = { linux: "Linux", windows: "Windows", macos: "Mac" };
  var card = document.querySelector('[data-platform="' + platform + '"]');
  if (card) card.classList.add("detected");

  var grid = document.getElementById("dlgrid");
  var toggle = document.getElementById("platformToggle");
  if (card && grid && toggle) {
    var right = card.querySelector(".dlright");
    if (right) right.appendChild(toggle);
    grid.classList.add("detected-only");
    toggle.hidden = false;
    var label = platform === "macos" ? "Mac" : names[platform];
    toggle.textContent = "Not " + label + "?";
    toggle.addEventListener("click", function () {
      var only = grid.classList.toggle("detected-only");
      toggle.textContent = only ? "Not " + label + "?" : "Show less";
    });
  }

  var hero = document.getElementById("heroDownload");
  if (hero) {
    hero.textContent = platform === "macos"
      ? "Mac coming soon"
      : "Download for " + names[platform];
  }
})();
