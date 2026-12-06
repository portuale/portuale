//! Every v0 message survives a JSON round trip, and the wire names the
//! architecture document fixes stay put.

use std::fmt::Debug;

use portuale_agent_proto::{
    Anchor, Attrs, Color, Cursor, InvalidArg, JobEvent, JobId, JobInfo, JobState, Line, LogRequest,
    LogResponse, ProtocolError, Request, Response, RunRequest, StyleRun, ViewFrame, ViewId,
    ViewMode, ViewMoveRequest, ViewRateRequest, ViewRequest, decode_json, encode_json,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

fn roundtrip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let bytes = encode_json(value).expect("message serialises");
    let parsed: T = decode_json(&bytes).expect("message parses");
    assert_eq!(&parsed, value);
}

fn job_id(id: &str) -> JobId {
    JobId::new(id)
}

fn job_info(state: JobState) -> JobInfo {
    JobInfo {
        job: job_id("01JOB"),
        state,
        argv: vec![
            "portuale".into(),
            "emerge".into(),
            "-1".into(),
            "sys-apps/which".into(),
        ],
        user_extra: Some(vec![3]),
        cols: 160,
        rows: 48,
        created_at_ms: 1_766_000_000_000,
        started_at_ms: Some(1_766_000_000_100),
        ended_at_ms: Some(1_766_000_000_900),
        exit: Some(0),
        total_lines: 12_345,
        last_event: Some("done".into()),
    }
}

fn plain_info(state: JobState) -> JobInfo {
    JobInfo {
        job: job_id("01PLAIN"),
        state,
        argv: vec!["/bin/true".into()],
        user_extra: None,
        cols: 80,
        rows: 24,
        created_at_ms: 1,
        started_at_ms: None,
        ended_at_ms: None,
        exit: None,
        total_lines: 0,
        last_event: None,
    }
}

fn styled_line() -> Line {
    Line {
        text: ">>> Emerging (1 of 2) sys-apps/which".into(),
        styles: vec![
            StyleRun {
                start: 0,
                len: 3,
                fg: Some(Color::Indexed(2)),
                bg: None,
                attrs: Attrs {
                    bold: true,
                    ..Attrs::default()
                },
            },
            StyleRun {
                start: 4,
                len: 9,
                fg: Some(Color::Rgb {
                    r: 255,
                    g: 128,
                    b: 0,
                }),
                bg: Some(Color::Indexed(0)),
                attrs: Attrs {
                    italic: true,
                    underline: true,
                    reverse: true,
                    ..Attrs::default()
                },
            },
        ],
    }
}

fn view_frame() -> ViewFrame {
    ViewFrame {
        view: ViewId::new(7),
        seq: 3,
        total_lines: 900,
        first_line: 860,
        lines: vec![(860, styled_line()), (861, Line::plain("città — 日本語"))],
        cursor: Some(Cursor {
            row: 47,
            col: 0,
            visible: true,
        }),
        mode: ViewMode::Tail,
    }
}

#[test]
fn every_request_round_trips() {
    let requests = vec![
        Request::Run(RunRequest {
            argv: vec![
                "portuale".into(),
                "emerge".into(),
                "-uDvN".into(),
                "@world".into(),
            ],
            user_extra: Some(vec![3]),
            cols: 160,
            rows: 48,
            env_allow: Some(vec!["FEATURES".into()]),
        }),
        Request::Run(RunRequest {
            argv: vec!["qcheck".into()],
            user_extra: None,
            cols: 80,
            rows: 24,
            env_allow: None,
        }),
        Request::List,
        Request::Get {
            job: job_id("01JOB"),
        },
        Request::Cancel {
            job: job_id("01JOB"),
        },
        Request::Kill {
            job: job_id("01JOB"),
        },
        Request::Attach {
            job: job_id("01JOB"),
        },
        Request::AttachInput {
            data: "aGkK".into(),
        },
        Request::Detach,
        Request::SubscribeEvents { job: None },
        Request::SubscribeEvents {
            job: Some(job_id("01JOB")),
        },
        Request::UnsubscribeEvents,
        Request::View(ViewRequest {
            job: job_id("01JOB"),
            anchor: Anchor::Tail,
            rows: 40,
            max_fps: 10,
        }),
        Request::View(ViewRequest {
            job: job_id("01JOB"),
            anchor: Anchor::Line(1234),
            rows: 40,
            max_fps: 0,
        }),
        Request::ViewMove(ViewMoveRequest {
            view: ViewId::new(7),
            anchor: Anchor::Line(600),
            rows: 30,
        }),
        Request::ViewRate(ViewRateRequest {
            view: ViewId::new(7),
            max_fps: 1,
        }),
        Request::ViewClose {
            view: ViewId::new(7),
        },
        Request::Log(LogRequest {
            job: job_id("01JOB"),
            from_byte: 4096,
            len: 8192,
        }),
    ];
    for request in &requests {
        roundtrip(request);
    }
}

#[test]
fn every_response_round_trips() {
    let responses = vec![
        Response::Run {
            job: job_id("01JOB"),
        },
        Response::List {
            jobs: vec![job_info(JobState::Done), plain_info(JobState::Orphaned)],
        },
        Response::Get {
            job: job_info(JobState::Running),
        },
        Response::Cancel {
            job: job_id("01JOB"),
            state: JobState::Cancelled,
        },
        Response::Kill {
            job: job_id("01JOB"),
            state: JobState::Cancelled,
        },
        Response::Attach {
            rows: 24,
            cols: 80,
            screen: "root # ".into(),
        },
        Response::AttachData {
            data: "cmF3IGJ5dGVz".into(),
        },
        Response::AttachEnd {
            state: JobState::Done,
        },
        Response::Detach,
        Response::SubscribeEvents,
        Response::UnsubscribeEvents,
        Response::Event(JobEvent::State {
            job: job_id("01JOB"),
            state: JobState::Done,
        }),
        Response::Event(JobEvent::Lagged),
        Response::View {
            view: ViewId::new(7),
        },
        Response::ViewFrame(view_frame()),
        Response::ViewMove,
        Response::ViewRate,
        Response::ViewClose,
        Response::Log(LogResponse {
            from_byte: 0,
            total_bytes: 4,
            data: vec![0x1b, b'[', b'1', b'm'],
        }),
        Response::Error(ProtocolError::NotAllowed),
        Response::Error(ProtocolError::Invalid),
        Response::Error(ProtocolError::InvalidArg(InvalidArg {
            index: 3,
            token: "--sync".into(),
            reason: "changes the command class".into(),
        })),
        Response::Error(ProtocolError::Refused {
            reason: "job is merging a package; use cancel".into(),
        }),
    ];
    for response in &responses {
        roundtrip(response);
    }
}

#[test]
fn kill_messages_roundtrip() {
    let request = Request::Kill {
        job: job_id("01JOB"),
    };
    assert_eq!(
        encode_json(&request).unwrap(),
        br#"{"type":"kill","job":"01JOB"}"#.to_vec()
    );
    roundtrip(&request);

    let response = Response::Kill {
        job: job_id("01JOB"),
        state: JobState::Cancelled,
    };
    assert_eq!(
        encode_json(&response).unwrap(),
        br#"{"result":"kill","job":"01JOB","state":"cancelled"}"#.to_vec()
    );
    roundtrip(&response);

    let refused = Response::Error(ProtocolError::Refused {
        reason: "job is merging a package; use cancel".into(),
    });
    assert_eq!(
        encode_json(&refused).unwrap(),
        br#"{"result":"error","error":"refused","reason":"job is merging a package; use cancel"}"#
            .to_vec()
    );
    roundtrip(&refused);
}

#[test]
fn input_answer_resize_roundtrip() {
    let input = Request::Input {
        job: job_id("01JOB"),
        data: "eWVzCg==".into(),
    };
    assert_eq!(
        encode_json(&input).unwrap(),
        br#"{"type":"input","job":"01JOB","data":"eWVzCg=="}"#.to_vec()
    );
    roundtrip(&input);

    let answer = Request::Answer {
        job: job_id("01JOB"),
        text: "yes".into(),
    };
    assert_eq!(
        encode_json(&answer).unwrap(),
        br#"{"type":"answer","job":"01JOB","text":"yes"}"#.to_vec()
    );
    roundtrip(&answer);

    let resize = Request::Resize {
        job: job_id("01JOB"),
        rows: 24,
        cols: 80,
    };
    assert_eq!(
        encode_json(&resize).unwrap(),
        br#"{"type":"resize","job":"01JOB","rows":24,"cols":80}"#.to_vec()
    );
    roundtrip(&resize);

    let input = Response::Input {
        job: job_id("01JOB"),
    };
    assert_eq!(
        encode_json(&input).unwrap(),
        br#"{"result":"input","job":"01JOB"}"#.to_vec()
    );
    roundtrip(&input);

    let answer = Response::Answer {
        job: job_id("01JOB"),
    };
    assert_eq!(
        encode_json(&answer).unwrap(),
        br#"{"result":"answer","job":"01JOB"}"#.to_vec()
    );
    roundtrip(&answer);

    let resize = Response::Resize {
        job: job_id("01JOB"),
        rows: 24,
        cols: 80,
    };
    assert_eq!(
        encode_json(&resize).unwrap(),
        br#"{"result":"resize","job":"01JOB","rows":24,"cols":80}"#.to_vec()
    );
    roundtrip(&resize);
}

#[test]
fn attach_messages_roundtrip() {
    let attach = Request::Attach {
        job: job_id("01JOB"),
    };
    assert_eq!(
        encode_json(&attach).unwrap(),
        br#"{"type":"attach","job":"01JOB"}"#.to_vec()
    );
    roundtrip(&attach);

    let input = Request::AttachInput {
        data: "aGkK".into(),
    };
    assert_eq!(
        encode_json(&input).unwrap(),
        br#"{"type":"attach_input","data":"aGkK"}"#.to_vec()
    );
    roundtrip(&input);

    let detach = Request::Detach;
    assert_eq!(
        encode_json(&detach).unwrap(),
        br#"{"type":"detach"}"#.to_vec()
    );
    roundtrip(&detach);

    let attached = Response::Attach {
        rows: 24,
        cols: 80,
        screen: "root # ".into(),
    };
    assert_eq!(
        encode_json(&attached).unwrap(),
        br#"{"result":"attach","rows":24,"cols":80,"screen":"root # "}"#.to_vec()
    );
    roundtrip(&attached);

    let data = Response::AttachData {
        data: "cmF3IGJ5dGVz".into(),
    };
    assert_eq!(
        encode_json(&data).unwrap(),
        br#"{"result":"attach_data","data":"cmF3IGJ5dGVz"}"#.to_vec()
    );
    roundtrip(&data);

    let end = Response::AttachEnd {
        state: JobState::Done,
    };
    assert_eq!(
        encode_json(&end).unwrap(),
        br#"{"result":"attach_end","state":"done"}"#.to_vec()
    );
    roundtrip(&end);

    let detached = Response::Detach;
    assert_eq!(
        encode_json(&detached).unwrap(),
        br#"{"result":"detach"}"#.to_vec()
    );
    roundtrip(&detached);

    let busy = Response::Error(ProtocolError::Busy);
    assert_eq!(
        encode_json(&busy).unwrap(),
        br#"{"result":"error","error":"busy"}"#.to_vec()
    );
    roundtrip(&busy);
}

#[test]
fn event_messages_roundtrip() {
    let unfiltered = Request::SubscribeEvents { job: None };
    assert_eq!(
        encode_json(&unfiltered).unwrap(),
        br#"{"type":"subscribe_events"}"#.to_vec()
    );
    roundtrip(&unfiltered);

    let filtered = Request::SubscribeEvents {
        job: Some(job_id("01JOB")),
    };
    assert_eq!(
        encode_json(&filtered).unwrap(),
        br#"{"type":"subscribe_events","job":"01JOB"}"#.to_vec()
    );
    roundtrip(&filtered);

    let unsubscribe = Request::UnsubscribeEvents;
    assert_eq!(
        encode_json(&unsubscribe).unwrap(),
        br#"{"type":"unsubscribe_events"}"#.to_vec()
    );
    roundtrip(&unsubscribe);

    let subscribed = Response::SubscribeEvents;
    assert_eq!(
        encode_json(&subscribed).unwrap(),
        br#"{"result":"subscribe_events"}"#.to_vec()
    );
    roundtrip(&subscribed);

    let unsubscribed = Response::UnsubscribeEvents;
    assert_eq!(
        encode_json(&unsubscribed).unwrap(),
        br#"{"result":"unsubscribe_events"}"#.to_vec()
    );
    roundtrip(&unsubscribed);

    let state = Response::Event(JobEvent::State {
        job: job_id("01JOB"),
        state: JobState::Running,
    });
    assert_eq!(
        encode_json(&state).unwrap(),
        br#"{"result":"event","event":"state","job":"01JOB","state":"running"}"#.to_vec()
    );
    roundtrip(&state);

    let raw = Response::Event(JobEvent::Raw {
        job: job_id("01JOB"),
        line: r#"{"ev":"phase"}"#.to_owned(),
    });
    assert_eq!(
        encode_json(&raw).unwrap(),
        br#"{"result":"event","event":"raw","job":"01JOB","line":"{\"ev\":\"phase\"}"}"#.to_vec()
    );
    roundtrip(&raw);

    let lagged = Response::Event(JobEvent::Lagged);
    assert_eq!(
        encode_json(&lagged).unwrap(),
        br#"{"result":"event","event":"lagged"}"#.to_vec()
    );
    roundtrip(&lagged);
}

#[test]
fn every_job_state_round_trips_and_keeps_its_name() {
    let states = [
        (JobState::Queued, "queued"),
        (JobState::Running, "running"),
        (JobState::Done, "done"),
        (JobState::Failed, "failed"),
        (JobState::Cancelled, "cancelled"),
        (JobState::Orphaned, "orphaned"),
    ];
    for (state, name) in states {
        assert_eq!(
            encode_json(&state).unwrap(),
            format!("\"{name}\"").into_bytes()
        );
        roundtrip(&job_info(state));
        roundtrip(&plain_info(state));
    }
}

#[test]
fn anchors_keep_the_documented_shape() {
    assert_eq!(encode_json(&Anchor::Tail).unwrap(), br#""tail""#.to_vec());
    assert_eq!(
        encode_json(&Anchor::Line(42)).unwrap(),
        br#"{"line":42}"#.to_vec()
    );

    let request = Request::View(ViewRequest {
        job: job_id("01JOB"),
        anchor: Anchor::Tail,
        rows: 24,
        max_fps: 10,
    });
    let json = encode_json(&request).unwrap();
    assert!(
        json.starts_with(br#"{"type":"view""#),
        "unexpected tag in {json:?}"
    );
    roundtrip(&request);
}

#[test]
fn errors_keep_the_documented_shape() {
    let not_allowed = encode_json(&Response::Error(ProtocolError::NotAllowed)).unwrap();
    assert_eq!(
        not_allowed,
        br#"{"result":"error","error":"not_allowed"}"#.to_vec()
    );

    let invalid_arg = encode_json(&ProtocolError::InvalidArg(InvalidArg {
        index: 2,
        token: "$(reboot)".into(),
        reason: "metacharacters stay literal".into(),
    }))
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&invalid_arg).unwrap();
    assert_eq!(parsed["error"], "invalid_arg");
    assert_eq!(parsed["index"], 2);
    assert_eq!(parsed["token"], "$(reboot)");
    assert_eq!(parsed["reason"], "metacharacters stay literal");
}

#[test]
fn optional_run_fields_are_absent_from_the_wire_when_unset() {
    let request = Request::Run(RunRequest {
        argv: vec!["qcheck".into()],
        user_extra: None,
        cols: 80,
        rows: 24,
        env_allow: None,
    });
    let parsed: serde_json::Value =
        serde_json::from_slice(&encode_json(&request).unwrap()).unwrap();
    assert_eq!(parsed["type"], "run");
    assert!(parsed.get("user_extra").is_none());
    assert!(parsed.get("env_allow").is_none());

    let decoded: Request =
        decode_json(br#"{"type":"run","argv":["qcheck"],"cols":80,"rows":24}"#).unwrap();
    assert_eq!(decoded, request);
}

#[test]
fn a_non_ascii_line_survives_both_alone_and_in_a_frame() {
    let line = Line::plain("città — 日本語 — ✓");
    roundtrip(&line);

    let frame = view_frame();
    roundtrip(&frame);
    let parsed: ViewFrame = decode_json(&encode_json(&frame).unwrap()).unwrap();
    assert_eq!(parsed.lines[1].1.text, "città — 日本語");
}

#[test]
fn line_encoding_keeps_text_styles_and_omits_defaults() {
    let plain = Line::plain("plain");
    let json: serde_json::Value = serde_json::from_slice(&encode_json(&plain).unwrap()).unwrap();
    assert_eq!(json["text"], "plain");
    assert!(json.get("styles").is_none());

    let styled = styled_line();
    let json: serde_json::Value = serde_json::from_slice(&encode_json(&styled).unwrap()).unwrap();
    assert_eq!(json["text"], styled.text);
    assert_eq!(json["styles"][0]["start"], 0);
    assert_eq!(json["styles"][0]["len"], 3);
    assert_eq!(json["styles"][0]["fg"]["indexed"], 2);
    assert_eq!(json["styles"][0]["attrs"]["bold"].as_bool(), Some(true));
    assert!(json["styles"][0].get("bg").is_none());
    assert_eq!(json["styles"][1]["fg"]["rgb"]["g"], 128);
    assert_eq!(json["styles"][1]["attrs"]["reverse"].as_bool(), Some(true));
    roundtrip(&styled);
}

#[test]
fn view_frames_omit_the_cursor_when_it_is_hidden() {
    let mut frame = view_frame();
    frame.cursor = None;
    let json: serde_json::Value = serde_json::from_slice(&encode_json(&frame).unwrap()).unwrap();
    assert!(json.get("cursor").is_none());
    assert_eq!(json["mode"], "tail");
    roundtrip(&frame);
}

#[test]
fn a_fixed_view_frame_round_trips() {
    let mut frame = view_frame();
    frame.mode = ViewMode::Fixed;
    roundtrip(&frame);
    let json: serde_json::Value = serde_json::from_slice(&encode_json(&frame).unwrap()).unwrap();
    assert_eq!(json["mode"], "fixed");
}
