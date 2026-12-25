# Albums and scanning

**November 2026**

[Home](Home) · Previous: [Getting started](Getting-started) · Next: [How culling works](How-culling-works)

## An album is a folder

Each album points to one folder tree. Its name starts as the folder name; renaming the album does not rename the folder. The album stores its shoot type, switches, grouping choices, and results. Conrod never moves or changes the original photographs.

**Import photos** creates an album and starts its scan. Everything after that — a scan of the photos you added, one step again, a write — works on the same album; nothing is imported twice.

## Shoot types

The shoot type decides:

- what Conrod looks for (cars, bikes, people, faces, animals);
- what it reads (race numbers, plates, make/model, livery, names);
- which moments matter (tyre smoke, a first kiss, a jump apex);
- how strictly blur is judged and whether panning is forgiven.

See the full table in [Shoot types](../shoot-types.md). Key defaults:

- **Motorsport** types look for cars and people. Faces are off until you ask, because helmets hide drivers. People stay on: crowds, pit lane, paddock.
- **Field and court sports** read jersey numbers from person boxes. Court sports also read names from faces.
- **Shows, events, parties, portraits, weddings, concerts, rodeo, equestrian, wildlife, property, landscape, and astro** leave vehicles off by default. Switch cars on for a car-heavy event.

You can change any switch for one album, or clear it to follow the shoot type again.

## The scan queue

Only one album scans at a time. Other albums wait in the queue:

- The Library shows each album's status: *queued*, *scanning*, *stopped*, or *done*.
- The queue runs first come, first served.
- **Remove from queue** takes a waiting album out of the line. It keeps its photos and results and goes back to *stopped*, ready to start by hand.
- Asking again for an album already in the queue keeps its place; it does not jump the line.
- If an album in the queue is deleted before its turn, it is skipped.

The same queue is visible in `status.queue` for scripts and the CLI.

## The Scan page

While an album scans, opening it shows the scan. When the scan is done, opening it shows Review.

- **The bar** says what is being done, how much of the whole scan is behind you, and how long the rest takes. Its share is counted in time: a minute of naming cars weighs as much as a minute of reading photos.
- **The wall** shows the newest photos with what was just found in them: the subject that was boxed, the number or plate that was read, what was seen happening, the car that was named.
- **The steps** stand at the right (**Steps** brings them out in a small window), each with its count, its speed and the time it took. Press one to hold the wall to that step and to see what each of its workers has in hand.

The steps are: reading the photos, finding subjects, checking sharpness, grouping bursts, picking keepers, reading numbers, spotting moments and naming subjects.

- **Pause** holds every step at the photo it is on. **Resume** goes on from there.
- **Stop** ends the run. What was done stays; **Resume** does the rest later.
- A step can be paused on its own, left out of this run, or given another number of workers. The number of workers holds from the next scan on.

A rescan has the same page, without the steps.

## Unfinished scans

If Conrod closes or crashes mid-scan, the next start finds unfinished albums and returns them to *stopped*. Open one and press **Resume** to finish it.

## Folder watch

**Folder watch** scans new frames as they settle while cards copy. It uses the album's selected stage: a cull album stays cull-only, an identify album stays identify-only. Disabling the watch removes its saved configuration.

## Copies and re-imports

The same frame can arrive twice under different names. **Collapse copies** hides the duplicate; bursts, picks, counts, and writes ignore it. **Restore copies** shows it again and regroups.

## Doing it again

The status button in Review's bar has everything that can be run again. Your stars, picks and edits stay.

- **Scan again** measures and rates every photo again.
- **Read the new ones** reads the subjects nobody has read yet.
- **Run one step again**: find the cars, check sharpness, read the cars, judge the moments, or pick the best of each burst.
- **Regroup** works out which photos show the same car, across bursts.

**Shoot** > **Album resets** clears results instead: your ratings, the identifications, the detections with their crops, or all of it. The photographs and their sidecars are not touched.

## Album settings worth knowing

- **Blur strictness**: per album, from lenient to critical.
- **Burst gap**: seconds between frames of one camera that still belong to one burst (default 1.5).
- **Grouping sensitivity**: off, gentle, normal, or eager — how readily one time burst is split into moments.
- **Workflow**: Identify + cull, cull only, or identify only.
- **Identify scope**: keepers or everything.

The exact defaults and meanings are in the [settings reference](Settings-reference) and [shoot types](../shoot-types.md).
