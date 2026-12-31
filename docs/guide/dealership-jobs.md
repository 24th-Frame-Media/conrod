# Dealership stock photos

This page is for a photographer shooting stock photos of cars for a dealer, one vehicle at a time from every angle.

> **Little tested.** Dealership jobs have had far less testing than racing. Conrod was tested most on motorsport. Check every plate and model read before you hand the photos over.

![Car at a dealership](../../website/assets/img/dealership.webp)

*Photo: Dietmar Rabich / Wikimedia Commons, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).*


## Set up the job

Work one album per car. It needs no feature that is missing today, and it keeps each car's photos together.

1. On the computer, make one folder per car. Name it with the plate or the stock number, such as `ABC123_Corvette`. Put that car's photos in it. Angle subfolders inside it are fine.
2. Press **Import photos** (Ctrl+I) and choose the car's folder. Tick **Include subfolders** if you used angle folders.
3. In the **Shoot type** picker, open the **Vehicles** group and choose **Dealership stock**.
4. Press **Change** and check what it does (next section). Switch anything for this car only.
5. Leave **Workflow** on **Identify + cull**.
6. Press the main button.

If several cars must share one album, import the parent folder instead, with **Include subfolders** ticked. Then work car by car with the plate search in the next section. One album per car is still the tidy way.

## What Dealership stock really does

- Looks for one car at a time. People are off: a salesperson in the frame is not a subject.
- Reads the number plate, and make and model. It does not read race numbers or sponsor livery. The built-in reader names the exact model only when a badge or model name can be read in the photo. A side view alone often leaves it blank, so include a shot of the badge.
- Does not mark a photo down for bright white areas. White walls and bright yards are normal here.
- Stacks photos taken within about a second and a half of each other. It does not know which angle a photo shows, so if you walk around the car quickly, two angles can land in one stack.
- Has no moments. There is no tyre smoke to spot on a stock shoot, and no moment lifts a frame here.
- Judges blur at the usual **Moderate** level. Pans are not forgiven.

## Check one car in Review

1. Review opens when the scan finishes. Open a burst with **Enter**, and move to the next stack with **Tab**.
   If one stack holds two angles, set **Group** in Review's bar to **Individual photos** and choose the keepers yourself.
2. Press **Space** for the large view. Press **F** for the subject, and check the plate letters and the badge details.
3. In the **Subjects** panel, check the plate, make and model. Click a wrong field, type the correction, and press **Save (Enter)**.
4. Star the keeper for each angle with **1** to **5**, or press **P** for a pick. Reject a blurred one with **X**. Conrod suggests one keeper per stack, not one per angle.
5. In a shared album, type the plate into **Search photos** in Review's bar to pull up only this car's photos. Search matches plates, make and model, colour and file names.

## Finish

Press **Export** in Review. Stars, colour labels and keywords go into the car's files. The plate goes in as a keyword when **Write plate as a keyword** is on in Settings, which is the usual setting. See [Settings reference](../wiki/Settings-reference.md) and [Using Conrod with Greycard or Lightroom](hand-over.md).

> **Experimental: Dealership Shot Tagger.** Conrod includes an opt-in local angle tagger (`kapsikkum/conrod-dealer` `v0.1.0-exp`, ~342 MB ONNX + config) for **Dealership stock** jobs. It is never downloaded automatically. Turn it on in **Settings → AI models** under **Dealership shot tagger (Experimental)**, press **Download**, and choose your **Driver side** (**RHD** or **LHD**) so physical left/right views map cleanly to **Driver** and **Passenger**.
>
> - **How it behaves:** Runs only on Dealership stock albums as an assist-prefill feature. Tags at `>= 0.75` are **Prefilled**, group matching `(angle, side)` frames together, count toward the missing-angle checklist, and export hierarchical `Dealer|...` XMP keywords (plus `Dealer|Flag|Plate Visible` when a plate is visible). Tags at `0.60–0.75` (**Suggested**) and `< 0.60` (**Needs check**) never mark an angle covered or export automatically; use the Inspector's top-3 quick-pick chips to confirm or override in one click.
> - **Expected accuracy & speed:** Roughly `~83–85%` un-gated top-1 accuracy, `~98.6%` at `p >= 0.75`, and `93.9%` top-3 across 38 dealership tags. On a 4-thread CPU, single-pass inference averages `~1.83s` per photo (`~3.9s` with horizontal-flip TTA). The **Auto** TTA mode enables flip-check TTA (`batch=2`) on GPU and uses fast single-pass tagging (`batch=1`) on CPU.
> - **Licence note:** Built on upstream `facebook/PE-Spatial-B16-512` (Apache-2.0). Note that the upstream repository's `setup.py` carries a stale licence field; refer to the model card for the authoritative Apache-2.0 licence notice.
>
> A live camera-tethered shot list while you shoot remains open work ([issue 25](https://github.com/24th-Frame-Media/conrod/issues/25)).

> **Presets.** Open **Apply a preset…** in Review's **Shoot** menu (or **Presets…** in **Settings > External**) and lay a preset over all suggested keepers, your hand picks, or the photos you have selected, with Greycard, Lightroom or darktable. Photos that already have an edit are skipped unless you tick the box. See [hand-over](hand-over.md#presets).
