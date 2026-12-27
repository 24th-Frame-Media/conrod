# Troubleshooting

[Home](Home.md) · Previous: [Recommended setups](Recommended-setups.md) · Next: [Roadmap](Roadmap.md)

## Start-up and scanning

| What you see | What it means | What to do |
|---|---|---|
| The start-up screen stops on **Checking models** | A model is downloading, or the connection dropped | Wait; it resumes. Check disk space. In **Settings > Advanced**, **Check setup** lists what is missing. |
| **Checking for unfinished scans**, then an album shows stopped | A close or crash left it half-scanned | Open the album and press **Resume**. Nothing already measured is lost. |
| An album says **Queued**, with its place in line | Another album is scanning first | Wait, or press **Remove from queue** to take it out of the line. |
| An album opens on the Scan page, not Review | It is scanning, paused or waiting, so it is locked | Press **View progress** to watch it. Review opens when the run finishes. |
| A step line stays at the top of the Scan page | That step stopped by itself | Read its line, fix the cause, then press **Resume**. |
| **No dedicated graphics card found** | Detection runs on the processor | Fine, just slower. Cloud reading still works. |
| **Setup needed**, or **Ready · photos not read** | A needed model is missing, or nothing is set up to read photos | Open the activity button at the top of the window, then **Settings > AI models**. |

## The scan stops with a plain reason

| What you see | What it means | What to do |
|---|---|---|
| **The disk is full** | Conrod ran out of room for its saved previews | Clear space, or clear the previews in **Settings > Advanced**, then press **Resume**. |
| **Conrod lost the folder** | The album folder or its drive is gone | Reconnect the drive, then press **Resume**. |
| **The network drive is offline** | Conrod cannot reach the folder over the network | Check the network drive, then press **Resume**. |
| **Conrod could not start reading** | A needed model could not be loaded | Check the downloads in **Settings > Advanced**, then press **Resume**. |
| Conrod closes or vanishes mid-scan, and memory is low | Other big programs are using the computer's memory | In beta 2, scans use fewer workers when memory is low. If Conrod closes, it says why and writes `conrod.log` in `.conrod`. Close other big programs, open Conrod again, and press **Resume**. Windows with DirectML still needs testing on the laptop. |

## Vision and identification

| What you see | What it means | What to do |
|---|---|---|
| **vision model off for this album** | This album switched vision off | Turn vision on for the album in its shoot settings, or clear its own choice. |
| **vision model off in Settings** | The global switch is off | Turn on the built-in reader or a service in **Settings > AI models**. |
| **no vision service set up** | Vision is on, but nothing can answer | Add a service under **External Inference**, or switch on the built-in reader. |
| **this type of shoot does not ask the vision model** | This shoot type has nothing to read that way | Normal. Plates and numbers may still run. |
| **Photo reading is not working**, with a reason | The reading service refused, is offline, or has no credit | Read the reason. Fix the key, address or credit, then press **Test** on the service. |
| **Nothing is set up to read photos** | No built-in reader and no service is switched on | Switch one on in **Settings > AI models**. |
| A key is refused, credit is empty, or requests are turned away | The provider refused the key, the balance is empty, or too many requests arrived at once | Copy the key again and check it on the provider's site. Add credit, or wait a few minutes and try again. |
| A number is marked as read by text only | The vision model has not confirmed it | Check the vision switch and service above. |
| A race number looks like a sponsor word | Text reading picked up livery writing | Add an entry list. With one, Roundel chooses only listed numbers. |

## Culling

| What you see | What it means | What to do |
|---|---|---|
| A sharp frame is not the keeper | Another frame in the burst is sharper, or you picked one | Choose your own pick; a hand pick wins. |
| A background car is dimmed | It is not the car under your focus area | Normal. It drives no rating, pick or reading. |
| No keeper in a burst | Every frame is below the blur bar or the pick line | Lower the blur strictness or the pick line for the album, or pick the best frame by hand. |
| Moments never appear | No moment judge is set up, or the moments are below the confidence line | Check the switches in **Settings > AI models**. A frame can be judged with no moment found. That is different from never judged. |
| **Not enough video memory** for a model | Another program is using the graphics card, or the card is too small for both models | Close the other program, choose **Smaller and faster** under **Model size**, or leave that model off. Nothing is demoted. |

## Lightroom and Greycard

| What you see | What it means | What to do |
|---|---|---|
| No Lightroom items anywhere | Lightroom Classic is not on this computer | Nothing to fix. If Lightroom is on another computer, tick **I use Lightroom Classic** in **Settings > External**. |
| No **Install plug-in** button | The plug-in card only shows where Lightroom Classic is found | Install it on the computer that has Lightroom Classic. |
| Lightroom shows nothing after an export | The files are written, but the catalog has not taken them yet | In Lightroom Classic, choose **Library > Plug-in Extras > Apply verdicts from Conrod**. Or import the photos again so it reads the files. |
| The plug-in menu does nothing | Lightroom was not restarted after installing | Restart Lightroom Classic. |
| **Import from Lightroom** finds nothing | No package is waiting, or the photos are in another catalog | Send the flags from Lightroom again, or read your catalog with the button on that sheet. |
| **Open in Greycard** is missing | Greycard's window is not on this computer | The files still carry the same stars and labels for any photo program. |

## Settings and files

| What you see | What it means | What to do |
|---|---|---|
| I changed a default and an album did not move | Expected. Albums keep their own copy | Change the album itself in **Shoot > Shoot type and settings…** in Review. |
| My old album changed after the setup questions | Albums should not move. Only new albums take the new defaults | Check the album's shoot settings. |
| Disk filling up | Saved previews and cached pictures | In **Settings > Advanced**, press **Clear previews** or **Clear unused cache**. |
| I shared the settings file | Keys are stored unencrypted | Delete the provider keys on the provider's site. |

Still stuck? Open the activity button at the top of the window. Its log says what the last run was doing, step by step.
