# Roadmap

[Home](Home.md) · Previous: [Troubleshooting](Troubleshooting.md)

Version 2.0 beta is out as a public test version, for Windows and Linux. Version 1.0.7 is the current normal version. No dates are promised.

## What 2.0 brings

- A new Library, Scan and Review, made as one native app.
- The Scan page shows your photos as they are read, what each of its eight steps finds, and how long is left.
- Albums wait in line. Add a whole weekend, and Conrod scans one album after another.
- Review keeps each burst together with the suggested photo in front, and **Accept all** takes every suggestion at once.
- Greycard works beside Conrod, with the same stars, picks and colour labels.
- Stars Conrod wrote are no longer mistaken for yours, also after you reset an album.
- A photo of the empty track no longer gets five stars or the pick.
- Close racing, overtakes and tandem drifts now need at least two vehicles in the photo.
- Small windows keep every button. Side panes slide away, and the Review bar stays on one row.
- Bursts that a stopped scan had not reached no longer look rejected.
- [Roundel (race numbers): a new race-number reader](https://github.com/24th-Frame-Media/conrod/issues/9) is in the 2.0 beta. PP-OCR (older) stays as a choice.
- [Fill a car in from the entry list without asking the reading model](https://github.com/24th-Frame-Media/conrod/issues/10) is in the 2.0 beta.
- [Stop Conrod vanishing on Windows when memory runs low](https://github.com/24th-Frame-Media/conrod/issues/29) and [cut the memory a scan uses on Windows](https://github.com/24th-Frame-Media/conrod/issues/30): scans use fewer workers when memory is low. Windows with DirectML and Linux both level off with album size.
- [Fix the percentage shown when a scan resumes](https://github.com/24th-Frame-Media/conrod/issues/7): a resumed scan counts the work already done.
- [Presets for Lightroom, Greycard and darktable](https://github.com/24th-Frame-Media/conrod/issues/12): bring presets from those three programs into Conrod's own library and apply one to your picks. Greycard can also use Lightroom presets. The album remembers the preset and the program.
- [Best photos of the newest session](https://github.com/24th-Frame-Media/conrod/issues/13): show each burst's pick from the latest import, then copy or open the picks without writing to the card. Photos arriving within four hours in a watched folder belong to the same session.
- Lightroom in three presses: **Cull in Conrod**, **Start**, then **Get results**. Stars, flags, colours and keywords come back into Lightroom.
- Composition labels are measured at the end of an import. An older album gets them when you open it in Review.
- Choose **Stable releases** or **Beta releases** for updates, in **Settings > About Conrod**.

The full notes are with the [release](https://github.com/24th-Frame-Media/conrod/releases).

## Then: version 2.0

- [Settle the race number when two readers disagree](https://github.com/24th-Frame-Media/conrod/issues/11)

## Later

- [Find cars Conrod currently misses](https://github.com/24th-Frame-Media/conrod/issues/15)
- [Stop a big sharp car counting as background when focus is elsewhere](https://github.com/24th-Frame-Media/conrod/issues/16)
- [Cut false tyre smoke tags](https://github.com/24th-Frame-Media/conrod/issues/17)
- [Tell a good pan from motion blur more reliably](https://github.com/24th-Frame-Media/conrod/issues/18)

The live helper is not in the 2.0 beta. It shows results while you shoot, on a laptop, tablet or phone.

- [Live helper: works while you shoot](https://github.com/24th-Frame-Media/conrod/issues/14)
- [Check a camera keeps shooting while it sends photos](https://github.com/24th-Frame-Media/conrod/issues/19)
- [Read only the preview from each RAW file](https://github.com/24th-Frame-Media/conrod/issues/20)
- [Make car finding light enough for a laptop or tablet](https://github.com/24th-Frame-Media/conrod/issues/21)
- [Live view: the best photos so far](https://github.com/24th-Frame-Media/conrod/issues/22)
- [Live view: who on the entry list is still missing](https://github.com/24th-Frame-Media/conrod/issues/23)
- [Live view: how many different cars at a meet](https://github.com/24th-Frame-Media/conrod/issues/24)
- [Live view: which views are still missing](https://github.com/24th-Frame-Media/conrod/issues/25)
- [Android app for a tablet or phone](https://github.com/24th-Frame-Media/conrod/issues/26)
- [See the live results on an iPhone](https://github.com/24th-Frame-Media/conrod/issues/27)
