# Getting your cull into Greycard or Lightroom

This page is for a photographer whose cull is done in Review and who needs the stars, picks, labels and keywords in another photo program.

![Conrod large photo view of a white and orange race car, with its box, focus area and burst filmstrip shown](../../website/assets/img/loupe.webp)

There are two roads. The files road needs nothing installed. The plug-in road is optional, and only for Lightroom Classic on the same computer. Both carry the same stars and colour labels. A pick has no place in a file, so it travels as a keyword plus the colour label you set for keepers.

## Road one: the files

1. In Review, make sure your picks and stars are as you want them. Press **Space** on a photo to check it large before it goes.
2. Press **Export**. The sheet lists the photos and what will be written: stars, colour labels and keywords.
3. Press **Export** again. If the sheet says every file is up to date, nothing needed writing.
4. Open the album folder in Greycard or Lightroom. Both read the sidecar files beside your RAW photos, and the details inside JPEGs. If the photos are already in Lightroom, select them and choose **Metadata > Read Metadata from Files**.

Writing happens by default after each scan as well, unless **Write the files after each scan** is off in **Settings > Files and metadata**. Export still works with it off. See [Settings reference](../wiki/Settings-reference.md).

![Conrod Export sheet listing photos, stars, colour labels and keywords before writing](../../website/assets/img/export.webp)

Keep photo paths stable between the Conrod scan and the other program. Renaming or moving files afterwards breaks the match in Lightroom's catalog. Move files before you scan, or re-import them after a move.

## Greycard

Where Greycard's window is on this computer, **Open in Greycard** appears in three places: on an album card's menu in the Library, in Review's **Shoot** menu, and beside a photo in Review's panel. It opens that album folder, or that single photo, in Greycard.

Greycard reads the same files, so stars, picks, labels and keywords are already there. One switch helps it keep up: in **Settings > External**, **Keep the Greycard library up to date** makes Greycard read an album's folders again as soon as Conrod has written to them. It is off unless you turn it on.

To lay a Greycard preset over your picks, open the **Shoot** menu in Review and choose **Apply a Greycard preset…** (or use the same action beside a photo in the Inspector). Pick a preset from your Greycard store and choose **Suggested keepers**, **Hand picks**, the **Current selection**, or **This photo**. Photos that already have an edit are skipped unless you tick **Also apply to photos that already have an edit**. Conrod adds the preset as one step in that photo's Greycard history, so it can be undone there. The album remembers the preset for next time. **Open in Greycard** then opens the album or photo. Conrod never applies a preset during an import or scan.

## Lightroom Classic: the optional plug-in

The plug-in applies stars, picks and colour labels inside the Lightroom Classic catalog, so they show at once without reading metadata again. The files carry the same values either way.

Conrod only shows Lightroom items where Lightroom Classic is on this computer. If yours is on another computer, tick **I use Lightroom Classic** in **Settings > External**, under **Other photo programs**, and the items show here too.

1. On the computer with Lightroom Classic, open **Settings > External**. The **Lightroom plug-in** card shows the installed version and this build's version.
2. Press **Install plug-in**, or **Remove plug-in** to take only Conrod's folder away.
3. Restart Lightroom Classic after installing it.
4. Back in Conrod, finish your cull and press **Export**. The Export sheet gives you the last step in Lightroom.
5. In Lightroom Classic, choose **Library > Plug-in Extras > Apply verdicts from Conrod**.

Your RAW and JPEG files are not moved or deleted by this.

## Bring Lightroom flags back into Conrod

If you starred or flagged photos in Lightroom first, bring those back before you cull:

1. In Review, open the **Shoot** menu and choose **Import from Lightroom…**. It appears where Lightroom is used.
2. The sheet lists packages waiting from the plug-in. Import against the album those photos belong to.
3. Or press **Read my Lightroom catalog (.lrcat)**, choose the catalog file, then **Read catalog**. The catalog is opened read-only.

Full detail is in [Lightroom integration](../wiki/Lightroom-integration.md).
