# Your first race day: cards to a finished cull

This page is for a photographer who has come home from one race meeting with cards full of RAW photos and wants a finished cull, with no entry list.

![Conrod Scan page: new results arriving photo by photo, with the eight steps at the right](../../website/assets/img/scan.webp)

## 1. Get the photos onto the computer

Copy each card into its own folder on your computer. Use one folder for the day, and name it for the meeting, such as `Saturday_hillclimb`. Keep the folders inside it if your camera wrote subfolders. Conrod scans what you point it at, and it never moves your files.

## 2. Start the album

1. Open Conrod and press **Import photos** (Ctrl+I), or drop the folder anywhere on the window.
2. Press **Browse…** and choose the folder. The sheet shows the photos in it, and how many your library already has.
3. Tick **Include subfolders** if the photos sit in folders inside the one you chose.
4. Leave the **Album name** as the folder name, or type your own. Renaming the album does not rename the folder.
5. Pick the **Shoot type**. Use **Motorsport** for a general race meeting, or a specific type such as **Track days**, **Rallies** or **Drifting** when it fits. Press **Change** to see what it looks for and reads, and switch anything you want for this day only.
6. Leave **Workflow** on **Identify + cull**. Leave **Identify** on **Keepers (suggested)**, so only each burst's keeper is read in full.
7. Leave **Blur strictness** on the shoot type's own level.
8. Leave **Write the files after the scan** ticked. Stars, picks, colour labels and keywords then go into your files when the scan finishes. By default that writing goes beside each RAW file. See [Settings reference](../wiki/Settings-reference.md) for the switch that sends it inside the RAW file instead.
9. Press the main button to start.

## 3. While it scans

The album is locked while it runs, and its Scan page opens. The wall shows each photo as it is read, with what was found in it. The steps at the right show how far each one has got.

**Pause** holds the run and **Resume** goes on from there. **Stop** ends the run, and what was done stays. If Conrod closes mid-scan, the next start puts the album back to stopped, ready to resume.

> **Memory in beta 2.** Scans use fewer workers when the computer has little memory left. If Conrod has to close, it says why and writes `conrod.log` in `.conrod`. Open Conrod again and press **Resume** to carry on where it stopped. Linux isolated tests passed. Windows with DirectML still needs testing on the laptop, so close other big programs on long Windows scans for now ([issue 29](https://github.com/24th-Frame-Media/conrod/issues/29), [issue 30](https://github.com/24th-Frame-Media/conrod/issues/30)).

## 4. Check the cull in Review

When the scan finishes, Review opens with bursts stacked and the suggested keeper in front. Work through it like this:

1. Press **Enter** to open a burst. Arrow keys move between photos, and **Tab** moves to the next burst.
2. Press **Space** to view a photo large. Press **F** to zoom to the subject, and check sharpness there, not in the background.
3. Press **P** to keep a photo, **X** to reject it, and **1** to **5** for stars. Press the same key again to undo. Your hand pick always beats the suggestion.
4. When the reading is done, the main button may read **Accept all**. It accepts everything Conrod found and read.
5. Click a detection to correct it. The fields are in the **Subjects** panel. Type the change and press **Save (Enter)**.

How sharpness, the main subject and moments are judged is explained in [How culling works](../wiki/How-culling-works.md).

## 5. Finish

Press **Export**. The sheet lists what will be written. Press **Export** again to write stars, picks, colour labels and keywords into your files. Greycard and Lightroom then read the same files. The steps for each program are in [Using Conrod with Greycard or Lightroom](hand-over.md) and [Lightroom integration](../wiki/Lightroom-integration.md).
