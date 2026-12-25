# AI models in Conrod: what they do and how to set them up

Conrod reads your photos in stages. Finding cars, measuring sharpness, grouping bursts and reading plates run on your PC. Two larger models can be switched on top of that:

- **Conrod Spotter**, built into Conrod, reads the subject: make, model, colour, team, plate and race number.
- **Conrod Decider**, also built into Conrod, judges moments: tyre smoke, airborne, contact, a jump at its peak.

You can add online services beside them, or turn every model off and keep sharpness, bursts and suggested keepers. Prices change often. Check the provider's page before you add money.

## 1. Where everything is

Open **Settings > AI models**. It has three cards, plus the known vehicles and compare sections below them.

**On this PC** holds Conrod's own two models. They are free, and your photos never leave this computer. Each model has a switch, a state (In use, Ready, Not downloaded or Downloading), and a button to download. **Model size** has three choices: **Automatic**, **Best quality** and **Smaller and faster**. One choice applies to both models. Automatic uses Best quality when it fits your graphics card, and Smaller and faster when it does not.

**External Inference** holds the services you add: OpenCode, OpenRouter, a local Ollama server, Gemini, Anthropic or OpenAI. Each service has a switch, and can be tested, edited and removed. Press **Add service** to add one. Online services charge per photo.

**Photo helpers** lists what Conrod finds, checks and reads, and the model behind each: cars, bikes and trucks; number plates; race numbers; other text; action; and subjects. Switch one off to skip it. Two switches matter most:

- **Reads subjects**: ask a reading model what the subject is. The built-in Spotter is one way to answer.
- **Thinking**: let the model reason before it answers. Slower, and sometimes dearer. Off by default.

Below the cards:

- **Known vehicles and names**: fill blanks from cars you have met before, tidy make and model names, and your entry list.
- **Compare models**: opens the Model benchmark, where you say what is on a few of your photos and see which reading model gets the most right.

An album can follow the global reading switch or set its own. The album's own choice wins. When vision is off for an album, the reading screens say why in plain words.

### Keeping Conrod's own models up to date

**Check daily** looks for a newer build of Conrod Spotter or Conrod Decider once a day, in the background. **Check now** does the same on demand. Only the model site is contacted. Nothing about you, your photos or your computer is sent.

When a newer build is ready, the On this PC card shows it with an **Update** button. The download carries on where it stopped if you press it again. Your old model keeps working until the new files are in place, and your settings stay as they are. Turn **Check daily** off to stop the background checks. **Check now** still works when you want it.

## 2. What stays on your PC

| | Stays on your PC | Can go to a cloud service, only if you choose |
|---|---|---|
| Your photo files (RAW, JPEG) | Always. Whole files are never uploaded. | Never |
| Finding cars, sharpness, bursts, plates, text reading | Always | Never |
| **Reading a subject** | Built-in Spotter, or your own Ollama server | A cropped picture of one subject at a time, plus a short instruction |
| **Judging moments** | Built-in Decider | OpenCode JEV, or OpenRouter, when you choose them |
| Your key | Stored in your settings file, **not encrypted** | Sent to the provider, to prove it is you |

If you shoot weddings, children, or anything under a privacy agreement, keep reading on this PC or turn it off.

## 3. Which setup is right for you?

See [Recommended setups](../wiki/Recommended-setups.md) in the wiki. In short:

- **Good graphics card**: built-in Spotter and Decider on this PC. Nothing leaves the computer, and nothing costs per photo.
- **Laptop or weak card**: read subjects in the cloud. Leave the built-in downloads off if you do not want them.
- **Mixed**: reading in the cloud, moment judging on this PC, or the other way round.

Detection runs on the processor if there is no graphics card. Conrod tells you at start-up.

## 4. OpenRouter, step by step

OpenRouter is one account that can use many companies' models. You pay only for what you use.

1. Go to **openrouter.ai** and sign up.
2. On the **Credits** page, add money. Five or ten dollars lasts a long time for keepers-only reading.
3. On the **Keys** page, press **Create key**. Name it "Conrod". Set a credit limit, for example $5, so a mistake can never cost more than that. Copy the key now. OpenRouter shows it only once.
4. On **openrouter.ai/models**, filter to models that take images, so you only see models that can look at photos. Check the current price there. Pick one, or pick a cheaper one to start.
5. In Conrod, open **Settings > AI models**, then **External Inference**, and press **Add service**. Choose **OpenRouter**, paste the key, and pick the model. Press **Test**. It checks the key without reading a photo. Then press **Add**.

OpenRouter says it does not log your prompts or pictures unless you turn logging on yourself. Leave it off, and look at its privacy settings page before a sensitive shoot.

## 5. OpenCode credits

OpenCode Console is pay as you go. You add credit to your workspace, and each request is charged to that balance. There is no monthly allowance to spend first.

**Use OpenCode credits, not the Go coding subscription.** Go is sold for coding assistants. Conrod charges your credit balance, and one key covers both reading subjects and JEV moment checks.

1. Go to **opencode.ai/console** and sign in.
2. In **Billing**, add a payment method and add credits.
3. In **Account**, open **Personal API keys**, press **Add API key**, name it "Conrod", and copy the key. OpenCode shows it only once. Set a budget for the key if you like.
4. In Conrod, open **Settings > AI models**, then **External Inference**, and press **Add service**. Choose **OpenCode**, paste the key, and pick a model that reads pictures. Press **Test**, then **Add**.

For moment checks, the same key covers JEV. In the service list, a moment service can reuse the key of an OpenCode reading service, so you do not need a second key.

Requests fail when the balance is empty. They never take the balance below zero.

## 6. Ollama on this PC

Ollama is a free program that runs reading models on your own PC (ollama.com). Install it, then download a model that can look at photos:

```sh
ollama pull qwen3-vl:8b-instruct-q4_K_M
```

In Conrod, open **Settings > AI models**, then **External Inference**, and press **Add service**. Choose **Local Ollama**. The address is usually left as it is. Pick the model, press **Test**, then **Add**. If Test cannot connect, start Ollama first. It sits in your system tray.

Your photos stay on your PC with Ollama. The model shares your graphics card with detection, so a big shoot takes time. Leave the scan running.

## 7. If something goes wrong

Most messages are covered in the wiki [Troubleshooting](../wiki/Troubleshooting.md) page. The ones about keys and credit:

| What you see | What to do |
|---|---|
| The key is refused | Copy it again. Check there is no trailing space, and that it still exists on the provider's site. |
| Credit is empty | Add credit on the provider's site, or switch the service off and use the built-in reader. |
| Too many requests | Wait a few minutes. On OpenRouter, adding credit raises the limit for free models. |
| The model cannot look at pictures | Pick a model that takes images. On OpenRouter, filter the model list by Input: Image. |
| Not enough video memory | Close other programs that use the graphics card, choose **Smaller and faster**, or leave that model off. Detection and sharpness still run. |
| Moments never appear | Check the moment switches in **Settings > AI models**. With no moment judge set up, the reading model only shows the action tags it named, marked unverified. |

Your key is saved in Conrod's settings file on your PC without encryption. Use a key with a credit limit or a workspace budget, and delete the key on the provider's website if you ever share the file or the PC.
