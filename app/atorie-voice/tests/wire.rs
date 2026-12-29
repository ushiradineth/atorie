use atorie_voice::{emotion, mouth, wire::*};

fn profile() -> Profile {
    Profile {
        version: 1,
        mouth: mouth::ProfilePart::default(),
        emotion: emotion::ProfilePart::default(),
    }
}
fn roundtrip(m: Message) {
    let text = serde_json::to_string(&m).unwrap();
    assert_eq!(Message::parse(&text).unwrap(), m);
}
#[test]
fn every_message_shape() {
    for emotion in [Mode::Basic, Mode::Model] {
        roundtrip(Message::Ready { emotion });
    }
    roundtrip(Message::Mouth {
        open: 0.62,
        v: [0.7, 0.1, 0., 0.2, 0.],
    });
    for mood in [
        Mood::Neutral,
        Mood::Happy,
        Mood::Hype,
        Mood::Angry,
        Mood::Sad,
        Mood::Surprised,
    ] {
        roundtrip(Message::Mood {
            mood,
            level: 1.,
            arousal: -1.,
            valence: 1.,
        });
    }
    for on in [true, false] {
        roundtrip(Message::Laugh { on });
    }
    roundtrip(Message::Meter {
        db: -90.,
        noise: 0.,
        speech: true,
    });
    for step in [
        Step::Quiet,
        Step::Talk,
        Step::Aa,
        Step::Ih,
        Step::Ou,
        Step::Ee,
        Step::Oh,
        Step::Done,
        Step::Failed,
    ] {
        roundtrip(Message::Calib {
            step,
            left: 0.,
            ok: true,
        });
    }
    roundtrip(Message::Profile {
        data: Box::new(profile()),
    });
    for code in [
        Fault::None,
        Fault::NoMic,
        Fault::Lost,
        Fault::Busy,
        Fault::Denied,
        Fault::Silent,
        Fault::ModelBad,
    ] {
        roundtrip(Message::Fault { code });
    }
    roundtrip(Message::Mics {
        list: vec![Mic {
            id: "endpoint".into(),
            name: "Microphone".into(),
            default: true,
        }],
    });
    for command in [
        Command::Tune {
            values: Tune::default(),
        },
        Command::Profile {
            data: Box::new(profile()),
        },
        Command::Calibrate {
            op: Operation::Start,
        },
        Command::Calibrate {
            op: Operation::Cancel,
        },
    ] {
        let text = serde_json::to_string(&command).unwrap();
        assert_eq!(Command::parse(&text).unwrap(), command);
    }
}
#[test]
fn reject_ranges_unknown_fields_types_and_sizes() {
    for text in [
        r#"{"t":"mouth","open":1.01,"v":[1,0,0,0,0]}"#,
        r#"{"t":"mouth","open":-0.01,"v":[1,0,0,0,0]}"#,
        r#"{"t":"mouth","open":0,"v":[0,0,0,0,0]}"#,
        r#"{"t":"mouth","open":0,"v":[1,0,0,0,0.02]}"#,
        r#"{"t":"mouth","open":0,"v":[1.1,-0.1,0,0,0]}"#,
        r#"{"t":"mouth","open":0,"v":[1,0,0,0]}"#,
        r#"{"t":"mood","mood":"sleep","level":0,"arousal":0,"valence":0}"#,
        r#"{"t":"mood","mood":"happy","level":1.01,"arousal":0,"valence":0}"#,
        r#"{"t":"mood","mood":"happy","level":0,"arousal":-1.01,"valence":0}"#,
        r#"{"t":"mood","mood":"happy","level":0,"arousal":0,"valence":1.01}"#,
        r#"{"t":"meter","db":-90.01,"noise":0,"speech":false}"#,
        r#"{"t":"meter","db":0,"noise":0.01,"speech":false}"#,
        r#"{"t":"calib","step":"quiet","left":-0.01,"ok":true}"#,
        r#"{"t":"calib","step":"talk","left":10.01,"ok":true}"#,
        r#"{"t":"calib","step":"done","left":1,"ok":true}"#,
        r#"{"t":"fault","code":"path/to/mic"}"#,
        r#"{"t":"ready","emotion":"other"}"#,
        r#"{"t":"laugh","on":1}"#,
        r#"{"t":"laugh","on":true,"text":"secret"}"#,
        r#"{"t":"mics","list":[{"id":"","name":"x","default":true}]}"#,
    ] {
        assert!(Message::parse(text).is_err(), "accepted {text}");
    }
    assert!(Message::parse(&" ".repeat(MICS_LIMIT + 1)).is_err());
    let m = Message::Mics {
        list: (0..33)
            .map(|_| Mic {
                id: "id".into(),
                name: "n".into(),
                default: false,
            })
            .collect(),
    };
    assert!(!m.valid());
    let m = Message::Mics {
        list: vec![Mic {
            id: "id".into(),
            name: "n".repeat(MICS_LIMIT),
            default: false,
        }],
    };
    assert!(Message::parse(&serde_json::to_string(&m).unwrap()).is_err());
    assert!(
        !Message::Meter {
            db: f32::NAN,
            noise: 0.,
            speech: false
        }
        .valid()
    );
    assert!(
        !Message::Mouth {
            open: f32::INFINITY,
            v: [1., 0., 0., 0., 0.]
        }
        .valid()
    );
    for (field, value) in [
        ("gate", -70.01),
        ("gate", -19.99),
        ("mouth", 0.29),
        ("mouth", 2.01),
        ("mood", 2.),
        ("sense", 0.49),
        ("sense", 2.01),
        ("hold", 0.99),
        ("hold", 20.01),
    ] {
        let mut t = serde_json::to_value(Command::Tune {
            values: Tune::default(),
        })
        .unwrap();
        t[field] = value.into();
        assert!(Command::parse(&t.to_string()).is_err(), "{t}");
    }
    for text in [
        r#"{"t":"calibrate","op":"reset"}"#,
        r#"{"t":"calibrate","op":"start","file":"secret"}"#,
    ] {
        assert!(Command::parse(text).is_err());
    }
    let mut t = Tune::default();
    t.allow.push(Allowed::Laugh);
    assert!(!t.valid());
    let mut t = serde_json::to_value(Command::Tune {
        values: Tune::default(),
    })
    .unwrap();
    t["unknown"] = true.into();
    assert!(Command::parse(&t.to_string()).is_err());
    for (field, lo, hi) in [
        ("gate", -70., -20.),
        ("mouth", 0.3, 2.),
        ("sense", 0.5, 2.),
        ("hold", 1., 20.),
    ] {
        for value in [lo, hi] {
            let mut t = serde_json::to_value(Command::Tune {
                values: Tune::default(),
            })
            .unwrap();
            t[field] = value.into();
            assert!(Command::parse(&t.to_string()).is_ok(), "{t}");
        }
    }
}
#[test]
fn profiles_are_numeric_bounded_and_versioned() {
    let mut p = profile();
    assert!(p.valid());
    p.version = 2;
    assert!(!p.valid());
    p.version = 1;
    p.mouth.hi = p.mouth.lo + 11.;
    assert!(!p.valid());
    p.mouth.hi = -20.;
    for bad in [f32::NAN, 0., -1., 10001.] {
        p.mouth.sd[0] = bad;
        assert!(!p.valid());
    }
    p = profile();
    p.emotion.sd[0] = -1.;
    assert!(!p.valid());
    p = profile();
    p.emotion.mean[0] = f32::INFINITY;
    assert!(!p.valid());
    p = profile();
    p.mouth.vowels[0][0] = 10001.;
    assert!(!p.valid());
    let mut value = serde_json::to_value(Command::Profile {
        data: Box::new(profile()),
    })
    .unwrap();
    value["data"]["transcript"] = "secret".into();
    assert!(Command::parse(&value.to_string()).is_err());
    value["data"].as_object_mut().unwrap().remove("transcript");
    value["data"]["emotion"]["mean"] = serde_json::json!([0, 0]);
    assert!(Command::parse(&value.to_string()).is_err());
    assert!(Command::parse(&" ".repeat(PROFILE_LIMIT + 1)).is_err());
}
#[test]
fn writer_rates_edges_heartbeat_and_quantisation() {
    let mut w = Writer::new(Vec::new(), Mode::Model);
    let mouth = |open| Message::Mouth {
        open,
        v: [0.3333333, 0.3333333, 0.3333333, 0., 0.],
    };
    assert!(w.send(0, mouth(0.)).unwrap());
    assert!(w.send(1, mouth(0.3)).unwrap());
    assert!(!w.send(100, mouth(0.4)).unwrap());
    assert!(w.send(513, mouth(0.4)).unwrap());
    assert!(!w.send(1025, mouth(0.40001)).unwrap());
    assert!(w.send(1026, mouth(0.)).unwrap());
    let mood = || Message::Mood {
        mood: Mood::Happy,
        level: 0.7,
        arousal: 0.4,
        valence: 0.6,
    };
    assert!(w.send(0, mood()).unwrap());
    assert!(!w.send(15999, mood()).unwrap());
    assert!(w.send(16000, mood()).unwrap());
    let meter = || Message::Meter {
        db: -30.,
        noise: -60.,
        speech: true,
    };
    assert!(w.send(0, meter()).unwrap());
    assert!(!w.send(1599, meter()).unwrap());
    assert!(w.send(1600, meter()).unwrap());
    let calib = || Message::Calib {
        step: Step::Talk,
        left: 4.,
        ok: true,
    };
    assert!(w.send(0, calib()).unwrap());
    assert!(!w.send(3199, calib()).unwrap());
    assert!(w.send(3200, calib()).unwrap());
    assert!(w.send(0, Message::Fault { code: Fault::Lost }).unwrap());
    assert!(!w.send(10, Message::Fault { code: Fault::Lost }).unwrap());
    assert!(w.send(11, Message::Fault { code: Fault::None }).unwrap());
    let data = String::from_utf8(w.into_inner()).unwrap();
    for line in data.lines() {
        assert!(line.len() < 256);
        let m = Message::parse(line).unwrap();
        if let Message::Mouth { v, .. } = m {
            assert!((v.iter().sum::<f32>() - 1.).abs() < 0.00001);
        }
    }
}
#[test]
fn basic_rejects_model_only_signals() {
    let mut w = Writer::new(Vec::new(), Mode::Basic);
    assert!(w.send(0, Message::Laugh { on: false }).is_err());
    for (mood, valence) in [(Mood::Happy, 0.), (Mood::Neutral, 0.01)] {
        assert!(
            w.send(
                0,
                Message::Mood {
                    mood,
                    level: 0.,
                    arousal: 0.,
                    valence
                }
            )
            .is_err()
        );
    }
    assert!(
        w.send(
            0,
            Message::Mood {
                mood: Mood::Hype,
                level: 1.,
                arousal: 1.,
                valence: 0.
            }
        )
        .is_ok()
    );
}

#[test]
fn saved_profile_is_quantised_once_and_roundtrips() {
    let mut p = profile();
    p.mouth.vowels[0][0] = 1.23456;
    p.emotion.mean[0] = 3.45678;
    p.round_wire();
    assert_eq!(p.mouth.vowels[0][0], 1.23);
    assert_eq!(p.emotion.mean[0], 3.46);
    let mut writer = Writer::new(Vec::new(), Mode::Basic);
    writer
        .send(
            0,
            Message::Profile {
                data: Box::new(p.clone()),
            },
        )
        .unwrap();
    let line = String::from_utf8(writer.into_inner()).unwrap();
    let Message::Profile { data } = Message::parse(line.trim()).unwrap() else {
        panic!()
    };
    assert_eq!(*data, p);
    assert_eq!(
        Command::parse(line.trim()).unwrap(),
        Command::Profile { data }
    );
}

#[test]
fn fractional_twelve_db_profiles_survive_rounding_and_command_parsing() {
    for cents in 0..5000 {
        let mut p = profile();
        p.mouth.hi = -(cents as f32) / 100.;
        p.mouth.lo = p.mouth.hi - 12.;
        p.round_wire();
        assert!(p.valid(), "hi={}, lo={}", p.mouth.hi, p.mouth.lo);
        let command = Command::Profile {
            data: Box::new(p.clone()),
        };
        assert_eq!(
            Command::parse(&serde_json::to_string(&command).unwrap()).unwrap(),
            command
        );
        p.mouth.lo = p.mouth.hi - 11.99;
        p.round_wire();
        assert!(!p.valid(), "accepted an interval below 12 dB");
    }
}

#[test]
fn meter_and_calibration_keep_their_cadence_on_256_sample_blocks() {
    for (period, expected, message) in [
        (
            1600,
            100,
            Message::Meter {
                db: -30.,
                noise: -60.,
                speech: true,
            },
        ),
        (
            3200,
            50,
            Message::Calib {
                step: Step::Talk,
                left: 4.,
                ok: true,
            },
        ),
    ] {
        let mut writer = Writer::new(Vec::new(), Mode::Basic);
        let mut sent = Vec::new();
        for block in 1..=625 {
            let at = block * 256;
            if writer.send(at, message.clone()).unwrap() {
                sent.push(at);
            }
        }
        assert_eq!(sent.len(), expected);
        for (i, at) in sent.into_iter().enumerate() {
            let deadline = 256 + i as u64 * period;
            assert!(
                at >= deadline && at < deadline + 256,
                "sent at {at}, deadline {deadline}"
            );
        }
    }
}
#[test]
fn periodic_messages_skip_missed_deadlines_without_drifting_or_bursting() {
    let mut writer = Writer::new(Vec::new(), Mode::Basic);
    let meter = Message::Meter {
        db: -30.,
        noise: -60.,
        speech: true,
    };
    assert!(writer.send(256, meter.clone()).unwrap());
    assert!(writer.send(8000, meter.clone()).unwrap());
    assert!(!writer.send(8001, meter.clone()).unwrap());
    assert!(!writer.send(8255, meter.clone()).unwrap());
    assert!(writer.send(8256, meter).unwrap());
}
