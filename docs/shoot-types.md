# Shoot types: what Conrod does for each

Generated from `crates/conrod-core/src/profile.rs` (`ShootPreset::policy`, `ShootPreset::prompt_context`), `crates/conrod-core/src/vocab_v4.rs` (the moment vocabulary) and `frontend/src/lib/types.ts` (`PROFILE_GROUPS`). The app's shoot-type summary uses the same table (`preset_policy`); `presets_match_the_frontend_copy` checks that its copy stays in sync.

Forty presets, offered in five picker groups: Motorsport, Vehicles, Portraits, Events & sport, Mixed.

Each detector and reader below is a per-album switch in the import sheet and album *Shoot settings*. A switch sets an album `overrides` value; clear it to follow the type. Readers need their detector: numbers, plates, make/model, and livery need *cars & bikes* (jersey numbers in field and court sports need *people*); names need *faces & eyes*; *let moments lift ranking* needs *spot moments*.

## The picker groups

The Import sheet's shoot-type picker and the first-run wizard share one list. A group header is itself the preset for that group's catch-all, so picking the header picks that preset; the rows under it are the specific types.

| Group (header preset) | Hint | Rows under it |
|---|---|---|
| **Motorsport** (`motorsport`) | Numbers, plates, pans, moments | Track days, Rallies, Bike racing, Motocross, Drifting, Drag racing, Burnouts, Bike stunts |
| **Vehicles** (`heavy-vehicle`) | Parked cars, stock, trucks, boats, planes | Meet (Cars), Meet (Bikes), Dealership stock, Trains, Boats, Aviation |
| **Portraits** (`portrait`) | People and pets, faces on | Group photos, Couple photos, Pets |
| **Events & sport** (`event`) | Crowds, action, stage and arenas | Live shows (performers), Parties, Weddings, Concerts, Field sports, Court sports, Cycling, Action sports, Rodeo, Equestrian |
| **Mixed** (`mix`) | Street, landscape, wildlife, property | Street, Landscape, Macro, Birds, Mammals, Astro, Property listing, Condition report |

Motorsport is the racing and action types; every stationary vehicle type is under Vehicles. The two meets are relabelled **Meet (Cars)** (`motorsport-meet`) and **Meet (Bikes)** (`motorsport-bike-meet`), and they sit first in Vehicles. The picker shows *Live shows (performers)* for the preset whose label is *Shows*, so a stage show is not mistaken for a car show.

## The table

| Type | Looks for | Reads | Moments | Other | Why |
|---|---|---|---|---|---|
| **Motorsport** (`motorsport`) | cars & bikes, people | race numbers, make & model, sponsors & livery | tyre smoke, flames, sparks, kerb strike, wheel lift, knee down, elbow down, close racing, contact, crash or spin, chequered flag, podium, glowing brakes, brake lockup, overtake, start launch, wet spray, night headlights, safety car or flag, mechanical failure, driver celebration, driver waving | pan forgiven, blur critical | Circuit racing: the car decides the frame. Numbers and livery identify it; race cars carry no plates; drivers sit behind helmets, so faces are off until you ask (`include_people`). |
| **Burnouts** (`motorsport-burnouts`) | cars & bikes, people | race numbers, number plates, make & model | smoke cloud, flames, tyre burst, sparks, crowd reaction, night headlights, mechanical failure, driver celebration, driver waving | pan forgiven, blur lenient | Burnout comps run numbered street cars, so numbers and plates both; the crowd and the smoke are part of the shot, so people stay on. Faces are the photographer's choice: off until switched on (or chosen in setup). |
| **Track days** (`motorsport-track`) | cars & bikes, people | race numbers, number plates, make & model, sponsors & livery, names (from faces) | tyre smoke, sparks, kerb strike, wheel lift, knee down, elbow down, foot down, close racing, contact, crash or spin, pit lane work, flames, glowing brakes, brake lockup, overtake, start launch, wet spray, night headlights, safety car or flag, mechanical failure, driver waving | pan forgiven, blur critical | Track days are road cars with taped numbers, so plates and numbers. Paddock, pit lane, crew, owners and kids at the fence are normal, so people stay on; the car still decides action frames. Faces (and the names that ride on them) are the photographer's choice: off until switched on or chosen in setup. |
| **Rallies** (`motorsport-rally`) | cars & bikes, people | race numbers, number plates, make & model, sponsors & livery, names (from faces) | airborne, dust, water splash, sideways, wheel lift, foot down, crash or spin, crowd reaction, gravel roost, wet spray, night headlights, mechanical failure, driver celebration, driver waving | pan forgiven, blur lenient | Door numbers and plated cars; crews, service park and spectators are common, so people stay on. Faces (and names) are the photographer's choice: off until switched on or chosen in setup. |
| **Drifting** (`motorsport-drift`) | cars & bikes, people | race numbers, number plates, make & model | tandem drift, tyre smoke, smoke cloud, sideways, sparks, flames, contact, crash or spin, crowd reaction, night headlights, driver celebration, driver waving | pan forgiven, blur critical | Drift comps: the car decides, numbers and livery identify it, and angle, proximity and smoke are the moments. Faces stay off; drivers wear helmets. |
| **Drag racing** (`motorsport-drag`) | cars & bikes, people | race numbers, number plates, make & model | start launch, drag wheelstand, parachute deploy, tyre smoke, flames, sparks, tyre burst, crash or spin, night headlights, mechanical failure, driver celebration, driver waving | pan forgiven, blur critical | Drag strips: launch, wheelstand and parachute are the moments; numbered, plated cars. Faces stay off; drivers wear helmets. |
| **Bike racing** (`motorsport-bike-road`) | cars & bikes, people | race numbers, make & model, sponsors & livery | knee down, elbow down, wheel lift, wheelie, stoppie, tyre smoke, sparks, flames, close racing, contact, crash or spin, wet spray, rider lookback, pit or grid, chequered flag, podium, rider waving | pan forgiven, blur critical | Road racing and track-day bikes: knee and elbow are the moments, and numbers and livery identify the entry. Helmets hide faces. |
| **Motocross** (`motorsport-bike-dirt`) | cars & bikes, people | race numbers, make & model, sponsors & livery | airborne, motocross whip, dirt roost, berm lean, dust, foot down, wheel lift, wheelie, water splash, wet spray, close racing, contact, crash or spin, pit or grid, rider waving | pan forgiven, blur critical | Off-road bikes: whips, roost and berms; numbers and livery identify the rider; helmets hide faces. |
| **Bike stunts** (`motorsport-bike-stunt`) | cars & bikes, people | race numbers, number plates, make & model | wheelie, stoppie, tyre smoke, smoke cloud, flames, sparks, airborne, foot down, crash or spin, crowd reaction, rider waving | pan forgiven, blur lenient | Stunt paddocks: wheelies, stoppies and smoke; a lenient blur like burnouts, and the crowd is part of the shot. Faces stay off. |
| **Meet (Cars)** (`motorsport-meet`) | cars & bikes, people, faces & eyes | number plates, make & model | owner with car, badge detail, engine bay, interior, wheel detail, night headlights, driver waving | no pan forgiveness, blur moderate | Meets and shows are parked cars with owners: plates and make/model, never race numbers, no sponsor-livery reading; owners and detail shots keep people on. Routes bike frames to Meet (Bikes) per frame. |
| **Meet (Bikes)** (`motorsport-bike-meet`) | cars & bikes, people, faces & eyes | number plates, make & model | bike detail, pit or paddock, badge detail, wheel detail, crowd reaction, rider waving | no pan forgiveness, blur moderate | Parked bikes with riders around them: plates and make/model, never race numbers. Routes car frames to Meet (Cars) per frame. |
| **Cycling** (`sport-cycling`) | bicycles, people | race numbers | airborne, sprint finish, crash or spin, peloton, climbing effort, corner lean, gravel or mud spray, victory celebration | pan forgiven, blur moderate | The bicycle (COCO class 1) is the subject, never a car. Bib numbers are read; helmets hide faces. |
| **Action sports** (`sport-action`) | bicycles & motorcycles, people | race numbers | airborne, trick at its peak, spray or dust, crash or spin, grab, barrel wave, rail or ledge grind, inverted flip, powder slash | pan forgiven, blur moderate | Bikes (bicycle and motorcycle classes) and riders; numbers on bibs and boards; faces off (helmets, goggles). |
| **Dealership stock** (`auto-dealer`) | cars & bikes | number plates, make & model | none | no pan forgiveness, blur moderate | Stock photography: one car per angle, no people. Plate and make/model identify the stock; no numbers, no livery. |
| **Aviation** (`aviation`) | aircraft | registrations, aircraft type, operator & livery | vapour, afterburner, formation, gear down, landing flare, banked hard, touchdown smoke, takeoff rotation, aerobatic smoke, low pass, prop or rotor blur, wet runway spray, spoilers or reversers, head-on or topside bank, pilot in cockpit, night or beacon lights | pan forgiven, blur moderate | Aircraft only (COCO airplane). Registration rides the plate lane, type the make/model lane, operator the livery lane; no people, no race numbers. |
| **Heavy vehicles** (`heavy-vehicle`) | trucks & buses, people | number plates, make & model, operator & livery | exhaust stack plume, heavy haul oversize, off-road dust or mud, night marker lights, convoy or truck show, working machinery, badge or chrome detail | no pan forgiveness, blur strict | Buses, coaches and trucks (COCO classes 5 and 7): big, slow subjects, so plates and operator livery matter more than motion. Faces stay off. |
| **Trains** (`rail`) | trains, people | make & model | steam plume, diesel exhaust, pantograph sparks, bridge or viaduct, curving consist, passing meet, headlight beam, snow plough, tunnel portal, level crossing, station platform, double-header | no pan forgiveness, blur moderate | Locomotives and rolling stock (COCO class 6): make/model identifies the class; rail scenes and stations are part of the shot, and pans are not the point. Faces stay off. |
| **Boats** (`maritime`) | boats, people | make & model | bow wave spray, sailing heel, full spinnaker, tug assist, wake trail, port cranes, bridge or canal, naval formation, sunset silhouette | no pan forgiveness, blur moderate | Vessels on water (COCO class 8): make/model identifies the hull; sea state, harbour and wake are part of the shot. Faces stay off. |
| **Portraits** (`portrait`) | people, faces & eyes, animals | nothing | genuine smile, laughter, eye contact, candid moment | no pan forgiveness, blur strict | People and faces; eyes decide the frame. Animals stay on (a dog in the shot); no vehicles, no readers. |
| **Group photos** (`portrait-group`) | people, faces & eyes, animals | nothing | everyone looking, genuine smile, laughter | no pan forgiveness, blur strict | As portraits, with a smaller minimum box so every person in a group counts. |
| **Couple photos** (`portrait-couple`) | people, faces & eyes, animals | nothing | embrace, laughing together, eye contact, kiss | no pan forgiveness, blur strict | As portraits. |
| **Pets** (`portrait-pets`) | people, faces & eyes, animals | nothing | eye contact, playful action, happy face, catching toy, water shake, owner bond | no pan forgiveness, blur strict | As portraits; the animal is the subject. |
| **Events** (`event`) | people, faces & eyes, animals | names (from faces) | speaker gesture, crowd reaction, presentation, laughter, fireworks, parade or float | pan forgiven, blur moderate | General events: people first, animals where they turn up, names from faces. Cars off by default; switch on for a car-heavy event. |
| **Shows** (`event-shows`) | people, faces & eyes, animals | names (from faces) | performer at peak, crowd reaction, animal in motion, animal portrait, prize moment, fireworks, parade or float | pan forgiven, blur lenient, dark ok | Agricultural and stage shows: animals, riders, performers, crowd. Cars are off by default (a show is not a car meet); dark frames are fine on stage. |
| **Parties** (`event-parties`) | people, faces & eyes | names (from faces) | laughter, toast, dancing, hug, candid moment, cake and candles, fireworks | no pan forgiveness, blur moderate | People and faces, names. No vehicles, no animals by default. |
| **Weddings** (`wedding`) | people, faces & eyes | names (from faces) | first kiss, ring exchange, vows, first dance, confetti, tears or laughter, bouquet toss, walk down the aisle, couple portrait, dress or detail | no pan forgiveness, blur moderate | Couple, guests, expressions: people and faces, names; no vehicles. |
| **Concerts** (`concert`) | people, faces & eyes | names (from faces) | jump, crowd surfing, pyro, guitar raised, singer and crowd, stage light beams, performer emotion, instrument peak action | pan forgiven, blur lenient, dark ok | Performers in blackout and stage light: people and faces, dark frames fine, lenient blur. |
| **Field sports** (`sport-field`) | people | jersey numbers | ball contact, goal or try, celebration, tackle, peak of a jump, diving save, kick or strike, header, face-off or scrum | no pan forgiveness, blur moderate | Players and the ball; faces off at field distance; jersey numbers are read off the people (they identify a player when the face is too small; a moving player makes it hit and miss, so a number below the confidence bar stays unread); names off. |
| **Court sports** (`sport-court`) | people, faces & eyes | jersey numbers, names (from faces) | shot release, dunk or spike, celebration, block, peak of a jump, racket impact, diving dig, serve toss | pan forgiven, blur strict | Players and the ball, closer in: faces on; jersey numbers read off the people; names on. |
| **Rodeo** (`sport-rodeo`) | people, faces & eyes, animals | names (from faces) | rider airborne, bucking peak, dismount or fall, rodeo clown, arena dust kickup, roping catch, chute exit | no pan forgiveness, blur moderate | Rider and animal; no numbers; names off faces. |
| **Equestrian** (`sport-equestrian`) | people, faces & eyes, animals | names (from faces) | jump apex, all hooves off ground, landing, rider focus, water jump splash, dressage extension, finish stretch, horse portrait | pan forgiven, blur moderate | Horse and rider; pans forgiven; no numbers (saddle cloths are a gap). |
| **Mixed** (`mix`) | cars & bikes, people, faces & eyes, animals | race numbers, number plates, make & model, sponsors & livery, names (from faces) | airborne, tyre smoke, flames, laughter, celebration, crowd reaction | pan forgiven, blur moderate | Unknown shoot: look for everything, read everything. |
| **Street** (`street`) | cars & bikes, people | number plates, make & model | decisive gesture, shadow or light play, reflection framing, urban motion blur, visual juxtaposition, candid expression | no pan forgiveness, blur moderate | Candid urban scenes: the gesture decides the frame; vehicles where they pass, plates and make/model. Faces stay off. |
| **Macro** (`nature-macro`) | nothing (whole frame) | nothing | insect in action, dew droplets, sharp eye focus, pollination, colour contrast | no pan forgiveness, blur strict | Small subjects close up: no people, vehicles or animals; blur strict, with a low box floor so a small subject still counts. |
| **Mammals** (`wildlife-mammals`) | animals | nothing | running or leaping, hunting or feeding, eye contact, interaction or fight, parent and young, water crossing, environmental portrait | pan forgiven, blur moderate | Animals only; no people, no faces, no readers. |
| **Property listing** (`property-listing`) | nothing (whole frame) | nothing | none | no pan forgiveness, blur strict, level check | Rooms: nothing to detect or read; level check, blur strict. |
| **Condition report** (`property-report`) | nothing (whole frame) | nothing | none | no pan forgiveness, blur strict, level check, keeps most | Condition report: as listing; keeps nearly everything. |
| **Birds** (`wildlife-birds`) | animals | nothing | in flight, catch, eye contact, wings at apex, interaction, water takeoff splash, clean perch, courtship or threat display, feeding young | pan forgiven, blur moderate | Animals only; no people, no readers. |
| **Landscape** (`landscape`) | nothing (whole frame) | nothing | golden hour, dramatic light, mirror reflection, fog or mist, rainbow or lightning, waterfall or surf motion, alpenglow, leading-lines vista | no pan forgiveness, blur strict, level check, keeps most | Nothing to detect; level check; keeps nearly everything. |
| **Astro** (`astro`) | nothing (whole frame) | nothing | milky way core, meteor, aurora, star trails, deep-sky object, eclipse or lunar detail, foreground silhouette | no pan forgiveness, blur lenient, dark ok | Nothing to detect; dark frames are the subject; lenient blur. |

Vehicle detection is on by default wherever vehicles are the subject or common: the motorsport presets, both meets, cycling and action sports (their bicycle and motorcycle classes), dealerships, aviation (aircraft), heavy vehicles (trucks and buses), trains, boats, street, and mixed.

Field and court sports read **jersey numbers** from person boxes through the players lane using `prompts/player.txt`, so *People* must be on. Names are court-only. Faces are off by default wherever helmets or distance hide them (the racing presets except the two meets, cycling, action sports, field sports) and where faces are not the subject (dealership stock, aviation, heavy vehicles, trains, boats, street, macro, birds, mammals, property, landscape and astro); the photographer can enable them per album or as a type default in setup.

## Auto: the 24 groups

An album whose shoot type is **Auto** (`auto`) has no type yet: the Decision stage samples the frames and asks the decision model which of v4's 24 shoot groups this is. Those 24 group names are the only suggestions accepted; an unknown name is rejected and no suggestion is shown. Accepting a group stores the preset the album opens with.

| Group | Covers | Preset |
|---|---|---|
| `motorsport-car` | Car racing, track days, rallies, drift, drag, burnouts | `motorsport` |
| `motorsport-bike` | Motorcycle racing, motocross, track days, stunts | `motorsport-bike-road` |
| `motorsport-meet` | Car or bike meets, shows, dealership lots | `motorsport-meet` |
| `aviation` | Air shows and aircraft | `aviation` |
| `rail` | Trains and railways | `rail` |
| `maritime` | Ships and vessels on water | `maritime` |
| `heavy-vehicle` | Buses, coaches, trucks, heavy machinery | `heavy-vehicle` |
| `sport-field` | Football, rugby, cricket, hockey, baseball | `sport-field` |
| `sport-court` | Basketball, tennis, volleyball, netball, badminton | `sport-court` |
| `sport-cycling` | Road, criterium, track, gravel and mountain biking | `sport-cycling` |
| `sport-action` | Surfing, skateboarding, snowboarding, skiing, BMX | `sport-action` |
| `sport-rodeo` | Rodeo | `sport-rodeo` |
| `sport-equestrian` | Equestrian | `sport-equestrian` |
| `wildlife-birds` | Wild birds | `wildlife-birds` |
| `wildlife-mammals` | Wild mammals | `wildlife-mammals` |
| `portrait-pets` | Pets | `portrait-pets` |
| `wedding` | Weddings | `wedding` |
| `portrait` | Portrait sessions: individuals, couples, groups | `portrait` |
| `event` | Events, parties, parades, crowds | `event` |
| `concert` | Concerts and gigs | `concert` |
| `landscape` | Landscape or property | `landscape` |
| `astro` | Astrophotography | `astro` |
| `street` | Street photography | `street` |
| `nature-macro` | Nature macro | `nature-macro` |

Three groups are wider than one preset: `motorsport-car` opens the capture-first Motorsport preset, `motorsport-bike` opens Bike racing, and `landscape` opens Landscape even though it also covers property. Every other group opens the preset of the same name.

## Meets route per frame

Meet (Cars) and Meet (Bikes) are routing presets: neither owns a moment vocabulary. The preset the photographer picks states the album's majority and supplies its label, policy and defaults. Each frame is then asked with the preset that matches the vehicle in it (`ShootPreset::resolve`):

| Chosen preset | Frame shows a car | Frame shows a motorcycle |
|---|---|---|
| Meet (Cars) (`motorsport-meet`) | `motorsport-meet` | `motorsport-bike-meet` |
| Meet (Bikes) (`motorsport-bike-meet`) | `motorsport-meet` | `motorsport-bike-meet` |

The detector's class decides: car, truck and bus are a car; motorcycle is a motorcycle; anything else (a bicycle, or no vehicle box) keeps the majority the photographer picked. No extra model call is made. The request uses the resolved preset's own `prompt_context`, so each request stays in the form v4 was trained on. Drifting stays its own preset, not a routed car-stunt branch.

## What changed

| Type | Race numbers | Plates | Cars by default |
|---|---|---|---|
| Burnouts | same | - -> P | same |
| Track days | same | - -> P | same |
| Rallies | same | - -> P | same |
| Cycling | same | same | - -> V |
| Action sports | - -> N | same | same |
| Events | same | same | V -> - |
| Shows | same | same | V -> - |
| Field sports | N -> - | same | same |
| Court sports | N -> - | same | same |
| Mixed | - -> N | - -> P | same |

`N` numbers on, `P` plates on, `V` vehicles on, `-` off. Other changes: *aviation* reads registration, type and operator but no race numbers; the model is never asked about a car when the crop is an aircraft or a bicycle.

### Defaults decided after that table (setup wizard release)

| Type | Faces & eyes | People | Numbers | Moments |
|---|---|---|---|---|
| Track days | on -> off | on | same | on |
| Rallies | on -> off | on | same | on |
| Burnouts | on -> off | on | same | on |
| Field sports | off | on | off -> on (jersey numbers) | on |
| Court sports | on | on | off -> on (jersey numbers) | on |

- **Faces at motorsport are the photographer's choice.** Helmets hide drivers, so face and eye work at a track day, rally or burnout comp mostly finds nothing and costs a pass over every frame. People stay on, though: a rally has crowds, a track day has a pit lane and a paddock, a burnout comp has spectators. The faces switch stays in the *Look for* list on every one of these types, and the setup wizard asks "who is in your pictures?" for each motorsport type the photographer shoots. Names ride on faces, so they are idle until faces are switched on (the *Names* row shows *needs Faces & eyes*). Turning faces on also turns the portrait-style judging of person frames back on. The two meets keep faces on: owners with their cars or bikes are the point.
- **Field and court sports read jersey numbers.** The number reader needs a vehicle everywhere else; on these two types it works on the *people* instead (`PresetPolicy::players`, `Lanes::reads_players`). The identification lane runs on person boxes, with its own prompt (`prompts/player.txt`): jersey number only, no make, model, plate or livery. Switch *People* off and the number reader has nothing to read (*needs People*). Names stay court-only.
- **Moments are on for every type that has a vocabulary** (`moments_detect` and `moments_rank`). They were already on by default in the policy table; this release pins that with a test and puts the two switches in the wizard's "How picky" screen.

## Your defaults (setup wizard)

The first-run wizard (also *Settings > Set up Conrod again*) stores the photographer's answers in the **global** setting `user_profile` (`crates/conrod-core/src/user_profile.rs`):

```json
{
  "done": true,
  "default_preset": "motorsport-track",
  "shoots": ["motorsport-track", "wedding"],
  "blur": "strict",
  "all": { "moments_rank": false },
  "presets": { "motorsport-track": { "faces": true } }
}
```

- `default_preset` is the shoot type new imports start on (the first one chosen). `blur` is an optional level for new albums; without it each type keeps its own.
- `all` is a switch for every type, `presets` a switch for one type; a type's own entry wins.
- **Resolution order for any one switch, first present wins:** the album's own override (`overrides`), then the photographer's default for the album's type (`user_defaults`), then the type's policy. `Lanes::resolve_with` is the one place that does it; the older `include_people` switch still sets faces and ranks just below the album override.
- **An album takes a copy.** When an album is created (or its shoot type changes) the engine copies the profile's defaults for that type into the album's own `user_defaults`. Changing the profile later moves no existing album; an album saved before the wizard existed has none and behaves exactly as before. The global file never carries `user_defaults`.
- Clearing an album's switch goes back to the photographer's default, not the policy: the *default* the UI shows on each row is that value.
- A skipped wizard writes `{"done": true}` and nothing else, so it never opens again by itself and changes no default.
- A shoot type this build does not know is neither dropped nor validated: its name and switches ride along in `shoots`, `presets` and `default_preset`, so a settings file written by a newer build survives a load and re-save here. When an album applies an unknown type, the engine still falls back exactly as before.

## Sources

Background reading for what photographers shoot at each event; the tag sets and defaults are our synthesis of these and of the photographer's own practice, not a quotation. The links resolved when checked.

- **Motorsport**: https://digital-photography-school.com/3-tips-taking-better-motorsport-photos/; https://en.wikipedia.org/wiki/Track_day
- **Burnouts**: https://digital-photography-school.com/7-tips-taking-better-photographs-cars/; https://digital-photography-school.com/take-better-action-photos/
- **Track days**: https://en.wikipedia.org/wiki/Track_day; https://digital-photography-school.com/3-tips-taking-better-motorsport-photos/
- **Rallies**: https://en.wikipedia.org/wiki/Rallying; https://digital-photography-school.com/take-better-action-photos/
- **Meet (Cars) / Meet (Bikes)**: https://digital-photography-school.com/7-tips-taking-better-photographs-cars/
- **Cycling**: https://digital-photography-school.com/top-5-tips-for-extreme-sports-photography/; https://digital-photography-school.com/take-better-action-photos/
- **Action sports**: https://digital-photography-school.com/top-5-tips-for-extreme-sports-photography/
- **Dealership stock**: https://digital-photography-school.com/7-tips-taking-better-photographs-cars/
- **Aviation**: https://digital-photography-school.com/air-show-photography-a-guide-for-beginners/; https://digital-photography-school.com/seven-tips-aviation-photography/
- **Portraits**: https://digital-photography-school.com/11-tips-for-better-candid-photography/
- **Group photos**: https://digital-photography-school.com/11-tips-for-better-candid-photography/
- **Couple photos**: https://digital-photography-school.com/11-tips-for-better-candid-photography/
- **Pets**: https://digital-photography-school.com/6-tips-for-photographing-dogs-in-action/
- **Events**: https://digital-photography-school.com/tips-event-photography/; https://digital-photography-school.com/event-photography-etiquette-avoid-embarrassment-10-tips/
- **Shows**: https://digital-photography-school.com/6-tips-on-how-to-do-horse-show-photography-for-parents/; https://digital-photography-school.com/tips-event-photography/
- **Parties**: https://digital-photography-school.com/tips-event-photography/; https://digital-photography-school.com/12-tips-better-nighttime-event-photography/
- **Weddings**: https://digital-photography-school.com/wedding-photography-21-tips-for-for-amateur-wedding-photographers/; https://digital-photography-school.com/5-tips-for-doing-candid-wedding-photography/
- **Concerts**: https://digital-photography-school.com/how-to-take-better-concert-photos/
- **Field sports**: https://digital-photography-school.com/take-better-action-photos/
- **Court sports**: https://digital-photography-school.com/indoor-sports-photography/
- **Rodeo**: https://en.wikipedia.org/wiki/Rodeo
- **Equestrian**: https://en.wikipedia.org/wiki/Show_jumping; https://digital-photography-school.com/6-tips-on-how-to-do-horse-show-photography-for-parents/
- **Property listing**: https://digital-photography-school.com/real-estate-photography-a-guide-to-getting-started/
- **Condition report**: https://digital-photography-school.com/real-estate-photography-a-guide-to-getting-started/
- **Birds**: https://digital-photography-school.com/tips-for-photographing-birds-in-flight/; https://digital-photography-school.com/10-tips-for-improving-your-wildlife-photography/
- **Landscape**: https://digital-photography-school.com/11-surefire-tips-for-improving-your-landscape-photography/
- **Astro**: https://digital-photography-school.com/how-to-do-milky-way-photography-a-comprehensive-tutorial/

## Judging moments

A *moment* is what makes a keeper at that kind of shoot: a first kiss, tyre smoke, a jump apex. Each type has a vocabulary (6 to 22 tags, in `vocab_v4.rs` in the order v4 asks them, each with a plain question and a weight). A judge reads each keeper frame and says which moments are clearly visible and how sure it is.

- **Two switches per album**: *Spot moments* (`moments_detect`: ask and show tags) and *Let moments lift ranking* (`moments_rank`). Either can be off; ranking needs spotting. Both default on where the type has a vocabulary; property reports, listings and dealership stock have none.
- **Threshold** (`moments_threshold`, default **0.85**, album setting): a moment at or above it is *sure* and may lift a frame; from 0.5 up to it, it shows as **Maybe** and never changes ranking. The probability is stored per tag.
- **Ranking**: a sure moment (and a burst's peak pick) only breaks ties inside the same sharpness band, among frames that clear the sharpness bar and that no rule culled. It never rescues an unsharp or culled frame and never demotes a sharp one: with ranking off the order is exactly what it was. The inspector says why (`Lifted: first kiss`).
- **Backends** (`moments_backend`, Settings > Identification > Moments):
  - `vlm`: the vision model already used to identify vehicles, asked for the type's tags only when clearly visible. It is a fallback, not a moments model: the built-in Spotter reads vehicles, so it usually answers none, and any populated vehicle `action` tag is kept as an unverified moment. It gives no probability: a model that says it is confident (>= 0.7) yields p = 0.9, one that is unsure p = 0.6 (a maybe). Readings are marked *unverified*. With the default threshold of 0.85 a confident tag counts. Use a decision model below for reliable moments. When the built-in Decider is on, the photo reader is not asked for moments at all: a Decider failure leaves the frame unjudged, never silently replaced by the reader.
  - `decider`: a decision model, which returns calibrated probabilities. OpenCode's JEV (`jev-1.13`, or `jev-1.13-free`) is the default cloud one; Perplexity's pplx-decider through OpenRouter is the other. One request per frame: one `noul` question per tag (the tag's plain question) plus one `score` question for overall strength (levels: no moment, ordinary, good, peak) whose expected level scales the lift. Calibration is on the `noul` P(true) against the threshold. For a burst, one `choice` request over up to 8 downscaled frames asks which shows the peak; a clear winner (>= 0.5 and ahead of the rest) gets the tie-break.
  - Transports (same JSON, `DecisionTransport` in `conrod-core/src/decision.rs`): `opencode` (`POST https://opencode.ai/inference/systemone/v1/systemone`, JEV; images sent as `image_url` parts inside `state`, which JEV reads; key in `moments_opencode_key`, else the key of an enabled OpenCode vision service), `openrouter` (`POST https://openrouter.ai/api/alpha/decisions`, model `perplexity/pplx-decider-flash-v1.3:free` by default, images sent the same way because OpenRouter rejects a top-level `images` field; key in `moments_openrouter_key`) and `in_process` (the on-device model: `conrod_engine::decider::service().decide(..)` seated through `InProcess::with(..)` in `conrod-engine/src/moments.rs`). `moments_transport` is `auto` by default: in-process when **Use the decision model** is on and the model is ready, else OpenCode when a key is set, else OpenRouter when a key is set, else the lane is skipped with a note (no moment, no demotion). `in_process`, `opencode` and `openrouter` force one. In-process calls queue on the decider's single GPU slot, show on the DECIDER node of the flowchart (`decider-progress`: questions under ASKING, probabilities under DECIDES), and burst-peak picks use the same seat. On a card of 8 GB or less running the 8-bit model, a call waits for the scan's detector and face passes (`conrod-engine/src/gpu.rs`) instead of loading beside them; at 4 bits or on bigger cards nothing waits.
- **Failures never block**: a missing key, a timeout or a broken reply leaves the frame unjudged; nothing is demoted and the scan does not wait.

## Gaps: what Conrod cannot judge or read today

Not built; suggested approach in brackets.

- Helmet-obscured faces and eyes (track, rally, cycling, action): faces are skipped or low-confidence. [Judge the helmet/livery or the car instead; add a rider-pose model.]
- Motorcycle rider numbers on bibs versus fairings versus helmets: one `number` field. [Ask for `number_location` by kind and keep the fairing number as the identity.]
- Horse numbers and saddle cloths (equestrian, rodeo, field days): not read. [A saddle-cloth crop from the horse box into the OCR lane.]
- Livery text versus sponsors: both come from `visible_text`; the split is a guess. [Ask for sponsors and team separately.]
- Aircraft registrations versus tail numbers versus display numbers: all ride the plate lane with plate-shaped OCR. [An aircraft-registration pattern set per country.]
- Night and low light: dark frames are tolerated but the detector and OCR lose small subjects. [Exposure-lifted second pass for dark frames.]
- Drone shots: top-down vehicles and people look unlike COCO training data. [A top-down detector, or a lower threshold per album.]
- Pit boards and signage: read as incidental text. [A signage region type.]
- Animals beyond COCO's ten classes (kangaroo, emu, cattle breeds, poultry): not detected, so shows and wildlife rely on the whole-frame fallback. [A wildlife detector, or the vision model as a region proposer.]
- Moments the vision model cannot judge reliably: tears, genuine versus posed smiles, 'peak' timing, close racing (needs several vehicles), crowd reaction. [Use the decision model and, for timing, burst-peak detection: motion between consecutive frames plus the peak choice.]
- Burst peak with the vision model: it cannot compare frames, so only the decision backend picks a peak. [Frame-difference energy as a free peak signal.]
- Moment probabilities are not calibrated for the vision backend: p = 0.9 is a stand-in. [Calibrate on a labelled burst set.]
- Facet counts use the default threshold (0.85), not an album's own. [Carry the album threshold into the review payload.]
