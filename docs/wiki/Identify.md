# Identify

**November 2026**

[Home](Home) · Previous: [How culling works](How-culling-works) · Next: [Lightroom integration](Lightroom-integration)

Identify reads the subjects found during culling. It runs after a scan, from Review, or on its own for an album scanned with **Cull only**.

## What it reads

- **Race numbers** — from the car's panels, with a check against your entry list.
- **Number plates** — found and read by dedicated plate models.
- **Make, model, colour, team** — from the vision model.
- **Sponsors and livery** — as visible text, split into sponsors and team.
- **Names** — from faces, on portrait, event, court sport, and wedding types.
- **Jersey numbers** — on field and court sports, read from person boxes by the players lane.

On a motorsport type the car is the subject. On a people type the person is. On aviation the registration, type, and operator ride the plate, make/model, and livery lanes.

## Vision on and off

If a vision model runs, it reads the crops. If vision is off, Conrod still finds cars, measures sharpness, groups bursts, suggests keepers, and reads plates and race numbers with OCR. Make, model, colour, and team stay empty, and numbers are marked as read by OCR only.

While an album is read, its **Scan** page shows the steps that name subjects, what they find and how long is left. Review stays open meanwhile: its main button, **Show progress**, leads there. A step that is off says why when you open it:

- it is switched off for this album,
- it is switched off in Settings,
- no model is switched on that could name the subjects,
- or this type of shoot does without it.

The album can follow the global switch or set its own. An album's own choice wins.

## Vision services

Add one or more servers in **Settings > AI models**:

- **Ollama** on this PC or another machine on the network. For local reading, Conrod recommends `qwen3-vl:8b-instruct-q4_K_M`: the best free score in our 22 November 2026 test, with every door number right. The older `qwen2.5vl:7b` still works well on small GPUs.
- **OpenRouter** with an API key. **Test key** checks the key without spending a model call.
- **OpenCode Go** with a subscription key.

Enable several servers if you want. **Load balancing** chooses least busy, round robin, or random. Open **Naming subjects** on the Scan page to see the model that answers.

A built-in vision model is planned, not shipped. See [Recommended setups](Recommended-setups) and [AI models in Conrod](../user/ai-models.md).

## OCR's role

Whole-crop OCR is the weakest number reader and can mistake sponsor text for a number:

- If the vision model ran, the shoot is not a race shoot, and OCR disagrees with the model, the OCR number is discarded.
- If you have an entry list, an OCR number that is not on the list is treated as livery or sponsor text, not a number.
- With vision off, OCR is the only number reader; its read is kept and clearly marked as OCR only.

The plate reader is separate from race numbers and keeps working either way.

## Race numbers and the tiebreak

A car can show several numbers: door, nose, windscreen. Conrod reconciles them:

1. An **entry-list** number the vision model read is trusted on its own.
2. An OCR number the list does not contain is rejected.
3. If the model's number and OCR agree, confidence rises, but never above the model's own ceiling.
4. A unique **driver name** on the car can correct the number: car 2's nose board saying 1 loses to "Wood" and "Evans" on the windscreen. A team alone proves nothing, because a team runs two cars.
5. Across a burst, the number read most often on the most prominent panels settles a tie. This keeps one car's identity consistent through the pass.

The identify feed records the model and OCR reads, entry-list matches, and merged result.

## Scopes

- **Keepers (suggested)** — the default. Reads the frame you picked by hand, or, when a burst has no hand pick, the engine's suggested keeper. A hand star alone is not a keeper.
- **Everything** — every unreviewed, non-bystander subject, culled or not. Use it when you want metadata on frames you did not keep.

Scope is an album setting; a run can override it.

## Reading the new ones

After a second import, a new look for cars, or **Skip**, some subjects may be unread. **Read the new ones**, in the menu of the status button in Review's bar, reads just those; a full identify reads every subject of the album's scope again.

## Skipping it

**Skip**, in the same menu, marks every unread subject as read without asking a model. It deletes nothing. Subjects found later are unread again, and **Read the new ones** reads them.

## Watching a run

A run is shown on the album's [Scan page](Albums-and-scanning#the-scan-page), in its last steps: the numbers and plates as they are read, what was seen happening in a photo, and each car with its close-up as it is named.

## Reset

- **Reset identifications** removes identification results and keeps detections and hand work.
- **Reset detections** removes detections and crops and returns frames to pending.
- **Reset album** returns one album to just after import, keeping photographs, XMP sidecars, settings, the registry, and training labels.
