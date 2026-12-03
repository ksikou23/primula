use futures_util::StreamExt;
use gst::prelude::*;
use gst_plugin_webrtc_signalling::server::async_tungstenite::{
    tokio::connect_async,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::{HeaderValue, header::AUTHORIZATION},
    },
};
use gstreamer as gst;
use gstreamer_webrtc::{WebRTCDataChannel, WebRTCDataChannelState};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

struct TestProcess(Child);

impl Drop for TestProcess {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn start_sender(arguments: &[&str]) -> (TestProcess, serde_json::Value, mpsc::Receiver<String>) {
    let child = Command::new(env!("CARGO_BIN_EXE_primula-remote"))
        .args(arguments)
        .env("GST_DEBUG", "webrtc-signaller:7")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = TestProcess(child);
    let stdout = child.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    eprintln!("Failed to read sender output: {error}");
                    break;
                }
            }
        }
    });
    let line = receiver
        .recv_timeout(Duration::from_secs(15))
        .expect("signalling startup timed out");
    let ready: serde_json::Value = serde_json::from_str(&line).expect("missing signalling event");
    (child, ready, receiver)
}

fn stop_sender(child: &mut TestProcess, token: &str) {
    drop(child.0.stdin.take());
    let status = child.0.wait().unwrap();
    assert!(status.success(), "stream process did not stop cleanly");
    let mut stderr = String::new();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(!stderr.contains(token), "signalling token was logged");
}

fn wait_for_producer(ready: &serde_json::Value) {
    let port = ready["port"].as_u64().unwrap();
    let token = ready["token"].as_str().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let url = format!("ws://127.0.0.1:{port}");
        let mut request = url.as_str().into_client_request().unwrap();
        request.headers_mut().insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        let (mut socket, _) = connect_async(request).await.unwrap();
        let welcome = tokio::time::timeout(Duration::from_secs(5), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(welcome.to_text().unwrap()).unwrap()["type"],
            "welcome"
        );
        socket
            .send(Message::text(
                r#"{"type":"setPeerStatus","roles":["listener"],"meta":null}"#,
            ))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            assert!(
                tokio::time::Instant::now() < deadline,
                "producer did not register"
            );
            socket
                .send(Message::text(r#"{"type":"list"}"#))
                .await
                .unwrap();
            let response = tokio::time::timeout(Duration::from_secs(3), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let message: serde_json::Value =
                serde_json::from_str(response.to_text().unwrap()).unwrap();
            if message["type"] == "list"
                && message["producers"]
                    .as_array()
                    .is_some_and(|producers| !producers.is_empty())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        socket.close(None).await.unwrap();
    });
}

#[test]
fn synthetic_producer_registers_with_authenticated_signalling() {
    let (mut child, ready, _output) = start_sender(&["--webrtc-synthetic", "0"]);
    assert_eq!(ready["token"].as_str().unwrap().len(), 64);
    wait_for_producer(&ready);
    stop_sender(&mut child, ready["token"].as_str().unwrap());
}

struct TestPipeline(gst::Pipeline);

impl Drop for TestPipeline {
    fn drop(&mut self) {
        if let Err(error) = self.0.set_state(gst::State::Null) {
            eprintln!("failed to stop receiver: {error}");
        }
    }
}

fn receive_media(
    ready: &serde_json::Value,
    channel_sender: Option<mpsc::Sender<WebRTCDataChannel>>,
    after_receiving: impl FnOnce(),
) {
    gst::init().unwrap();
    gst::log::set_threshold_for_name("webrtc-signaller", gst::DebugLevel::Warning);
    let port = ready["port"].as_u64().unwrap();
    let token = ready["token"].as_str().unwrap();
    let pipeline = gst::parse::launch(
        "webrtcsrc name=receiver connect-to-first-producer=true stun-server=\"\" \
         receiver.video_0 ! queue ! video/x-raw ! fakesink name=video_check signal-handoffs=true sync=false \
         receiver.audio_0 ! queue ! audio/x-raw ! fakesink name=audio_check signal-handoffs=true sync=false",
    )
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let pipeline = TestPipeline(pipeline);
    let receiver = pipeline.0.by_name("receiver").unwrap();
    let signaller = receiver.property::<gst::glib::Object>("signaller");
    signaller.set_property("uri", format!("ws://127.0.0.1:{port}"));
    let headers = gst::Structure::builder("headers")
        .field("Authorization", format!("Bearer {token}"))
        .build();
    signaller.set_property("headers", headers);
    if let Some(channel_sender) = channel_sender {
        signaller.connect("webrtcbin-ready", false, move |values| {
            let webrtcbin = values[2].get::<gst::Element>().unwrap();
            let channel_sender = channel_sender.clone();
            webrtcbin.connect("on-data-channel", false, move |values| {
                let channel = values[1].get::<WebRTCDataChannel>().unwrap();
                if channel.label().as_deref() == Some("primula-input") {
                    let _ = channel_sender.send(channel);
                }
                None
            });
            None
        });
    }

    let video = Arc::new(AtomicUsize::new(0));
    let audio = Arc::new(AtomicUsize::new(0));
    for (name, count) in [
        ("video_check", video.clone()),
        ("audio_check", audio.clone()),
    ] {
        pipeline
            .0
            .by_name(name)
            .unwrap()
            .connect("handoff", false, move |_| {
                count.fetch_add(1, Ordering::Relaxed);
                None
            });
    }
    let bus = pipeline.0.bus().unwrap();
    pipeline.0.set_state(gst::State::Playing).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut after_receiving = Some(after_receiving);
    let mut target = (10, 10);
    while Instant::now() < deadline {
        if let Some(message) = bus.timed_pop_filtered(
            gst::ClockTime::from_mseconds(100),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        ) {
            match message.view() {
                gst::MessageView::Error(error) => {
                    panic!("receiver error: {} {:?}", error.error(), error.debug())
                }
                gst::MessageView::Eos(_) => panic!("receiver ended unexpectedly"),
                _ => unreachable!(),
            }
        }
        if video.load(Ordering::Relaxed) >= target.0 && audio.load(Ordering::Relaxed) >= target.1 {
            if let Some(callback) = after_receiving.take() {
                callback();
                target = (
                    video.load(Ordering::Relaxed) + 3,
                    audio.load(Ordering::Relaxed) + 3,
                );
            } else {
                return;
            }
        }
    }
    panic!(
        "media reception timed out: video={} audio={}",
        video.load(Ordering::Relaxed),
        audio.load(Ordering::Relaxed)
    );
}

#[test]
fn synthetic_media_is_received_through_authenticated_signalling() {
    let (mut child, ready, _output) = start_sender(&["--webrtc-synthetic", "0"]);
    wait_for_producer(&ready);
    receive_media(&ready, None, || {});
    stop_sender(&mut child, ready["token"].as_str().unwrap());
}

#[test]
#[ignore = "requires PRIMULA_TEST_HWND and PRIMULA_TEST_PID for a visible window"]
fn window_media_is_received_through_authenticated_signalling() {
    let hwnd = std::env::var("PRIMULA_TEST_HWND").unwrap();
    let pid = std::env::var("PRIMULA_TEST_PID").unwrap();
    let (mut child, ready, _output) = start_sender(&["--webrtc-window-check", "0", &hwnd, &pid]);
    wait_for_producer(&ready);
    receive_media(&ready, None, || {});
    stop_sender(&mut child, ready["token"].as_str().unwrap());
}

#[test]
#[ignore = "requires PRIMULA_TEST_HWND and PRIMULA_TEST_PID for a visible window"]
fn window_media_and_parent_input_work_together() {
    let hwnd = std::env::var("PRIMULA_TEST_HWND").unwrap();
    let pid = std::env::var("PRIMULA_TEST_PID").unwrap();
    let (mut child, ready, output) =
        start_sender(&["--webrtc-window-input-check", "0", &hwnd, &pid]);
    wait_for_producer(&ready);
    receive_media(&ready, None, || {
        let input = child.0.stdin.as_mut().unwrap();
        for (command, expected) in [
            (r#"{"action":"up"}"#, true),
            (r#"{"action":"unknown"}"#, false),
            (r#"{"action":"up"}"#, true),
        ] {
            writeln!(input, "{command}").unwrap();
            input.flush().unwrap();
            let response = output.recv_timeout(Duration::from_secs(5)).unwrap();
            let response: serde_json::Value = serde_json::from_str(&response).unwrap();
            assert_eq!(response["event"], "input");
            assert_eq!(response["ok"], expected);
            if !expected {
                assert!(response["error"].as_str().is_some());
            }
        }
    });
    stop_sender(&mut child, ready["token"].as_str().unwrap());
}

#[test]
#[ignore = "requires PRIMULA_TEST_HWND and PRIMULA_TEST_PID for a visible window"]
fn window_media_and_authenticated_data_input_work_together() {
    let hwnd = std::env::var("PRIMULA_TEST_HWND").unwrap();
    let pid = std::env::var("PRIMULA_TEST_PID").unwrap();
    let (mut child, ready, _output) =
        start_sender(&["--webrtc-window-data-check", "0", &hwnd, &pid]);
    wait_for_producer(&ready);

    for iteration in 0..2 {
        let (channel_tx, channel_rx) = mpsc::channel();
        receive_media(&ready, Some(channel_tx), || {
            let channel = channel_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("input data channel was not received");
            let deadline = Instant::now() + Duration::from_secs(5);
            while channel.ready_state() != WebRTCDataChannelState::Open {
                assert!(Instant::now() < deadline, "input data channel did not open");
                thread::sleep(Duration::from_millis(10));
            }
            let (response_tx, response_rx) = mpsc::channel();
            channel.connect_on_message_string(move |_, message| {
                if let Some(message) = message {
                    let _ = response_tx.send(message.to_owned());
                }
            });
            if iteration == 0 {
                let (other_tx, other_rx) = mpsc::channel();
                receive_media(&ready, Some(other_tx), || {
                    assert!(
                        matches!(
                            other_rx.recv_timeout(Duration::from_secs(1)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        ),
                        "another viewer received an input channel"
                    );
                });
            }
            for (command, expected) in [
                (r#"{"action":"up"}"#, true),
                (r#"{"action":"unknown"}"#, false),
                (r#"{"action":"up"}"#, true),
            ] {
                channel.send_string_full(Some(command)).unwrap();
                let response = response_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                let response: serde_json::Value = serde_json::from_str(&response).unwrap();
                assert_eq!(response["ok"], expected);
                if !expected {
                    assert!(response["error"].as_str().is_some());
                }
            }
            if iteration == 0 {
                let binary = gst::glib::Bytes::from_static(b"invalid");
                channel.send_data_full(Some(&binary)).unwrap();
                let deadline = Instant::now() + Duration::from_secs(5);
                while channel.ready_state() != WebRTCDataChannelState::Closed {
                    assert!(Instant::now() < deadline, "binary input was not rejected");
                    thread::sleep(Duration::from_millis(10));
                }
            } else {
                channel.close();
            }
        });
    }
    stop_sender(&mut child, ready["token"].as_str().unwrap());
}
