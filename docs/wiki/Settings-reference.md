# Settings reference

**December 2026**

[Home](Home) · Previous: [Lightroom integration](Lightroom-integration) · Next: [Recommended setups](Recommended-setups)

Settings opens from the foot of the sidebar. It has seven tabs: **General**, **Culling**, **AI models**, **Files and metadata**, **External**, **Advanced** and **About Conrod**. **Find a setting…** above them searches all of them at once.

A change waits until you press **Save changes**. **Discard** puts back what was saved. A setting marked **per album** can have another value in an album (see [Per-album settings](#per-album-settings)).

## General

- **Theme**: Charcoal, Grey or Light. The button in the title bar switches between Charcoal and Light.
- **Window buttons**: Automatic follows your system. Windows, KDE and macOS choose a style.
- **Colour-manage previews**: shows photos in your monitor's own colours. Turn it off only if previews look wrong.
- **Language**: Automatic follows the language of the computer.
- **Default shoot type**: what the import sheet starts on. Per album.
- **Keep running in the tray when closed**: only where the desktop shows a tray icon.

## Culling

**Keep or reject**

Rejected photos are only marked. No file is ever deleted.

- **Blur strictness**: how much softness a photo may have. **By shoot type** lets each type use its own level. Critical, Strict, Moderate or Lenient uses one level for all of them. Per album.
- **Burst gap**: photos taken closer together than this form one burst. 1.5 s unless you change it. Per album.
- **Reject blurred photos**: photos with nothing in focus.
- **Reject blown or crushed photos**: too bright or too dark for even a raw file to recover. Night, stage and high-key shoots are exempt.
- **Reject below**: a subject with fewer stars than this is rejected. 0 rejects none.
- **Suggest picks from**: a burst's best photo is only suggested as the pick with this many stars. 0 allows any.

**Colour labels**

The label each photo gets, here and in Lightroom: for keepers, for 4–5 stars, for 3 stars, and for 1–2 stars and rejected photos. **None** leaves the label alone.

**Detection tuning** (folded)

Scores and fractions for rare cases: **Sharp at**, **Blurred below**, **Detection confidence**, **Smallest subject** and **Vehicles per photo**. Blur strictness covers everyday use.

## AI models

**On this PC** holds the two models that come with Conrod. They are free, and your photos never leave the computer.

- **Spotter** says what each subject is: make, model, colour and team.
- **Decider** says what is happening: dust, tyre smoke, airborne, contact and other moments.
- **Model size**: Automatic picks what fits your graphics card. Best quality and Smaller and faster choose for you.
- **Check now** and **Check daily** look for newer model files on huggingface.co. Nothing about you or your photos is sent.

**Photos at a time** is how many photos each step reads at once while both models run on this PC. The Identify page shows the same card.

**External Inference** holds online services and other computers: OpenCode, OpenRouter, a local Ollama server, Gemini, Anthropic or OpenAI. Each service has a switch, and can be tested, edited and removed. Online services charge per photo. See [AI models in Conrod](../user/ai-models.md) for set-up, prices and privacy.

**Photo helpers** lists what Conrod finds and reads, and the model behind each: cars and people, plates, race numbers, subjects and moments. Switch one off to skip it.

**Known vehicles and names**

- **Use known vehicles**: fills blanks from cars you have met before.
- **Known vehicles**: opens the table of plates and cars. Click a field to edit it. Tick rows to merge or remove them. A removed vehicle can be brought back from the note that says so.
- **Tidy make and model names**: the same car is written the same way everywhere.
- **Entry list**: a CSV or JSON file with number, team, drivers, make, model and sponsors. Team and drivers are then filled in from the car number.

**Compare models** opens the **Model benchmark**. Say what is on a few of your photos and see which vision model gets the most right. Online models charge for each photo they are asked about.

**Moment confidence** (folded) is how sure a moment must be before it is shown as sure or can make a photo a stronger pick. 0.85 unless you change it. Per album.

**Vision limits** (folded) are the timeout, the retries and the longest image edge. They are only worth changing when a service is slow or turns away large photos.

## Files and metadata

**What Conrod writes** for other photo programs to read:

- **Write the files after each scan**: brings the files up to date as soon as an album is scanned. Off leaves it to **Export** in Review.
- **Star rating**, **Colour label**, **Caption** and **Plate as a keyword**: each can be left out. A file has no place for a pick, so a pick becomes a keyword and the colour label chosen for it under Culling.
- **Keyword prefix** goes in front of every keyword Conrod writes.

RAW files stay as they are: they get an XMP file beside them. JPEGs carry it inside. Only with **Write sidecars next to RAW files** off does Conrod write into the RAW file itself.

**Overwrite existing metadata** (folded) decides, for stars, colour labels and captions, whether Conrod may replace what you set in another program. Off keeps it. What Conrod wrote itself it always brings up to date.

## External

**Greycard**, the RAW editor, reads Conrod's stars, colour labels, keywords and picks from the same files. Conrod finds it by itself and says here what of it is on this computer. **Open in Greycard** then opens an album from its menu in the Library or from **Shoot** in Review, and a photo from the panel beside it.

- **Keep the Greycard library up to date**: when Conrod has written to an album's files, Greycard reads those folders again.

**Lightroom Classic** has its card where it is installed, with the optional plug-in that applies flags and labels in the catalog. The button installs, updates or removes it. On a computer without Lightroom, **I use Lightroom Classic** is folded away under **Other photo programs**, for one on another computer. See [Lightroom integration](Lightroom-integration).

## Advanced

- **Reading order**: which of OCR, Spotting moments and Vision goes first. Untick a step to leave it out. **Run the steps at the same time** is quicker when the computer can hold every model at once.
- **Maintenance**: **Check setup** lists what Conrod needs, and **Install what is missing** downloads it. **Clear unused cache** and **Clear previews** free the space of saved pictures. **Reset library…** removes albums, detections and ratings from Conrod. Your RAW and JPEG files are never touched.
- **Developer**: use another model file or prompt in place of the built-in ones.

## About Conrod

The version, **Check for updates**, **What's new**, what the library holds and where it is stored, and **Set up Conrod again**, which asks what you shoot and tunes the defaults to it.

## Per-album settings

Open an album in Review and choose **Shoot → Shoot type and settings…**. An album can have its own shoot type, blur strictness, burst gap, moment confidence, and its own choice of what is read.

- Changing what counts as a burst, the shoot type or the reject line groups or rates the album again. Conrod shows the progress and returns to Review.
- Changing what is read applies to the next run. **Review → status → Read the new ones** starts one.
- An album keeps the values it was imported with. Changing a default later does not move it.
- About Conrod lists how many albums differ from the defaults.

## Where settings live

`~/.conrod/settings.json` (on Windows `%USERPROFILE%\.conrod\settings.json`), with the library database beside it. API keys are stored there **without encryption**. Use a provider key with a credit limit, and delete the key on the provider's site if you share the computer or the file.
