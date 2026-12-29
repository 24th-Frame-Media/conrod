# A whole race weekend, with an entry list

This page is for a photographer shooting several sessions over a race weekend, with an entry list to hand.

![Yellow and black Ford Mustang race car from behind, door number 26 readable](../../website/assets/img/number.webp)

## 1. Lay out the weekend on the computer

Make one folder per session, inside a weekend folder. For example: `Friday_practice`, `Saturday_qualifying`, `Sunday_race`. Conrod queues albums one at a time, so the order you import them is the order they scan.

## 2. Import each session as its own album

1. Press **Import photos** (Ctrl+I) and choose the first session folder. Tick **Include subfolders** if needed.
2. Pick the shoot type that fits that session. Practice and qualifying are often **Track days** or **Motorsport**. A rally weekend uses **Rallies** for every stage folder.
3. Leave **Workflow** on **Identify + cull** and **Identify** on **Keepers (suggested)**.
4. Leave **Write the files after the scan** ticked.
5. Press the main button. The album joins the queue. Import the next session the same way.

In the Library, a waiting album shows its place in line, under **Needs attention**. Press **Remove from queue** on its card to take it out of the line without losing its photos or results. The album that is scanning is locked, and opening it shows its Scan page. See [Albums and scanning](../wiki/Albums-and-scanning.md).

## 3. Add the entry list

An entry list tells Conrod which team and drivers belong to each race number. Add it in the import sheet: open **Advanced**, then press **Entry list (CSV or JSON)…** and choose the file. You can also set one later in **Settings > AI models**, under **Known vehicles and names**.

![Conrod Import photos sheet with Advanced open and the Entry list button visible. Demo screen with sample photos and a scratch folder path.](../../website/assets/img/entry-list.webp)

In the 2.0 beta, Roundel (race numbers) is the new race-number reader. **Settings > AI models > Read race numbers** offers **Roundel (race numbers)** or **PP-OCR (older)**. Roundel needs its own models. They are fetched with the other models. It leaves a number blank when not sure enough. With an entry list, it chooses only listed numbers.

Two file forms are accepted:

**CSV, with a header row.** Only the number column is required. Its heading can be `number`, `No`, `No.`, `Num`, `Car`, `Race number` or `Racenumber`, in any letter case. The other columns are optional:

| Column | What goes in it |
|---|---|
| `number` | The race number, such as `26` or `C151` |
| `team` | The team name |
| `drivers` or `driver` | One driver, or several separated by `;`, `/` or ` & ` |
| `make` | The car make, such as `Ford` |
| `model` | The car model, such as `Mustang GT` |
| `sponsors` | Sponsor names separated by `;` |

A small example:

```csv
number,team,drivers,make,model,sponsors
26,Example Racing Team,Jane Citizen; John Citizen,Ford,Mustang GT,Example Tyres; Example Fuel
38,Harbour Motorsport,Aaron Example,Holden,Commodore,Example Brakes
```

Rows with no digits in the number are skipped. Leading zeros do not matter, so `007` and `7` are the same car. A class letter may be present on one side only, so `C151` in a photo matches `151` in the list. Two different class letters never match.

**JSON.** Either a plain list of entries, or one object with an `entries` list. Each entry uses the same field names. Make and model can sit under a `car` object (`"car": {"make": "Ford", "model": "Mustang GT"}`) or at the top level. Sponsors can be a `sponsors` list, or a `primary_sponsor` plus a `livery_sponsors` list.

## 4. Check doubtful numbers

1. In Review, open the burst and press **Space** for the large view. Press **F** to zoom to the door or nose panel.
2. Compare the number in the **Subjects** panel with the panel you can see. Sponsor boards and windscreen banners carry other numbers. The door number is the one that counts.
3. If Conrod read the wrong number, click its field, type the right one, and press **Save (Enter)**. The team and drivers then fill in from the entry list for the corrected number.
4. If the number is right but the team is wrong, the entry list has the wrong team for that number. Fix the list, or type over the team field for this car. Typing over works for that subject.
5. Names painted on the car help too. When one driver's name appears on the car and matches one entry, Conrod can settle the number from it. A team name alone never settles it, because one team runs two cars.

When a confident number names one entry, Conrod can fill car, team and drivers from the entry list without asking the vision model. The photo says when the entry list filled it. Turn this off with **Skip the vision model for listed numbers** in **Settings > AI models**.

Across a burst, the number read most often on the most prominent panels settles the car's number. See [Identify](../wiki/Identify.md).

## 5. Finish each session

When a session finishes scanning, Review opens. Check its bursts as in [Your first race day](first-race-day.md), then press **Export**. Move to the next album in the queue. Each album keeps its own shoot type, entry list and results, so a wrong setting on Saturday does not disturb Sunday.
