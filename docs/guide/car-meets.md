# Car meets and bike shows

This page is for a photographer shooting parked cars or bikes at a meet or show, with owners standing around them.

> **Little tested.** Meets have had far less testing than racing. Conrod was tested most on motorsport. Treat every read on a meet album as a suggestion to check.

![Car meet](../../website/assets/img/car-meet.webp)

*Photo: [Car meet Singapore](https://commons.wikimedia.org/wiki/File:Car_meet_Singapore.jpg), CC0.*

## Pick the meet type

1. Press **Import photos** (Ctrl+I) and choose the folder.
2. In the **Shoot type** picker, open the **Vehicles** group. Choose **Meet (Cars)** for a car meet, or **Meet (Bikes)** for a bike show.
3. Press **Change** to see what the type does. Switch anything for this album only.
4. Leave **Workflow** on **Identify + cull** if you want plates and make and model filled in.
5. Press the main button.

The picker choice is the album's majority. Each frame is then read with the type that matches the vehicle in it: a bike frame in a car meet album is read as **Meet (Bikes)**, and a car frame in a bike meet album is read as **Meet (Cars)**. A frame with no vehicle, or with a bicycle, keeps the type you picked.

## What it really does

- Looks for cars, bikes and people. Faces and eyes are on, because owners with their cars are part of the shot.
- Reads number plates, and make and model. It does not read race numbers, and it does not read sponsor livery. The built-in reader names the exact model only when a badge or model name can be read in the photo. A side view alone often leaves it blank, so include a shot of the badge.
- Judges blur at the **Moderate** level. Pans are not forgiven, because parked vehicles are the subject.
- Spots meet moments: owner with car, badge detail, engine bay, interior, wheel detail, night headlights and driver waving. Bike frames add bike detail, pit or paddock, crowd reaction and rider waving. A sure moment can break a tie between two sharp frames of the same car. It never rescues a soft frame.

## Go through one car at a time

There is no car counter. The way through a meet album, car by car, is by plate:

1. In Review, open the **Order** menu and choose **By number plate**. It appears when the album has plates read. Frames then stand in plate order.
2. Open the first car. Check its plate in the **Subjects** panel.
3. Type that plate into **Search photos** in Review's bar. Search matches plate text, race numbers, make and model, colour, team, driver names and file names. The view narrows to that car's photos.
4. Press **Space** to view each photo large. Star the keepers per car: a clean side view, the front, detail shots worth keeping.
5. Clear the search, and move to the next plate in the order.

This only groups cars whose plate was read. If a car's plate is blank, open one of its photos, read the plate yourself, type it into the plate field and press **Save (Enter)**. Then search for it. If the plate cannot be read from any photo, work that car by file name order instead.

If bursts split one parked car into odd stacks, set **Group** in Review's bar to **Individual photos**. Each photo then stands on its own, and no keeper is suggested.

## Finish

Press **Export** in Review. Stars, colour labels and keywords go into your files. Picks go in as a keyword and a colour label. See [Using Conrod with Greycard or Lightroom](hand-over.md).

> **Not in Conrod yet.** Counting different cars at a meet, with the same car counted once from its plate and look, is live-helper work ([issue 24](https://github.com/24th-Frame-Media/conrod/issues/24)). For now you have to count them yourself.

> **Presets.** Open **Apply a preset…** in Review's **Shoot** menu (or **Presets…** in **Settings > External**) and lay a preset over all suggested keepers, your hand picks, or the photos you have selected, with Greycard, Lightroom or darktable. Photos that already have an edit are skipped unless you tick the box. See [hand-over](hand-over.md#presets).
