# What works today, and what does not

This page is for anyone deciding whether the 2.0 beta test version fits their work today.

![Conrod Review: a race album as bursts of photos, suggested keepers marked, ready to cull](../../website/assets/img/review.webp)

Most testing has been on circuit racing. Other motorsport has had less, and car meets and dealership jobs far less. For anything marked **little tested**, we can't promise how well it works for you.

## The short table

| Feature | Today | Notes |
|---|---|---|
| Finding cars, bikes and trucks, and people | Works on motorsport | Some plainly visible cars are still missed ([issue 15](https://github.com/24th-Frame-Media/conrod/issues/15)). |
| Sharpness, bursts and suggested keepers on a race day | Works | The main path, and the most tested. |
| Pans at slow shutter speeds | Works, with a known fault | Good pans and motion blur are still confused at times ([issue 18](https://github.com/24th-Frame-Media/conrod/issues/18)). |
| Race numbers, plates, and the entry list | Works on motorsport | Roundel (race numbers) is the new reader in the 2.0 beta. It leaves a number blank when not sure enough. With an entry list, it chooses only listed numbers ([issue 9](https://github.com/24th-Frame-Media/conrod/issues/9)). |
| Make, model, colour and team reading | Works, little tested outside racing | The exact model needs a badge or model name in the photo. |
| Faces, eyes and names from faces | Works, little tested | On for people types and meets. Drivers behind helmets are not found, by design. |
| Moments (tyre smoke, airborne, a jump at its peak) | Works, with known faults | Tyre smoke is sometimes tagged where there is none ([issue 17](https://github.com/24th-Frame-Media/conrod/issues/17)). |
| A big sharp car as main subject | Works, with a known fault | When focus sat beside it, a big sharp car counted as background ([issue 16](https://github.com/24th-Frame-Media/conrod/issues/16)). |
| Queue, stop and resume, doing one step again | Works | A resumed scan counts the work already done ([issue 7](https://github.com/24th-Frame-Media/conrod/issues/7)). |
| Greycard and Lightroom files | Works | Stars, picks, labels and keywords travel in the files. See [hand-over](hand-over.md). |
| Apply a Greycard preset to picks | Works | In Review's Shoot menu or beside a photo. Photos that already have an edit are skipped unless you tick the box. |
| Best photos of the newest session | Works | **Show > Best of newest session** shows each new burst's pick. Copy or open the picks without changing the card; turn off writing after the scan for a read-only import. |
| Canon RAW (CR3, CR2) and JPEG files | Works | Other RAW types (NEF, ARW, RAF, RW2, ORF) are not read yet. Focus point readers for those brands are written, but Conrod does not open those files. |
| Car meets (Meet Cars, Meet Bikes) | Works, little tested | Plates, make and model only. No car counting yet. See [car meets](car-meets.md). |
| Dealership stock | Works, little tested | Plates, make and model. It does not know one angle from another, and there is no shot list. See [dealership jobs](dealership-jobs.md). |
| Long scans on Windows | Works | Scans use fewer workers when memory is low. Memory levels off with album size on Windows with DirectML and on Linux. If Conrod has to close, it says why and writes `conrod.log` in `.conrod`. |
| A live helper while you shoot | Not in Conrod yet | Not in the 2.0 beta ([issue 14](https://github.com/24th-Frame-Media/conrod/issues/14)). |
| Mac app | Not in Conrod yet | Windows and Linux only today. Mac support is coming soon. |

> **In the 2.0 beta.** Roundel (race numbers) reads race numbers. A confident listed number can fill car, team and drivers from the entry list without asking the vision model. A resumed scan counts work already done. Scans use fewer workers when memory is low. Memory levels off with album size on Windows and Linux.

> **Not in Conrod yet.** There is no Mac version, no live phone or tablet view while you shoot, no count of different cars at a meet ([issue 24](https://github.com/24th-Frame-Media/conrod/issues/24)), and no shot list for dealership angles ([issue 25](https://github.com/24th-Frame-Media/conrod/issues/25)).

## How to read this page

**Works** means the feature is in the 2.0 beta. **Works, little tested** means it is in the 2.0 beta, but mostly on one kind of work, or hardly at all. Outside motorsport, treat reads as suggestions and check them in Review.

Found a fault this page does not list? Check [Troubleshooting](../wiki/Troubleshooting.md) first. It covers the messages the 2.0 beta shows.
