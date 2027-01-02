# Dealership stock photos

This page is for a photographer shooting stock photos of cars for a dealer, one vehicle per album from every angle.

![Car at a dealership](../../website/assets/img/dealership.webp)

*Photo: Dietmar Rabich / Wikimedia Commons, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).*

## Set up the album

Work one album per vehicle. Every photo in the album belongs to that car, and the album stores that vehicle's details in one place.

1. Make one folder per car on your computer, named with the plate or stock number such as `ABC123_Corvette`. Angle subfolders inside it are fine.
2. Press **Import photos** (Ctrl+I) and pick the car's folder. Tick **Include subfolders** if you sorted angles into subfolders.
3. In the **Shoot type** picker, open **Vehicles** and choose **Dealership stock**.
4. Press the main button to start the scan.

## What Dealership stock does

Dealership stock runs a dedicated single-vehicle workflow instead of the general motorsport or car-meet pipeline:

- **Skips car and people detection.** Every photo is treated as part of this vehicle's shoot, so close-ups of wheels, badges, steering wheels, dashboards, and interiors are never flagged as "no vehicle found".
- **Checks frame-level sharpness.** Sharpness is judged on the crisp focal area of the photo so shallow depth-of-field detail shots (badges, gauges, trim, wheels) stay sharp instead of losing marks to a blurred background. Bright white yard walls and sky are also left alone.
- **Tags angles and sides (Experimental).** On your first Dealership stock scan, Conrod automatically downloads and runs the **Experimental** Dealership shot tagger to label each photo's angle (such as **Front 3/4 · Driver**, **Interior · Dash**, or **Detail · Wheel**) and check whether a plate is visible. Set your **Driver side** (**RHD** or **LHD**) in **Settings > AI models** so left and right views map cleanly to **Driver** and **Passenger**.
- **Reads visible number plates into Vehicle details.** When the shot tagger spots a visible plate, Conrod reads the plate from those frames and fills the album's **Plate** automatically in **Vehicle details** (marked **Auto** until you edit it).
- **Groups by angle and picks keepers.** Photos showing the same angle and side are grouped together so Conrod can suggest the sharpest keeper for each angle.

> **Experimental shot tagger.** High-confidence tags are **Prefilled** automatically, count toward the missing-angle checklist, and export hierarchical `Dealer|...` keywords (plus `Dealer|Flag|Plate Visible` when a plate is visible). Lower-confidence tags are marked **Suggested** or **Needs check** and never mark an angle covered until you confirm or pick one of the top-3 chips in the Inspector. If you want to turn the shot tagger off, switch it off in **Settings > AI models**.

## Review and edit the car

1. Open the album in Review. The **Photo** tab of the Inspector shows **Vehicle details** for the whole album: **Plate**, **Odometer**, **Make**, **Model**, **Year**, and **Stock #**.
2. Check the auto-read **Plate** and fill in odometer, make, model, year, and stock number. Press **Enter** or click away to save each field.
3. Under **Shot angle**, confirm or change any **Suggested** or **Needs check** angle in one click using the top-3 chips. The checklist below shows how many standard angles are covered and which ones are still missing.
4. Step through each angle group with **Enter** and **Tab**, pick keepers with **P**, rate with **1** to **5**, or reject soft shots with **X**.
5. To re-run only part of the workflow after changing settings or confirming angles, open the status menu in Review's top bar and choose **Tag angles again**, **Read plates again**, **Rate sharpness again**, or **Pick keepers again**.

## Export and presets

Press **Export** in Review to write stars, colour labels, and `Dealer|...` keywords into the photos' files. The plate is written as a keyword when **Write plate as a keyword** is on in Settings. See [Settings reference](../wiki/Settings-reference.md) and [Using Conrod with Greycard or Lightroom](hand-over.md).

> **Presets.** Open **Apply a preset…** in Review's **Shoot** menu (or **Presets…** in **Settings > External**) to apply a preset to suggested keepers, hand picks, or selected photos with Greycard, Lightroom, or darktable. Photos that already have an edit are skipped unless you tick the box. See [hand-over](hand-over.md#presets).

A live camera-tethered shot list while shooting remains open work ([issue 25](https://github.com/24th-Frame-Media/conrod/issues/25)).
