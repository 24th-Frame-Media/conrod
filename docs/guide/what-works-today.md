# What works today, and what does not

This page is for a photographer deciding whether the 2.0 beta test version fits their work today, in beta 5.

![Conrod Review: a race album as bursts of photos, suggested keepers marked, ready to cull](../../website/assets/img/review.webp)

Most testing has been on circuit racing. Other motorsport has had less, and car meets and dealership jobs far less. It has been checked with photos from a real event, the Bathurst 1000, and two full race days have been scanned on Windows. Tablet and phone have not been tested yet.

## The short table

| Feature | Today | Notes |
|---|---|---|
| Finding cars, bikes and trucks, and people | Works with a limit | Works on motorsport. Some plainly visible cars are still missed ([issue 15](https://github.com/24th-Frame-Media/conrod/issues/15)). |
| Sharpness, bursts and suggested keepers on a race day | Works | The main path, and the most tested. |
| Pans at slow shutter speeds | Works with a limit | Good pans and sideways motion blur are still confused at times ([issue 18](https://github.com/24th-Frame-Media/conrod/issues/18)). |
| Race numbers, plates, and the entry list | Works with a limit | Works on motorsport. Roundel (race numbers) is the race-number reader in the 2.0 beta. It leaves a number blank when not sure enough. With an entry list, it chooses only listed numbers ([issue 9](https://github.com/24th-Frame-Media/conrod/issues/9)). |
| Make, model, colour and team reading | Works with a limit | Little tested outside racing. The exact model needs a badge or model name in the photo. |
| Faces, eyes and names from faces | Works with a limit | Little tested. On for people types and meets. Drivers behind helmets are not found, by design. |
| Moments (tyre smoke, airborne, a jump at its peak) | Works with a limit | Tyre smoke is sometimes tagged where there is none ([issue 17](https://github.com/24th-Frame-Media/conrod/issues/17)). |
| A big sharp car as main subject | Works with a limit | When focus sat beside it, a big sharp car counted as background ([issue 16](https://github.com/24th-Frame-Media/conrod/issues/16)). |
| Queue, stop and resume, doing one step again | Works | A resumed scan counts the work already done ([issue 7](https://github.com/24th-Frame-Media/conrod/issues/7)). |
| Greycard, Lightroom and other photo programs through your files | Works | Stars, picks, labels and keywords travel in the files. See [hand-over](hand-over.md). |
| Lightroom plug-in: the three presses | Works with a limit | In Lightroom press **Cull in Conrod**. In Conrod press **Start**. Back in Lightroom press **Get results**. It brings stars, flags, colours, keywords, custom Metadata panel fields (car number, driver, team and burst) and optional per-car collections. Photos you marked by hand stay as they are unless you tick **Replace what I set by hand**. See [Lightroom integration](../wiki/Lightroom-integration.md). |
| Presets for Lightroom, Greycard and darktable | Works with a limit | You can bring Lightroom (`.xmp`, `.lrtemplate`), Greycard (`.gcp`) and darktable (`.dtstyle`) presets into Conrod's own library (**Keep in Conrod**), send presets to Lightroom or Greycard without replacing same-name presets unless you confirm, or save a `.dtstyle` copy to import in darktable's Styles module. Lightroom takes only Lightroom presets and darktable only darktable styles. Greycard can also use Lightroom presets. Conrod itself does not convert a preset. Photos that already have an edit are skipped unless you ask for them too. A Lightroom profile is not a preset. See [hand-over](hand-over.md#presets). |
| Composition labels | Works | Measured at the end of an import. An older album gets them when you open it in Review. See [How culling works](../wiki/How-culling-works.md). |
| Best photos of the newest session | Works with a limit | Photos arriving in a watched folder within four hours belong to the same session. **Show > Best of newest session** shows each new burst's pick. **Copy picks…** runs in the background, can be cancelled, never overwrites, and skips what is already there. Opening more than 20 picks asks first. |
| Canon RAW (CR3, CR2) and JPEG files | Works | Most testing has been on these. |
| Nikon, Sony, Fujifilm, Olympus and OM System, Panasonic, Leica RWL, Pentax and Samsung RAW files | Works with a limit | Little tested. Tried on sample files from 51 cameras, not yet on a whole shoot. Most Sony, Panasonic and Fujifilm files hold a small picture, so a sharp photo gets one or two stars fewer than from Canon. See [RAW files Conrod reads](https://github.com/24th-Frame-Media/conrod/blob/main/docs/raw-support.md). |
| DNG files | Not yet | Many DNG files hold only a small picture, too small to judge. |
| Car meets (Meet Cars, Meet Bikes) | Works with a limit | Little tested. Plates, make and model only. No car counting yet. See [car meets](car-meets.md). |
| Dealership stock | Works with a limit | Little tested. Plates, make and model, plus an opt-in experimental Dealership Shot Tagger (off by default in **Settings > AI models**) that groups frames by angle, shows top-3 quick picks, tracks covered and missing angles, and writes hierarchical `Dealer\|...` keywords. See [dealership jobs](dealership-jobs.md). |
| Long scans on Windows | Works with a limit | Scans use fewer workers when memory is low. If Conrod has to close, it says why and writes `conrod.log` in `.conrod`. Two full race days have been scanned on Windows. |
| Choosing beta or stable updates | Works with a limit | In **Settings > About Conrod**, **Get updates from** offers **Stable releases** and **Beta releases**. Beta versions come sooner and may have faults. Flatpak installs take their updates from Flatpak instead. |
| Judging large close-ups and sideways motion blur | Works with a limit | Better in beta 4. See the warning below. |
| Lightroom edits both ways with Greycard and darktable | Not yet | Lightroom and Greycard presets are applied by their own program. There is no path that edits in one program and applies in another for you. |
| Car details in Lightroom | Works | Make, model, colour, race number, team and driver arrive as keywords. Car number, driver, team and burst also fill Conrod's own searchable fields in Lightroom's Metadata panel, and **Export** can create a collection per car. |
| The live helper while you shoot | Not yet | Not in the 2.0 beta ([issue 14](https://github.com/24th-Frame-Media/conrod/issues/14)). |
| Mac app | Not yet | Windows and Linux only today. Mac support is coming soon. |
| Tablet and phone | Not yet | Not tested. There is no tablet or phone app in the beta. |

> **Look through the rejects before you delete anything.** Culling is stricter with sideways motion blur since beta 4, but it still makes mistakes. It can reject a good photo, and a blurred one can still get 3 stars or more. A rejected photo is only marked. Nothing is deleted for you.

> **Windows, from beta 2.** Beta 2 cannot update itself. Install beta 5 once by hand (see [Getting started](../wiki/Getting-started.md)). Your library, settings and entry list stay.

> **Not in Conrod yet.** There is no Mac version, no live phone or tablet view while you shoot, no count of different cars at a meet ([issue 24](https://github.com/24th-Frame-Media/conrod/issues/24)), and no live missing-angle view while you shoot ([issue 25](https://github.com/24th-Frame-Media/conrod/issues/25); an opt-in local post-scan Dealership Shot Tagger is in beta 5).

## How to read this page

**Works** means the feature is in the 2.0 beta. **Works with a limit** means it is in the beta, but with the fault, the small print, or the little testing named in its row. Outside motorsport, treat reads as suggestions and check them in Review. **Not yet** means it is not in the beta.

Found a fault this page does not list? Check [Troubleshooting](../wiki/Troubleshooting.md) first. It covers the messages the 2.0 beta shows.
