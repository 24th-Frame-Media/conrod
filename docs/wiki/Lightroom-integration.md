# Lightroom integration

[Home](Home.md) · Previous: [Identify](Identify.md) · Next: [Settings reference](Settings-reference.md)

Conrod puts stars, colour labels and keywords into your files. It does this after each scan, unless you turn that off, and whenever you press **Export** in Review. Lightroom reads them on import, or with **Metadata > Read Metadata from Files** for photos it already has. Nothing needs installing for that.

Greycard reads the same files, so the two programs work side by side on your albums. See the end of this page.

Conrod only speaks of Lightroom where Lightroom Classic is on this computer. If yours is on another computer, tick **I use Lightroom Classic** in **Settings > External**, under **Other photo programs**. The Lightroom items then show here too.

## The optional plug-in

The Conrod Bridge plug-in applies stars, picks and colour labels inside the Lightroom Classic catalog, so they show there at once without reading the metadata again. It is optional. Your files already carry the same stars and labels.

Where Lightroom Classic is found, **Settings > External** shows a **Lightroom plug-in** card. **Install plug-in** copies it to Lightroom. **Remove plug-in** removes only Conrod's folder. The card shows the installed version and the version this build carries. Restart Lightroom Classic after installing it.

After an export, the Export sheet tells you the last step in Lightroom Classic: **Library > Plug-in Extras > Apply verdicts from Conrod**.

## Bringing Lightroom flags into Conrod

In Review, the **Shoot** menu holds **Import from Lightroom…**, where Lightroom is used. The sheet lists packages waiting from the plug-in. It can also read a Lightroom Classic catalog directly: press **Read my Lightroom catalog (.lrcat)**, choose the `.lrcat` file, then **Read catalog**. The catalog is opened read-only.

Keep photo paths stable between the Conrod scan and the Lightroom step. If a package will not apply, re-export the album and try again. Old packages are not updated.

## Greycard

Greycard is a RAW editor that reads Conrod's stars, colour labels, keywords and picks from the same files. Where its window is on this computer, **Open in Greycard** appears on an album's card menu in the Library, in Review's **Shoot** menu, and beside a photo in Review.

In **Settings > External**, **Keep the Greycard library up to date** makes Greycard read an album's folders again as soon as Conrod has written to them. It is off unless you turn it on.
