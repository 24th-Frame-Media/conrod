# Lightroom integration

[Home](Home.md) · Previous: [Identify](Identify.md) · Next: [Settings reference](Settings-reference.md)

Conrod puts stars, colour labels and keywords into your files. It does this after each scan, unless you turn that off, and whenever you press **Export** in Review. Lightroom reads them on import, or with **Metadata > Read Metadata from Files** for photos it already has. Nothing needs installing for that.

Greycard reads the same files, so the two programs work side by side on your albums. See the end of this page.

Conrod only speaks of Lightroom where Lightroom Classic is on this computer. If yours is on another computer, tick **I use Lightroom Classic** in **Settings > External**, under **Other photo programs**. The Lightroom items then show here too.

## The optional plug-in

The plug-in puts Conrod's stars, flags, colours and keywords into your Lightroom Classic catalog, so they show there at once without reading the metadata again. It is optional. Your files already carry the same stars and labels.

Where Lightroom Classic is found, **Settings > External** shows a **Conrod in Lightroom** card. Press **Install in Lightroom** to copy the plug-in into Lightroom's Modules folder. Press **Remove from Lightroom** to take it out again. Your photos are not touched either way. The card says "Not installed" or which version is installed, and which version this build carries. Restart Lightroom Classic after installing it.

On Windows, the installer and the portable zip (from beta 4) both include the plug-in. Unzip the whole folder before running `Conrod.exe`. Moving or deleting that folder leaves Lightroom's copy in place. You still need Conrod to work with Lightroom. If you move it, open Conrod once from its new folder.

## Cull in Lightroom, in three presses

1. In Lightroom, open a folder or a collection, or select photos, and choose **Library > Plug-in Extras > Cull in Conrod**. A folder sends the whole folder. A collection or a selection sends only the photos you sent. Only those photos are brought into Conrod.
2. In Conrod, the import sheet opens ready for a new album. Press **Start** there. If the folder is already an album, Conrod opens it. If the sent photos include new ones, Conrod asks **Already in Conrod** and you press **Add photos**. Only the sent photos are added, and the scan starts.

   If the photos you sent are on more than one drive, Conrod says so and starts nothing. Conrod can cull one drive at a time. Select the photos of one drive in Lightroom and try again. If Conrod is not open, your request is saved. The next start shows it. A request nobody answers is dropped after a day. A collection finds its album by the folders its photos are in.
3. Back in Lightroom, choose **Library > Plug-in Extras > Get results from Conrod**. It always brings the latest decisions you made in Conrod, and Conrod may open if it is closed. When the photos in view belong to more than one album in Conrod, for example a collection of two days or a second card copied into the same folder, it brings the results of all of them in one go. The window first says what will happen, in photo terms. For example, how many photos will be flagged as picks or rejected, and how many photos you already marked stay as they are. Photos Conrod has no results for are left alone. Then press **Apply**.

The keywords are the same ones Conrod puts into your files, such as the make, the colour and the race number.

Stars, flags, colours and keywords you set by hand stay as they are, unless you tick **Replace what I set by hand**. That choice says what it does before you press anything. A rejected photo is only flagged. No photo is deleted.

Afterwards the plug-in says what changed and how to undo it. It works in blocks of 500 photos, and one **Ctrl+Z** (Cmd+Z on a Mac) takes back one block, so the message says how many times to press it.

Useful plug-in menu items, all under **Library > Plug-in Extras**:

- **Open the Conrod window**: shows what Conrod says about the folder in view, and the next step.
- **Cull in Conrod**: sends the folder, collection or selected photos to Conrod.
- **Get results from Conrod**: brings Conrod's stars, flags, colours and keywords into Lightroom.
- **Apply a preset from Conrod**: see Presets below.
- **Show this photo in Conrod**: opens the selected photo in Conrod.
- **Send my stars and flags to Conrod**: sends the marks you set in Lightroom back to Conrod. Then, in Conrod's Review, open the **Shoot** menu and choose **Import from Lightroom…**.

If Lightroom is busy, the plug-in says so and says whether any photo changed. Nothing is changed while it waits. Wait for Lightroom to finish, then press the same button again.

## Presets in Lightroom

Lightroom presets are applied in Lightroom, by the plug-in. The steps are in [hand-over](../guide/hand-over.md#presets). Greycard can also use Lightroom presets. Greycard converts them, so the look can differ from Lightroom. Conrod itself does not convert a preset.

A `.xmp` preset that is only in Conrod's library is copied into Lightroom's preset folder when that folder is there, and never overwrites a file that is already there. Restart Lightroom so it can see it. A `.lrtemplate` preset is not copied. Bring it into Lightroom with Lightroom's own import first, then apply it from Conrod. A Lightroom profile is not a preset. Conrod does not take profiles in as presets.

The plug-in looks for the exact preset name in the group named in the file. With no group, it checks **User Presets** first. If there is no match there, it checks all groups. If either step finds more than one match, nothing changes. Rename one of them and try again.

Photos that already have edits are left alone, unless you tick the box that asks for them too. If Lightroom does not know the preset yet, restart Lightroom, or import the preset in Lightroom, then try again. Nothing was changed.

## Bringing Lightroom flags into Conrod

In Review, the **Shoot** menu holds **Import from Lightroom…**, where Lightroom is used. It brings in the stars, flags and colours you sent from Lightroom with **Send my stars and flags to Conrod**. It can also read a Lightroom Classic catalog directly: press **Read my Lightroom catalog (.lrcat)**, choose the `.lrcat` file, then **Read catalog**. The catalog is opened read-only.

Keep photo paths stable between the Conrod scan and the Lightroom step. If a set of marks will not apply, send them again from Lightroom, or export the album again and try again.

## Greycard

Greycard is a RAW editor that reads Conrod's stars, colour labels, keywords and picks from the same files. Where its window is on this computer, **Open in Greycard** appears on an album's card menu in the Library, in Review's **Shoot** menu, and beside a photo in Review.

In **Settings > External**, **Keep the Greycard library up to date** makes Greycard read an album's folders again as soon as Conrod has written to them. It is off unless you turn it on.

Presets for Greycard, Lightroom and darktable are covered in [hand-over](../guide/hand-over.md#presets).
