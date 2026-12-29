# Albums and scanning

[Home](Home.md) · Previous: [Getting started](Getting-started.md) · Next: [How culling works](How-culling-works.md)

## An album is a folder

Each album points to one folder tree. Its name starts as the folder name. The album stores its shoot type, its switches, its grouping choices and its results. Conrod never moves or deletes your photographs. Its writing goes into sidecar files beside Canon RAW files by default. One Settings switch can send it inside the Canon RAW file instead. See [Settings reference](Settings-reference.md).

**Import photos** creates an album and starts its scan. Importing the same folder again adds only its new photos.

In Review, **Show** offers **Best of newest session**: the sharpest pick of each burst from the latest import. In a watched folder, photos arriving within four hours of the last batch belong to the same newest session. A batch that arrives four hours or more after the last one starts a new session.

From that view, **Copy picks…** copies the original files to a folder you choose without changing the sources. It runs in the background and can be cancelled. It never overwrites a file. What is already there is skipped, and pressing it again adds nothing new. **Open picks** opens them in your usual photo program. If there are more than 20, Conrod asks first. Cancel opens nothing. Turning **Write the files after the scan** off on the import sheet keeps the card untouched; you can still use Export later when you want to write ratings and labels.

## Shoot types

The shoot type decides what Conrod looks for, what it reads, which moments it understands, and how strictly blur is judged. The picker groups types under Motorsport, Vehicles, Portraits, Events & sport, and Mixed. The full table is in [Shoot types](../shoot-types.md).

Motorsport types look for cars and people. People stay on for crowds, pit lane and paddock. Faces stay off until you ask, because helmets hide drivers. Field and court sports read jersey numbers from people. You can switch any of these for one album, or clear the switch to follow the type again.

## The queue

Only one album scans at a time. Add a whole race weekend, and the albums scan one after another.

The Library groups albums under **Needs attention** and **Ready to review**. A waiting album shows its place in line. Press **Remove from queue** on its card to take it out of the line. It keeps its photos and results, and goes back to stopped.

An album that is scanning, paused or waiting is locked. Opening it shows the Scan page. Its button reads **View progress**, and Review opens when the run finishes. The running album can be paused, resumed and stopped on the Scan page, and from the activity button at the top of the window.

## The Scan page

The header line says which step is running and how many photos it has done, how much time is left, and the share of the whole run.

The wall shows the newest results as they arrive: the boxed subject, the number or plate that was read, what was seen happening, the car that was named, and its stars.

The steps stand at the right. In a narrow window, press **Steps** to bring them out. Press a step to see what its workers have in hand. A step can be held with **Pause this step**, left out of this run with **Skip it**, or given more or fewer workers. If a step stops by itself, its line stays at the top of the page so you can see why.

The eight steps, in order, are: **Reading photos**, **Finding subjects**, **Checking sharpness**, **Grouping bursts**, **Picking keepers**, **Reading numbers**, **Spotting moments**, and **Naming subjects**. Steps this album does not run say so instead of counting.

**Pause** holds the run. **Resume** goes on from there. **Stop** ends the run, and what was done stays.

When Conrod is only reading a finished album, an **Open Review** button stays on the page, so you can go on with the album while it is read.

A run that measures every photo again has the same wall, without the list of steps.

## Unfinished scans

If Conrod closes or crashes mid-scan, the next start checks for unfinished scans and puts those albums back to stopped. Open the album and press **Resume** to finish it. Nothing already measured is lost. The count picks up the work done before the stop.

## Doing it again

The status button in Review's bar opens a menu with everything that can run again:

- **Read the new ones** reads the subjects nobody has read yet.
- **Skip** reads nothing new. What was read so far stays as it is.
- **Scan again** measures and rates every photo again. Your stars, picks and edits stay.
- **Run one step again** runs one step at a time: find the cars again, check sharpness again, read the cars again, judge moments again, or pick the best of each burst again. A hand pick always wins.

In Review, **Group** can also show **Duplicates** when the album has copies of the same photo.

The **Shoot** menu holds the resets. Each one asks you to confirm first:

- **Remove all ratings…** clears the stars you gave. Conrod's measured stars come back.
- **Remove all identifications…** clears plates, numbers and detected subject names.
- **Reset detections & crops…** removes the boxes and saved crops.
- **Reset all…** puts the album back to the moment it was created.

Your photographs and their sidecar files are not touched by a reset.

## Album settings worth knowing

Open an album in Review, then **Shoot > Shoot type and settings…**. The album can have its own:

- **Shoot type**, **Workflow** and **Identify** choice.
- **Blur strictness**: Critical, Strict, Moderate or Lenient.
- **Reject line**: photos below it are rejected.
- **Moment confidence**: 0.85 unless you change it.
- **Reading and moments** switches, and the [burst grouping](How-culling-works.md#bursts-and-stacks) choices.

Changing the shoot type, the reject line or how bursts are grouped rates or groups the album again. Changing what is read applies to the next run. The defaults for new albums are in the [settings reference](Settings-reference.md).
