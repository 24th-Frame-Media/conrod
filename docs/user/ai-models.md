<!-- Matches the Settings "AI models" page from branch wt/ai-models (e49623f). Re-check the menu names and the
     prices below after that branch is merged and before each release. Prices and limits checked 22 November 2026.
     Parts marked "(coming)" describe features designed in docs/plans/burst-pipeline.md (built-in vision model,
     vision model judging moments, the setup-wizard step, the OpenRouter key test in the vision server form). Remove the
     marks as each one ships. The OpenRouter decision model is no longer offered for photos (decided 2026-11-22). -->

# AI models in Conrod: what they do and how to set them up

Conrod uses several models to cull and label photos. Most run on your PC and need no setup. The larger **vision model**
can run in the cloud. The **on-device decision model** runs on your PC; OpenCode's pay-as-you-go credits can also provide JEV for moment checks.
(coming) The vision model can also do the decision model's job, so you do not need both.

You can turn off every model and still get sharpness checks, bursts, and suggested keepers. Models add vehicle detection,
number and plate reads, car identification, and moment spotting.

Prices and limits were checked on **22 November 2026**. Check the provider's page before adding money.

---

## 1. What each model does

**Settings > AI models** lists each model, where it runs, its status, and its switch.

| In Settings it is called | What it does for you | Where it runs | Needs |
|---|---|---|---|
| **Car & person detector (YOLO26)** | Finds the cars, bikes, trucks and people in every photo. Everything else starts from here: it decides what the "subject" is, and which car is the main one (the one your camera focused on). | Your PC, using the graphics card if it has one (any recent card), otherwise the processor (slower). | About 82 MB, installed automatically. Always on. |
| **Plate finder + plate reader** | Finds a number plate on the car and reads its letters and digits. | Your PC | About 12 MB, installed automatically. |
| **Number/text reader (OCR)** | Reads race numbers, signs and sponsor boards as text. It fills in a number only when the vision model did not see one. | Your PC | About 15 MB, installed automatically. |
| **Faces/eyes** | Finds faces and checks whether eyes are open, so a shut eye can lower a portrait's rating. It can also help suggest names. Nothing leaves your PC. | Your PC | About 43 MB, installed automatically. Turn on with **People**. |
| **Sharpness/quality** | Checks how sharp the subject is. The main sharpness check is a measurement of the picture itself and needs no download. The optional quality model scores a subject's technical quality and is used only to choose between two equally sharp frames. | Your PC | The optional model is a small extra download. Off by default. |
| **Vision model** | Looks at a cropped picture of a car and reads **make, model, colour, team and race number**. This is the model that "knows what a car is". It is the slowest part of a scan. | (coming) **Built into Conrod** ("This PC (built-in)"), no extra program needed. Or your PC through **Ollama** (a free program you install yourself). Or the cloud (OpenRouter, OpenCode credits, and others). | Built-in: about 5.2 GB of download and about 6 GB of free video memory (the graphics card's own memory). Ollama: about 6 GB of each. Cloud: a key. |
| **Decision model** | Answers yes/no questions about a photo: tyre smoke? a kiss? the peak of a jump? It helps choose between equally sharp frames. Optional. | On-device: your PC's graphics card. Cloud moments: JEV through OpenCode credits. | About 3 GB download and about 4.25 GB of free video memory for the on-device model (Conrod Decider). |

**The vision model can stand in for the decision model.** (coming) If the on-device model does not fit or you do not want
its download, the vision model can answer the same yes/no questions using the full photo and car crop in the car-reading
request. Its answers are less precise, so more show as "maybe". The setup wizard chooses based on your graphics card and
keys; you can change the choice later.

The "same car?" matcher also runs on your PC (about 23 MB) and groups the same car across bursts. An optional "taste"
ranker is available.

### What "vision off" means

If the vision model is **off** (or no server is set up or reachable), Conrod still finds cars, checks sharpness,
groups bursts and suggests keepers. It still reads **plates and race numbers** with the plate and text readers. It
does **not** read make, model, colour or team, and numbers are less certain: they are marked "Number read by OCR
only". Nothing is wrong; it just does less. The scan screen tells you when vision is off and why.

### How good are they?

In Conrod's motorsport tests, the local vision model read the race number correctly about
**83%** of the time and the exact model about **91%** of the time. At a car meet it was weaker: the make was right about
**73%** of the time and the model only about half the time. Always glance at what it reads before you rely on it.
The cloud models listed below are mostly **untested** by us; only one has been tried (see section 6).

---

## 2. What stays on your PC and what can go to the cloud

| | Stays on your PC | Can go to the cloud (only if you choose) |
|---|---|---|
| Your photo files (RAW, JPEG) | Always. Conrod never uploads whole files. | Never |
| Detector, plates, text reader, faces/eyes, sharpness, grouping | Always | Never |
| **Vision model** | If you pick "this PC" (built-in or Ollama) | A **cropped picture of one car** (up to about 1,500 pixels on its long side), plus a short instruction. At shoots where Conrod reads jersey numbers, the crop is of a **person**. (coming) If the cloud vision model also answers the yes/no moment questions, it gets a **small copy of the whole photo** (about 640 pixels wide) as well. |
| **On-device decision model** | Always. | Never |
| **JEV moment checks** | Never | Through OpenCode credits, if enabled. |
| Your key | Stored on your PC in Conrod's settings file, **not encrypted** | Sent to the company that owns it, to prove it is you |

If you shoot weddings, children, or anything with a privacy agreement, keep the vision model on your PC or turn it
off.

---

## 3. Which setup is right for you?

### (a) A good graphics card: everything on your PC

For a card with 12 GB of video memory or more. No usage fees; photos stay on the PC.

1. (coming) In Conrod, Settings, **AI models**, press **Download the built-in vision model** (about 5.2 GB). Nothing else
   to install. (Today: install **Ollama**, ollama.com, free, let it download `qwen3-vl:8b-instruct-q4_K_M`, and add it as
   your vision server, section 7.)
2. With a 16 GB card or more, also turn on **Use the decision model** and let it download (about 5.5 GB). With 12 to 16 GB
   you can skip it: the vision model answers the moment questions too (see section 1).

A local vision read takes about 9 seconds per car. The built-in model aims for 5 to 8 seconds, but has not been measured.
Large shoots take time; leave Conrod running.

### (b) A laptop or a weak graphics card: use the cloud

For under about 6 GB of video memory or no graphics card. Cloud reads are quick and cost cents.

Try OpenCode first: it may be the best value. Its **pay-as-you-go credit balance** covers vision reads and JEV moment checks (`jev-1.13` or `jev-1.13-free`) with one key, and you add money only when you need it. **Do not use the OpenCode Go coding subscription** for Conrod: Go is sold for coding assistants, and spending its allowance from a photo app breaks OpenCode's terms.

1. Set up **OpenRouter** (section 4) or **OpenCode credits** (section 5) as your vision server.
2. Leave the on-device **decision model** off if you do not want its download. You can select JEV through OpenCode credits for
   moment checks. The built-in Spotter reads vehicles, not moments, so a vision-only setup only shows the action tags the
   car reader names and reports every other frame as judged with no moment.

Detection will run on the processor if there is no graphics card, which is slower: Conrod tells you at start-up.
With no graphics card and no key, Conrod still reads plates and race numbers, but not make or model.

### (c) Mixed: a mid-range card (8 GB) with a cloud helper

For an 8 GB card, common in gaming laptops. The vision and decision models do not both fit on the card. If you have a key:

1. Vision model in the **cloud** (OpenRouter or OpenCode credits), so the card is free for the detector.
2. Decision model on your **graphics card**. Or skip it and let the
   cloud vision model answer the moment questions (a bit less precise, much faster).

With **no key**: use the built-in vision model (coming) and let it answer the moment questions too. It is the only big
model on the card, so everything fits. It is slow, a few hours for a very big shoot, which is the price of keeping every
photo on your PC.

Conrod chooses between these setups when a scan starts and tells you which it picked.

---

## 4. OpenRouter, step by step

OpenRouter is one account that can use many companies' models. You pay only for what you use.

### 4.1 Sign up

1. Go to **openrouter.ai** and press **Sign up** (Google, GitHub or email).

### 4.2 Add credits

1. Open the **Credits** page (openrouter.ai/settings/credits) and add money. Five or ten dollars lasts a long time
   (see the table in 4.4).
2. OpenRouter keeps a fee of **5.5% (at least $0.80)** when you buy credits.
3. Buying **$10 or more** of credits in total also raises the daily limit on **free** models (20 requests a minute, 50 a day below $10, 1,000 a day from $10). Paid models, like the ones below, have no such daily limit.

### 4.3 Make a key

A key is a long password that lets Conrod use your account.

1. Open **Keys** (openrouter.ai/settings/keys) and press **Create key**.
2. Name it "Conrod". **Set a credit limit** (for example $5) so a mistake can never cost more than that.
3. Copy the key now (it starts with `sk-or-`). OpenRouter shows it only once. Keep it private.

### 4.4 Pick a vision model

Open openrouter.ai/models and filter **Input: Image** so you only see models that can look at photos. Prices are per
million "tokens" (roughly, pieces of text and picture). The last three columns are the cost for **1,000 photos**.

How the cost is worked out. A **read** is one cropped car picture sent, and a short answer back (about 1,900 tokens in and
150 out). Today Conrod reads the **keeper** of each burst, about **160 reads per 1,000 photos**. (coming) The new burst
scan reads each car in a burst until two reads agree, at most three: about **300 reads per 1,000 photos**. (coming) If the
vision model also answers the yes/no moment questions for every sharp photo, that adds about **300 quick checks** (a small
copy of the whole photo plus the crop, about 1,100 tokens in and 60 out). Reading **everything** would be about 1,100 reads.

| Model (type this into Conrod) | Price per million, in / out | Today: keepers only | (coming) Per burst | (coming) Per burst + moment checks | Note |
|---|---|---|---|---|---|
| `z-ai/glm-5.3-flash` | $0.04 / $0.078 | about **1.4 cents** | about **2.6 cents** | about **4 cents** | Cheapest. Same family as the one model Conrod has tried in the cloud (section 6). A good first choice. |
| `google/gemini-2.5-flash-lite` | $0.10 / $0.40 | about 4 cents | about 7.5 cents | about 12 cents | Fast, well known. Untested by us. |
| `anthropic/claude-haiku-5.5` | $0.10 / $0.50 | about 4 cents | about 8 cents | about 12 cents | Untested by us. |
| `qwen/qwen3-vl-8b-instruct` | $0.25 / $0.75 | about 9 cents | about 18 cents | about 27 cents | Same family as the local model. Untested by us. |
| `google/gemini-3.1-flash-lite` | $0.25 / $1.50 | about 11 cents | about 21 cents | about 32 cents | Untested by us. |
| `qwen/qwen2.5-vl-72b-instruct` | $0.80 / $1.00 | about 27 cents | about 50 cents | about 78 cents | The bigger sibling of the older local model, and Conrod's suggested starting model in the list. About 20 times the cost of the cheapest. Untested by us. |

Real bills can be **two or three times higher**: some models turn one photo into many tokens, and some "think" out loud
before answering and charge for it. Watch the **Activity** page on openrouter.ai after your first scan. Prices are from
OpenRouter's public list on 22 November 2026, plus the 5.5% fee on the money you add.

### 4.5 The on-device decision model is not available through OpenRouter

The on-device **decision model** runs on your graphics card. OpenRouter's hosted decision model accepts text and JSON,
not images, so Conrod does not send photos to it. OpenCode credits support JEV for moment checks with the same key used for
vision reads.
### 4.6 Privacy

- OpenRouter says it does **not log your prompts or pictures** unless you turn on logging yourself (it offers a 1%
  discount for that: leave it off).
- It passes your request to a model company. OpenRouter says it avoids companies that train on your data unless you allow
  it in **openrouter.ai/settings/privacy**. Look at that page and the "zero data retention" option.
- Remember what is sent: car crops and, (coming) when the cloud vision model also answers moment questions, a small copy of the whole photo. See section 2.

### 4.7 Put it into Conrod

1. Open Conrod, **Settings**, then the **Identification** tab, then **AI models**.
2. In the **Vision model** row press **+ Add server**. For **Type** choose **OpenRouter**. Paste your key. For **Model** pick
   one from the list (press the refresh arrow if it is empty) or choose **Other** and type a model name from the table above.
3. (coming) Press **Test key**. It says "OpenRouter key works" and shows your key's name. This check **does not spend any
   credit**. (In the version that is out now, the **Test OpenRouter key** button sits in the **Decision model** row next to
   the **OpenRouter key** field: paste the key there, test it, then press **Use the decision model's OpenRouter key** in the
   vision form.)
4. Press **Add**, make sure **Use a vision model** is switched on, then press **Save changes**.
---

## 5. OpenCode credits (pay as you go)

### 5.1 What it is

OpenCode Console is a **pay-as-you-go** gateway: you add credit to your workspace and each request is charged to that
balance at the model's list price. There is no monthly allowance and no coding-assistant requirement. Conrod uses it for
vision reads and JEV moment checks.

**Do not use OpenCode Go (the $10/month coding subscription) for Conrod.** Go is sold for coding assistants and its
usage limits are meant for that traffic; spending them from a photo app breaks OpenCode's terms. Conrod never calls the
Go endpoint, so a Console key used here is charged to credits.

### 5.2 One key, no separate "credits key"

There is **no special credits key type**. A Console key starts `oc_sk_…` and the **endpoint** decides what it bills:

- `https://opencode.ai/inference/...` (the base Conrod uses) charges your **credit balance**. OpenCode's own cost report
  labels these requests `billing_source: "balance"`.
- `https://opencode.ai/inference/go/...` draws on the **Go subscription**. Conrod does not use it, and the Settings
  **Endpoint** field exists only for a proxy: leave it blank unless you run one.

The same key can therefore serve the vision model and JEV, because both go through the credits base.

### 5.3 How to get a key and add credit

1. Go to **opencode.ai/console** and sign in.
2. **Settings, Billing**: add a payment method and press **Add credits** ($10, $50, $100 or another amount). A
   processing fee of 4.6% + $0.31 is added on top; the full amount goes to your balance.
3. **Account, Personal API keys**: press **Add API key**, name it "Conrod", and copy the key. OpenCode shows it only once.
4. Optional: set a **budget** for the key or workspace so a mistake cannot cost more than that.

### 5.4 Which models can read photos, and what they cost

Prices are per **1 million tokens**, checked 22 November 2026 (Console pricing page). Pictures work with, among others:
**GLM-5.3-Flash**, **Qwen3.8 Flash**, **Claude Haiku 5.5**, **GPT-6 Luna** and **Gemini 4 Argon**.

Use **GLM-5.3-Flash** (`glm-5.3-flash`): $0.15 in / $0.50 out. It is the only one Conrod's team has tried; it read a test
car's number correctly. At our assumed 1,900 tokens in and 150 out per read it is about **0.04 cents per read**, or
**about 6 cents per 1,000 photos** for keepers only (about 160 reads). Reading every car in a burst is about 12 cents.
**Do not use DeepSeek V4.1 Flash for cars:** in our test it kept thinking and never gave an answer.

For moment checks, use JEV: `jev-1.13` costs **$0.042 per million input tokens**, output free; `jev-1.13-free` is free
for a limited time. A check is about 1,100 tokens, so roughly **0.005 cents each**, and about **1.5 cents per 1,000
photos** if the vision model also answers moment questions. Real bills vary with image size and model behaviour; watch
**Activity** in the Console after the first scan.

### 5.5 Limits and privacy

- Requests fail with **402** when the balance is empty. The balance never goes negative. Auto-recharge can top it up.
- **Privacy:** Console models are hosted in the US and EU, and the providers keep zero data retention except where the
  Console pricing page says otherwise. **GLM-5.3-Flash is listed at 0 days**, so it does not train on or keep your
  requests. JEV is a TypeSafe AI model on the same zero-retention terms.
- Conrod sends only a cropped car picture (and a short instruction) for a vision read, or a small copy of the frame plus
  the crop for a JEV check. Whole files never leave your PC.

### 5.6 Put it into Conrod

1. **Settings**, **Identification** tab, **AI models**, **Vision model** row, **+ Add server**.
2. For **Type** choose **OpenCode (pay-as-you-go credits)**. Paste the key. Do not paste a Go subscription key you also
   use for coding.
3. For **Model**, press the refresh arrow: if a list of models appears, your key works. Pick **GLM-5.3-Flash**.
4. Press **Add**, make sure **Use a vision model** is on, and press **Save changes**.
5. For moments, choose **OpenCode (JEV)** under **Where it runs**. Leave the OpenCode key blank there to reuse the vision
   server's key, or paste the same key.

The key test loads OpenCode's model list and spends no model credit.

---

## 6. What has been tried

- **Local, on your own graphics card:** `qwen3-vl:8b-instruct-q4_K_M` through Ollama is Conrod's recommendation. In our
  22 November 2026 test it got 2 of 3 cars and all 3 door numbers right and found 11 of 16 sponsors: the best free score,
  ahead of every cloud model on accuracy, at about 9 seconds per car and no cost. The older `qwen2.5vl:7b` is still fine on
  small GPUs, but it got only 1 of 3 cars right.
- **Built-in vision model:** (coming) a Qwen2.5-VL 7B model built into Conrod. It has not been measured yet: we
  expect 5 to 8 seconds per car and about 6 GB of video memory, and we will only make it the default once its readings match
  Ollama's.
- **Cloud:** only `glm-5.3-flash` through OpenCode credits has been tried, on one car. Everything else in the tables is a
  sensible guess from price and model family. If you try one, spot-check the first 20 readings.

---

## 7. Where everything is in Conrod

**Settings**, then the **Identification** tab, then **AI models**.

- Each model has a row with a plain description, **where it runs** ("This PC", "This PC's graphics card", "Cloud"),
  its state (**Ready**, **Downloading**, **Off**, **Not set up**), and a switch.
- **Vision model** row: (coming) **Download the built-in vision model**, and **+ Add server** for a local Ollama or a
  cloud provider. You can add more than one; Conrod shares the work between them. **Use a vision model** is the on/off switch.
  (coming) **Moments are judged by**: Automatic (the decision model if it fits, otherwise the vision model), Decision model,
  or Vision model.
- **Decision model** row: **Use the decision model** switch. The on-device
  model runs on your graphics card.
- (coming) The first-run **setup wizard** has an "AI helpers" step that picks sensible choices from your graphics card and
  any key you paste, and shows how long a 1,000-photo shoot should take. **Re-check my setup** in Settings runs it again.
- **Save changes** at the bottom saves everything.
- An album can follow this switch or set its own. When vision is off for an album, the scan screen says so ("vision model off for this album").

### Two sizes: Best quality or Smaller and faster

Conrod Spotter and Conrod Decider each come in two sizes. Both sizes are the same model, trained the same way; the
smaller one stores its numbers more compactly, so it needs less video memory and a smaller download.

| | Best quality | Smaller and faster |
|---|---|---|
| **Conrod Spotter** (reads cars and bikes) | needs about 3.5 GB of video memory, 2.7 GB download | needs about 2.8 GB of video memory, 1.9 GB download (1.1 GB if Best is already on this PC: the two share a file) |
| **Conrod Decider** (judges moments) | needs about 4.3 GB of video memory, 3.0 GB download | needs about 3.3 GB of video memory, 1.8 GB download |

- **Accuracy.** In our tests the smaller size read within about one point of the best one, and the smaller Decider
  judged moments just as well.
- **Speed.** The smaller Spotter is faster: about a fifth less time per car. The smaller Decider runs at the same speed
  as the best one.
- **Choosing.** In **Settings > AI models**, the **On this PC** card opens with one line saying what Conrod is doing
  now ("Using Spotter (best quality) to find cars · Decider not downloaded"). Under it, **Model size** has three
  choices: **Automatic**, **Best quality** or **Smaller and faster**. One choice applies to both models. Each model
  (**Spotter** finds the car, **Decider** makes the call) is one row: its switch, a status chip (**In use**, **Ready**,
  **Not downloaded** or **Downloading 42%**) and one button (**Download**, **Try again** or **Cancel**). The row's
  second line gives the size you chose: its download and the video memory it needs. A running download shows a bar,
  the percent and the speed, on the row and in the status line. The first-run setup wizard offers the same choice on
  its **This computer** screen and marks the one it recommends for your graphics card.
- **Automatic** (the default) downloads Best quality when your graphics card has room for it, and Smaller and faster
  when it does not. If neither fits, Conrod says so. When both sizes are on your PC it uses the one that fits, Best
  first. It never swaps a Best quality model you already have for the smaller one on its own.
- **Switching** to the other size uses it straight away when it is already on your PC, and shows **Download** on the
  row when it is not. Conrod keeps both sizes until you press the small **Remove ...** link under the row (it appears
  only when both sizes are on your PC), which frees the disk space of the size you are not using. Nothing is deleted
  when you change the choice.

### Keeping Conrod's own models up to date

Conrod Spotter (it reads cars and bikes) and Conrod Decider (it answers the moment questions) are Conrod's own models.
Sometimes a better build comes out: a fixed version under the same name, a new version (for example version 5), or
a smaller 4-bit build that needs less video memory.

- **When Conrod looks.** Once a day, in the background, a little while after Conrod starts. It never looks during a
  scan, and it never slows start-up. You can also press **Check now** at any time.
- **What is contacted.** Only **huggingface.co**, the site the models are downloaded from in the first place. Conrod
  asks for the list of files in the two model folders (`kapsikkum/conrod-spotter-2b` and `kapsikkum/conrod-decider-2b`)
  and nothing else: no account, no key, nothing about you, your PC or your photos. If the site cannot be reached,
  nothing happens; Conrod tries again later.
- **How Conrod knows a build is newer.** Each model file has a fingerprint (a checksum). Conrod compares the
  fingerprint of the file on your PC with the one on the site, and looks for a higher version number or another build
  of the model you have. The first check reads your existing model files once, in the background, to take their
  fingerprints; after that it remembers them.
- **What you see.** In **Settings > AI models**, on the **On this PC** card: a row such as "A newer Conrod Spotter is
  ready (2.7 GB)", one line on what changed, an **Update** button, and at the foot of the card one line with when
  Conrod last checked, **Check now** and the **Check daily** switch. A small blue dot appears beside **Settings** in the sidebar while a newer model waits. Another
  build of the same version is listed with a **Use this build** button but gets no dot. The Smaller and faster size is
  installed beside the Best one, never in its place, and once it is on your PC it is not offered again.
- **Installing.** **Update** downloads the new files next to the old ones. If the download stops, pressing it again
  carries on where it stopped. Conrod checks every file against its fingerprint before using it, and only then
  switches over. Until that moment, and whenever a download fails or is cancelled, the model you had keeps working.
  The old files are deleted after the switch, never while a scan is running. When it is done the card says "Updated to
  Conrod Spotter version 5." Your settings stay as they are.
- **When it has to wait.** An update does not start while a scan or a read is running, or while another download is
  going. The card tells you which, in plain words; press **Update** again when it is done.
- **Turning it off.** Switch off **Check daily** on the same card (it is also found by searching
  Settings for "update"). Nothing is checked in the background then. **Check now** still works when you want it.

---

## 8. If something goes wrong

| What you see | What it usually means | What to do |
|---|---|---|
| "Vision model: Not set up" | No server added, or the switch is off | Add a server (section 4.7 or 5.6) and switch **Use a vision model** on |
| "Ollama offline at http://localhost:11434" | The Ollama program is not running | Start Ollama (it sits in the system tray), then press the refresh arrow |
| "No auth", **401**, "key refused" | The key is wrong, has a space on the end, was deleted, or hit its credit limit | Copy it again; check the key on the provider's website |
| **402**, "insufficient credits" | No money left | Add credits (OpenRouter or the OpenCode Console) |
| **429**, "rate limit" | Too many requests too fast, or a free-model daily limit | Wait a few minutes. On OpenRouter, buy $10 of credits to raise the free limit. On OpenCode, check the key's budget |
| "does not support images" or empty answers | The model cannot look at pictures | Pick one from the tables above, or filter by **Input: Image** on openrouter.ai/models |
| **400**, "MissingSessionID" | A custom **Endpoint** points at OpenCode's Go base | Clear **Endpoint** so Conrod uses the credits base |
| Numbers say "Number read by OCR only" | Vision is off or failed for that car | Check the vision switch and server; the scan screen says why |
| "Not enough video memory: X free, needs Y" (decision model) | Another program (a game, a video, Ollama) is using the card, or the card is too small for both models | Close it, choose **Smaller and faster** (section 7), or leave the on-device model off. You can select JEV through OpenCode credits for moments. (coming) The vision model can answer moment questions too. The scan works without either |
| (coming) "Built-in vision model: not enough video memory" | The card has under about 6 GB free | Close other programs that use the graphics card, use a cloud vision server, or leave vision off |
| (coming) The built-in vision model download stops or fails | A dropped connection or full disk (it needs about 5.2 GB free) | Press download again: it carries on where it stopped and checks the file when done |
| "Could not reach Hugging Face to check for model updates" | No internet, or huggingface.co is down or blocked | Nothing to fix: your models keep working. Press **Check now** later |
| "Conrod is busy with a scan. Update the model when the scan is done." | An update never replaces a model in the middle of a scan or a read | Press **Update** again when the scan has finished |
| "No graphics card was found" | Detection runs on the processor | Fine, just slower. Cloud vision still works |
| Moments such as "tyre smoke" never appear | No moments model (Conrod Decider or JEV) is set up, or the moment threshold is not reached | Check the Moments row in AI models. The built-in Spotter reads vehicles, not moments, so a vision-only setup can only show its populated action tags; add a moments helper for reliable moments. With the built-in Decider on, the Spotter is not asked for moments. A frame the judge answered is shown as judged with no moment, which is different from one never judged |
| The bill is bigger than expected | A "thinking" model, a big model, or "read everything" | Check **Activity** on openrouter.ai; set a **credit limit** on the key; switch to `z-ai/glm-5.3-flash`; read keepers only |
| A scan is slow | Local vision is about 9 seconds per car | Use a cloud server for the vision model, or leave it running |

Your key is saved in Conrod's settings file on your PC without encryption. Use a key with a **credit limit** or a
workspace **budget**, and delete the key on the provider's website if you ever share the file or the PC.

---

## 9. Sources (checked 22 November 2026)

- OpenRouter model list and prices: openrouter.ai/api/v1/models (queried that day)
- OpenRouter credits, fees, privacy: openrouter.ai/docs/faq
- OpenRouter free-model and rate limits: openrouter.ai/docs/api/reference/limits
- Why the decision model is not offered through OpenRouter (images not yet supported): see the hosted decision model's page on openrouter.ai
- Built-in vision model files and sizes: huggingface.co/ggml-org/Qwen2.5-VL-7B-Instruct-GGUF (Apache-2.0)
- OpenCode Console plans, credits, fees and privacy: opencode.ai/docs/console/billing, opencode.ai/docs/console/models
- OpenCode credits vs Go: the Console inference base charges the balance (`billing_source: "balance"`); `/inference/go` draws the Go coding subscription: opencode.ai/docs/console/api/inference, opencode.ai/docs/console/go
- OpenCode model list and JEV endpoint (which accept pictures, prices): opencode.ai/inference/v1/models and opencode.ai/docs/console/models
- Conrod's own test numbers: the project's model notes (the 22 November 2026 benchmark, with qwen3-vl:8b as the winner and qwen2.5vl:7b rounds 1 and 2; GLM-5.3-Flash through OpenCode on 18 November 2026)
