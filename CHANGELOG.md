# Changelog

What changed in Conrod, release by release, in plain language. Generated from the git history by
`python3 scripts/release-notes.py --all --write`; wording is steered by `scripts/release-notes.overrides.json`.

Installers and checksums are on the [releases page](https://github.com/24th-Frame-Media/conrod/releases).

## 2.0.0-beta.5 - 2026-12-31

Two-way workflows with Lightroom Classic, Greycard and darktable, an opt-in Dealership Shot Tagger, and scan and update fixes.

### Before you update

- This is a test version. If something goes wrong, open an issue at github.com/24th-Frame-Media/conrod/issues and say what you pressed and what you saw. A screenshot helps.
- On Windows, beta 2 cannot update itself. Close Conrod, then download the beta 5 setup file and double-click it. Your library, settings and entry list stay as they are. Updating from beta 3 or beta 4 inside Conrod should work; if not, use the setup file.

### New

- Two-way workflow with Lightroom Classic, Greycard and darktable: bring in stars and flags from all three (never overwriting your own Conrod marks without asking), import folders directly from a Lightroom catalog, Greycard library or darktable library, and use Open in Lightroom, Open in Greycard or Open in darktable from Review.
- External presets in Conrod: choose Keep in Conrod to store them in Conrod's own library, Add to Lightroom or Add to Greycard (with a prompt before replacing an existing preset of the same name), or Save a copy to import a .dtstyle file into darktable.
- The Lightroom Classic plug-in now fills custom searchable Car number, Driver, Team and Burst fields in Lightroom's Metadata panel, and can create per-car collections on export.
- Opt-in experimental Dealership Shot Tagger: turn on the optional local AI model in Settings > AI models (off by default) for Dealership stock shoots. It groups frames by angle and side (RHD or LHD), marks high-confidence angles ready, shows top-3 quick picks to confirm or fix in one click, tracks covered and missing angles, flags visible number plates, and writes hierarchical Dealer|... XMP keywords.

### Fixed

- Scanning an album with an unreadable photo no longer stops stars, labels and keywords from being written for the readable photos.
- Checking for updates in the Linux package now reports new releases and links to the releases page instead of showing a platform error.
- When two drivers share a race number in the entry list, Conrod no longer assigns the wrong driver. Leave the album's group blank to keep only the number and shared details, or set the album's group to pick the matching driver.
- Uninstalling Conrod on Windows now removes empty folders under %LOCALAPPDATA%\Conrod without touching files you placed there.

### Known limits

- Culling still makes mistakes. It can reject a good photo, and a blurred one can still get 3 stars or more. Look through the rejects before deleting anything.
- Non-Canon RAW files are still lightly tested, and DNG files are not read.
- The experimental Dealership Shot Tagger is opt-in and early (around 83-85% un-gated accuracy, around 98.6% at high confidence), and runs slower on computers without a graphics card.
- Lightroom Classic and darktable two-way features were checked with test catalogs, XML and plug-in tests rather than a full live shoot. darktable styles still import via a saved .dtstyle copy.
- Tablet, phone, Mac and the live helper are still not in beta 5.

## 2.0.0-beta.4 - 2026-12-31

RAW files from more camera brands, better at spotting motion blur, and a round of fixes for testers.

### Before you update

- This is a test version. If something goes wrong, open an issue at github.com/24th-Frame-Media/conrod/issues and say what you pressed and what you saw. A screenshot helps.
- On Windows, beta 2 cannot update itself. Close Conrod, then download the beta 4 setup file and double-click it. Your library, settings and entry list stay as they are. Updating from beta 3 inside Conrod is new and has not been tried with a published version yet. If it does not work, use the setup file.
- Albums you already scanned keep their stars. To rate one with the new blur check, open it in Review, click the status button in the bar and choose Scan again. Your own stars, picks and edits stay.

### New

- Conrod opens RAW files from Nikon (NEF), Sony (ARW), Fujifilm (RAF), Olympus and OM System (ORF), Panasonic (RW2), Leica (RWL), Pentax (PEF) and Samsung (SRW). Stars and keywords for them always go into an .xmp file beside the photo. The RAW file itself is never changed.

### Improved

- Culling spots cars smeared by sideways motion better, also when the livery is busy.
- After identifying, the Scan page says how many cars were not read.
- While Conrod looks for moments, the progress counts checks, not photos. It checks every photo and then every burst, so the number is higher than the number of photos.

### Fixed

- Identify everything now reads cars the cull rejected and rejects you marked before the run. With an online service, that can mean more requests. Bystanders and cars you already reviewed are left out.
- Cars that beta 2 marked as read after only their number was read are offered again, so they can be named. If a finished album has only numbers and no named cars, it is left alone. Turn vision on and run a full identify there.
- The Windows zip now includes the Lightroom plug-in.
- The Lightroom plug-in finds a preset without a group when Lightroom is not in English. This was tested with a stand-in for Lightroom, not with a real one in another language.
- When OpenRouter or OpenCode refuses a key, Settings says so. Before, it looked like a connection problem.
- The switch Tidy make and model names is gone. It never did anything. Names stay as they were.
- With a screen reader, switches in Settings always show what is set, the buttons of the loupe can be pressed, and the start-up texts are no longer read out once Conrod is open.

### Known limits

- Culling still makes mistakes. It can reject a good photo, and a blurred one can still get 3 stars or more. Look through the rejects before deleting anything.
- The new camera brands were tried on sample files from 51 cameras, not on a whole shoot, and no Nikon Z was among them. Many Sony, Panasonic and Fujifilm files hold only a small picture for Conrod to judge, so a sharp photo gets one or two stars fewer than from Canon. DNG files are not read.
- If one photo in an album cannot be read, Conrod writes no stars or keywords after the scan, for the whole album. Open the menu beside the main button in Review and choose Export to write them. This is issue 81.
- Still not in beta 4 are Lightroom edits both ways with Greycard and darktable, separate car fields in Lightroom (the names come as keywords), and the live helper.
- Tablet and phone have not been tested yet.

## 2.0.0-beta.3 - 2026-12-30

On Windows, beta 2 has to be updated by hand once. Then: Lightroom culling in three presses, presets for Lightroom, Greycard and darktable, and composition labels are back.

### Before you update

- On Windows, beta 2 cannot update itself. Download the beta 3 setup file and double-click it to install beta 3 once by hand. Close Conrod first. If it is still open, setup closes it without asking. Your library, settings and entry list stay as they are. After uninstalling, some empty folders may remain in %LOCALAPPDATA%\Conrod. They hold nothing, so you can delete them.

### New

- Lightroom works in three presses. In Lightroom, choose Cull in Conrod. In Conrod, press Start. Back in Lightroom, press Get results. Stars, flags, colours and keywords come into Lightroom. Marks you set by hand stay as they are, unless you tick Replace what I set by hand. The plug-in works in blocks of 500 photos and says how many times to press Ctrl+Z (Cmd+Z on a Mac) to undo it all. A rejected photo is only flagged. No photo is deleted.
- Presets now work for Lightroom, Greycard and darktable. Bring Lightroom (.xmp and .lrtemplate), Greycard (.gcp) and darktable (.dtstyle) presets into Conrod's own library, then apply one to your picks. Lightroom takes only Lightroom presets and darktable only darktable styles. Greycard can also use Lightroom presets. Greycard converts them, so the look can differ from Lightroom. Conrod itself does not convert a preset. Photos that already have an edit are skipped unless you ask for them too. Lightroom presets are applied in Lightroom by the plug-in. A Lightroom profile is not a preset. In darktable, a photo already in darktable's library must be selected there and load sidecar file... chosen.
- Composition labels are back. They are measured at the end of an import. An album made before gets them when you open it in Review.
- You can choose your updates in Settings > About Conrod, under Get updates from. Stable releases gives you finished versions only. Beta releases gives you test versions sooner. Beta versions may have faults.

### Improved

- In a watched folder, photos arriving within four hours belong to the same newest session. Copy picks runs in the background and can be cancelled. It never overwrites, and skips what is already there, so pressing it again adds nothing new.

### Fixed

- On Windows, Install in Lightroom was greyed out in beta 2. It works now.
- Opening more than 20 picks now asks first. Cancel opens nothing.
- Taking a photo reject back also takes the reject off its cars, except a car Conrod set aside for its own reason, such as blur, which stays set aside.
- Stop now works while Conrod waits for an online service that asked it to slow down. The screen also says which service Conrod is waiting for and when it tries again.
- Cars whose race number was read before Conrod closed are now offered to identify again, so they can be named.
- Cars that beta 2 already skipped are not repaired by opening the album, and a full identify brings them back except cars you edited by hand.

### Known limits

- For Lightroom on Windows, use the setup file. The zip does not include the Lightroom plug-in.
- Culling is unchanged from beta 2. It can still reject a good large close-up, and sideways motion blur can still get 3 stars or more. Look through the rejects before deleting anything.
- Still not in beta 3 are Lightroom edits both ways with Greycard and darktable, separate car fields in Lightroom (the names come as keywords), more camera brands, and the live helper.
- Tablet and phone have not been tested yet.

## 2.0.0-beta.2 - 2026-12-28

A low-memory crash fix, Roundel race-number reading, and cars filled from the entry list.

### New

- Roundel (race numbers) is now the race-number reader. It reads door panels and windscreens, leaves a number blank when it is not sure enough, and chooses only listed numbers when an entry list is loaded. You can still choose PP-OCR (older) in Settings.
- With an entry list, a confident number fills in the car, team and drivers from the list without asking the vision model. The photo says when the entry list filled it.

### Improved

- Scans use fewer workers when the computer has little memory left.

### Fixed

- If Conrod has to close when memory runs low, it says why, writes conrod.log in the .conrod folder, and keeps the album ready to resume.
- A resumed scan counts the work already done instead of showing a low percentage.
- The Windows installer updates and uninstalls cleanly, and leaves no empty folder behind.

## 2.0.0-beta.1 - 2026-12-25

Conrod is rebuilt from the ground up for Linux and Windows. This is a beta: keep a backup of your .conrod folder before you install it.

### New

- A new Library, Scan and Review, made as one app instead of web pages in a window.
- The Scan page shows your photos as they are read, what each step finds in them, and how long is left.
- Albums wait in line. Add a whole weekend, and Conrod scans one album after another.
- Review keeps each burst together with the suggested photo in front, and Accept all takes every suggestion at once.
- Greycard works beside Conrod: open your albums there with their stars, picks and colour labels.

### Improved

- Stars that Conrod wrote are no longer mistaken for yours, also after you reset an album.
- A photo of the empty track no longer gets five stars or the pick.
- Close racing, overtakes and tandem drifts need at least two vehicles in the photo. Albums you scanned before keep their old tags until you run moments again.
- Small windows keep every button: side panes slide away and the Review bar stays on one row.

### Fixed

- Bursts that a stopped scan had not reached no longer look rejected.

## 1.0.7 - 2026-12-06

The built-in Conrod Decider now judges moments out of the box, so its maybes and sure moments appear in Review.

### Improved

- The built-in Conrod Decider now judges moments whenever it is switched on, even when no moments service has been added. Its calibrated maybes and sure moments appear in Review. A moments service you choose yourself still wins.

## 1.0.6 - 2026-12-06

One frame in focus on the scan screen, sharper culling for blurred and obstructed frames, and honest moments.

### New

- The scan screen keeps one frame in focus with a compact live queue, so readers arriving or finishing no longer move the page.

### Improved

- A photo with a sharp fence, barrier or foreground detail no longer reads sharp when the car behind it is soft. The frame says what is in front and stays as a three-star record instead of being culled.
- A photo with no detected subject is now rated on the camera's focus area, not on the sharpest detail anywhere in the frame. Blurred frames stop earning a perfect score from a crisp background.
- The built-in photo reader reads vehicles, not moments. Any action it names is kept as a moment, and the inspector says whether moments were judged with none found or never judged at all. A moments helper gives reliable moments.

### Fixed

- A frame whose result could not be saved is now listed as a failed photo instead of making the whole album read as unfinished.
- The scan-complete message names the step that actually failed, not the next file read.
- Review counts ignore unreadable and not-yet-read frames, and the empty state says whether filters or the scan are responsible.
- Settings no longer show a phantom unsaved change after reordering, a failed model update check no longer sticks on Checking, and every count uses the app language.
- Escape closes only the open menu, and the app badge and title bar prefer a running scan over a paused stage.
- A caption is now written even when a frame has no keywords.

## 1.0.5 - 2026-12-06

A desktop without a tray now says so, and an album whose photos cannot be read lists every file and reason.

### Fixed

- A desktop with no tray icon now says so in Settings and quits cleanly when you close the window, with no panic in the log.
- An album where none of the photos could be read now lists every file and its reason, instead of claiming a filter matched nothing.

## 1.0.4 - 2026-12-06

A calmer first run: the built-in reader starts alone, the sidebar tells the truth, and the review toolbar fits every language and window.

### Improved

- A new install starts on the built-in reader. No separate Ollama service is enabled or loaded behind your back.
- While Conrod reads an album, the sidebar count follows the same stage and numbers as the progress page.
- The review toolbar folds and wraps, so the album name and every control stay usable in all seven languages and on a narrow window.
- A language switch updates the frame notes at once, without reopening the album.
- The Select button explains that it needs Individual photos when the grid is grouped into burst stacks, instead of doing nothing.

### Fixed

- A finished run no longer shows a red Failed badge because one reader prompt was trimmed. The note stays in the event log.
- An unreadable photo or a failed write stays with its album and no longer paints the whole app red after the album is removed.
- Race numbers compare without leading zeros, so a read of #02 and a read of #2 match one entry.
- Compare says no other frame is in this view when a filter hides the rest of the burst.
- The photo cards in the reading view and the start-up Ready line are translated in every language.
- The model update card says a smaller build uses less video memory, without 4-bit or 8-bit jargon.

## 1.0.3 - 2026-12-06

A full real-shoot pass: bulk marking, entry-list teams, a stop that resumes where it stopped, and every screen in seven languages.

### New

- Review has multi-select: drag a row or shift-click, then mark keepers, rejects, stars and labels across several photos at once.
- Compare one, two or four photos with a shared zoom and keeper marks. A short burst says why a pane is empty instead of showing the same frame twice.
- Linux builds are available as a Flatpak, signed and updated from Conrod's own repository.
- The AI card offers Automatic, Best quality and Smaller and faster, says how much video memory each needs, and checks for new model builds once a day.

### Improved

- The review counts are exact: keepers, undecided, rejected, star buckets and entry-list matches agree with the photos you can see.
- Every identified car is checked against the imported entry list, and its team, drivers and race number appear on the detection card.
- Identify can be stopped and resumed: it continues at the stage it stopped, reads only what is still unread, and says what it will do next.
- All seven languages are complete, including the rerun menu, entry-list badges, plurals and moment words. Switching language changes the whole screen in one step.
- The loupe has a visible Grid button, previews load with an honest spinner, and the filmstrip is sized from its own height.

### Fixed

- The scan progress bar and the time left now come from the same numbers, so they stop disagreeing.
- Older albums whose entry list was saved empty now use the global entry list, so their cars are matched again.
- Resume identify on the Library now opens the reading screen and starts, instead of a dead end.
- A run that judged moments but read no new cars counts frames, not an empty vehicle total.
- The detection tab is named Subjects, so a frame with only people no longer says Cars.

## 1.0.2 - 2026-12-05

Much faster scans from slow hard drives with live progress, one Conrod Decider model, and a steady sidebar.

### Improved

- The decision model is now Conrod Decider only, the one we trained for this job: one download of about 3 GB, no precision menu to puzzle over. Settings and the setup wizard say how much video memory the Spotter and the Decider each need, in plain words.
- Scanning from a slow hard drive is much quicker and steadier. Conrod reads about a fifth of the data per photo (about 4 MB instead of 17 MB for a Canon CR3), reads from a hard drive or a network share one photo at a time, and reuses what it already read instead of opening each photo again.

### Fixed

- The sidebar is the same width on every screen and every window size, until you drag it yourself.

## 1.0.1 - 2026-12-05

Tidier Library with a single album, and the built-in AI models shown by their real names.

### Fixed

- A single album no longer stretches across the whole window, and an album whose cover cannot be read shows the folder mark instead of an empty card.
- Settings shows the built-in models by name, Conrod Spotter and Conrod Decider, instead of internal file names.

## 1.0.0 - 2026-12-05

A new Conrod: one shell with a sidebar, a full-size photo and a filmstrip, blue keepers, and two trained AI models that read and judge your photos on this PC.

### New

- Scanning and identifying share one live screen, with the frames Conrod is reading.
- A new con-rod mark for the app and its downloads.
- Moments have their own questions for each shoot type, and ranking only lifts when the moment is clear.
- OpenRouter is available as a vision provider, so a cloud model can read your cars, and its key has a test button that does not use up a request.
- Settings has one AI models page that lists every model in plain words, says where each one runs and whether it is ready, with a switch for each. The decision model can run on your graphics card or through OpenRouter, with a key test, and OpenRouter can also read cars for you.
- Conrod installs and updates the Lightroom Classic plug-in for you from Settings, with its own status line.
- Review says which car a frame is about and why it was kept or set aside, queued albums show in the scan screen and activity popover, and the export sheet explains what happens to undecided frames.
- New scans group photos shot together into bursts before any photo is read, so a stopped album still shows sensible stacks.
- Bursts appear as finished units rather than the whole album flipping at once, and the time-left estimate now covers every remaining step.
- Moments can run through an online helper, with a fallback if one is busy.
- The AI services page is rebuilt: add the services you use, pick each model, and see what each photo costs.
- Each AI service in Settings has its own thinking switch, so one service can reason before it answers while another replies straight away.
- Open any album and see what Conrod is doing with it — the work screen is always there: scanning, waiting its turn, stopped, or finished with its summary.
- A new layout: albums and filters in a left sidebar, the photo large in the middle, details on the right and a filmstrip underneath. Every panel folds away and is remembered.
- Keepers are blue, matching the Blue label your photos get in Lightroom.
- Two AI models that run on this PC: one reads the photo (cars, bikes, trucks and buses, plates, race numbers and captions), one judges moments and shoot types. Both download from inside Conrod.
- Compare one, two or four photos at once, with a shared zoom and a keeper mark.
- Settings is one tidy list. AI models, culling, imports, Lightroom and maintenance each have one place.
- A simpler import: what will happen is one line, with the switches behind Change, and Cancel and Import always in reach.

### Improved

- Hardening: image paths and provider calls are confined, keys travel in a header, and the app talks only to hosts it should.
- The con-rod mark is sharper and reads at small sizes.
- A failed scan stays in view, Review opens while a scan runs, and the readiness badge says one thing.
- Scanning shows one sentence with the count and the time left for the whole album.
- The car and person detector is faster and finds distant cars more reliably.
- A cloud moments service now lists its decision models to pick from instead of asking you to type one, and every cloud model shows its price so you can estimate what a shoot costs.
- On a graphics card that can hold only one of the two reading models, Conrod finishes every photo with the decision model before the vision model loads, instead of running out of video memory. If your card holds both, they stay loaded together and the album's own worker counts decide how much runs at once.
- Scanning and identifying show one plain sentence with the count and time left; the technical detail is in Details if you want it.
- Conrod warns before you turn on a model this computer cannot hold in its video memory.
- Shoot types each explain themselves, and a wrong or old shoot type no longer gets rewritten.
- The camera's focus point decides the subject when the detector misses it.
- Look-alike bursts a few seconds apart are joined into one.
- Hardening: damaged RAW files, retried requests and interrupted writes no longer leave a scan stuck.

### Fixed

- A sharp frame the detector found no car in is kept and marked as kept for its sharp focus, instead of being shown as culled.
- On motorsport shoots a car the detector labels a truck or bus is still treated as a car and never dropped.
- A car close enough to fill the frame is found even when the detector is unsure, and a sharp car that touches the edge is kept instead of being culled.
- Only the car the camera focused on counts now. Other cars in the picture are shown dimmed as background cars and never change the rating, the pick or what gets identified.
- Conrod now applies its suggested stars and picks to your photos and to Lightroom automatically when an album finishes.
- A car detail you corrected by hand is no longer overwritten when Conrod tidies the album.
- An album sitting alone in a group no longer stretches into one giant card.
- Car reading no longer trips over the moments job's own entry: a settings file that picked the built-in reader as a vision service is cleaned on load, and the two AI service lists can no longer mix.
- The moments job says who is actually doing the work: when a cloud service like OpenCode JEV judges your photos, the AI services card and the live DECIDER step name that service and its model, instead of claiming the local decision model is not installed.
- Conrod refuses to send your key to anything but a secure or local address. A service on your own machine or network keeps working; a plain-http address on the internet is turned away with a note saying which setting to change, and the Ollama model list shows that note instead of an answer.
- The Test button tells the truth: it checks the key or host with the real service, and when the service refuses it says plainly why it is not ready instead of claiming it is ready.
- After the last car is read, Conrod says what it is still doing — comparing your bursts, with a count — instead of sitting silently at a full bar.
- Editing a car by hand no longer splits it off from its frames: regrouping still groups it with the right car.
- A car you fill in by hand is treated as read: Identify no longer offers it again or counts it among the new cars.
- Settings are saved safely, and an unreadable settings file is kept aside and reported instead of being replaced with the defaults.
- Download now actually installs the missing model and waits until that model appears before offering its switch, instead of pretending a short timer finished the job.
- The built-in model rows read the real list of models on your PC and the decision-model setting, so a model that is installed and active shows its switch on instead of a Download button.
- Choosing None - skip for a model now leaves it out of the pool and its estimated cost, instead of still counting and charging for it.
- Your own picks can't be overwritten any more. If you pick, star or reject a frame in Review while Conrod is still writing metadata for that album, your choice stays and that frame is left out of that write instead of being marked as a reject.
- Model downloads check free disk space before they start and say plainly when there is not enough. A download that fails or is interrupted keeps its reason and its partial file so the next try resumes, and a model with no published source yet reads not available yet instead of offering a Download that cannot work.
- A stopped scan picks up where it left off: identification continues with the subjects nobody has read and the frames nobody has decided, and the live screen shows only that remaining work.
- A stopped scan picks up where it left off: the identification screen offers Continue, and the decision model's step shows only the frames still left.
- A rodeo shoot is judged on the rider and the bull, not on cars: the live identification strip and the ingest screen now name the subjects that shoot actually reads, and say they are judging moments when there is nothing to read. No lane claims vehicles for a shoot with none.
- A bull, a horse or any other animal in the photo is listed under Animals in the viewer instead of being counted as a vehicle.
- The live scan header counts only the steps that are actually running: an album with OCR, Decision and Vision switched off no longer says it is on stage 8 of 6 while it groups and picks.
- Plates are read again on meet albums, and race numbers keep their class letters (C151, 103F).

## 1.0.0-beta.8 - 2026-11-19

A much smarter cull: sharpness measured on the subject itself, better pans and bursts, top-three picks, undo, a light theme and live identification.

### New

- Culling roadmap (pick, compare, filmstrip, dupes, eyes, people, NIMA).
- Gradient-ratio edge blur estimator and labelled experiment.
- Subject sharpness from native-resolution edge blur, mapped onto the star scale.
- Split bursts into moments by subject framing; keeper prefers the prominent uncut subject among equally sharp frames.
- Per-album blur strictness (strict/moderate/lenient), moderate by default.
- Per-album race entry list (CSV/JSON) with lookup, candidates and settings field.
- Tight vehicle-reading prompt (visible text only, racing hints, plate validation) and design-only models kept as suggestions.
- Race entry list fills team, drivers, car and sponsor spellings from the read number.
- Panning = sharp subject over a coherently streaked background (85% of real pans, 5.6% false on static).
- Review marks each burst's top three candidates and can filter to them.
- Unslop polish (graphite chrome, amber china-pencil keeper mark, line icons, sentence case) and per-shoot facet tabs.
- Framing features from detection boxes (K4).
- Exposure measure for blown highlights and crushed shadows.
- Sport subjects -- the ball in play, and the rider on the animal.
- Per-album burst gap with one default, one-time migration, worker caps and the scan-progress payload.
- Instant regroup with counts, one-shot scan and the pipeline snapshot.
- Emit one scan-progress event from the status thread.
- Expression reads eye open, smile and head pose from MediaPipe landmarks.
- One-sheet import and transparent scan screen with pipeline flowchart, worker lanes, live thumbnails and summary.
- Album-scoped sheet choices, real stage queues and a weighted overall.
- Wire the keeper signals into the scan, the sets and the rank.
- Export sheet with album counts, dry run and Lightroom instructions; Review shows a loading state instead of an empty album.
- Ctrl+Z / Ctrl+Shift+Z undo and redo the last culling decision, moving back to the frame it changed.
- Settings overhaul - culling first, per-album chips, search, dirty footer, known vehicles as a catalog.
- Learned taste sort from DINOv2 embeddings, never a keeper pick.
- A deliberate light theme with a header toggle.
- Identifications sheet (what was read, accept one by one), sheets render through a portal and only close on a backdrop press, pan is a flag beside sharp/soft.
- OpenCode (Console/Go) provider with model list; research note on keeper and motorsport models.
- Pans are rated on the picture - capped by the sharp share of the frame, so most pans land at three stars.
- Suggested keepers are green and one click to accept.
- A burst with nothing above two stars has no keeper, and the grid says so.
- Hide duplicate copies of a shot; a rated subject beats a frame the detector missed.
- Critical strictness for track work; a pan's frame stars read the picture; a missed frame is rated on the whole frame.
- Group a burst by its pictures, and rate a missed frame where the camera focused.
- Composition labels - placement, balance, symmetry, leading lines and background clutter.
- Tunable stacking, the camera's focus area in the payload, and a blurred subject the background cannot vouch for.
- Keep/cull pills, stack decisions, composition labels, the AF box and cross-stack arrows.
- Measure a subject inside the camera's focus box on a re-score.
- An album can cull, identify, or both.
- Choose cull, identify or both, and follow it in the pipeline.
- Store lens, ISO and file size and add shoot_stats.
- A shoot statistics card and shot details in the viewer.
- Identify the effective keeper by default and open shoot statistics in their own dialog.
- Add library-wide statistics and fix the keeper-index freeze.
- Add the live identification flow and OpenCode Go support.
- One live page per worker, action reads and a richer viewer.
- A connecting-rod C for the mark and app icon.

### Improved

- Time-windowed near-duplicate search, parallel hashing, one burst gap default.
- Compact the review payload and make it testable.

### Fixed

- Keep opt-in NIMA out of install-everything.
- Detect birds and other animals as subjects in every preset.
- Rate subject-less frames on their in-focus area so detail shots are not blurred.
- Continuous top of the blur-to-rating map; sharper subject breaks rating ties.
- A frame whose framing changed stands alone instead of merging into the previous moment.
- App vehicle reading matches the benchmark: no repeat penalty on first ask, entry-list numbers trusted, 8k Ollama context.
- Top-3 ranks skip rejected frames and NaN ratings, shared rank badge on grid and filmstrip, keyboard blur-strictness control.
- Portrait picks use the softer eye and never a shut face, subject-less frames take directional edge blur, profile-aware readiness.
- Filters apply inside burst stacks, selection never jumps, burst keyboard model, P sets the keeper, per-album view prefs, virtualised stacks, album-only settings.
- Post-merge.
- Rank framing after size and give exposure and smiles margins.
- Let the blendshape mesh only confirm a closed eye, never invent one.
- Preset blur default reaches the app, deliver-most culls real blur, dark_ok in the preset policy; add wiring review.
- Bottleneck becomes an hourglass in the card corner, steadier time-left estimate (median agreement, smoothed readout), blind-run pick export.
- Name COCO animals (cow, horse, bird, ...) instead of calling every one a vehicle.
- Lead room from the pan axis, and a total keeper order.
- Keep six-letter personalised plates the bench already reads.
- Rows with a number or plate come first, and a livery with no number shows its words.
- A pan is one moment however far the car travels, and a pan that only keeps part of the car sharp is capped by its weakest quarter.
- A subject-less frame with pan streaks is judged like a pan, with a diagnostic example.
- Re-read pixels and rate subject-less frames, so a re-score actually replaces a stale pan rating.
- A pan is rated by its cap, not by its sharpest detail; the scan and a re-score agree.
- A pan stays one moment through the frames the detector missed.
- A pan no longer swallows a static moment framed elsewhere.
- The Close button sits at the top right of the side panel.
- Read focus points only for the frames the detector missed.
- The crop's tile score must not overrule the edge census.
- The camera's focus area may only lower a subject's score.
- A frame whose own crop reads soft does not keep the burst.
- One toolbar row with controls the same height.
- A featureless patch is unmeasured, not perfectly sharp.
- Keep the model's number confidence and read the official window number.
- Let a driver name on the car correct a misread number.

## 1.0.0-beta.7 - 2026-09-25

Use several vision servers at once, compare vision models on your own photos, and cull shoots with people in them.

### New

- VLM servers, benchmark, people split, updater fixes.

## 1.0.0-beta.6 - 2026-09-25

Safer update and metadata handling, and one version number across the app.

### Fixed

- Audit fixes, single-source version, release script.

## 1.0.0-beta.5 - 2026-09-24

Lightroom-style zoom and pan, and a redesigned Settings screen with update status.

### New

- Decode full-resolution preview and zoom directly to subject.
- Overhaul zoom and pan with Lightroom photographic inspection controls.
- Resilient update check with atom fallback, settings makeover, and ollama model discovery.
- Add right-hand stats, version, and updater sidebar dashboard.

### Fixed

- Add category tabs to settings and fix dropdown text clipping.

## 1.0.0-beta.4 - 2026-09-24

A main button that always offers the next step, shoot settings, and a rebuilt Review table.

### New

- Add ML-eligible filtering, EXIF subsecond extraction, and bulk edit support.
- Overhaul Review and Known Vehicles UI with DetectionsTable and vehicle merge.
- Split primary action button, shoot settings, resizable inspector, and release v1.0.0-beta.4.

### Fixed

- Fix panned shutter burst grouping across angle changes and unculled album threshold.
- Eliminate hallucinated race numbers from plates, calendar years, and VLM guesses.

## 1.0.0-beta.3 - 2026-09-21

A shorter path from import to a finished cull.

## 1.0.0-beta.2 - 2026-09-20

A clearer view of a scan while it runs.

### New

- Improve scan monitoring and review.

## 1.0.0-beta.1 - 2026-09-20

Conrod is now a native Windows app. The Python version is retired; your library and settings carry over.

### New

- A native app with an installer and a portable zip: no Python to install, and it starts much faster.
- Everything is rebuilt natively: reading RAW files, finding cars, rating sharpness, grouping bursts, reading plates and race numbers, and writing XMP files for Lightroom.
- Updates arrive through the app itself.

## 0.8.0 - 2026-09-06

Faster capture-time reading, and vision work can spread over several machines.

## 0.7.0 - 2026-09-05

Big shoots open in seconds; thumbnails and details fill in behind.

## 0.6.4 - 2026-09-05

Updates install even when last time's folder will not go away.

## 0.6.3 - 2026-09-05

A watched folder no longer keeps scanning after you delete its album.

## 0.6.2 - 2026-09-05

Frames with no vehicle in them are measured again too.

## 0.6.1 - 2026-09-05

Each car is learned once, not once per frame.

## 0.6.0 - 2026-09-05

Conrod remembers the plates it has already read.
