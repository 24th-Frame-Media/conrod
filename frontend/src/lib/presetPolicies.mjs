import { tx } from './i18n.mjs';
// Generated from the Rust policy table (conrod-core profile.rs). Do not edit:
// UPDATE_PRESET_POLICIES=1 cargo test -p conrod-core presets_match_the_frontend_copy
export default {
  "portrait": {
    "preset": "portrait",
    "label": tx("Portraits"),
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "genuine_smile",
          "label": tx("Genuine smile"),
          "weight": 0.8
        },
        {
          "key": "laughter",
          "label": tx("Laughter"),
          "weight": 0.8
        },
        {
          "key": "eye_contact",
          "label": tx("Eye contact"),
          "weight": 0.6
        },
        {
          "key": "candid",
          "label": tx("Candid moment"),
          "weight": 0.5
        }
      ]
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "portrait-group": {
    "preset": "portrait-group",
    "label": tx("Group photos"),
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "everyone_looking",
          "label": tx("Everyone looking"),
          "weight": 0.8
        },
        {
          "key": "genuine_smile",
          "label": tx("Genuine smile"),
          "weight": 0.8
        },
        {
          "key": "laughter",
          "label": tx("Laughter"),
          "weight": 0.8
        }
      ]
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "portrait-couple": {
    "preset": "portrait-couple",
    "label": tx("Couple photos"),
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "embrace",
          "label": tx("Embrace"),
          "weight": 0.7
        },
        {
          "key": "laughing_together",
          "label": tx("Laughing together"),
          "weight": 0.8
        },
        {
          "key": "eye_contact",
          "label": tx("Eye contact"),
          "weight": 0.6
        },
        {
          "key": "kiss",
          "label": tx("Kiss"),
          "weight": 0.8
        }
      ]
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "portrait-pets": {
    "preset": "portrait-pets",
    "label": tx("Pets"),
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "pet_eye_contact",
          "label": tx("Eye contact"),
          "weight": 0.7
        },
        {
          "key": "playful_action",
          "label": tx("Playful action"),
          "weight": 0.8
        },
        {
          "key": "happy_face",
          "label": tx("Happy face"),
          "weight": 0.5
        },
        {
          "key": "catching_toy",
          "label": tx("Catching toy"),
          "weight": 0.8
        },
        {
          "key": "water_shake",
          "label": tx("Water shake"),
          "weight": 0.7
        },
        {
          "key": "owner_bond",
          "label": tx("Owner bond"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport": {
    "preset": "motorsport",
    "label": tx("Motorsport"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "tyre_smoke",
          "label": tx("Tyre smoke"),
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": tx("Sparks"),
          "weight": 0.6
        },
        {
          "key": "kerb_strike",
          "label": tx("Kerb strike"),
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": tx("Wheel lift"),
          "weight": 0.6
        },
        {
          "key": "knee_down",
          "label": tx("Knee down"),
          "weight": 0.6
        },
        {
          "key": "elbow_down",
          "label": tx("Elbow down"),
          "weight": 0.5
        },
        {
          "key": "close_racing",
          "label": tx("Close racing"),
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": tx("Contact"),
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "chequered_flag",
          "label": tx("Chequered flag"),
          "weight": 0.7
        },
        {
          "key": "podium",
          "label": tx("Podium"),
          "weight": 0.6
        },
        {
          "key": "glowing_brakes",
          "label": tx("Glowing brakes"),
          "weight": 0.8
        },
        {
          "key": "brake_lockup",
          "label": tx("Brake lockup"),
          "weight": 0.7
        },
        {
          "key": "overtake",
          "label": tx("Overtake"),
          "weight": 0.8
        },
        {
          "key": "start_launch",
          "label": tx("Start launch"),
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": tx("Wet spray"),
          "weight": 0.6
        },
        {
          "key": "night_headlights",
          "label": tx("Night headlights"),
          "weight": 0.6
        },
        {
          "key": "safety_car_or_flag",
          "label": tx("Safety car or flag"),
          "weight": 0.5
        },
        {
          "key": "mechanical_failure",
          "label": tx("Mechanical failure"),
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": tx("Driver celebration"),
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": tx("Driver waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "critical",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-burnouts": {
    "preset": "motorsport-burnouts",
    "label": tx("Burnouts"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "smoke_cloud",
          "label": tx("Smoke cloud"),
          "weight": 0.7
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "tyre_burst",
          "label": tx("Tyre burst"),
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": tx("Sparks"),
          "weight": 0.6
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        },
        {
          "key": "night_headlights",
          "label": tx("Night headlights"),
          "weight": 0.6
        },
        {
          "key": "mechanical_failure",
          "label": tx("Mechanical failure"),
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": tx("Driver celebration"),
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": tx("Driver waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "lenient",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-track": {
    "preset": "motorsport-track",
    "label": tx("Track days"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "tyre_smoke",
          "label": tx("Tyre smoke"),
          "weight": 0.6
        },
        {
          "key": "sparks",
          "label": tx("Sparks"),
          "weight": 0.6
        },
        {
          "key": "kerb_strike",
          "label": tx("Kerb strike"),
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": tx("Wheel lift"),
          "weight": 0.6
        },
        {
          "key": "knee_down",
          "label": tx("Knee down"),
          "weight": 0.6
        },
        {
          "key": "elbow_down",
          "label": tx("Elbow down"),
          "weight": 0.5
        },
        {
          "key": "foot_down",
          "label": tx("Foot down"),
          "weight": 0.5
        },
        {
          "key": "close_racing",
          "label": tx("Close racing"),
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": tx("Contact"),
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "pit_lane",
          "label": tx("Pit lane work"),
          "weight": 0.4
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "glowing_brakes",
          "label": tx("Glowing brakes"),
          "weight": 0.8
        },
        {
          "key": "brake_lockup",
          "label": tx("Brake lockup"),
          "weight": 0.7
        },
        {
          "key": "overtake",
          "label": tx("Overtake"),
          "weight": 0.8
        },
        {
          "key": "start_launch",
          "label": tx("Start launch"),
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": tx("Wet spray"),
          "weight": 0.6
        },
        {
          "key": "night_headlights",
          "label": tx("Night headlights"),
          "weight": 0.6
        },
        {
          "key": "safety_car_or_flag",
          "label": tx("Safety car or flag"),
          "weight": 0.5
        },
        {
          "key": "mechanical_failure",
          "label": tx("Mechanical failure"),
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": tx("Driver waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "critical",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-rally": {
    "preset": "motorsport-rally",
    "label": tx("Rallies"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": tx("Airborne"),
          "weight": 0.9
        },
        {
          "key": "dust",
          "label": tx("Dust"),
          "weight": 0.6
        },
        {
          "key": "water_splash",
          "label": tx("Water splash"),
          "weight": 0.7
        },
        {
          "key": "sideways",
          "label": tx("Sideways"),
          "weight": 0.7
        },
        {
          "key": "wheel_lift",
          "label": tx("Wheel lift"),
          "weight": 0.6
        },
        {
          "key": "foot_down",
          "label": tx("Foot down"),
          "weight": 0.5
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        },
        {
          "key": "roost_gravel",
          "label": tx("Gravel roost"),
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": tx("Wet spray"),
          "weight": 0.6
        },
        {
          "key": "night_headlights",
          "label": tx("Night headlights"),
          "weight": 0.6
        },
        {
          "key": "mechanical_failure",
          "label": tx("Mechanical failure"),
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": tx("Driver celebration"),
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": tx("Driver waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "lenient",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-meet": {
    "preset": "motorsport-meet",
    "label": tx("Meet (Cars)"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "owner_with_car",
          "label": tx("Owner with car"),
          "weight": 0.5
        },
        {
          "key": "badge_detail",
          "label": tx("Badge detail"),
          "weight": 0.4
        },
        {
          "key": "engine_bay",
          "label": tx("Engine bay"),
          "weight": 0.4
        },
        {
          "key": "interior",
          "label": tx("Interior"),
          "weight": 0.4
        },
        {
          "key": "wheel_detail",
          "label": tx("Wheel detail"),
          "weight": 0.3
        },
        {
          "key": "night_headlights",
          "label": tx("Night headlights"),
          "weight": 0.6
        },
        {
          "key": "driver_wave",
          "label": tx("Driver waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "event": {
    "preset": "event",
    "label": tx("Events & sport"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "speaker_gesture",
          "label": tx("Speaker gesture"),
          "weight": 0.6
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        },
        {
          "key": "presentation",
          "label": tx("Presentation"),
          "weight": 0.5
        },
        {
          "key": "laughter",
          "label": tx("Laughter"),
          "weight": 0.8
        },
        {
          "key": "fireworks",
          "label": tx("Fireworks"),
          "weight": 0.7
        },
        {
          "key": "parade_or_float",
          "label": tx("Parade or float"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "event-shows": {
    "preset": "event-shows",
    "label": tx("Live shows (performers)"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "performer_peak",
          "label": tx("Performer at peak"),
          "weight": 0.7
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        },
        {
          "key": "animal_in_motion",
          "label": tx("Animal in motion"),
          "weight": 0.6
        },
        {
          "key": "animal_portrait",
          "label": tx("Animal portrait"),
          "weight": 0.6
        },
        {
          "key": "prize_moment",
          "label": tx("Prize moment"),
          "weight": 0.5
        },
        {
          "key": "fireworks",
          "label": tx("Fireworks"),
          "weight": 0.7
        },
        {
          "key": "parade_or_float",
          "label": tx("Parade or float"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": true,
    "blur": "lenient",
    "levelCheck": false,
    "darkOk": true,
    "highKeyOk": false,
    "deliverMost": false
  },
  "event-parties": {
    "preset": "event-parties",
    "label": tx("Parties"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "laughter",
          "label": tx("Laughter"),
          "weight": 0.8
        },
        {
          "key": "toast",
          "label": tx("Toast"),
          "weight": 0.6
        },
        {
          "key": "dancing",
          "label": tx("Dancing"),
          "weight": 0.7
        },
        {
          "key": "hug",
          "label": tx("Hug"),
          "weight": 0.6
        },
        {
          "key": "candid",
          "label": tx("Candid moment"),
          "weight": 0.5
        },
        {
          "key": "cake_candles",
          "label": tx("Cake and candles"),
          "weight": 0.7
        },
        {
          "key": "fireworks",
          "label": tx("Fireworks"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "mix": {
    "preset": "mix",
    "label": tx("Mixed"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": tx("Airborne"),
          "weight": 0.9
        },
        {
          "key": "tyre_smoke",
          "label": tx("Tyre smoke"),
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "laughter",
          "label": tx("Laughter"),
          "weight": 0.8
        },
        {
          "key": "celebration",
          "label": tx("Celebration"),
          "weight": 0.7
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "sport-field": {
    "preset": "sport-field",
    "label": tx("Field sports"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Jersey numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "people",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "ball_contact",
          "label": tx("Ball contact"),
          "weight": 0.8
        },
        {
          "key": "goal_or_try",
          "label": tx("Goal or try"),
          "weight": 1.0
        },
        {
          "key": "celebration",
          "label": tx("Celebration"),
          "weight": 0.7
        },
        {
          "key": "tackle",
          "label": tx("Tackle"),
          "weight": 0.8
        },
        {
          "key": "peak_jump",
          "label": tx("Peak of a jump"),
          "weight": 0.8
        },
        {
          "key": "diving_save",
          "label": tx("Diving save"),
          "weight": 0.9
        },
        {
          "key": "kick_or_strike",
          "label": tx("Kick or strike"),
          "weight": 0.8
        },
        {
          "key": "header",
          "label": tx("Header"),
          "weight": 0.8
        },
        {
          "key": "face_off_or_scrum",
          "label": tx("Face-off or scrum"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "sport-court": {
    "preset": "sport-court",
    "label": tx("Court sports"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Jersey numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "people",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "shot_release",
          "label": tx("Shot release"),
          "weight": 0.8
        },
        {
          "key": "dunk_or_spike",
          "label": tx("Dunk or spike"),
          "weight": 1.0
        },
        {
          "key": "celebration",
          "label": tx("Celebration"),
          "weight": 0.7
        },
        {
          "key": "block",
          "label": tx("Block"),
          "weight": 0.8
        },
        {
          "key": "peak_jump",
          "label": tx("Peak of a jump"),
          "weight": 0.8
        },
        {
          "key": "racket_impact",
          "label": tx("Racket impact"),
          "weight": 0.8
        },
        {
          "key": "diving_dig",
          "label": tx("Diving dig"),
          "weight": 0.8
        },
        {
          "key": "serve_toss",
          "label": tx("Serve toss"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": true,
    "blur": "strict",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "sport-rodeo": {
    "preset": "sport-rodeo",
    "label": tx("Rodeo"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "rider_airborne",
          "label": tx("Rider airborne"),
          "weight": 0.9
        },
        {
          "key": "bucking_peak",
          "label": tx("Bucking peak"),
          "weight": 1.0
        },
        {
          "key": "dismount_or_fall",
          "label": tx("Dismount or fall"),
          "weight": 0.8
        },
        {
          "key": "clown_action",
          "label": tx("Rodeo clown"),
          "weight": 0.5
        },
        {
          "key": "dust_kickup",
          "label": tx("Arena dust kickup"),
          "weight": 0.6
        },
        {
          "key": "roping_catch",
          "label": tx("Roping catch"),
          "weight": 0.8
        },
        {
          "key": "chute_exit",
          "label": tx("Chute exit"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "sport-equestrian": {
    "preset": "sport-equestrian",
    "label": tx("Equestrian"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "jump_apex",
          "label": tx("Jump apex"),
          "weight": 1.0
        },
        {
          "key": "hooves_off_ground",
          "label": tx("All hooves off ground"),
          "weight": 0.9
        },
        {
          "key": "landing",
          "label": tx("Landing"),
          "weight": 0.6
        },
        {
          "key": "rider_focus",
          "label": tx("Rider focus"),
          "weight": 0.4
        },
        {
          "key": "water_jump_splash",
          "label": tx("Water jump splash"),
          "weight": 0.8
        },
        {
          "key": "dressage_extension",
          "label": tx("Dressage extension"),
          "weight": 0.7
        },
        {
          "key": "finish_stretch",
          "label": tx("Finish stretch"),
          "weight": 0.8
        },
        {
          "key": "horse_portrait",
          "label": tx("Horse portrait"),
          "weight": 0.5
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "sport-cycling": {
    "preset": "sport-cycling",
    "label": tx("Cycling"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Bicycles"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": tx("Airborne"),
          "weight": 0.9
        },
        {
          "key": "sprint_finish",
          "label": tx("Sprint finish"),
          "weight": 1.0
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "peloton",
          "label": tx("Peloton"),
          "weight": 0.5
        },
        {
          "key": "climb_effort",
          "label": tx("Climbing effort"),
          "weight": 0.5
        },
        {
          "key": "corner_lean",
          "label": tx("Corner lean"),
          "weight": 0.7
        },
        {
          "key": "gravel_or_mud_spray",
          "label": tx("Gravel or mud spray"),
          "weight": 0.7
        },
        {
          "key": "podium_or_celebration",
          "label": tx("Victory celebration"),
          "weight": 0.8
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "sport-action": {
    "preset": "sport-action",
    "label": tx("Action sports"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": tx("Airborne"),
          "weight": 0.9
        },
        {
          "key": "trick_peak",
          "label": tx("Trick at its peak"),
          "weight": 1.0
        },
        {
          "key": "spray_or_dust",
          "label": tx("Spray or dust"),
          "weight": 0.6
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "grab",
          "label": tx("Grab"),
          "weight": 0.7
        },
        {
          "key": "barrel_wave",
          "label": tx("Barrel wave"),
          "weight": 0.9
        },
        {
          "key": "rail_or_ledge_grind",
          "label": tx("Rail or ledge grind"),
          "weight": 0.8
        },
        {
          "key": "inverted_flip",
          "label": tx("Inverted flip"),
          "weight": 0.9
        },
        {
          "key": "powder_slash",
          "label": tx("Powder slash"),
          "weight": 0.8
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "property-listing": {
    "preset": "property-listing",
    "label": tx("Property listing"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": true
      },
      "vocabulary": []
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": true,
    "darkOk": false,
    "highKeyOk": true,
    "deliverMost": false
  },
  "property-report": {
    "preset": "property-report",
    "label": tx("Condition report"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": true
      },
      "vocabulary": []
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": true,
    "darkOk": false,
    "highKeyOk": true,
    "deliverMost": true
  },
  "auto-dealer": {
    "preset": "auto-dealer",
    "label": tx("Dealership stock"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": true
      },
      "vocabulary": []
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": true,
    "deliverMost": false
  },
  "wedding": {
    "preset": "wedding",
    "label": tx("Weddings"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "first_kiss",
          "label": tx("First kiss"),
          "weight": 1.0
        },
        {
          "key": "ring_exchange",
          "label": tx("Ring exchange"),
          "weight": 0.9
        },
        {
          "key": "vows",
          "label": tx("Vows"),
          "weight": 0.8
        },
        {
          "key": "first_dance",
          "label": tx("First dance"),
          "weight": 0.8
        },
        {
          "key": "confetti",
          "label": tx("Confetti"),
          "weight": 0.7
        },
        {
          "key": "tears_or_laughter",
          "label": tx("Tears or laughter"),
          "weight": 0.8
        },
        {
          "key": "bouquet_toss",
          "label": tx("Bouquet toss"),
          "weight": 0.7
        },
        {
          "key": "walk_aisle",
          "label": tx("Walk down the aisle"),
          "weight": 0.8
        },
        {
          "key": "couple_portrait",
          "label": tx("Couple portrait"),
          "weight": 0.7
        },
        {
          "key": "dress_or_detail",
          "label": tx("Dress or detail"),
          "weight": 0.5
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": true,
    "deliverMost": false
  },
  "concert": {
    "preset": "concert",
    "label": tx("Concerts"),
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "jump",
          "label": tx("Jump"),
          "weight": 0.8
        },
        {
          "key": "crowd_surf",
          "label": tx("Crowd surfing"),
          "weight": 0.8
        },
        {
          "key": "pyro",
          "label": tx("Pyro"),
          "weight": 0.9
        },
        {
          "key": "guitar_raised",
          "label": tx("Guitar raised"),
          "weight": 0.7
        },
        {
          "key": "singer_crowd",
          "label": tx("Singer and crowd"),
          "weight": 0.7
        },
        {
          "key": "dramatic_stage_beams",
          "label": tx("Stage light beams"),
          "weight": 0.7
        },
        {
          "key": "close_emotion",
          "label": tx("Performer emotion"),
          "weight": 0.7
        },
        {
          "key": "drum_or_instrument_action",
          "label": tx("Instrument peak action"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": true,
    "blur": "lenient",
    "levelCheck": false,
    "darkOk": true,
    "highKeyOk": false,
    "deliverMost": false
  },
  "wildlife-birds": {
    "preset": "wildlife-birds",
    "label": tx("Birds"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "in_flight",
          "label": tx("In flight"),
          "weight": 0.8
        },
        {
          "key": "catch",
          "label": tx("Catch"),
          "weight": 0.9
        },
        {
          "key": "animal_eye_contact",
          "label": tx("Eye contact"),
          "weight": 0.7
        },
        {
          "key": "wings_apex",
          "label": tx("Wings at apex"),
          "weight": 0.8
        },
        {
          "key": "interaction",
          "label": tx("Interaction"),
          "weight": 0.6
        },
        {
          "key": "water_takeoff_splash",
          "label": tx("Water takeoff splash"),
          "weight": 0.8
        },
        {
          "key": "perched_clean",
          "label": tx("Clean perch"),
          "weight": 0.5
        },
        {
          "key": "mating_or_threat_display",
          "label": tx("Courtship or threat display"),
          "weight": 0.8
        },
        {
          "key": "feeding_young",
          "label": tx("Feeding young"),
          "weight": 0.8
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "landscape": {
    "preset": "landscape",
    "label": tx("Landscape"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "golden_hour",
          "label": tx("Golden hour"),
          "weight": 0.6
        },
        {
          "key": "dramatic_light",
          "label": tx("Dramatic light"),
          "weight": 0.7
        },
        {
          "key": "mirror_reflection",
          "label": tx("Mirror reflection"),
          "weight": 0.7
        },
        {
          "key": "fog_or_mist",
          "label": tx("Fog or mist"),
          "weight": 0.7
        },
        {
          "key": "rainbow_or_lightning",
          "label": tx("Rainbow or lightning"),
          "weight": 0.9
        },
        {
          "key": "waterfall_or_surf_motion",
          "label": tx("Waterfall or surf motion"),
          "weight": 0.6
        },
        {
          "key": "alpenglow",
          "label": tx("Alpenglow"),
          "weight": 0.8
        },
        {
          "key": "leading_lines_vista",
          "label": tx("Leading-lines vista"),
          "weight": 0.5
        }
      ]
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": true,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": true
  },
  "astro": {
    "preset": "astro",
    "label": tx("Astro"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "milky_way_core",
          "label": tx("Milky Way core"),
          "weight": 0.9
        },
        {
          "key": "meteor",
          "label": tx("Meteor"),
          "weight": 0.9
        },
        {
          "key": "aurora",
          "label": tx("Aurora"),
          "weight": 1.0
        },
        {
          "key": "star_trails",
          "label": tx("Star trails"),
          "weight": 0.8
        },
        {
          "key": "deep_sky_object",
          "label": tx("Deep-sky object"),
          "weight": 0.8
        },
        {
          "key": "eclipse_or_lunar_detail",
          "label": tx("Eclipse or lunar detail"),
          "weight": 0.9
        },
        {
          "key": "foreground_silhouette",
          "label": tx("Foreground silhouette"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": false,
    "blur": "lenient",
    "levelCheck": false,
    "darkOk": true,
    "highKeyOk": false,
    "deliverMost": false
  },
  "aviation": {
    "preset": "aviation",
    "label": tx("Aviation"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Aircraft"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Registrations"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Aircraft type"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Operator & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "vapour",
          "label": tx("Vapour"),
          "weight": 0.6
        },
        {
          "key": "afterburner",
          "label": tx("Afterburner"),
          "weight": 0.9
        },
        {
          "key": "formation",
          "label": tx("Formation"),
          "weight": 0.8
        },
        {
          "key": "gear_down",
          "label": tx("Gear down"),
          "weight": 0.5
        },
        {
          "key": "landing_flare",
          "label": tx("Landing flare"),
          "weight": 0.6
        },
        {
          "key": "knife_edge",
          "label": tx("Banked hard"),
          "weight": 0.7
        },
        {
          "key": "touchdown_smoke",
          "label": tx("Touchdown smoke"),
          "weight": 0.8
        },
        {
          "key": "takeoff_rotation",
          "label": tx("Takeoff rotation"),
          "weight": 0.7
        },
        {
          "key": "aerobatic_smoke",
          "label": tx("Aerobatic smoke"),
          "weight": 0.8
        },
        {
          "key": "low_pass",
          "label": tx("Low pass"),
          "weight": 0.8
        },
        {
          "key": "prop_or_rotor_blur",
          "label": tx("Prop or rotor blur"),
          "weight": 0.6
        },
        {
          "key": "wet_runway_spray",
          "label": tx("Wet runway spray"),
          "weight": 0.7
        },
        {
          "key": "reverse_thrust_spoilers",
          "label": tx("Spoilers or reversers"),
          "weight": 0.5
        },
        {
          "key": "head_on_or_belly",
          "label": tx("Head-on or topside bank"),
          "weight": 0.6
        },
        {
          "key": "cockpit_pilot",
          "label": tx("Pilot in cockpit"),
          "weight": 0.6
        },
        {
          "key": "night_or_beacon",
          "label": tx("Night or beacon lights"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-drift": {
    "preset": "motorsport-drift",
    "label": tx("Drifting"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "drift_tandem",
          "label": tx("Tandem drift"),
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": tx("Tyre smoke"),
          "weight": 0.6
        },
        {
          "key": "smoke_cloud",
          "label": tx("Smoke cloud"),
          "weight": 0.7
        },
        {
          "key": "sideways",
          "label": tx("Sideways"),
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": tx("Sparks"),
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": tx("Contact"),
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        },
        {
          "key": "night_headlights",
          "label": tx("Night headlights"),
          "weight": 0.6
        },
        {
          "key": "driver_celebration",
          "label": tx("Driver celebration"),
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": tx("Driver waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "critical",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-drag": {
    "preset": "motorsport-drag",
    "label": tx("Drag racing"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "start_launch",
          "label": tx("Start launch"),
          "weight": 0.7
        },
        {
          "key": "drag_wheelstand",
          "label": tx("Drag wheelstand"),
          "weight": 0.9
        },
        {
          "key": "parachute_deploy",
          "label": tx("Parachute deploy"),
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": tx("Tyre smoke"),
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": tx("Sparks"),
          "weight": 0.6
        },
        {
          "key": "tyre_burst",
          "label": tx("Tyre burst"),
          "weight": 0.7
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "night_headlights",
          "label": tx("Night headlights"),
          "weight": 0.6
        },
        {
          "key": "mechanical_failure",
          "label": tx("Mechanical failure"),
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": tx("Driver celebration"),
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": tx("Driver waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "critical",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-bike-road": {
    "preset": "motorsport-bike-road",
    "label": tx("Bike racing"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "knee_down",
          "label": tx("Knee down"),
          "weight": 0.6
        },
        {
          "key": "elbow_down",
          "label": tx("Elbow down"),
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": tx("Wheel lift"),
          "weight": 0.6
        },
        {
          "key": "wheelie",
          "label": tx("Wheelie"),
          "weight": 0.8
        },
        {
          "key": "stoppie",
          "label": tx("Stoppie"),
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": tx("Tyre smoke"),
          "weight": 0.6
        },
        {
          "key": "sparks",
          "label": tx("Sparks"),
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "close_racing",
          "label": tx("Close racing"),
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": tx("Contact"),
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "wet_spray",
          "label": tx("Wet spray"),
          "weight": 0.6
        },
        {
          "key": "rider_lookback",
          "label": tx("Rider lookback"),
          "weight": 0.6
        },
        {
          "key": "pit_or_grid",
          "label": tx("Pit or grid"),
          "weight": 0.5
        },
        {
          "key": "chequered_flag",
          "label": tx("Chequered flag"),
          "weight": 0.7
        },
        {
          "key": "podium",
          "label": tx("Podium"),
          "weight": 0.6
        },
        {
          "key": "rider_wave",
          "label": tx("Rider waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "critical",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-bike-dirt": {
    "preset": "motorsport-bike-dirt",
    "label": tx("Motocross"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": tx("Airborne"),
          "weight": 0.9
        },
        {
          "key": "motocross_whip",
          "label": tx("Motocross whip"),
          "weight": 0.9
        },
        {
          "key": "roost",
          "label": tx("Dirt roost"),
          "weight": 0.7
        },
        {
          "key": "berm_lean",
          "label": tx("Berm lean"),
          "weight": 0.7
        },
        {
          "key": "dust",
          "label": tx("Dust"),
          "weight": 0.6
        },
        {
          "key": "foot_down",
          "label": tx("Foot down"),
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": tx("Wheel lift"),
          "weight": 0.6
        },
        {
          "key": "wheelie",
          "label": tx("Wheelie"),
          "weight": 0.8
        },
        {
          "key": "water_splash",
          "label": tx("Water splash"),
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": tx("Wet spray"),
          "weight": 0.6
        },
        {
          "key": "close_racing",
          "label": tx("Close racing"),
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": tx("Contact"),
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "pit_or_grid",
          "label": tx("Pit or grid"),
          "weight": 0.5
        },
        {
          "key": "rider_wave",
          "label": tx("Rider waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "critical",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-bike-stunt": {
    "preset": "motorsport-bike-stunt",
    "label": tx("Bike stunts"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "wheelie",
          "label": tx("Wheelie"),
          "weight": 0.8
        },
        {
          "key": "stoppie",
          "label": tx("Stoppie"),
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": tx("Tyre smoke"),
          "weight": 0.6
        },
        {
          "key": "smoke_cloud",
          "label": tx("Smoke cloud"),
          "weight": 0.7
        },
        {
          "key": "flames",
          "label": tx("Flames"),
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": tx("Sparks"),
          "weight": 0.6
        },
        {
          "key": "airborne",
          "label": tx("Airborne"),
          "weight": 0.9
        },
        {
          "key": "foot_down",
          "label": tx("Foot down"),
          "weight": 0.5
        },
        {
          "key": "crash",
          "label": tx("Crash or spin"),
          "weight": 1.0
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        },
        {
          "key": "rider_wave",
          "label": tx("Rider waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": true,
    "blur": "lenient",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "motorsport-bike-meet": {
    "preset": "motorsport-bike-meet",
    "label": tx("Meet (Bikes)"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": false
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "bike_detail",
          "label": tx("Bike detail"),
          "weight": 0.4
        },
        {
          "key": "pit_or_grid",
          "label": tx("Pit or paddock"),
          "weight": 0.5
        },
        {
          "key": "badge_detail",
          "label": tx("Badge detail"),
          "weight": 0.4
        },
        {
          "key": "wheel_detail",
          "label": tx("Wheel detail"),
          "weight": 0.3
        },
        {
          "key": "crowd_reaction",
          "label": tx("Crowd reaction"),
          "weight": 0.5
        },
        {
          "key": "rider_wave",
          "label": tx("Rider waving"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "heavy-vehicle": {
    "preset": "heavy-vehicle",
    "label": tx("Heavy vehicles"),
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "exhaust_stack",
          "label": tx("Exhaust stack plume"),
          "weight": 0.6
        },
        {
          "key": "heavy_haul_oversize",
          "label": tx("Heavy haul oversize"),
          "weight": 0.7
        },
        {
          "key": "mud_or_dust_offroad",
          "label": tx("Off-road dust or mud"),
          "weight": 0.7
        },
        {
          "key": "night_marker_lights",
          "label": tx("Night marker lights"),
          "weight": 0.6
        },
        {
          "key": "convoy_or_meet",
          "label": tx("Convoy or truck show"),
          "weight": 0.6
        },
        {
          "key": "working_machinery",
          "label": tx("Working machinery"),
          "weight": 0.6
        },
        {
          "key": "badge_or_chrome_detail",
          "label": tx("Badge or chrome detail"),
          "weight": 0.4
        }
      ]
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "rail": {
    "preset": "rail",
    "label": tx("Trains"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Trains"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "steam_plume",
          "label": tx("Steam plume"),
          "weight": 0.8
        },
        {
          "key": "diesel_exhaust",
          "label": tx("Diesel exhaust"),
          "weight": 0.6
        },
        {
          "key": "pantograph_sparks",
          "label": tx("Pantograph sparks"),
          "weight": 0.8
        },
        {
          "key": "bridge_or_viaduct",
          "label": tx("Bridge or viaduct"),
          "weight": 0.6
        },
        {
          "key": "curve_consist",
          "label": tx("Curving consist"),
          "weight": 0.6
        },
        {
          "key": "passing_meet",
          "label": tx("Passing meet"),
          "weight": 0.8
        },
        {
          "key": "headlight_beam",
          "label": tx("Headlight beam"),
          "weight": 0.6
        },
        {
          "key": "snow_plough",
          "label": tx("Snow plough"),
          "weight": 0.8
        },
        {
          "key": "tunnel_portal",
          "label": tx("Tunnel portal"),
          "weight": 0.6
        },
        {
          "key": "level_crossing",
          "label": tx("Level crossing"),
          "weight": 0.5
        },
        {
          "key": "station_platform",
          "label": tx("Station platform"),
          "weight": 0.4
        },
        {
          "key": "double_header",
          "label": tx("Double-header"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "maritime": {
    "preset": "maritime",
    "label": tx("Boats"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Boats"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "bow_wave_spray",
          "label": tx("Bow wave spray"),
          "weight": 0.7
        },
        {
          "key": "sailing_heel",
          "label": tx("Sailing heel"),
          "weight": 0.8
        },
        {
          "key": "spinnaker_full",
          "label": tx("Full spinnaker"),
          "weight": 0.8
        },
        {
          "key": "tug_assist",
          "label": tx("Tug assist"),
          "weight": 0.6
        },
        {
          "key": "wake_trail",
          "label": tx("Wake trail"),
          "weight": 0.5
        },
        {
          "key": "port_cranes",
          "label": tx("Port cranes"),
          "weight": 0.4
        },
        {
          "key": "bridge_or_canal",
          "label": tx("Bridge or canal"),
          "weight": 0.5
        },
        {
          "key": "naval_formation",
          "label": tx("Naval formation"),
          "weight": 0.7
        },
        {
          "key": "sunset_silhouette",
          "label": tx("Sunset silhouette"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "street": {
    "preset": "street",
    "label": tx("Street"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "decisive_gesture",
          "label": tx("Decisive gesture"),
          "weight": 0.8
        },
        {
          "key": "shadow_or_light_play",
          "label": tx("Shadow or light play"),
          "weight": 0.7
        },
        {
          "key": "reflection_framing",
          "label": tx("Reflection framing"),
          "weight": 0.7
        },
        {
          "key": "urban_motion_blur",
          "label": tx("Urban motion blur"),
          "weight": 0.6
        },
        {
          "key": "juxtaposition",
          "label": tx("Visual juxtaposition"),
          "weight": 0.7
        },
        {
          "key": "candid_expression",
          "label": tx("Candid expression"),
          "weight": 0.7
        }
      ]
    },
    "panForgiven": false,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "nature-macro": {
    "preset": "nature-macro",
    "label": tx("Macro"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "insect_in_action",
          "label": tx("Insect in action"),
          "weight": 0.8
        },
        {
          "key": "dew_droplets",
          "label": tx("Dew droplets"),
          "weight": 0.7
        },
        {
          "key": "sharp_eye_focus",
          "label": tx("Sharp eye focus"),
          "weight": 0.8
        },
        {
          "key": "pollination",
          "label": tx("Pollination"),
          "weight": 0.7
        },
        {
          "key": "colour_contrast",
          "label": tx("Colour contrast"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": false,
    "blur": "strict",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  },
  "wildlife-mammals": {
    "preset": "wildlife-mammals",
    "label": tx("Mammals"),
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": tx("Cars & bikes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": tx("People"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": tx("Faces & eyes"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": tx("Animals"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      }
    ],
    "reads": [
      {
        "key": "numbers",
        "label": tx("Race numbers"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": tx("Number plates"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": tx("Make & model"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": tx("Sponsors & livery"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": tx("Names (from faces)"),
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "faces",
        "blocked": true
      }
    ],
    "moments": {
      "detect": {
        "key": "moments_detect",
        "label": tx("Spot moments"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": tx("Let moments help choose keepers"),
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "running_or_leaping",
          "label": tx("Running or leaping"),
          "weight": 0.8
        },
        {
          "key": "hunting_or_feeding",
          "label": tx("Hunting or feeding"),
          "weight": 0.9
        },
        {
          "key": "animal_eye_contact",
          "label": tx("Eye contact"),
          "weight": 0.7
        },
        {
          "key": "interaction_or_fight",
          "label": tx("Interaction or fight"),
          "weight": 0.8
        },
        {
          "key": "parent_and_young",
          "label": tx("Parent and young"),
          "weight": 0.8
        },
        {
          "key": "water_crossing",
          "label": tx("Water crossing"),
          "weight": 0.7
        },
        {
          "key": "environmental_portrait",
          "label": tx("Environmental portrait"),
          "weight": 0.6
        }
      ]
    },
    "panForgiven": true,
    "blur": "moderate",
    "levelCheck": false,
    "darkOk": false,
    "highKeyOk": false,
    "deliverMost": false
  }
};
