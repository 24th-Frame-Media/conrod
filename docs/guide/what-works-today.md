# What works today, and what does not

This page is for anyone deciding whether the 2.0.0-beta.1 test version fits their work today.

![Conrod Review: a race album as bursts of photos, suggested keepers marked, ready to cull](../../website/assets/img/review.webp)

Conrod has been tested most on motorsport: circuit racing, rallies, track days and similar race work. Car meets and dealership jobs have had far less testing. Where this page says a thing works outside racing, it has not been tested enough to promise anything.

## The short table

| Feature | Today | Notes |
|---|---|---|
| Finding cars, bikes and trucks, and people | Works on motorsport | Some plainly visible cars are still missed ([issue 15](https://github.com/24th-Frame-Media/conrod/issues/15)). |
| Sharpness, bursts and suggested keepers on a race day | Works | The main path, and the most tested. |
| Pans at slow shutter speeds | Works, little tested | Good pans and motion blur are still confused at times ([issue 18](https://github.com/24th-Frame-Media/conrod/issues/18)). |
| Race numbers, plates, and the entry list | Works on motorsport | A new race-number reader is being built for beta 2 ([issue 9](https://github.com/24th-Frame-Media/conrod/issues/9)). |
| Make, model, colour and team reading | Works, little tested outside racing | Built-in Spotter reads them. Meets and dealership jobs are far less tested. |
| Faces, eyes and names from faces | Works, little tested | On for people types and meets. Drivers behind helmets are not found, by design. |
| Moments (tyre smoke, airborne, a jump at its peak) | Works, with known faults | Tyre smoke is sometimes tagged where there is none ([issue 17](https://github.com/24th-Frame-Media/conrod/issues/17)). |
| A big sharp car as main subject | Works, with a known fault | When focus sat beside it, a big sharp car counted as background ([issue 16](https://github.com/24th-Frame-Media/conrod/issues/16)). |
| Queue, stop and resume, doing one step again | Works | The percentage after a resume can read too low ([issue 7](https://github.com/24th-Frame-Media/conrod/issues/7)). |
| Greycard and Lightroom files | Works | Stars, picks, labels and keywords travel in the files. See [hand-over](hand-over.md). |
| Car meets (Meet Cars, Meet Bikes) | Works, little tested | Plates, make and model only. No car counting yet. See [car meets](car-meets.md). |
| Dealership stock | Works, little tested | Plates and make and model, one angle at a time. No shot list yet. See [dealership jobs](dealership-jobs.md). |
| Windows memory use in a long scan | Being built | Conrod can close when memory runs low, and uses a lot during a scan ([issue 29](https://github.com/24th-Frame-Media/conrod/issues/29), [issue 30](https://github.com/24th-Frame-Media/conrod/issues/30)). |
| A live helper while you shoot | Not in Conrod yet | On hold until beta 2 is out ([issue 14](https://github.com/24th-Frame-Media/conrod/issues/14)). |
| Mac app | Not in Conrod yet | Windows and Linux only today. |

> **Being built.** The beta 2 fixes for Windows memory, the resumed-scan percentage, and the new race-number reader are in progress. They are not in 2.0.0-beta.1. Do not plan a weekend around them yet.

> **Not in Conrod yet.** There is no Mac version, no live phone or tablet view while you shoot, no count of different cars at a meet ([issue 24](https://github.com/24th-Frame-Media/conrod/issues/24)), no shot list for dealership angles ([issue 25](https://github.com/24th-Frame-Media/conrod/issues/25)), and no applying a photo preset to picks from inside Conrod ([issue 12](https://github.com/24th-Frame-Media/conrod/issues/12)).

## How to read this page

**Works** means the feature is in beta 1 and has been used on real race shoots. **Works, little tested** means it is in beta 1, but mostly on one kind of work, or hardly at all. Outside motorsport, treat reads as suggestions and check them in Review.

Found a fault this page does not list? Check [Troubleshooting](../wiki/Troubleshooting.md) first. It covers the messages beta 1 actually shows.
