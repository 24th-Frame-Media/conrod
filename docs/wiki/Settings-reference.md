# Settings reference

[Home](Home.md) · Previous: [Lightroom integration](Lightroom-integration.md) · Next: [Recommended setups](Recommended-setups.md)

Settings opens from the foot of the sidebar. It has seven tabs: **General**, **Culling**, **AI models**, **Files and metadata**, **External**, **Advanced** and **About Conrod**. **Find a setting…** above them searches all of them at once.

A change waits until you press **Save changes**. **Discard** puts back what was saved. A setting marked **per album** can have another value in an album. See [Per-album settings](Settings-reference.md#per-album-settings).

## General

**Display**

- **Theme**: Charcoal, Grey or Light. The button in the title bar switches between Charcoal and Light.
- **Window buttons**: Automatic follows your system. Windows, KDE and Mac choose a style.
- **Colour-manage previews**: shows photos in your monitor's own colours. Turn it off only if previews look wrong.
- **Language**: Automatic follows the language of the computer. It appears here when this build has more than one language.

**New albums**

- **Default shoot type**: what the import sheet starts on. Per album.

**Desktop**

- **Keep running in the tray when closed**: only where the desktop shows a tray icon. On by default.

## Culling

**Keep or reject**

Rejected photos are only marked. No file is ever deleted.

- **Blur strictness**: how much softness a photo may have. **By shoot type** lets each type use its own level. Critical, Strict, Moderate or Lenient uses one level for all. Per album.
- **Burst gap**: photos taken closer together than this form one burst. 1.5 seconds unless you change it. Per album.
- **Reject blurred photos**: photos with nothing in focus. On by default.
- **Reject blown or crushed photos**: too bright or too dark for even a RAW file to recover. Night, stage and high-key shoots are exempt. On by default.
- **Reject below**: a subject with fewer stars than this is rejected. 3 stars unless you change it. 0 rejects none.
- **Suggest picks from**: a burst's best photo is only suggested as the pick with this many stars. 3 stars unless you change it. 0 allows any.

**Colour labels**

The label each photo gets, here and in its file. **None** leaves the label alone.

- **Keepers**: Blue by default.
- **4 to 5 stars**: Green by default.
- **3 stars**: Yellow by default.
- **1 to 2 stars and rejected**: Red by default.

**Detection tuning** (folded)

Scores and fractions for rare cases: **Sharp at**, **Blurred below**, **Detection confidence**, **Smallest subject** and **Vehicles per photo**. Blur strictness covers everyday use.

## AI models

**On this PC** holds the two models that come with Conrod. They are free, and your photos never leave this computer.

- **Conrod Spotter** says what each subject is: make, model, colour, team, plate and race number.
- **Conrod Decider** says what is happening: dust, tyre smoke, airborne, contact and other moments.
- **Model size**: Automatic uses Best quality when it fits your graphics card, and Smaller and faster when it does not. The other two choices pick one size for both models.
- **Check now** and **Check daily** look for newer model files. Nothing about you or your photos is sent. Check daily is on by default.

**External Inference** holds online services and other computers: OpenCode, OpenRouter, a local Ollama server, Gemini, Anthropic or OpenAI. Each service has a switch, and can be tested, edited and removed. Online services charge per photo. See [AI models in Conrod](../user/ai-models.md) for set-up, prices and privacy.

**Photo helpers** lists what Conrod finds, checks and reads: cars, bikes and trucks; number plates; race numbers; other text; action; and subjects. Each helper shows the model it uses. Switch one off to skip it. **Reads subjects** is the switch for asking a reading model what the subject is. **Thinking** lets a model reason before it answers. It is off by default.

**Read race numbers** offers **Roundel (race numbers)** or **PP-OCR (older)**. Roundel needs its own models, fetched with the other models. Roundel leaves a number blank when not sure enough: **Roundel confidence** sets how sure, and higher is stricter. With an entry list, it chooses only listed numbers.

**Known vehicles and names**

- **Use known vehicles**: fills blanks from cars you have met before.
- **Known vehicles**: opens the table of plates and cars. Click a field to edit it. Tick rows to merge or remove them.
- **Tidy make and model names**: the same car is written the same way everywhere.
- **Entry list**: a CSV or JSON file with number, team, drivers, make, model and sponsors. Team and drivers are then filled in from the car number.
- **Skip the vision model for listed numbers**: with an entry list, a confident number that names one entry fills car, team and drivers from the list without asking the vision model. Turn it off here.

**Compare models** opens the **Model benchmark**. Say what is on a few of your photos and see which reading model gets the most right. Online models charge for each photo they are asked about.

**Moment confidence** (folded) is how sure a moment must be before it is shown as sure or can make a photo a stronger pick. 0.85 unless you change it. Per album.

**Vision limits** (folded) are the timeout, the retries and the longest image edge. They are only worth changing when a service is slow or turns away large photos.

## Files and metadata

**What Conrod writes** for other photo programs to read:

- **Write the files after each scan**: brings the files up to date as soon as an album is scanned. On by default. Off leaves it to **Export** in Review.
- **Write star rating**, **Write colour label**, **Write caption** and **Write plate as a keyword**: each can be left out. A file has no place for a pick, so a pick becomes a keyword and the colour label chosen for it under Culling.
- **Write sidecars next to RAW files**: on by default. Canon RAW files then stay as they are, with an XMP file beside them. JPEGs carry the writing inside. Only with this off does Conrod write into the Canon RAW file itself.
- **Keyword prefix** goes in front of every keyword Conrod writes.

**Overwrite existing metadata** (folded) decides, for stars, colour labels and captions, whether Conrod may replace what you set in another program. Off keeps it, and is the default for all three. What Conrod wrote itself it always brings up to date.

## External

**Greycard**, the RAW editor, reads Conrod's stars, colour labels, keywords and picks from the same files. This card says what of it is on this computer. **Open in Greycard** then opens an album from its menu in the Library or from **Shoot** in Review, and a photo from beside it in Review.

- **Keep the Greycard library up to date**: when Conrod has written to an album's files, Greycard reads those folders again. Off unless you turn it on.

**Other photo programs** (folded) holds **I use Lightroom Classic**, for a Lightroom on another computer. On a computer with Lightroom Classic, this tab also shows the **Conrod in Lightroom** card, with **Install in Lightroom** and **Remove from Lightroom**. See [Lightroom integration](Lightroom-integration.md).

**Presets** holds **Photo presets** and a **Presets…** button. It opens the Presets window, where you look through presets, bring your own in, take imported ones out, and apply one to an album's photos with Greycard, Lightroom or darktable. Greycard can also use Lightroom presets. Greycard converts them, so the look can differ from Lightroom. See [hand-over](../guide/hand-over.md#presets).

## Advanced

- **Reading order**: which of OCR, Spotting moments and Vision goes first. The usual order is OCR, then Spotting moments, then Vision. Untick a step to leave it out. **Usual order** puts the steps back in the order they start with. **Run the steps at the same time** is off by default.
- **Maintenance**: **Check setup** lists what Conrod needs, and **Install what is missing** downloads it. **Clear unused cache** and **Clear previews** free the space of saved pictures. **Reset library…** removes albums, detections and ratings from Conrod. Your RAW and JPEG files are never touched.
- **Developer**: use another model file or prompt in place of the built-in ones. Each field has a **Reset to default** button. An empty field uses the built-in one.

## About Conrod

The version, **Check for updates**, **What's new**, release notes, what the library holds and where it is stored, albums with their own settings, and **Set up Conrod again**, which asks what you shoot and tunes the defaults to it.

**Get updates from** offers **Stable releases** and **Beta releases**. Beta versions come sooner and may have faults. Choose Stable releases if you want only finished versions. A Flatpak install does not show this choice. Flatpak updates it instead.

## Per-album settings

Open an album in Review and choose **Shoot > Shoot type and settings…**. An album can have its own shoot type, workflow, identify choice, blur strictness, reject line, moment confidence, and its own choice of what is read. The sheet groups these under **Reading and moments** and **Bursts**.

- Changing the shoot type, the reject line or how bursts are grouped rates or groups the album again. Conrod shows the progress and returns to Review.
- Changing what is read applies to the next run. **Read the new ones** in the status menu starts one.
- An album keeps the values it was imported with. Changing a default later does not move it.
- About Conrod lists how many albums differ from the defaults.

## Where settings live

`~/.conrod/settings.json` on Linux, and `%USERPROFILE%\.conrod\settings.json` on Windows, with the library files beside it. API keys are stored there **without encryption**. Use a provider key with a credit limit, and delete the key on the provider's site if you share the computer or the file.
