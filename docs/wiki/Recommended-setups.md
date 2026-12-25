# Recommended setups

[Home](Home.md) · Previous: [Settings reference](Settings-reference.md) · Next: [Troubleshooting](Troubleshooting.md)

For keys, prices and limits, see [AI models in Conrod](../user/ai-models.md). Check prices on the provider's page before you add money.

## Everything on this PC

Use the built-in reader, **Conrod Spotter**, in **Settings > AI models** under **On this PC**. It reads make, model, colour, team, plates and race numbers, and your photos never leave the computer. Detection, sharpness, bursts and plates run on this PC either way.

Turn on **Conrod Decider** beside it when your graphics card can hold it. The setup questions and the **Model size** choice (**Automatic**, **Best quality**, **Smaller and faster**) pick a size that fits. On a card that cannot hold both models at once, Conrod finishes one job before loading the other, and tells you what it chose.

If neither built-in model fits, leave them off. Sharpness, bursts, suggested keepers, plates and race numbers still run.

## Cloud reading

For a laptop or a computer with a small graphics card, add a cloud reading service in **Settings > AI models**, under **External Inference**. OpenCode credits and OpenRouter are the usual first choices. Use the service's **Test** button before a big run.

Leave the built-in models off if you do not want their downloads. Moments can still be judged with OpenCode credits. Without a moment judge, the reading model's own action tags show as unverified, and nothing is demoted.

Use OpenCode **credits**, not the Go coding subscription. Conrod charges your credit balance for reading and moment checks.

Without a graphics card, detection runs on the processor. Conrod tells you at start-up. With no card and no key, plates and race numbers are still read, but make and model stay empty.

## Mixed

Put the picture reading in the cloud and leave the graphics card for detection and the moment judge. Or keep the built-in reader on this PC and judge moments in the cloud. Either way, one model at a time is on the card.

Check a new model's first readings on a few race photos before you use it for a whole weekend.

## Privacy

- Your photo files never leave the PC.
- A cloud reading service gets a cropped picture of one subject at a time, plus a short instruction. It never gets the whole RAW file.
- The built-in models run on this PC. Moment checks in the cloud get a small copy of the photo and a crop of the subject, and only when you choose them.
- Keys are stored unencrypted in your settings file. Use a credit limit, or a workspace budget.

For weddings, children, or anything under a privacy agreement, keep reading on this PC or turn it off.

## What works with no reading model at all

Plates, race numbers read as text, sharpness, bursts, suggested keepers, hand rating, and stars, picks and colour labels written to your files. You lose make, model, colour, team and sure moments.
