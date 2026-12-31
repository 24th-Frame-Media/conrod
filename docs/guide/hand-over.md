# Getting your cull into Greycard or Lightroom

This page is for a photographer whose cull is done in Review and who needs the stars, picks, labels and keywords in another photo program.

![Conrod large photo view of a white and orange race car, with its box, focus area and burst filmstrip shown](../../website/assets/img/loupe.webp)

There are two roads. The files road needs nothing installed. The plug-in road is optional, and only for Lightroom Classic on the same computer. Both carry the same stars and colour labels. A pick has no place in a file, so it travels as a keyword plus the colour label you set for keepers.

## Road one: the files

1. In Review, make sure your picks and stars are as you want them. Press **Space** on a photo to check it large before it goes.
2. Press **Export**. The sheet lists the photos and what will be written: stars, colour labels and keywords.
3. Press **Export** again. If the sheet says every file is up to date, nothing needed writing.
4. Open the album folder in Greycard or Lightroom. Both read the files beside your RAW photos, and the details inside JPEGs. If the photos are already in Lightroom, select them and choose **Metadata > Read Metadata from Files**.

Writing happens by default after each scan as well, unless **Write the files after each scan** is off in **Settings > Files and metadata**. Export still works with it off. See [Settings reference](../wiki/Settings-reference.md).

![Conrod Export sheet listing photos, stars, colour labels and keywords before writing.](../../website/assets/img/export.webp)

Keep photo paths stable between the Conrod scan and the other program. Renaming or moving files afterwards breaks the match in Lightroom's catalog. Move files before you scan, or re-import them after a move.

## Greycard

Where Greycard's window is on this computer, **Open in Greycard** appears in three places: on an album card's menu in the Library, in Review's **Shoot** menu, and beside a photo in Review's panel. It opens that album folder, or that single photo, in Greycard.

Greycard reads the same files, so stars, picks, labels and keywords are already there. One switch helps it keep up: in **Settings > External**, **Keep the Greycard library up to date** makes Greycard read an album's folders again as soon as Conrod has written to them. It is off unless you turn it on.

## Working both ways with Lightroom Classic, Greycard and darktable

- **Bring in stars and flags:** Choose **Bring in stars and flags…** in Review's **Shoot** menu to read marks from Lightroom Classic, Greycard or darktable. Conrod never replaces stars or flags you already set in Conrod unless you confirm when asked.
- **Start from their folders:** The Import window lists folders found in your Lightroom catalog, Greycard library or darktable library (read-only) with a label showing which program listed them.
- **Open in:** Review's **Shoot** menu offers **Open in Lightroom**, **Open in Greycard** and **Open in darktable** for the programs found on this computer.
- **Presets round-trip:** In **Presets…**, use **Keep in Conrod** to save an external preset in Conrod's library (darktable styles are saved as `.dtstyle` files), **Add to Lightroom** or **Add to Greycard** (never replacing a same-name preset without asking), or **Save copy for darktable** (darktable has no safe external import, so Conrod saves a `.dtstyle` copy and explains how to import it in darktable's Styles module).

## Presets

Presets are Conrod's own library, plus the presets Lightroom, Greycard and darktable keep on this computer. Open the window with **Presets…** in **Settings > External**, with **Apply a preset…** in Review's **Shoot** menu, or with **Apply a preset…** beside a photo. Searching, bringing presets in and taking imported ones out work with no album open. Applying needs an album open.

**Bring presets in.** Press **Import files…** or **Import a folder…** and choose your files. Conrod takes Lightroom presets (`.xmp` and `.lrtemplate`), Greycard presets (`.gcp`) and darktable styles (`.dtstyle`), and keeps the originals in its own library. A Lightroom profile is not a preset, and Conrod does not take profiles in. If a preset you bring in has a name you already use, the window says so. Press **Replace** to use the new one, or **Keep mine** to keep yours. The new one is then not brought in.

**Apply a preset.** Choose a preset, choose the photo program to apply it with under **Apply with**, choose what to lay it over under **Apply to** (**Suggested keepers**, **Hand picks**, **Current selection**, or **This photo**), then press **Apply**. Lightroom takes only Lightroom presets. darktable takes only darktable styles. Greycard can also use Lightroom presets. Greycard converts them, so the look can differ from Lightroom. Conrod itself does not convert a preset. Photos that already have an edit are skipped, unless you tick **Also apply to photos that already have an edit**. Nothing changes until you press **Apply**, and Conrod never applies a preset during an import or scan.

- **Greycard.** The preset is added as one step in that photo's Greycard history, so it can be undone there. **Open in Greycard** then opens the album or photo.
- **Lightroom.** The preset is applied in Lightroom by the plug-in, not by Conrod. After you press **Apply** in Conrod, open Lightroom and choose **Library > Plug-in Extras > Apply a preset from Conrod**. A `.xmp` preset that is only in Conrod's library is copied into Lightroom's preset folder when that folder is there, never overwriting. Restart Lightroom so it can see it. A `.lrtemplate` preset is not copied. Bring it into Lightroom with Lightroom's own import first. If Lightroom does not know the preset yet, the plug-in says so and nothing was changed. Restart Lightroom, or import the preset in Lightroom, then try again. If the file names no group, the plug-in checks **User Presets** first. If there is no match there, it checks all groups. If either step finds more than one match, rename one of them and try again.
- **darktable.** Conrod writes the style into each photo's darktable sidecar file. If the photo is already in darktable's library, that library keeps its own edit until you select the photo in darktable and choose **load sidecar file...**. That is the step that brings Conrod's writing into the photo you see in darktable.

Conrod remembers the preset and the program for this album. The tick for photos that already have an edit is not remembered. It is off again next time you open the window.

## Lightroom Classic: the optional plug-in

The plug-in applies stars, picks and colour labels inside the Lightroom Classic catalog, so they show at once without reading the files again. The files carry the same values either way.

Conrod only shows Lightroom items where Lightroom Classic is on this computer. If yours is on another computer, tick **I use Lightroom Classic** in **Settings > External**, under **Other photo programs**, and the items show here too.

1. On the computer with Lightroom Classic, open **Settings > External**. The **Conrod in Lightroom** card shows whether the plug-in is installed. Press **Install in Lightroom** to copy it into Lightroom's Modules folder. On Windows, use the installer or unzip the whole portable folder (beta 4 or later) first. Press **Remove from Lightroom** to take the plug-in out again. Your photos are not touched either way.
2. Restart Lightroom Classic after installing it. There is nothing else to set up.
3. The everyday path is three presses. In Lightroom, open a folder or a collection, or select photos, and choose **Library > Plug-in Extras > Cull in Conrod**. A folder sends the whole folder. A collection or a selection sends only the photos you sent. In Conrod, the import sheet opens ready for a new album. Press **Start** there. If the folder is already an album, Conrod opens it. If the sent photos include new ones, Conrod asks and you press **Add photos**. The scan then starts. Back in Lightroom, choose **Library > Plug-in Extras > Get results from Conrod**, read what will happen, then press **Apply**.

If the photos you sent are on more than one drive, Conrod says so and starts nothing. Conrod can cull one drive at a time. Select the photos of one drive in Lightroom and try again. If Conrod is not open, your request is saved and the next start shows it. A request nobody answers is dropped after a day. A collection finds its album by the folders its photos are in. Photos in the collection that are not in that album's folder are left alone when you press **Apply**.

The plug-in brings stars, flags, colours and keywords. Marks you set by hand stay as they are, unless you tick **Replace what I set by hand**. A rejected photo is only flagged. No photo is deleted. It works in blocks of 500 photos. Afterwards it says how many times to press **Ctrl+Z** (Cmd+Z on a Mac) to undo it all.

Your RAW and JPEG files are not moved or deleted by this.

## Bring Lightroom flags back into Conrod

If you starred or flagged photos in Lightroom first, bring those back before you cull:

1. In Lightroom, select the photos, or open the folder or collection, and choose **Library > Plug-in Extras > Send my stars and flags to Conrod**.
2. In Conrod's Review, open the **Shoot** menu and choose **Import from Lightroom…**. It appears where Lightroom is used. Import against the album those photos belong to.
3. Or press **Read my Lightroom catalog (.lrcat)**, choose the catalog file, then **Read catalog**. The catalog is opened read-only.

Full detail is in [Lightroom integration](../wiki/Lightroom-integration.md).
