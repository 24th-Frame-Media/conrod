# Panning: sharp car, streaked background

This page is for a photographer who pans at slow shutter speeds and wants to know what Conrod does with those frames.

![Black and yellow race car number 18 sharp against a streaked green background, a held pan](../../website/assets/img/pan.webp)

## How Conrod treats a pan

Sharpness is measured on the subject, not on the whole frame. For a pan, Conrod also looks at the background around the car. When that background is streaked in one direction and the car itself is crisp, the frame reads as a held pan. The car is judged on its own sharpness, and the streaked background does not count against it.

Race shoot types expect pans. Track days, rallies, drifting and the other motorsport types forgive the streaked background. A parked car type does not, because pans are not part of that work.

In Review, a frame Conrod took for a pan carries a `panned` mark on its detection. When only one end of the subject is sharp, Review says which end. That note means the pan drifted: one end of the car is crisp and the other is soft.

## Blur strictness is yours to set

Each album has a blur bar: **Lenient**, **Moderate**, **Strict** or **Critical**. Most race types start strict, because a soft car at a race meeting is usually a missed frame. A pan-heavy day is different. If good pans keep landing below the bar, the bar is too high for that day's shutter speeds.

1. Open the album in Review.
2. Choose **Shoot > Shoot type and settings…**.
3. Set **Blur strictness** one step softer, such as from **Critical** to **Strict**.
4. Press **Save**. The album is rated again. Your hand stars stay.

Do not soften the bar for the whole weekend in Settings. Set it per album, for the sessions where you panned. See [Settings reference](../wiki/Settings-reference.md).

## Check its choices before you trust them

1. Open a burst with **Enter**. Use **Tab** to move through the day's bursts.
2. Press **Space** for the large view. Press **F** to zoom to the subject, then **Z** for real size.
3. Look at the car's edges, not the trees. Check both ends of the car. A pan can be sharp at the nose and soft at the tail.
4. Press **O** to show or hide the boxes. The main subject is the car Conrod judged the frame on.
5. Filter the view if you want. The view choices in Review include keepers and frames still to decide.

## When it is wrong

Your marks win, and they stay won:

- Press **P** to keep the frame, **X** to reject it, **1** to **5** for stars, and **U** to clear back to the measured stars.
- If many pans came out wrong the same way, soften **Blur strictness** for the album as above, then use the status button menu in Review's bar: **Run one step again > Check sharpness again**. It re-measures from the pixels. A hand star is never lowered by it.
- If one frame only is wrong, just mark it. Do not re-rate the whole album for one frame.

> **Being built.** Telling a good pan from plain motion blur is a known weakness. Conrod's pan picks have not been tested enough to promise. A second round of testing, against photographers' own picks, is planned ([issue 18](https://github.com/24th-Frame-Media/conrod/issues/18)). Until then, check pans at full size before you export.

How bursts and keepers are picked is explained in [How culling works](../wiki/How-culling-works.md).
