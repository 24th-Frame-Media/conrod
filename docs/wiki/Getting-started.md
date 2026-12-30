# Getting started

[Home](Home.md) · Next: [Albums and scanning](Albums-and-scanning.md)

These pages describe Conrod 2.0. Version 2.0 beta is a public test version. Version 1.0.7 is the current normal version. Copy your `.conrod` folder before you try a beta.

## 1. Install

Get the file for the version you want from the releases page, then install it or unzip it and run the app. On Windows, files for both the current version and the beta are there:

- **Windows installer** (`Conrod-<v>-win64-setup.exe`): per-user install, no admin rights.
- **Windows portable** (`Conrod-<v>-win64.zip`): unzip the whole folder and run `Conrod.exe`. From beta 4, the zip includes the Lightroom Classic plug-in. For beta 2 or beta 3, use the installer if you need the plug-in.

Builds are not code-signed. When Windows asks, choose **More info**, then **Run anyway**.

**Coming from beta 2 on Windows?** Beta 2 cannot update itself. Download the beta 3 setup file (`Conrod-2.0.0-beta.3-win64-setup.exe`) from the releases page and double-click it to install beta 3 once by hand. Close Conrod first. If it is still open, setup closes it without asking. Your library, settings and entry list stay as they are. Copy your `.conrod` folder first if you want a backup. After uninstalling Conrod on Windows, some empty folders may remain in `%LOCALAPPDATA%\Conrod`. They hold nothing. You can delete them.

Your library, settings and downloaded models live in `%USERPROFILE%\.conrod` on Windows and `~/.conrod` on Linux. Both installs use the same folder.

### Linux

The Flatpak repo gives you the current normal version, 1.0.7. Add it once, then install:

```sh
flatpak remote-add --user --if-not-exists kapsikkum-apps https://kapsikkum.github.io/apps/flatpak/kapsikkum-apps.flatpakrepo
flatpak install --user kapsikkum-apps com.kapsikkum.Conrod
```

Open Conrod from your app menu, or run `flatpak run com.kapsikkum.Conrod`. `flatpak update` brings new versions of 1.0.7.

For the 2.0 beta, the repo does not have it yet. Download the `.flatpak` bundle (`Conrod-<v>-x86_64.flatpak`) from the latest 2.0 beta release page, then install the file you downloaded:

```sh
flatpak install --user <file>
```

Other Linux builds are listed in the [README](../../README.md#linux).

The Flatpak can read your home folder, Pictures and attached drives, and it writes ratings and keywords into your files. On NVIDIA, `flatpak update` installs the graphics extension that matches your driver.

## 2. First launch

A start-up screen shows each step as it happens:

1. **Opening your library**
2. **Checking for unfinished scans**
3. **Checking models**
4. **Looking for ExifTool**
5. **Checking the graphics card**

If a step has a problem it says so, and Conrod still opens.

## 3. The setup questions

On first run, five short screens ask:

1. **What you shoot**: pick the types you photograph. New albums start on the first one you pick.
2. **People, and what to read**: who is in your pictures, vehicles only or with people, and what Conrod should read.
3. **How picky should Conrod be?**: the blur check for each type or one level for all, and whether moments may help choose keepers.
4. **This computer**: the built-in reader and the moment judge on this PC, when they fit your graphics card, and which model size to use.
5. **All set**: a summary of the choices.

<img src="../../website/assets/img/setup.webp" width="1440" height="920" alt="Conrod setup wizard asking what you shoot." loading="lazy" decoding="async">

Your answers become defaults for new albums. Each album keeps its own copy, so changing a default later does not move albums you already have. Skipping the questions changes no defaults, and they will not open again by themselves. Run them again from **Settings > About Conrod > Set up Conrod again**.

## 4. Your first album

1. Press **Import photos** (Ctrl+I), or drop a folder anywhere on the window.
2. Choose the folder with **Browse…**. The sheet shows the photos in it, and how many your library already has. Tick **Include subfolders** when the folder has folders inside it and you want them too.
3. Leave the **Album name** as the folder name, or type your own. Renaming the album does not rename the folder.
4. Pick the **Shoot type**. Press **Change** to see and switch what that type looks for and reads.
5. Leave **Workflow** on **Identify + cull** for a normal first pass. **Cull only** rates and rejects only. **Identify only** reads everything and rejects nothing for you.
6. Leave **Identify** on **Keepers (suggested)** unless you want every subject read.
7. Leave **Blur strictness** on the shoot type's own level unless you want another.
8. Leave **Write the files after the scan** ticked. Conrod then writes stars, picks, colour labels and keywords when the scan finishes.
9. Under **Advanced** you can change how bursts are grouped, and add an **Entry list (CSV or JSON)…** when the shoot type reads race numbers.
10. Press the main button. An album that is already in your library gains only its new photos.

The album is locked while it is scanned. Its [Scan page](Albums-and-scanning.md#the-scan-page) opens and fills with your photos as they are read. When the scan finishes, Review opens. See [How culling works](How-culling-works.md) for what the scores mean.

## 5. Keyboard shortcuts

Press **?** anywhere to open the full list. The keys that matter most:

| Key | What it does |
|---|---|
| Ctrl+I | Import photos |
| G / E | Grid view / large photo view in Review |
| Enter | Open the burst, or the single photo |
| Space | View the photo large |
| Tab, Shift+Tab | Next burst, previous burst |
| N | Next photo still to decide |
| P / X | Keep / reject. Press again to undo |
| 1 to 5, 0 | Give it that many stars / back to the measured stars |
| U | Clear its stars, keeper and reject |
| B, Shift+B | Keep only this photo of the burst / reject the whole burst |
| Ctrl+Z, Ctrl+Shift+Z | Undo / redo |
| S, Ctrl+A | Start or stop selecting / select every photo shown |
| F6 / F7 / F8 | Show or hide the filmstrip / left pane / right pane |
| \ | Hide every pane, or bring them back |
| Esc | Close the burst, then step back |
| ? | This list |

In the large photo view: **Z** for real size, **F** to zoom to the subject, **+** and **-** to zoom, **O** to show or hide the boxes.

## 6. Lightroom and reading models

Conrod writes stars, picks, colour labels and keywords into your files. Lightroom reads them on import, or with **Metadata > Read Metadata from Files**. With the optional plug-in, the everyday path is three presses: **Cull in Conrod** in Lightroom, **Start** in Conrod, then **Get results** in Lightroom. See [Lightroom integration](Lightroom-integration.md).

For updates, **Settings > About Conrod** offers **Get updates from**: **Stable releases** or **Beta releases**. On Windows, beta 2 cannot update itself to beta 3. Install beta 3 once by hand, as described under Install above.

For make, model, colour and team, use the built-in reader on this PC or add a service in **Settings > AI models**. See [Identify](Identify.md) and [AI models in Conrod](../user/ai-models.md).
