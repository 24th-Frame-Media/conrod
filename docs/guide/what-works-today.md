# What works today, and what does not

This page is for anyone deciding whether the 2.0.0-beta.2 test version fits their work today.

![Conrod Review: a race album as bursts of photos, suggested keepers marked, ready to cull](../../website/assets/img/review.webp)

Most testing has been on circuit racing. Other motorsport has had less, and car meets and dealership jobs far less. For anything marked **little tested**, we can't promise how well it works for you.

## The short table

| Feature | Today | Notes |
|---|---|---|
| Finding cars, bikes and trucks, and people | Works on motorsport | Some plainly visible cars are still missed ([issue 15](https://github.com/24th-Frame-Media/conrod/issues/15)). |
| Sharpness, bursts and suggested keepers on a race day | Works | The main path, and the most tested. |
| Pans at slow shutter speeds | Works, with a known fault | Good pans and motion blur are still confused at times ([issue 18](https://github.com/24th-Frame-Media/conrod/issues/18)). |
| Race numbers, plates, and the entry list | Works on motorsport | Roundel (race numbers) is the new reader in beta 2. It leaves a number blank when not sure enough. With an entry list, it chooses only listed numbers ([issue 9](https://github.com/24th-Frame-Media/conrod/issues/9)). |
| Make, model, colour and team reading | Works, little tested outside racing | The exact model needs a badge or model name in the photo. |
| Faces, eyes and names from faces | Works, little tested | On for people types and meets. Drivers behind helmets are not found, by design. |
| Moments (tyre smoke, airborne, a jump at its peak) | Works, with known faults | Tyre smoke is sometimes tagged where there is none ([issue 17](https://github.com/24th-Frame-Media/conrod/issues/17)). |
| A big sharp car as main subject | Works, with a known fault | When focus sat beside it, a big sharp car counted as background ([issue 16](https://github.com/24th-Frame-Media/conrod/issues/16)). |
| Queue, stop and resume, doing one step again | Works | A resumed scan counts the work already done ([issue 7](https://github.com/24th-Frame-Media/conrod/issues/7)). |
| Greycard and Lightroom files | Works | Stars, picks, labels and keywords travel in the files. See [hand-over](hand-over.md). |
| Canon RAW (CR3, CR2) and JPEG files | Works | Most testing has been on these. |
| Nikon, Sony, Fujifilm, Olympus and OM System, Panasonic, Leica RWL, Pentax and Samsung RAW files | Works, little tested | Tried on sample files from 51 cameras, not yet on a whole shoot. Most Sony, Panasonic and Fujifilm files hold a small picture, so a sharp photo gets one or two stars fewer than from Canon. See [RAW files Conrod reads](https://github.com/24th-Frame-Media/conrod/blob/main/docs/raw-support.md). |
| DNG files | Not yet | Many DNG files hold only a small picture, too small to judge. |
| Car meets (Meet Cars, Meet Bikes) | Works, little tested | Plates, make and model only. No car counting yet. See [car meets](car-meets.md). |
| Dealership stock | Works, little tested | Plates, make and model. It does not know one angle from another, and there is no shot list. See [dealership jobs](dealership-jobs.md). |
| Long scans on Windows | Works, little tested | In beta 2, scans use fewer workers when memory is low. If Conrod closes, it says why and writes `conrod.log` in `.conrod`. Linux isolated tests passed. Windows with DirectML still needs testing on the laptop, so this is not solved everywhere ([issue 29](https://github.com/24th-Frame-Media/conrod/issues/29), [issue 30](https://github.com/24th-Frame-Media/conrod/issues/30)). |
| A live helper while you shoot | Not in Conrod yet | Not in beta 2 ([issue 14](https://github.com/24th-Frame-Media/conrod/issues/14)). |
| Mac app | Not in Conrod yet | Windows and Linux only today. Mac support is coming soon. |

> **In beta 2.** Roundel (race numbers) reads race numbers. A confident listed number can fill car, team and drivers from the entry list without asking the vision model. A resumed scan counts work already done. Scans use fewer workers when memory is low. Windows with DirectML still needs testing on the laptop. Linux isolated tests passed.

> **Not in Conrod yet.** There is no Mac version, no live phone or tablet view while you shoot, no count of different cars at a meet ([issue 24](https://github.com/24th-Frame-Media/conrod/issues/24)), no shot list for dealership angles ([issue 25](https://github.com/24th-Frame-Media/conrod/issues/25)), and no applying a photo preset to picks from inside Conrod ([issue 12](https://github.com/24th-Frame-Media/conrod/issues/12)).

## How to read this page

**Works** means the feature is in beta 2. **Works, little tested** means it is in beta 2, but mostly on one kind of work, or hardly at all. Outside motorsport, treat reads as suggestions and check them in Review.

Found a fault this page does not list? Check [Troubleshooting](../wiki/Troubleshooting.md) first. It covers the messages beta 2 actually shows.
