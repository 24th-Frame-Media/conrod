# How culling works

[Home](Home.md) · Previous: [Albums and scanning](Albums-and-scanning.md) · Next: [Identify](Identify.md)

Conrod suggests, orders and annotates frames. You can override any of it. Composition and moments never demote a sharp frame.

## Sharpness is measured, not guessed

The main sharpness check measures edge detail on the subject itself. It needs no model download, so it works with the reading models off.

- The subject is measured at full size, so a soft car and a sharp car at the same distance are told apart.
- A held pan reads as a sharp subject over a streaked background, not as a blurred frame.
- **Blur strictness** is per album: Lenient, Moderate, Strict or Critical. By default each shoot type brings its own level.
- A frame that misses the album's bar gets a reason you can read in Review.

## The main subject

The camera's own focus area helps Conrod decide what you pointed at.

1. If the focus area sits inside a vehicle, that vehicle is the **main subject**.
2. If the focus area sits on no vehicle, the focus area is the subject and every detection becomes background.
3. If there is no usable focus data, the **sharpest vehicle** is the main subject, with ties going to the larger box.

Every other car in the frame is a background car. It is dimmed in Review. It is never rated, picked or read, so a sharp parked car behind the subject cannot become the keeper.

Focus areas are read from Canon, Sony, Fujifilm, Panasonic, Olympus and OM System RAW files, where the camera wrote one. Conrod does not read them from Nikon, Pentax or Samsung files. A photo focused by hand has none. With no focus data, the sharpest car rule above applies.

## The empty track

A burst often starts or ends with a photo the car has already left. Conrod compares it with other photos of the same view taken about the same time. When those show a car and this one does not, the photo is of the empty track.

Such a photo gets one star at most and is never the pick. Review says why. Stars you give it yourself count as always. This is done only on shoots where vehicles drive past. A photo of a view nobody drove through is judged like any other.

## Composition ranks, never culls

Composition measures subject placement, edge cuts, balance and background clutter. These values only help order frames within a burst. They never lower a sharp frame's rating and never cull it.

Composition labels are measured at the end of an import. An album made before labels were measured gets them when you open it in Review. The labels show beside the photo in Review.

## Bursts and stacks

A burst contains frames from one camera taken close together in time. The **burst gap** defaults to 1.5 seconds per album.

- **Sensitivity** decides how readily one time burst is split into moments: Off, Gentle, Normal or Eager. Normal is the usual choice.
- A **pause** of 0.8 seconds starts a new moment too, when the picture also changed. Set it to 0 to turn pause cuts off.
- **Keep pans together** keeps a pan as one burst however far the car travels.
- **Join look-alike bursts** joins neighbouring bursts that look like the same subject a few seconds apart.
- **Group photos into bursts** off gives every photo its own stack and suggests no keeper.

The suggested keeper is the sharpest frame that clears the blur bar and the pick line. The pick line is 3 stars unless you change it in Settings. Moments and framing only break ties among such frames. A hand pick you make replaces the suggestion for that burst.

## Moments

A moment is what makes a keeper at that kind of shoot: tyre smoke at a burnout comp, a car airborne on a rally stage, a chequered flag at the finish. Each shoot type has its own short list.

Two switches per album:

- **Spot moments**: ask for the tags and show them.
- **Let moments lift ranking**: allow a sure moment to break ties.

**Moment confidence** defaults to 0.85. A moment at or above it is sure and may lift a frame. Below it, down to 0.5, it shows as **Maybe** and changes no ranking.

Moments that take two vehicles, such as close racing, an overtake or a tandem drift, count only when Conrod found at least two vehicles in the photo.

A moment can break ties inside the same sharpness band, and give a burst's peak frame the tie-break. It cannot rescue an unsharp or culled frame, demote a sharp frame, or change anything with ranking off.

### Who judges moments

The moment judge on this PC, Conrod Decider, was made for this. It answers yes or no for each tag on the list, and says how sure it is. It still gets some wrong: tyre smoke is [sometimes found where there is none](https://github.com/24th-Frame-Media/conrod/issues/17). You can also judge moments with OpenCode credits or OpenRouter in **Settings > AI models**.

If no moment judge answers, the reading model is asked instead. It reads vehicles, not moments, so most frames come back with none. Any action it did name is kept as an unverified moment. Review tells these apart: *Moments were judged; none were found* is not the same as *Moments have not been judged for this photo*.

A missing key, a timeout or a broken reply leaves the frame unjudged. Nothing is demoted, and the scan does not wait.

## Your decisions win

A hand star, pick or reject is yours. Running a step again and regrouping never lower a hand star, and a hand pick always beats the suggestion. A rejected frame stays rejected until you clear it. Taking a photo reject back also takes the reject off its cars, except a car Conrod set aside for its own reason, such as blur, which stays set aside.

## Look through the rejects

Culling is stricter with sideways motion blur since beta 4, but it still makes mistakes. It can reject a good photo, and a blurred one can still get 3 stars or more. Albums scanned before keep their stars until you press **Scan again** (see [Doing it again](Albums-and-scanning.md#doing-it-again)). Look through the rejects before you delete anything. A rejected photo is only marked. Conrod never deletes your photos for you.
