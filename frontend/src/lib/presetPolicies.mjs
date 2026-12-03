// Generated from the Rust policy table (conrod-core profile.rs). Do not edit:
// UPDATE_PRESET_POLICIES=1 cargo test -p conrod-core presets_match_the_frontend_copy
export default {
  "portrait": {
    "preset": "portrait",
    "label": "Portraits",
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "genuine_smile",
          "label": "Genuine smile",
          "weight": 0.8
        },
        {
          "key": "laughter",
          "label": "Laughter",
          "weight": 0.8
        },
        {
          "key": "eye_contact",
          "label": "Eye contact",
          "weight": 0.6
        },
        {
          "key": "candid",
          "label": "Candid moment",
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
    "label": "Group photos",
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "everyone_looking",
          "label": "Everyone looking",
          "weight": 0.8
        },
        {
          "key": "genuine_smile",
          "label": "Genuine smile",
          "weight": 0.8
        },
        {
          "key": "laughter",
          "label": "Laughter",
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
    "label": "Couple photos",
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "embrace",
          "label": "Embrace",
          "weight": 0.7
        },
        {
          "key": "laughing_together",
          "label": "Laughing together",
          "weight": 0.8
        },
        {
          "key": "eye_contact",
          "label": "Eye contact",
          "weight": 0.6
        },
        {
          "key": "kiss",
          "label": "Kiss",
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
    "label": "Pets",
    "profile": "portrait",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "pet_eye_contact",
          "label": "Eye contact",
          "weight": 0.7
        },
        {
          "key": "playful_action",
          "label": "Playful action",
          "weight": 0.8
        },
        {
          "key": "happy_face",
          "label": "Happy face",
          "weight": 0.5
        },
        {
          "key": "catching_toy",
          "label": "Catching toy",
          "weight": 0.8
        },
        {
          "key": "water_shake",
          "label": "Water shake",
          "weight": 0.7
        },
        {
          "key": "owner_bond",
          "label": "Owner bond",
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
    "label": "Motorsport",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "tyre_smoke",
          "label": "Tyre smoke",
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": "Sparks",
          "weight": 0.6
        },
        {
          "key": "kerb_strike",
          "label": "Kerb strike",
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": "Wheel lift",
          "weight": 0.6
        },
        {
          "key": "knee_down",
          "label": "Knee down",
          "weight": 0.6
        },
        {
          "key": "elbow_down",
          "label": "Elbow down",
          "weight": 0.5
        },
        {
          "key": "close_racing",
          "label": "Close racing",
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": "Contact",
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "chequered_flag",
          "label": "Chequered flag",
          "weight": 0.7
        },
        {
          "key": "podium",
          "label": "Podium",
          "weight": 0.6
        },
        {
          "key": "glowing_brakes",
          "label": "Glowing brakes",
          "weight": 0.8
        },
        {
          "key": "brake_lockup",
          "label": "Brake lockup",
          "weight": 0.7
        },
        {
          "key": "overtake",
          "label": "Overtake",
          "weight": 0.8
        },
        {
          "key": "start_launch",
          "label": "Start launch",
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": "Wet spray",
          "weight": 0.6
        },
        {
          "key": "night_headlights",
          "label": "Night headlights",
          "weight": 0.6
        },
        {
          "key": "safety_car_or_flag",
          "label": "Safety car or flag",
          "weight": 0.5
        },
        {
          "key": "mechanical_failure",
          "label": "Mechanical failure",
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": "Driver celebration",
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": "Driver waving",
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
    "label": "Burnouts",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "smoke_cloud",
          "label": "Smoke cloud",
          "weight": 0.7
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "tyre_burst",
          "label": "Tyre burst",
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": "Sparks",
          "weight": 0.6
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
          "weight": 0.5
        },
        {
          "key": "night_headlights",
          "label": "Night headlights",
          "weight": 0.6
        },
        {
          "key": "mechanical_failure",
          "label": "Mechanical failure",
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": "Driver celebration",
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": "Driver waving",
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
    "label": "Track days",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "tyre_smoke",
          "label": "Tyre smoke",
          "weight": 0.6
        },
        {
          "key": "sparks",
          "label": "Sparks",
          "weight": 0.6
        },
        {
          "key": "kerb_strike",
          "label": "Kerb strike",
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": "Wheel lift",
          "weight": 0.6
        },
        {
          "key": "knee_down",
          "label": "Knee down",
          "weight": 0.6
        },
        {
          "key": "elbow_down",
          "label": "Elbow down",
          "weight": 0.5
        },
        {
          "key": "foot_down",
          "label": "Foot down",
          "weight": 0.5
        },
        {
          "key": "close_racing",
          "label": "Close racing",
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": "Contact",
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "pit_lane",
          "label": "Pit lane work",
          "weight": 0.4
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "glowing_brakes",
          "label": "Glowing brakes",
          "weight": 0.8
        },
        {
          "key": "brake_lockup",
          "label": "Brake lockup",
          "weight": 0.7
        },
        {
          "key": "overtake",
          "label": "Overtake",
          "weight": 0.8
        },
        {
          "key": "start_launch",
          "label": "Start launch",
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": "Wet spray",
          "weight": 0.6
        },
        {
          "key": "night_headlights",
          "label": "Night headlights",
          "weight": 0.6
        },
        {
          "key": "safety_car_or_flag",
          "label": "Safety car or flag",
          "weight": 0.5
        },
        {
          "key": "mechanical_failure",
          "label": "Mechanical failure",
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": "Driver waving",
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
    "label": "Rallies",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": "Airborne",
          "weight": 0.9
        },
        {
          "key": "dust",
          "label": "Dust",
          "weight": 0.6
        },
        {
          "key": "water_splash",
          "label": "Water splash",
          "weight": 0.7
        },
        {
          "key": "sideways",
          "label": "Sideways",
          "weight": 0.7
        },
        {
          "key": "wheel_lift",
          "label": "Wheel lift",
          "weight": 0.6
        },
        {
          "key": "foot_down",
          "label": "Foot down",
          "weight": 0.5
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
          "weight": 0.5
        },
        {
          "key": "roost_gravel",
          "label": "Gravel roost",
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": "Wet spray",
          "weight": 0.6
        },
        {
          "key": "night_headlights",
          "label": "Night headlights",
          "weight": 0.6
        },
        {
          "key": "mechanical_failure",
          "label": "Mechanical failure",
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": "Driver celebration",
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": "Driver waving",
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
    "label": "Meet (Cars)",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "owner_with_car",
          "label": "Owner with car",
          "weight": 0.5
        },
        {
          "key": "badge_detail",
          "label": "Badge detail",
          "weight": 0.4
        },
        {
          "key": "engine_bay",
          "label": "Engine bay",
          "weight": 0.4
        },
        {
          "key": "interior",
          "label": "Interior",
          "weight": 0.4
        },
        {
          "key": "wheel_detail",
          "label": "Wheel detail",
          "weight": 0.3
        },
        {
          "key": "night_headlights",
          "label": "Night headlights",
          "weight": 0.6
        },
        {
          "key": "driver_wave",
          "label": "Driver waving",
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
    "label": "Events & sport",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "speaker_gesture",
          "label": "Speaker gesture",
          "weight": 0.6
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
          "weight": 0.5
        },
        {
          "key": "presentation",
          "label": "Presentation",
          "weight": 0.5
        },
        {
          "key": "laughter",
          "label": "Laughter",
          "weight": 0.8
        },
        {
          "key": "fireworks",
          "label": "Fireworks",
          "weight": 0.7
        },
        {
          "key": "parade_or_float",
          "label": "Parade or float",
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
    "label": "Live shows (performers)",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "performer_peak",
          "label": "Performer at peak",
          "weight": 0.7
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
          "weight": 0.5
        },
        {
          "key": "animal_in_motion",
          "label": "Animal in motion",
          "weight": 0.6
        },
        {
          "key": "animal_portrait",
          "label": "Animal portrait",
          "weight": 0.6
        },
        {
          "key": "prize_moment",
          "label": "Prize moment",
          "weight": 0.5
        },
        {
          "key": "fireworks",
          "label": "Fireworks",
          "weight": 0.7
        },
        {
          "key": "parade_or_float",
          "label": "Parade or float",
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
    "label": "Parties",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "laughter",
          "label": "Laughter",
          "weight": 0.8
        },
        {
          "key": "toast",
          "label": "Toast",
          "weight": 0.6
        },
        {
          "key": "dancing",
          "label": "Dancing",
          "weight": 0.7
        },
        {
          "key": "hug",
          "label": "Hug",
          "weight": 0.6
        },
        {
          "key": "candid",
          "label": "Candid moment",
          "weight": 0.5
        },
        {
          "key": "cake_candles",
          "label": "Cake and candles",
          "weight": 0.7
        },
        {
          "key": "fireworks",
          "label": "Fireworks",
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
    "label": "Mixed",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": "Airborne",
          "weight": 0.9
        },
        {
          "key": "tyre_smoke",
          "label": "Tyre smoke",
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "laughter",
          "label": "Laughter",
          "weight": 0.8
        },
        {
          "key": "celebration",
          "label": "Celebration",
          "weight": 0.7
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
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
    "label": "Field sports",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Jersey numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "people",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "ball_contact",
          "label": "Ball contact",
          "weight": 0.8
        },
        {
          "key": "goal_or_try",
          "label": "Goal or try",
          "weight": 1.0
        },
        {
          "key": "celebration",
          "label": "Celebration",
          "weight": 0.7
        },
        {
          "key": "tackle",
          "label": "Tackle",
          "weight": 0.8
        },
        {
          "key": "peak_jump",
          "label": "Peak of a jump",
          "weight": 0.8
        },
        {
          "key": "diving_save",
          "label": "Diving save",
          "weight": 0.9
        },
        {
          "key": "kick_or_strike",
          "label": "Kick or strike",
          "weight": 0.8
        },
        {
          "key": "header",
          "label": "Header",
          "weight": 0.8
        },
        {
          "key": "face_off_or_scrum",
          "label": "Face-off or scrum",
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
    "label": "Court sports",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Jersey numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "people",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "shot_release",
          "label": "Shot release",
          "weight": 0.8
        },
        {
          "key": "dunk_or_spike",
          "label": "Dunk or spike",
          "weight": 1.0
        },
        {
          "key": "celebration",
          "label": "Celebration",
          "weight": 0.7
        },
        {
          "key": "block",
          "label": "Block",
          "weight": 0.8
        },
        {
          "key": "peak_jump",
          "label": "Peak of a jump",
          "weight": 0.8
        },
        {
          "key": "racket_impact",
          "label": "Racket impact",
          "weight": 0.8
        },
        {
          "key": "diving_dig",
          "label": "Diving dig",
          "weight": 0.8
        },
        {
          "key": "serve_toss",
          "label": "Serve toss",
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
    "label": "Rodeo",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "rider_airborne",
          "label": "Rider airborne",
          "weight": 0.9
        },
        {
          "key": "bucking_peak",
          "label": "Bucking peak",
          "weight": 1.0
        },
        {
          "key": "dismount_or_fall",
          "label": "Dismount or fall",
          "weight": 0.8
        },
        {
          "key": "clown_action",
          "label": "Rodeo clown",
          "weight": 0.5
        },
        {
          "key": "dust_kickup",
          "label": "Arena dust kickup",
          "weight": 0.6
        },
        {
          "key": "roping_catch",
          "label": "Roping catch",
          "weight": 0.8
        },
        {
          "key": "chute_exit",
          "label": "Chute exit",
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
    "label": "Equestrian",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "jump_apex",
          "label": "Jump apex",
          "weight": 1.0
        },
        {
          "key": "hooves_off_ground",
          "label": "All hooves off ground",
          "weight": 0.9
        },
        {
          "key": "landing",
          "label": "Landing",
          "weight": 0.6
        },
        {
          "key": "rider_focus",
          "label": "Rider focus",
          "weight": 0.4
        },
        {
          "key": "water_jump_splash",
          "label": "Water jump splash",
          "weight": 0.8
        },
        {
          "key": "dressage_extension",
          "label": "Dressage extension",
          "weight": 0.7
        },
        {
          "key": "finish_stretch",
          "label": "Finish stretch",
          "weight": 0.8
        },
        {
          "key": "horse_portrait",
          "label": "Horse portrait",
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
    "label": "Cycling",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Bicycles",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": "Airborne",
          "weight": 0.9
        },
        {
          "key": "sprint_finish",
          "label": "Sprint finish",
          "weight": 1.0
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "peloton",
          "label": "Peloton",
          "weight": 0.5
        },
        {
          "key": "climb_effort",
          "label": "Climbing effort",
          "weight": 0.5
        },
        {
          "key": "corner_lean",
          "label": "Corner lean",
          "weight": 0.7
        },
        {
          "key": "gravel_or_mud_spray",
          "label": "Gravel or mud spray",
          "weight": 0.7
        },
        {
          "key": "podium_or_celebration",
          "label": "Victory celebration",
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
    "label": "Action sports",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": "Airborne",
          "weight": 0.9
        },
        {
          "key": "trick_peak",
          "label": "Trick at its peak",
          "weight": 1.0
        },
        {
          "key": "spray_or_dust",
          "label": "Spray or dust",
          "weight": 0.6
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "grab",
          "label": "Grab",
          "weight": 0.7
        },
        {
          "key": "barrel_wave",
          "label": "Barrel wave",
          "weight": 0.9
        },
        {
          "key": "rail_or_ledge_grind",
          "label": "Rail or ledge grind",
          "weight": 0.8
        },
        {
          "key": "inverted_flip",
          "label": "Inverted flip",
          "weight": 0.9
        },
        {
          "key": "powder_slash",
          "label": "Powder slash",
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
    "label": "Property listing",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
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
    "label": "Condition report",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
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
    "label": "Dealership stock",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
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
    "label": "Weddings",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "first_kiss",
          "label": "First kiss",
          "weight": 1.0
        },
        {
          "key": "ring_exchange",
          "label": "Ring exchange",
          "weight": 0.9
        },
        {
          "key": "vows",
          "label": "Vows",
          "weight": 0.8
        },
        {
          "key": "first_dance",
          "label": "First dance",
          "weight": 0.8
        },
        {
          "key": "confetti",
          "label": "Confetti",
          "weight": 0.7
        },
        {
          "key": "tears_or_laughter",
          "label": "Tears or laughter",
          "weight": 0.8
        },
        {
          "key": "bouquet_toss",
          "label": "Bouquet toss",
          "weight": 0.7
        },
        {
          "key": "walk_aisle",
          "label": "Walk down the aisle",
          "weight": 0.8
        },
        {
          "key": "couple_portrait",
          "label": "Couple portrait",
          "weight": 0.7
        },
        {
          "key": "dress_or_detail",
          "label": "Dress or detail",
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
    "label": "Concerts",
    "profile": "event",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "jump",
          "label": "Jump",
          "weight": 0.8
        },
        {
          "key": "crowd_surf",
          "label": "Crowd surfing",
          "weight": 0.8
        },
        {
          "key": "pyro",
          "label": "Pyro",
          "weight": 0.9
        },
        {
          "key": "guitar_raised",
          "label": "Guitar raised",
          "weight": 0.7
        },
        {
          "key": "singer_crowd",
          "label": "Singer and crowd",
          "weight": 0.7
        },
        {
          "key": "dramatic_stage_beams",
          "label": "Stage light beams",
          "weight": 0.7
        },
        {
          "key": "close_emotion",
          "label": "Performer emotion",
          "weight": 0.7
        },
        {
          "key": "drum_or_instrument_action",
          "label": "Instrument peak action",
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
    "label": "Birds",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "in_flight",
          "label": "In flight",
          "weight": 0.8
        },
        {
          "key": "catch",
          "label": "Catch",
          "weight": 0.9
        },
        {
          "key": "animal_eye_contact",
          "label": "Eye contact",
          "weight": 0.7
        },
        {
          "key": "wings_apex",
          "label": "Wings at apex",
          "weight": 0.8
        },
        {
          "key": "interaction",
          "label": "Interaction",
          "weight": 0.6
        },
        {
          "key": "water_takeoff_splash",
          "label": "Water takeoff splash",
          "weight": 0.8
        },
        {
          "key": "perched_clean",
          "label": "Clean perch",
          "weight": 0.5
        },
        {
          "key": "mating_or_threat_display",
          "label": "Courtship or threat display",
          "weight": 0.8
        },
        {
          "key": "feeding_young",
          "label": "Feeding young",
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
    "label": "Landscape",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "golden_hour",
          "label": "Golden hour",
          "weight": 0.6
        },
        {
          "key": "dramatic_light",
          "label": "Dramatic light",
          "weight": 0.7
        },
        {
          "key": "mirror_reflection",
          "label": "Mirror reflection",
          "weight": 0.7
        },
        {
          "key": "fog_or_mist",
          "label": "Fog or mist",
          "weight": 0.7
        },
        {
          "key": "rainbow_or_lightning",
          "label": "Rainbow or lightning",
          "weight": 0.9
        },
        {
          "key": "waterfall_or_surf_motion",
          "label": "Waterfall or surf motion",
          "weight": 0.6
        },
        {
          "key": "alpenglow",
          "label": "Alpenglow",
          "weight": 0.8
        },
        {
          "key": "leading_lines_vista",
          "label": "Leading-lines vista",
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
    "label": "Astro",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "milky_way_core",
          "label": "Milky Way core",
          "weight": 0.9
        },
        {
          "key": "meteor",
          "label": "Meteor",
          "weight": 0.9
        },
        {
          "key": "aurora",
          "label": "Aurora",
          "weight": 1.0
        },
        {
          "key": "star_trails",
          "label": "Star trails",
          "weight": 0.8
        },
        {
          "key": "deep_sky_object",
          "label": "Deep-sky object",
          "weight": 0.8
        },
        {
          "key": "eclipse_or_lunar_detail",
          "label": "Eclipse or lunar detail",
          "weight": 0.9
        },
        {
          "key": "foreground_silhouette",
          "label": "Foreground silhouette",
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
    "label": "Aviation",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Aircraft",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Registrations",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Aircraft type",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Operator & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "vapour",
          "label": "Vapour",
          "weight": 0.6
        },
        {
          "key": "afterburner",
          "label": "Afterburner",
          "weight": 0.9
        },
        {
          "key": "formation",
          "label": "Formation",
          "weight": 0.8
        },
        {
          "key": "gear_down",
          "label": "Gear down",
          "weight": 0.5
        },
        {
          "key": "landing_flare",
          "label": "Landing flare",
          "weight": 0.6
        },
        {
          "key": "knife_edge",
          "label": "Banked hard",
          "weight": 0.7
        },
        {
          "key": "touchdown_smoke",
          "label": "Touchdown smoke",
          "weight": 0.8
        },
        {
          "key": "takeoff_rotation",
          "label": "Takeoff rotation",
          "weight": 0.7
        },
        {
          "key": "aerobatic_smoke",
          "label": "Aerobatic smoke",
          "weight": 0.8
        },
        {
          "key": "low_pass",
          "label": "Low pass",
          "weight": 0.8
        },
        {
          "key": "prop_or_rotor_blur",
          "label": "Prop or rotor blur",
          "weight": 0.6
        },
        {
          "key": "wet_runway_spray",
          "label": "Wet runway spray",
          "weight": 0.7
        },
        {
          "key": "reverse_thrust_spoilers",
          "label": "Spoilers or reversers",
          "weight": 0.5
        },
        {
          "key": "head_on_or_belly",
          "label": "Head-on or topside bank",
          "weight": 0.6
        },
        {
          "key": "cockpit_pilot",
          "label": "Pilot in cockpit",
          "weight": 0.6
        },
        {
          "key": "night_or_beacon",
          "label": "Night or beacon lights",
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
    "label": "Drifting",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "drift_tandem",
          "label": "Tandem drift",
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": "Tyre smoke",
          "weight": 0.6
        },
        {
          "key": "smoke_cloud",
          "label": "Smoke cloud",
          "weight": 0.7
        },
        {
          "key": "sideways",
          "label": "Sideways",
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": "Sparks",
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": "Contact",
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
          "weight": 0.5
        },
        {
          "key": "night_headlights",
          "label": "Night headlights",
          "weight": 0.6
        },
        {
          "key": "driver_celebration",
          "label": "Driver celebration",
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": "Driver waving",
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
    "label": "Drag racing",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "start_launch",
          "label": "Start launch",
          "weight": 0.7
        },
        {
          "key": "drag_wheelstand",
          "label": "Drag wheelstand",
          "weight": 0.9
        },
        {
          "key": "parachute_deploy",
          "label": "Parachute deploy",
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": "Tyre smoke",
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": "Sparks",
          "weight": 0.6
        },
        {
          "key": "tyre_burst",
          "label": "Tyre burst",
          "weight": 0.7
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "night_headlights",
          "label": "Night headlights",
          "weight": 0.6
        },
        {
          "key": "mechanical_failure",
          "label": "Mechanical failure",
          "weight": 0.7
        },
        {
          "key": "driver_celebration",
          "label": "Driver celebration",
          "weight": 0.7
        },
        {
          "key": "driver_wave",
          "label": "Driver waving",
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
    "label": "Bike racing",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "knee_down",
          "label": "Knee down",
          "weight": 0.6
        },
        {
          "key": "elbow_down",
          "label": "Elbow down",
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": "Wheel lift",
          "weight": 0.6
        },
        {
          "key": "wheelie",
          "label": "Wheelie",
          "weight": 0.8
        },
        {
          "key": "stoppie",
          "label": "Stoppie",
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": "Tyre smoke",
          "weight": 0.6
        },
        {
          "key": "sparks",
          "label": "Sparks",
          "weight": 0.6
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "close_racing",
          "label": "Close racing",
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": "Contact",
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "wet_spray",
          "label": "Wet spray",
          "weight": 0.6
        },
        {
          "key": "rider_lookback",
          "label": "Rider lookback",
          "weight": 0.6
        },
        {
          "key": "pit_or_grid",
          "label": "Pit or grid",
          "weight": 0.5
        },
        {
          "key": "chequered_flag",
          "label": "Chequered flag",
          "weight": 0.7
        },
        {
          "key": "podium",
          "label": "Podium",
          "weight": 0.6
        },
        {
          "key": "rider_wave",
          "label": "Rider waving",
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
    "label": "Motocross",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "airborne",
          "label": "Airborne",
          "weight": 0.9
        },
        {
          "key": "motocross_whip",
          "label": "Motocross whip",
          "weight": 0.9
        },
        {
          "key": "roost",
          "label": "Dirt roost",
          "weight": 0.7
        },
        {
          "key": "berm_lean",
          "label": "Berm lean",
          "weight": 0.7
        },
        {
          "key": "dust",
          "label": "Dust",
          "weight": 0.6
        },
        {
          "key": "foot_down",
          "label": "Foot down",
          "weight": 0.5
        },
        {
          "key": "wheel_lift",
          "label": "Wheel lift",
          "weight": 0.6
        },
        {
          "key": "wheelie",
          "label": "Wheelie",
          "weight": 0.8
        },
        {
          "key": "water_splash",
          "label": "Water splash",
          "weight": 0.7
        },
        {
          "key": "wet_spray",
          "label": "Wet spray",
          "weight": 0.6
        },
        {
          "key": "close_racing",
          "label": "Close racing",
          "weight": 0.7
        },
        {
          "key": "contact",
          "label": "Contact",
          "weight": 0.9
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "pit_or_grid",
          "label": "Pit or grid",
          "weight": 0.5
        },
        {
          "key": "rider_wave",
          "label": "Rider waving",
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
    "label": "Bike stunts",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "wheelie",
          "label": "Wheelie",
          "weight": 0.8
        },
        {
          "key": "stoppie",
          "label": "Stoppie",
          "weight": 0.8
        },
        {
          "key": "tyre_smoke",
          "label": "Tyre smoke",
          "weight": 0.6
        },
        {
          "key": "smoke_cloud",
          "label": "Smoke cloud",
          "weight": 0.7
        },
        {
          "key": "flames",
          "label": "Flames",
          "weight": 0.7
        },
        {
          "key": "sparks",
          "label": "Sparks",
          "weight": 0.6
        },
        {
          "key": "airborne",
          "label": "Airborne",
          "weight": 0.9
        },
        {
          "key": "foot_down",
          "label": "Foot down",
          "weight": 0.5
        },
        {
          "key": "crash",
          "label": "Crash or spin",
          "weight": 1.0
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
          "weight": 0.5
        },
        {
          "key": "rider_wave",
          "label": "Rider waving",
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
    "label": "Meet (Bikes)",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "bike_detail",
          "label": "Bike detail",
          "weight": 0.4
        },
        {
          "key": "pit_or_grid",
          "label": "Pit or paddock",
          "weight": 0.5
        },
        {
          "key": "badge_detail",
          "label": "Badge detail",
          "weight": 0.4
        },
        {
          "key": "wheel_detail",
          "label": "Wheel detail",
          "weight": 0.3
        },
        {
          "key": "crowd_reaction",
          "label": "Crowd reaction",
          "weight": 0.5
        },
        {
          "key": "rider_wave",
          "label": "Rider waving",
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
    "label": "Heavy vehicles",
    "profile": "motorsport",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "exhaust_stack",
          "label": "Exhaust stack plume",
          "weight": 0.6
        },
        {
          "key": "heavy_haul_oversize",
          "label": "Heavy haul oversize",
          "weight": 0.7
        },
        {
          "key": "mud_or_dust_offroad",
          "label": "Off-road dust or mud",
          "weight": 0.7
        },
        {
          "key": "night_marker_lights",
          "label": "Night marker lights",
          "weight": 0.6
        },
        {
          "key": "convoy_or_meet",
          "label": "Convoy or truck show",
          "weight": 0.6
        },
        {
          "key": "working_machinery",
          "label": "Working machinery",
          "weight": 0.6
        },
        {
          "key": "badge_or_chrome_detail",
          "label": "Badge or chrome detail",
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
    "label": "Trains",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Trains",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "steam_plume",
          "label": "Steam plume",
          "weight": 0.8
        },
        {
          "key": "diesel_exhaust",
          "label": "Diesel exhaust",
          "weight": 0.6
        },
        {
          "key": "pantograph_sparks",
          "label": "Pantograph sparks",
          "weight": 0.8
        },
        {
          "key": "bridge_or_viaduct",
          "label": "Bridge or viaduct",
          "weight": 0.6
        },
        {
          "key": "curve_consist",
          "label": "Curving consist",
          "weight": 0.6
        },
        {
          "key": "passing_meet",
          "label": "Passing meet",
          "weight": 0.8
        },
        {
          "key": "headlight_beam",
          "label": "Headlight beam",
          "weight": 0.6
        },
        {
          "key": "snow_plough",
          "label": "Snow plough",
          "weight": 0.8
        },
        {
          "key": "tunnel_portal",
          "label": "Tunnel portal",
          "weight": 0.6
        },
        {
          "key": "level_crossing",
          "label": "Level crossing",
          "weight": 0.5
        },
        {
          "key": "station_platform",
          "label": "Station platform",
          "weight": 0.4
        },
        {
          "key": "double_header",
          "label": "Double-header",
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
    "label": "Boats",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Boats",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "bow_wave_spray",
          "label": "Bow wave spray",
          "weight": 0.7
        },
        {
          "key": "sailing_heel",
          "label": "Sailing heel",
          "weight": 0.8
        },
        {
          "key": "spinnaker_full",
          "label": "Full spinnaker",
          "weight": 0.8
        },
        {
          "key": "tug_assist",
          "label": "Tug assist",
          "weight": 0.6
        },
        {
          "key": "wake_trail",
          "label": "Wake trail",
          "weight": 0.5
        },
        {
          "key": "port_cranes",
          "label": "Port cranes",
          "weight": 0.4
        },
        {
          "key": "bridge_or_canal",
          "label": "Bridge or canal",
          "weight": 0.5
        },
        {
          "key": "naval_formation",
          "label": "Naval formation",
          "weight": 0.7
        },
        {
          "key": "sunset_silhouette",
          "label": "Sunset silhouette",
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
    "label": "Street",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": false
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "decisive_gesture",
          "label": "Decisive gesture",
          "weight": 0.8
        },
        {
          "key": "shadow_or_light_play",
          "label": "Shadow or light play",
          "weight": 0.7
        },
        {
          "key": "reflection_framing",
          "label": "Reflection framing",
          "weight": 0.7
        },
        {
          "key": "urban_motion_blur",
          "label": "Urban motion blur",
          "weight": 0.6
        },
        {
          "key": "juxtaposition",
          "label": "Visual juxtaposition",
          "weight": 0.7
        },
        {
          "key": "candid_expression",
          "label": "Candid expression",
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
    "label": "Macro",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "insect_in_action",
          "label": "Insect in action",
          "weight": 0.8
        },
        {
          "key": "dew_droplets",
          "label": "Dew droplets",
          "weight": 0.7
        },
        {
          "key": "sharp_eye_focus",
          "label": "Sharp eye focus",
          "weight": 0.8
        },
        {
          "key": "pollination",
          "label": "Pollination",
          "weight": 0.7
        },
        {
          "key": "colour_contrast",
          "label": "Colour contrast",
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
    "label": "Mammals",
    "profile": "mix",
    "detects": [
      {
        "key": "vehicles",
        "label": "Cars & bikes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "people",
        "label": "People",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "faces",
        "label": "Faces & eyes",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      {
        "key": "animals",
        "label": "Animals",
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
        "label": "Race numbers",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "plates",
        "label": "Number plates",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "make_model",
        "label": "Make & model",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "sponsors",
        "label": "Sponsors & livery",
        "on": false,
        "default": false,
        "overridden": false,
        "requires": "vehicles",
        "blocked": true
      },
      {
        "key": "names",
        "label": "Names (from faces)",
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
        "label": "Spot moments",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": null,
        "blocked": false
      },
      "rank": {
        "key": "moments_rank",
        "label": "Let moments lift ranking",
        "on": true,
        "default": true,
        "overridden": false,
        "requires": "moments_detect",
        "blocked": false
      },
      "vocabulary": [
        {
          "key": "running_or_leaping",
          "label": "Running or leaping",
          "weight": 0.8
        },
        {
          "key": "hunting_or_feeding",
          "label": "Hunting or feeding",
          "weight": 0.9
        },
        {
          "key": "animal_eye_contact",
          "label": "Eye contact",
          "weight": 0.7
        },
        {
          "key": "interaction_or_fight",
          "label": "Interaction or fight",
          "weight": 0.8
        },
        {
          "key": "parent_and_young",
          "label": "Parent and young",
          "weight": 0.8
        },
        {
          "key": "water_crossing",
          "label": "Water crossing",
          "weight": 0.7
        },
        {
          "key": "environmental_portrait",
          "label": "Environmental portrait",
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
