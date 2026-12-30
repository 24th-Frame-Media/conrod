# Identify

[Home](Home.md) · Previous: [How culling works](How-culling-works.md) · Next: [Lightroom integration](Lightroom-integration.md)

Identify reads the subjects found during culling. It runs as part of a scan, on its own for an album scanned with **Cull only**, or from Review.

## What it reads

- **Race numbers**, from the car's panels, checked against your entry list when you have one. In the 2.0 beta the reader is Roundel (race numbers) unless you choose PP-OCR (older) in **Settings > AI models**.
- **Number plates**, found and read on this PC.
- **Make, model, colour and team**, from the reading model.
- **Sponsors and livery**, as visible text.
- **Names**, from faces, on types that read people.
- **Jersey numbers**, on field and court sports, read from the players.

On a motorsport type the car is the subject. On a people type the person is. On aviation Conrod reads the aircraft's registration, type and operator, shown where a car has its plate, make and model, and livery.

## Vision on and off

The built-in reader on this PC is **Conrod Spotter**, in **Settings > AI models** under **On this PC**. It reads make, model, colour, team and race numbers. You can switch it off, and add your own services beside it.

With vision off, Conrod still finds cars, measures sharpness, groups bursts, suggests keepers, and reads plates and race numbers. Make, model, colour and team stay empty. A race number read without the vision model is marked as read by text only, so you can see it has not been confirmed.

When vision is off, the reading screens say why, in plain words:

- the vision model is off for this album;
- the vision model is off in Settings;
- no vision service is set up;
- or this type of shoot does not ask the vision model.

An album can follow the global switch or set its own. The album's own choice wins.

## Reading services

In **Settings > AI models**, **External Inference** holds the services you add: OpenCode, OpenRouter, a local Ollama server, Gemini, Anthropic or OpenAI. Each service can be tested, edited and switched off. **Test** checks the key or address without reading a photo.

You can switch on more than one service. **How work is shared** chooses Least busy, Round robin or Random. Online services charge per photo. Set-up steps, prices and privacy are in [AI models in Conrod](../user/ai-models.md), and [Recommended setups](Recommended-setups.md) says which pattern fits which computer.

## Race numbers and the entry list

A car can show several numbers: door, nose and windscreen. When you give an album an entry list, a number on that list is trusted. Across a burst, the number read most often on the most prominent panels settles the car's number, so one car keeps one identity through the pass.

Roundel leaves a number blank when not sure enough. With an entry list, Roundel chooses only listed numbers. **Read race numbers** in **Settings > AI models** offers **Roundel (race numbers)** or **PP-OCR (older)**. Roundel needs its own models, fetched with the other models.

An entry list is a CSV or JSON file with number, team, drivers, make, model and sponsors. Conrod fills team and drivers in from the number it reads. Add it in the import sheet under **Advanced**, in **Settings > AI models**, or in an album's shoot settings.

In the 2.0 beta, when a confident number names one entry, that entry fills car, team and drivers without asking the vision model. Its note says the entry list filled it. Turn this off with **Skip the vision model for listed numbers** in **Settings > AI models**.

## Scopes

- **Keepers (suggested)**, the default: the keeper you picked by hand, or the suggested keeper of each burst.
- **Everything**: includes cars the cull rejected and rejects you marked before the run. It skips bystanders and subjects you already reviewed. If you reject a car or photo while Conrod is reading it, Conrod skips it.

Use Everything when you want keywords on frames you did not keep.

## Reading the new ones, and skipping

After a second import, some subjects may be unread. The status button in Review's bar offers **Read the new ones**, which reads just those. **Skip** reads nothing new, and what was read so far stays as it is.

If Conrod closed after reading a car's number but before naming it, **Read the new ones** picks up where it stopped. When you open the library, Conrod also checks once for cars beta 2 marked as read too soon. It leaves reviewed cars and hand edits alone.

Beta 2 saved the same mark when you skipped naming or switched vision off. If a finished album has only number readings, Conrod leaves it alone. To name those cars, turn vision on and run a full identify.

While an album is being read, its Scan page shows the steps that name subjects: **Reading numbers**, **Spotting moments** and **Naming subjects**, with what they find and how long is left. If an online service asks Conrod to slow down, the page says which service it waits for and when it tries again. **Stop** ends the wait. Review's main button reads **Show progress** and leads there.

## Reset

The resets live in Review's **Shoot** menu. See [Doing it again](Albums-and-scanning.md#doing-it-again).
