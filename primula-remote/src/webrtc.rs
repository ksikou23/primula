use crate::{
    H264_ENCODERS, capture,
    client_requests::StreamQuality,
    remote_server::{AuthServer, Lifetime},
    signalling::Signalling,
    signalling_proxy::{StreamEndReason, Upstream, UpstreamRegistry},
};
use gst::prelude::*;
use gstreamer as gst;
#[cfg(windows)]
use std::io::BufRead;
use std::{
    error::Error,
    io::{self, IsTerminal, Read, Write},
    net::IpAddr,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const TEST_DURATION: Duration = Duration::from_secs(60);
const WINDOW_UNAVAILABLE_GRACE: Duration = Duration::from_secs(3);
const RESIZE_STALL_TIMEOUT: Duration = Duration::from_secs(2);
const RESIZE_RECOVERY_WINDOW: Duration = Duration::from_secs(30);

#[derive(Default)]
struct CaptureProgress {
    size: Option<(i32, i32)>,
    resized_at: Option<Instant>,
    last_frame: Option<Instant>,
    recovery_attempted: bool,
}

impl CaptureProgress {
    fn caps(&mut self, size: (i32, i32), now: Instant) {
        if self.size.is_some_and(|previous| previous != size) {
            self.resized_at = Some(now);
            self.recovery_attempted = false;
        }
        self.size = Some(size);
    }

    fn frame(&mut self, now: Instant) {
        self.last_frame = Some(now);
    }

    fn should_recover(&mut self, now: Instant) -> bool {
        let Some(resized_at) = self.resized_at else {
            return false;
        };
        if self.recovery_attempted || now.duration_since(resized_at) > RESIZE_RECOVERY_WINDOW {
            return false;
        }
        let last_progress = self
            .last_frame
            .map_or(resized_at, |frame| frame.max(resized_at));
        if now.duration_since(last_progress) < RESIZE_STALL_TIMEOUT {
            return false;
        }
        self.recovery_attempted = true;
        true
    }
}

fn restart_video_source(source: &gst::Element) -> Result<(), Box<dyn Error>> {
    source
        .set_state(gst::State::Null)
        .map_err(|error| format!("Failed to stop video capture for recovery: {error}"))?;
    source
        .sync_state_with_parent()
        .map_err(|error| format!("Failed to restart video capture: {error}"))?;
    Ok(())
}

fn monitor_video_source(
    source: &gst::Element,
) -> Result<Arc<Mutex<CaptureProgress>>, Box<dyn Error>> {
    let pad = source
        .static_pad("src")
        .ok_or("Video capture source pad missing")?;
    let progress = Arc::new(Mutex::new(CaptureProgress::default()));
    if let Some(caps) = pad.current_caps()
        && let Some(caps) = caps.structure(0)
        && let (Ok(width), Ok(height)) = (caps.get::<i32>("width"), caps.get::<i32>("height"))
    {
        progress
            .lock()
            .map_err(|error| format!("Failed to monitor video capture: {error}"))?
            .caps((width, height), Instant::now());
    }
    let progress_for_probe = Arc::clone(&progress);
    pad.add_probe(
        gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_DOWNSTREAM,
        move |_, info| {
            let mut progress = match progress_for_probe.lock() {
                Ok(progress) => progress,
                Err(error) => {
                    eprintln!("Failed to monitor video capture: {error}");
                    return gst::PadProbeReturn::Remove;
                }
            };
            match &info.data {
                Some(gst::PadProbeData::Buffer(_)) => progress.frame(Instant::now()),
                Some(gst::PadProbeData::Event(event)) => {
                    if let gst::EventView::Caps(event) = event.view()
                        && let Some(caps) = event.caps().structure(0)
                        && let (Ok(width), Ok(height)) =
                            (caps.get::<i32>("width"), caps.get::<i32>("height"))
                    {
                        eprintln!(
                            "Remote capture: {width}x{height}, pixel aspect {}",
                            caps.get::<gst::Fraction>("pixel-aspect-ratio")
                                .unwrap_or(gst::Fraction::new(1, 1))
                        );
                        progress.caps((width, height), Instant::now());
                    }
                }
                _ => {}
            }
            gst::PadProbeReturn::Ok
        },
    )
    .ok_or("Failed to monitor video capture")?;
    Ok(progress)
}

fn monitor_encoder_format(
    encoder: &gst::Element,
    requests: mpsc::Sender<Result<gst::Pad, String>>,
) -> Result<(), String> {
    let pad = encoder
        .static_pad("src")
        .ok_or("Video encoder source pad missing")?;
    let previous_size = Mutex::new(None);
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |pad, info| {
        if let Some(gst::PadProbeData::Event(event)) = &info.data
            && let gst::EventView::Caps(event) = event.view()
            && let Some(caps) = event.caps().structure(0)
            && let (Ok(width), Ok(height)) = (caps.get::<i32>("width"), caps.get::<i32>("height"))
        {
            let aspect = caps
                .get::<gst::Fraction>("pixel-aspect-ratio")
                .unwrap_or(gst::Fraction::new(1, 1));
            let size = (width, height, aspect);
            let Ok(mut previous_size) = previous_size.lock() else {
                eprintln!("Failed to monitor video encoder format");
                return gst::PadProbeReturn::Remove;
            };
            if *previous_size != Some(size) {
                eprintln!("Remote encoded video: {width}x{height}, pixel aspect {aspect}");
            }
            // A new keyframe carries the updated H.264 headers to existing viewers.
            if previous_size.is_some_and(|previous| previous != size)
                && requests.send(Ok(pad.clone())).is_err()
            {
                eprintln!("Failed to request a keyframe after video resize");
                return gst::PadProbeReturn::Remove;
            }
            *previous_size = Some(size);
        }
        gst::PadProbeReturn::Ok
    })
    .ok_or("Failed to monitor video encoder format")?;
    Ok(())
}

/// Skips frames when converting and encoding cannot keep up with the stream's frame rate.
/// `webrtcsink` queues up to 500 ms of frames for each viewer, which would otherwise stay full and
/// delay the video by that long. One newer frame may wait, since frames can arrive in pairs when the
/// system timer is coarse, and skipping one of each pair would lower the frame rate.
fn skip_outdated_frames(encoder: &gst::Element, source_name: &str) -> Result<(), String> {
    let source = encoder
        .parent()
        .and_then(|parent| parent.downcast::<gst::Bin>().ok())
        .and_then(|pipeline| pipeline.by_name(source_name))
        .ok_or("Video encoder source missing")?;
    let queue = source.downgrade();
    source
        .static_pad("src")
        .ok_or("Video encoder source pad missing")?
        .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            let newer_frames_wait = queue
                .upgrade()
                .is_some_and(|queue| queue.property::<u64>("current-level-buffers") > 1);
            if newer_frames_wait {
                gst::PadProbeReturn::Drop
            } else {
                gst::PadProbeReturn::Ok
            }
        })
        .ok_or("Failed to monitor video encoder source")?;
    Ok(())
}

/// Replaces frames whose size differs from the encoder's input size with blank frames. During
/// discovery, `webrtcsink` keeps the first size when the window is resized, and a smaller frame can
/// crash the encoder. The video encoded by discovery is not shown, so its content does not matter.
fn blank_mismatched_frames(encoder: &gst::Element) -> Result<(), String> {
    encoder
        .static_pad("sink")
        .ok_or("Video encoder sink pad missing")?
        .add_probe(gst::PadProbeType::BUFFER, |pad, info| {
            if let Some(gst::PadProbeData::Buffer(buffer)) = &mut info.data
                && let Some(meta) = buffer.meta::<gstreamer_video::VideoMeta>()
                && let Some(caps) = pad.current_caps()
                && let Ok(video) = gstreamer_video::VideoInfo::from_caps(&caps)
                && (meta.width(), meta.height()) != (video.width(), video.height())
            {
                let mut blank = gst::Buffer::from_mut_slice(vec![0_u8; video.size()]);
                let timing = blank.make_mut();
                timing.set_pts(buffer.pts());
                timing.set_duration(buffer.duration());
                *buffer = blank;
            }
            gst::PadProbeReturn::Ok
        })
        .ok_or("Failed to monitor video encoder input")?;
    Ok(())
}

fn video_mitigation_caps(
    info: &gstreamer_video::VideoInfo,
    bitrate: i32,
    downscaled: bool,
    downsampled: bool,
) -> gst::Caps {
    let mut structure = gst::Structure::new_empty("video/x-raw");
    structure.set("pixel-aspect-ratio", gst::Fraction::new(1, 1));
    structure.set("width", gst::IntRange::with_step(2, i32::MAX - 1, 2));
    // Unlike the sink's default, allow the scaler to follow the current aspect ratio, and keep the
    // full resolution down to 1.5 Mbps instead of 2 Mbps. The data saver quality encodes at almost
    // exactly 2 Mbps, so small changes would otherwise switch the resolution back and forth.
    if downscaled {
        let height = if bitrate < 1_000_000 {
            360
        } else if bitrate < 1_500_000 {
            720
        } else {
            info.height() as i32
        };
        structure.set(
            "height",
            gst::IntRange::new(1, height.min(info.height() as i32)),
        );
    }
    if bitrate < 500_000 && downsampled {
        let fps = info.fps() * gst::Fraction::new(1, 2);
        if fps.numer() != 0 {
            structure.set("framerate", fps);
        }
    }
    gst::Caps::builder_full_with_any_features()
        .structure(structure)
        .build()
}

#[derive(Debug)]
struct WindowClosed;

impl std::fmt::Display for WindowClosed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("The selected game window was closed")
    }
}

impl Error for WindowClosed {}

/// No device used the stream for the time set on the PC, which is a normal end of its stream.
#[derive(Debug)]
struct StreamIdle;

impl std::fmt::Display for StreamIdle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("No device used the stream")
    }
}

impl Error for StreamIdle {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    None,
    #[cfg(windows)]
    Parent,
    #[cfg(windows)]
    DataChannel,
}

/// The PC's addresses a stream offers for ICE, which decide the routes its media can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IceNetworks {
    /// Every address, for streams whose viewers are on this PC.
    All,
    /// Only Tailscale addresses, so media stays inside the tailnet's tunnels.
    Tailnet,
}

/// The addresses among `local` that `networks` allows, or `None` when all are allowed.
fn ice_addresses(
    networks: IceNetworks,
    local: impl IntoIterator<Item = IpAddr>,
) -> Option<Vec<IpAddr>> {
    match networks {
        IceNetworks::All => None,
        IceNetworks::Tailnet => {
            let mut addresses = Vec::new();
            for address in local {
                if crate::tailscale::is_tailnet_address(address) && !addresses.contains(&address) {
                    addresses.push(address);
                }
            }
            Some(addresses)
        }
    }
}

/// Limits the ICE candidates of every consumer to the addresses `networks` allows.
fn restrict_ice_addresses(
    sink: &gst::Element,
    networks: IceNetworks,
) -> Result<(), Box<dyn Error>> {
    let local = if_addrs::get_if_addrs()?
        .into_iter()
        .map(|interface| interface.ip());
    let Some(addresses) = ice_addresses(networks, local) else {
        return Ok(());
    };
    if addresses.is_empty() {
        return Err("No Tailscale address is available for streaming".into());
    }
    let addresses: Vec<String> = addresses.iter().map(IpAddr::to_string).collect();
    // The agent gathers candidates only on the addresses added before negotiation starts.
    sink.connect("consumer-added", false, move |values| {
        let webrtcbin = values[2]
            .get::<gst::Element>()
            .expect("consumer-added webrtcbin");
        let agent = webrtcbin.property::<gst::Object>("ice-agent");
        for address in &addresses {
            if !agent.emit_by_name::<bool>("add-local-ip-address", &[address]) {
                eprintln!("Failed to limit ICE candidates to {address}");
            }
        }
        None
    });
    Ok(())
}

pub struct AuthConfig<'a> {
    pub origin: &'a str,
    pub database: &'a Path,
    pub port: u16,
    pub assets: Option<&'a Path>,
}

fn video_encoder_rank(name: &str) -> gst::Rank {
    H264_ENCODERS
        .iter()
        .position(|allowed| *allowed == name)
        .map(|index| gst::Rank::from(300 - index as i32))
        .unwrap_or(gst::Rank::NONE)
}

fn configure_video_encoders() -> Result<(), Box<dyn Error>> {
    let factories = gst::ElementFactory::factories_with_type(
        gst::ElementFactoryType::VIDEO_ENCODER,
        gst::Rank::NONE,
    );
    for factory in factories {
        let name = factory.name();
        factory.set_rank(video_encoder_rank(name.as_str()));
    }

    if !H264_ENCODERS
        .iter()
        .any(|name| gst::ElementFactory::find(name).is_some())
    {
        return Err("No supported H.264 encoder factory is available".into());
    }
    Ok(())
}

struct RunningPipeline(gst::Pipeline);

#[derive(Debug)]
struct PipelineStartError(String);

impl std::fmt::Display for PipelineStartError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for PipelineStartError {}

impl Drop for RunningPipeline {
    fn drop(&mut self) {
        if let Err(error) = self.0.set_state(gst::State::Null) {
            eprintln!("Failed to stop WebRTC pipeline: {error}");
        }
    }
}

fn start_pipeline(pipeline: &gst::Pipeline, bus: &gst::Bus) -> Result<(), Box<dyn Error>> {
    if let Err(error) = pipeline.set_state(gst::State::Playing) {
        if let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(details) = message.view()
        {
            return Err(Box::new(PipelineStartError(format!(
                "WebRTC pipeline failed to start: {} ({:?}, source: {})",
                details.error(),
                details.debug(),
                message
                    .src()
                    .map(|source| source.path_string())
                    .unwrap_or_default()
            ))));
        }
        return Err(Box::new(PipelineStartError(format!(
            "WebRTC pipeline failed to start: {error}"
        ))));
    }
    Ok(())
}

#[cfg(windows)]
fn read_input_commands(
    mut input: impl BufRead,
    sender: mpsc::SyncSender<io::Result<Option<Vec<u8>>>>,
) {
    loop {
        let mut line = Vec::new();
        let result = (&mut input)
            .take(crate::input::MAX_COMMAND_BYTES + 1)
            .read_until(b'\n', &mut line)
            .and_then(|read| {
                if read as u64 > crate::input::MAX_COMMAND_BYTES {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Input command exceeds size limit",
                    ))
                } else if read == 0 {
                    Ok(None)
                } else {
                    Ok(Some(line))
                }
            });
        let finished = !matches!(result, Ok(Some(_)));
        if sender.send(result).is_err() || finished {
            break;
        }
    }
}

pub fn run(
    source: capture::CaptureSource,
    port: u16,
    input_mode: InputMode,
    auth_config: Option<AuthConfig<'_>>,
) -> Result<(), Box<dyn Error>> {
    run_with_lifetime(source, port, input_mode, auth_config, Lifetime::Diagnostic)
}

#[cfg(windows)]
pub fn serve_window(
    hwnd: usize,
    pid: u32,
    auth_config: AuthConfig<'_>,
) -> Result<(), Box<dyn Error>> {
    run_with_lifetime(
        capture::CaptureSource::Window { hwnd, pid },
        0,
        InputMode::DataChannel,
        Some(auth_config),
        Lifetime::Managed,
    )
}

struct Stream {
    #[cfg(windows)]
    data_input: Option<crate::data_input::DataInput>,
    pipeline: RunningPipeline,
    eligibility: Option<capture::CaptureEligibility>,
    signalling: Signalling,
    #[cfg(windows)]
    controller: Option<crate::input::WindowController>,
    source: capture::CaptureSource,
    input_mode: InputMode,
    bus: gst::Bus,
    unexpected_rx: mpsc::Receiver<String>,
    keyframe_rx: mpsc::Receiver<Result<gst::Pad, String>>,
    capture_progress: Option<Arc<Mutex<CaptureProgress>>>,
    unavailable_since: Option<Instant>,
    video_suspended: bool,
    #[cfg(windows)]
    placement: crate::window_placement::WindowPlacement,
    #[cfg(windows)]
    power_request: Option<crate::power_request::PowerRequest>,
    #[cfg(windows)]
    timer_resolution: Option<crate::timer_resolution::TimerResolution>,
    quality: StreamQuality,
    /// Ends the stream after this long without input from a device.
    #[cfg(windows)]
    idle_limit: Option<Duration>,
    stopped: bool,
}

/// Window capture delivers frames only when the window changes, but `webrtcsink` needs several
/// before it accepts viewers, so `imagefreeze` repeats the latest frame at the stream's frame rate.
/// `download` moves captured windows out of GPU memory. FEC is off because `webrtcsink` gives it up
/// to a third of the bitrate near the maximum, which blurred the video after fades; lost packets are
/// still retransmitted. `stream_volume` lets the controlling device make the audio louder than the
/// game plays it, which the PC's volume mixer cannot.
fn stream_description(
    source: capture::CaptureSource,
    quality: StreamQuality,
    download: bool,
) -> String {
    let framerate = quality.framerate();
    let (video, audio) = capture::sources(source, framerate, download);
    let start_bitrate = quality.start_bitrate();
    let min_bitrate = quality.min_bitrate();
    let max_bitrate = quality.max_bitrate();
    format!(
        "webrtcsink name=s stun-server=\"\" video-caps=\"video/x-h264\" do-fec=false \
         start-bitrate={start_bitrate} min-bitrate={min_bitrate} max-bitrate={max_bitrate} \
         {video} ! imagefreeze is-live=true allow-replace=true ! video/x-raw(ANY),framerate={framerate}/1 \
         ! queue ! videoconvert ! s. \
         {audio} ! queue ! audioconvert ! volume name=stream_volume ! audioconvert ! audioresample ! s."
    )
}

impl Stream {
    #[allow(clippy::too_many_arguments)]
    fn start(
        source: capture::CaptureSource,
        port: u16,
        input_mode: InputMode,
        registry: Option<Arc<UpstreamRegistry>>,
        audit: Option<Arc<crate::audit::AuditLog>>,
        preferred_device: Option<String>,
        quality: StreamQuality,
        networks: IceNetworks,
    ) -> Result<Self, Box<dyn Error>> {
        #[cfg(not(windows))]
        let _ = &audit;
        #[cfg(windows)]
        let mut controller = if input_mode != InputMode::None {
            match source {
                capture::CaptureSource::Window { hwnd, pid } => {
                    Some(crate::input::WindowController::new(hwnd, pid)?)
                }
                capture::CaptureSource::Synthetic => {
                    return Err("Synthetic video does not support input".into());
                }
            }
        } else {
            None
        };
        if let capture::CaptureSource::Window { hwnd, pid } = source {
            capture::validate_window(hwnd, pid)?;
            // Window placement is compared with display bounds in physical pixels.
            #[cfg(windows)]
            crate::input::enable_dpi_awareness()?;
        }
        gst::init()?;
        // The signaller logs request headers at high GStreamer debug levels.
        gst::log::set_threshold_for_name("webrtc-signaller", gst::DebugLevel::Warning);
        configure_video_encoders()?;
        let signalling = Signalling::start(port)?;
        // Declared before the pipeline so a startup failure restores the style after capture stops.
        let eligibility = capture::CaptureEligibility::acquire(source)?;
        // `nvh264enc`, which is preferred where it exists, does not take Direct3D 11 memory. For the
        // others, downloading and uploading each frame can take as long as encoding it.
        let download = gst::ElementFactory::find("nvh264enc").is_some();
        let pipeline = gst::parse::launch(&stream_description(source, quality, download))?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "WebRTC pipeline could not be created")?;
        let pipeline = RunningPipeline(pipeline);
        let sink = pipeline.0.by_name("s").ok_or("WebRTC sink missing")?;
        restrict_ice_addresses(&sink, networks)?;
        let mitigation_property = sink
            .find_property("enable-mitigation-modes")
            .ok_or("WebRTC mitigation modes missing")?;
        let mitigation_flags = gst::glib::FlagsClass::with_type(mitigation_property.value_type())
            .ok_or("Invalid WebRTC mitigation modes")?;
        if mitigation_flags.value_by_nick("downscaled").is_none()
            || mitigation_flags.value_by_nick("downsampled").is_none()
        {
            return Err("Unsupported WebRTC mitigation modes".into());
        }
        sink.connect("configure-mitigation-caps", false, move |values| {
            let info = values[2]
                .get::<gstreamer_video::VideoInfo>()
                .expect("mitigation video info");
            let bitrate = values[3].get::<i32>().expect("mitigation bitrate");
            Some(
                video_mitigation_caps(
                    &info,
                    bitrate,
                    mitigation_flags.is_set_by_nick(&values[4], "downscaled"),
                    mitigation_flags.is_set_by_nick(&values[4], "downsampled"),
                )
                .to_value(),
            )
        });
        let capture_progress = if matches!(source, capture::CaptureSource::Window { .. }) {
            let video_source = pipeline
                .0
                .by_name("video_source")
                .ok_or("Video capture source missing")?;
            Some(monitor_video_source(&video_source)?)
        } else {
            None
        };
        #[cfg(windows)]
        let data_input = if input_mode == InputMode::DataChannel {
            let capture::CaptureSource::Window { hwnd, pid } = source else {
                return Err("Window input requires a window source".into());
            };
            Some(crate::data_input::DataInput::new(
                controller.take().ok_or("Input controller missing")?,
                &sink,
                pipeline
                    .0
                    .by_name("stream_volume")
                    .ok_or("Stream volume missing")?,
                registry,
                audit,
                preferred_device,
                hwnd,
                pid,
            ))
        } else {
            None
        };
        let signaller = sink.property::<gst::glib::Object>("signaller");
        signaller.set_property("uri", format!("ws://127.0.0.1:{}", signalling.port));
        let headers = gst::Structure::builder("headers")
            .field("Authorization", format!("Bearer {}", signalling.token()))
            .build();
        signaller.set_property("headers", headers);
        let (unexpected_tx, unexpected_rx) = mpsc::channel::<String>();
        let (keyframe_tx, keyframe_rx) = mpsc::channel();
        sink.connect("encoder-setup", false, move |values| {
            let consumer = values[1].get::<String>().expect("encoder-setup consumer");
            let pad_name = values[2].get::<String>().expect("encoder-setup pad name");
            let encoder = values[3]
                .get::<gst::Element>()
                .expect("encoder-setup element");
            let name = encoder
                .factory()
                .map(|factory| factory.name().to_string())
                .unwrap_or_else(|| "<unknown>".to_owned());
            eprintln!("encoder: pad={pad_name} element={name}");
            if pad_name.starts_with("audio_") && name == "opusenc" {
                encoder.set_property("bitrate", 256_000_i32);
            }
            // Fades to and from black look noisy at a limited bitrate. Spatial adaptive quantization
            // gives more bits to the flat dark areas where the noise shows, and two passes spread the
            // bits of a scene change better. Weighted prediction, made for fades, is not allowed in
            // the constrained baseline profile that streams use.
            if pad_name.starts_with("video_") && name == "nvh264enc" {
                encoder.set_property("spatial-aq", true);
                encoder.set_property_from_str("multi-pass", "two-pass");
            }
            if pad_name.starts_with("video_") && !H264_ENCODERS.contains(&name.as_str()) {
                let _ = unexpected_tx.send(name);
            } else if pad_name.starts_with("video_") && consumer == "discovery" {
                if let Err(error) = blank_mismatched_frames(&encoder) {
                    let _ = keyframe_tx.send(Err(error));
                }
            } else if pad_name.starts_with("video_")
                && let Err(error) = monitor_encoder_format(&encoder, keyframe_tx.clone())
                    .and_then(|()| skip_outdated_frames(&encoder, &pad_name))
            {
                let _ = keyframe_tx.send(Err(error));
            }
            Some(false.to_value())
        });
        // Sleep would end the stream, and a game being watched may receive no input for a while.
        #[cfg(windows)]
        let power_request = crate::power_request::PowerRequest::acquire()
            .inspect_err(|error| eprintln!("{error}"))
            .ok();
        #[cfg(windows)]
        let timer_resolution = crate::timer_resolution::TimerResolution::acquire()
            .inspect_err(|error| eprintln!("{error}"))
            .ok();
        let bus = pipeline.0.bus().ok_or("WebRTC pipeline has no bus")?;
        if let Err(error) = start_pipeline(&pipeline.0, &bus) {
            if let Err(cleanup) = pipeline.0.set_state(gst::State::Null) {
                return Err(format!(
                    "{error}; failed to stop pipeline after startup failure: {cleanup}"
                )
                .into());
            }
            return Err(error);
        }
        Ok(Self {
            #[cfg(windows)]
            data_input,
            pipeline,
            eligibility: Some(eligibility),
            signalling,
            #[cfg(windows)]
            controller,
            source,
            input_mode,
            bus,
            unexpected_rx,
            keyframe_rx,
            capture_progress,
            unavailable_since: None,
            video_suspended: false,
            #[cfg(windows)]
            placement: Default::default(),
            #[cfg(windows)]
            power_request,
            #[cfg(windows)]
            timer_resolution,
            quality,
            #[cfg(windows)]
            idle_limit: None,
            stopped: false,
        })
    }

    fn upstream(&self) -> Result<Upstream, String> {
        if self.stopped {
            return Err("WebRTC stream is stopped".to_owned());
        }
        Ok(Upstream {
            port: self.signalling.port,
            token: self.signalling.token().to_owned(),
        })
    }

    fn window_closed(&self) -> bool {
        #[cfg(windows)]
        if let capture::CaptureSource::Window { hwnd, pid } = self.source {
            return capture::window_closed(hwnd, pid);
        }
        false
    }

    /// A minimized window has an empty client area, which makes the capture source renegotiate
    /// invalid caps repeatedly, so the source is stopped until the window is restored.
    #[cfg(windows)]
    fn suspend_video_while_minimized(&mut self, hwnd: usize) -> Result<(), Box<dyn Error>> {
        let minimized = capture::window_minimized(hwnd);
        if minimized == self.video_suspended {
            return Ok(());
        }
        let source = self
            .pipeline
            .0
            .by_name("video_source")
            .ok_or("Video capture source missing")?;
        if minimized {
            source
                .set_state(gst::State::Null)
                .map_err(|error| format!("Failed to suspend video capture: {error}"))?;
        } else {
            source
                .sync_state_with_parent()
                .map_err(|error| format!("Failed to resume video capture: {error}"))?;
        }
        self.video_suspended = minimized;
        Ok(())
    }

    fn check(&mut self) -> Result<(), Box<dyn Error>> {
        if self.stopped {
            return Err("WebRTC stream is stopped".into());
        }
        self.signalling.check()?;
        #[cfg(windows)]
        if let Some(controller) = self.controller.as_mut() {
            controller.release_if_unavailable()?;
        }
        #[cfg(windows)]
        if let Some(data_input) = self.data_input.as_mut() {
            data_input.check()?;
            if let Some(limit) = self.idle_limit
                && data_input.idle_for()? >= limit
            {
                return Err(Box::new(StreamIdle));
            }
        }
        if let Ok(name) = self.unexpected_rx.try_recv() {
            return Err(format!("Unexpected video encoder selected: {name}").into());
        }
        for request in self.keyframe_rx.try_iter() {
            let pad = request?;
            let event = gstreamer_video::UpstreamForceKeyUnitEvent::builder()
                .all_headers(true)
                .build();
            if !pad.send_event(event) {
                eprintln!("Video encoder did not accept the keyframe request");
            }
        }
        if let capture::CaptureSource::Window { hwnd, pid } = self.source {
            if self.window_closed() {
                return Err(Box::new(WindowClosed));
            }
            if let Err(error) = capture::validate_window_shown(hwnd, pid) {
                if self.window_closed() {
                    return Err(Box::new(WindowClosed));
                }
                let since = self.unavailable_since.get_or_insert_with(Instant::now);
                if since.elapsed() < WINDOW_UNAVAILABLE_GRACE {
                    return Ok(());
                }
                return Err(error);
            }
            self.unavailable_since = None;
            #[cfg(windows)]
            self.suspend_video_while_minimized(hwnd)?;
            #[cfg(windows)]
            if !self.video_suspended
                && let Err(error) = self.placement.keep_on_screen(hwnd)
            {
                eprintln!("{error}");
            }
        }
        if self.video_suspended {
            // No frames arrive while suspended, so a pending resize must not trigger recovery.
        } else if let Some(progress) = &self.capture_progress {
            let should_recover = progress
                .lock()
                .map_err(|error| format!("Failed to monitor video capture: {error}"))?
                .should_recover(Instant::now());
            if should_recover {
                eprintln!("Video capture stalled after a size change; restarting capture");
                let source = self
                    .pipeline
                    .0
                    .by_name("video_source")
                    .ok_or("Video capture source missing")?;
                restart_video_source(&source)?;
            }
        }
        if let Some(message) = self.bus.timed_pop_filtered(
            gst::ClockTime::from_mseconds(if self.input_mode != InputMode::None {
                10
            } else {
                100
            }),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        ) {
            match message.view() {
                gst::MessageView::Error(error) => {
                    if self.window_closed() {
                        eprintln!(
                            "WebRTC pipeline stopped as the game window closed: {} ({:?})",
                            error.error(),
                            error.debug()
                        );
                        return Err(Box::new(WindowClosed));
                    }
                    return Err(format!(
                        "WebRTC pipeline error: {} ({:?})",
                        error.error(),
                        error.debug()
                    )
                    .into());
                }
                gst::MessageView::Eos(_) if self.window_closed() => {
                    return Err(Box::new(WindowClosed));
                }
                gst::MessageView::Eos(_) => return Err("WebRTC pipeline ended unexpectedly".into()),
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<(), String> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        let mut errors = Vec::new();
        #[cfg(windows)]
        if let Some(data_input) = &self.data_input
            && let Err(error) = data_input.stop()
        {
            errors.push(format!("Failed to release data-channel input: {error}"));
        }
        #[cfg(windows)]
        if let Some(controller) = self.controller.as_mut()
            && let Err(error) = controller.release()
        {
            errors.push(format!("Failed to release parent input: {error}"));
        }
        if let Err(error) = self.pipeline.0.set_state(gst::State::Null) {
            errors.push(format!("Failed to stop WebRTC pipeline: {error}"));
        }
        self.eligibility = None;
        #[cfg(windows)]
        {
            self.power_request = None;
            self.timer_resolution = None;
        }
        self.signalling.stop();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("{error}");
        }
    }
}

pub(crate) struct StreamManager {
    upstream: Arc<UpstreamRegistry>,
    audit: Option<Arc<crate::audit::AuditLog>>,
    stream: Option<Stream>,
    error: Option<String>,
}

impl StreamManager {
    pub(crate) fn new(
        upstream: Arc<UpstreamRegistry>,
        audit: Option<Arc<crate::audit::AuditLog>>,
    ) -> Self {
        Self {
            upstream,
            audit,
            stream: None,
            error: None,
        }
    }

    fn start(
        &mut self,
        source: capture::CaptureSource,
        mode: InputMode,
        preferred_device: Option<String>,
        quality: StreamQuality,
        networks: IceNetworks,
    ) -> Result<(), String> {
        if self.stream.is_some() {
            return Err("A stream is already running".to_owned());
        }
        let stream = Stream::start(
            source,
            0,
            mode,
            Some(Arc::clone(&self.upstream)),
            self.audit.clone(),
            preferred_device,
            quality,
            networks,
        )
        .map_err(|error| {
            if error.is::<PipelineStartError>() {
                eprintln!("{error}");
                "stream_start_failed".to_owned()
            } else {
                error.to_string()
            }
        })?;
        self.upstream.replace(Some(stream.upstream()?))?;
        self.stream = Some(stream);
        self.error = None;
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) fn start_window(
        &mut self,
        hwnd: usize,
        pid: u32,
        preferred_device: Option<String>,
        quality: StreamQuality,
        idle_stop_minutes: u32,
    ) -> Result<(), String> {
        if hwnd == 0 || pid == 0 {
            return Err("Window handle and process ID must be nonzero".to_owned());
        }
        self.start(
            capture::CaptureSource::Window { hwnd, pid },
            InputMode::DataChannel,
            preferred_device,
            quality,
            IceNetworks::Tailnet,
        )?;
        if let Some(stream) = self.stream.as_mut()
            && idle_stop_minutes > 0
        {
            stream.idle_limit = Some(Duration::from_secs(u64::from(idle_stop_minutes) * 60));
        }
        Ok(())
    }

    pub(crate) fn start_synthetic(&mut self) -> Result<(), String> {
        self.start(
            capture::CaptureSource::Synthetic,
            InputMode::None,
            None,
            StreamQuality::Standard,
            IceNetworks::All,
        )
    }

    pub(crate) fn stop(&mut self) -> Result<(), String> {
        self.stop_with_reason(StreamEndReason::Stopped)
    }

    pub(crate) fn stop_for_switch(
        &mut self,
        device_id: &str,
        confirmation: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        if self.stream.is_none() {
            return Err("No active stream".to_owned());
        }
        if let Some(revision) = self.upstream.prepare_switch(device_id, confirmation)? {
            return Ok(
                serde_json::json!({ "status": "confirmation_required", "confirmation": revision }),
            );
        }
        if self.stream.is_some() {
            self.record_end(StreamEndReason::Switched);
        }
        if let Some(mut stream) = self.stream.take()
            && let Err(error) = stream.stop()
        {
            self.upstream.end(StreamEndReason::Failed)?;
            return Err(error);
        }
        self.error = None;
        Ok(serde_json::json!({ "status": "stopped" }))
    }

    /// Records why the stream ended. The device that asked to stop it is recorded with its request.
    fn record_end(&self, reason: StreamEndReason) {
        if let Some(audit) = &self.audit {
            audit.record_now(crate::audit::Event {
                severity: crate::audit::Severity::Info,
                kind: "stream_ended",
                device_id: None,
                device_name: None,
                source: crate::audit::PC_SOURCE,
                detail: Some(serde_json::json!({ "reason": reason })),
            });
        }
    }

    fn stop_with_reason(&mut self, reason: StreamEndReason) -> Result<(), String> {
        if self.stream.is_some() {
            self.record_end(reason);
        }
        let unpublished = if self.stream.is_some() {
            self.upstream.end(reason)
        } else {
            self.upstream.replace(None)
        };
        let stopped = match self.stream.take() {
            Some(mut stream) => stream.stop(),
            None => Ok(()),
        };
        if let Err(error) = stopped {
            if let Err(reset_error) = self.upstream.end(StreamEndReason::Failed) {
                return Err(format!(
                    "{error}; failed to report stream failure: {reset_error}"
                ));
            }
            if let Err(unpublish_error) = unpublished {
                return Err(format!("{unpublish_error}; {error}"));
            }
            return Err(error);
        }
        unpublished?;
        self.error = None;
        Ok(())
    }

    pub(crate) fn check(&mut self) -> Result<(), String> {
        if let Some(stream) = self.stream.as_mut()
            && let Err(error) = stream.check()
        {
            let window_closed = error.is::<WindowClosed>() || stream.window_closed();
            let idle = !window_closed && error.is::<StreamIdle>();
            if window_closed {
                eprintln!("WebRTC stream ended because the game window closed: {error}");
            } else if idle {
                eprintln!("WebRTC stream ended: {error}");
            } else {
                eprintln!("WebRTC stream failed: {error}");
            }
            let mut reason = error.to_string();
            let end_reason = if window_closed {
                StreamEndReason::WindowClosed
            } else if idle {
                StreamEndReason::Idle
            } else {
                StreamEndReason::Failed
            };
            if let Err(error) = self.stop_with_reason(end_reason) {
                reason.push_str(&format!("; failed to stop stream: {error}"));
                self.error = Some(reason);
                return Err(error);
            }
            if !window_closed && !idle {
                self.error = Some(reason);
            }
        }
        Ok(())
    }

    pub(crate) fn active(&self) -> bool {
        self.stream.is_some()
    }

    /// Whether the last stream ended because no device used it.
    pub(crate) fn ended_idle(&self) -> Result<bool, String> {
        Ok(self.upstream.status()?.1 == Some(StreamEndReason::Idle))
    }

    pub(crate) fn status(&self) -> serde_json::Value {
        let quality = self.stream.as_ref().map(|stream| stream.quality);
        serde_json::json!({ "active": self.active(), "error": self.error, "quality": quality })
    }
}

impl Drop for StreamManager {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("Failed to stop managed stream: {error}");
        }
    }
}

fn run_with_lifetime(
    source: capture::CaptureSource,
    port: u16,
    input_mode: InputMode,
    auth_config: Option<AuthConfig<'_>>,
    lifetime: Lifetime,
) -> Result<(), Box<dyn Error>> {
    if io::stdout().is_terminal() {
        return Err(
            "WebRTC test requires stdout to be connected to a trusted parent process".into(),
        );
    }
    // A window served through Tailscale keeps its media inside the tailnet, as in Primula.
    let networks = match (source, &auth_config) {
        (capture::CaptureSource::Window { .. }, Some(_)) => IceNetworks::Tailnet,
        _ => IceNetworks::All,
    };
    let mut stream = Stream::start(
        source,
        port,
        input_mode,
        None,
        None,
        None,
        StreamQuality::Standard,
        networks,
    )?;
    let auth_server = match auth_config {
        Some(config) => Some(AuthServer::start(
            config.origin,
            config.database,
            config.port,
            Some(stream.upstream()?),
            config.assets,
            lifetime,
            None,
        )?),
        None => None,
    };
    if auth_server.is_none() {
        let mut output = io::stdout().lock();
        let ready = serde_json::json!({
            "event": "signalling",
            "port": stream.signalling.port,
            "token": stream.signalling.token(),
        });
        serde_json::to_writer(&mut output, &ready)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    let stop_rx = if auth_server.is_none() {
        let (stop_tx, stop_rx) = mpsc::sync_channel::<io::Result<Option<Vec<u8>>>>(8);
        thread::spawn(move || {
            #[cfg(windows)]
            if input_mode == InputMode::Parent {
                read_input_commands(io::stdin().lock(), stop_tx);
                return;
            }
            let mut byte = [0];
            let result = io::stdin().read(&mut byte).map(|_| None);
            let _ = stop_tx.send(result);
        });
        Some(stop_rx)
    } else {
        None
    };
    let deadline = match lifetime {
        Lifetime::Diagnostic => Some(Instant::now() + TEST_DURATION),
        Lifetime::Managed => None,
    };
    let result = (|| -> Result<(), Box<dyn Error>> {
        while deadline.is_none_or(|deadline| Instant::now() < deadline) {
            if let Some(stop_rx) = &stop_rx {
                match stop_rx.try_recv() {
                    Ok(Ok(None)) => return Ok(()),
                    #[cfg(windows)]
                    Ok(Ok(Some(message))) => {
                        let controller =
                            stream.controller.as_mut().ok_or("Input is not enabled")?;
                        let result = controller.handle_message(&message)?;
                        let error = result.as_ref().err().map(|error| error.to_string());
                        let mut output = io::stdout().lock();
                        serde_json::to_writer(
                            &mut output,
                            &serde_json::json!({
                                "event": "input",
                                "ok": result.is_ok(),
                                "error": error,
                            }),
                        )?;
                        output.write_all(b"\n")?;
                        output.flush()?;
                    }
                    #[cfg(not(windows))]
                    Ok(Ok(Some(_))) => {
                        return Err("Window input is only supported on Windows".into());
                    }
                    Ok(Err(error)) => return Err(error.into()),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("Parent input monitor stopped".into());
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            if let Some(auth_server) = &auth_server
                && auth_server.check()?
            {
                return Ok(());
            }
            stream.check()?;
        }
        Ok(())
    })();
    let stopped = stream.stop();
    if let Err(error) = result {
        if let Err(stop_error) = stopped {
            eprintln!("{stop_error}");
        }
        return Err(error);
    }
    stopped.map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_quality_sets_the_sink_bitrates() {
        gst::init().unwrap();
        for (quality, start_bitrate, min_bitrate, max_bitrate) in [
            (
                StreamQuality::Standard,
                8_000_000_u32,
                4_000_000_u32,
                40_000_000_u32,
            ),
            (StreamQuality::Saver, 2_048_000, 1_000, 3_000_000),
        ] {
            let pipeline = gst::parse::launch(&stream_description(
                capture::CaptureSource::Synthetic,
                quality,
                true,
            ))
            .unwrap()
            .downcast::<gst::Pipeline>()
            .unwrap();
            let sink = pipeline.by_name("s").unwrap();
            assert_eq!(sink.property::<u32>("start-bitrate"), start_bitrate);
            assert_eq!(sink.property::<u32>("min-bitrate"), min_bitrate);
            assert_eq!(sink.property::<u32>("max-bitrate"), max_bitrate);
            assert!(!sink.property::<bool>("do-fec"));
            let volume = pipeline.by_name("stream_volume").unwrap();
            assert_eq!(volume.factory().unwrap().name(), "volume");
            assert_eq!(volume.property::<f64>("volume"), 1.0);
        }
    }

    #[test]
    fn stream_quality_is_read_in_lowercase_and_defaults_to_standard() {
        assert_eq!(
            serde_json::from_str::<StreamQuality>("\"saver\"").unwrap(),
            StreamQuality::Saver
        );
        assert!(serde_json::from_str::<StreamQuality>("\"Saver\"").is_err());
        assert_eq!(StreamQuality::default(), StreamQuality::Standard);
    }

    #[test]
    fn mitigation_keeps_square_pixels_and_bitrate_limits() {
        gst::init().unwrap();
        let info =
            gstreamer_video::VideoInfo::builder(gstreamer_video::VideoFormat::I420, 1920, 1080)
                .fps(gst::Fraction::new(30, 1))
                .build()
                .unwrap();
        for (bitrate, max_height, fps) in [
            (499_999, 360, Some(gst::Fraction::new(15, 1))),
            (1_000_000, 720, None),
            (1_499_999, 720, None),
            (1_500_000, 1080, None),
        ] {
            let caps = video_mitigation_caps(&info, bitrate, true, true);
            let structure = caps.structure(0).unwrap();
            assert_eq!(
                structure
                    .get::<gst::Fraction>("pixel-aspect-ratio")
                    .unwrap(),
                gst::Fraction::new(1, 1)
            );
            assert_eq!(
                structure.get::<gst::IntRange<i32>>("height").unwrap().max(),
                max_height
            );
            assert_eq!(structure.get::<gst::Fraction>("framerate").ok(), fps);
        }
        let caps = video_mitigation_caps(&info, 300_000, false, false);
        let structure = caps.structure(0).unwrap();
        assert!(!structure.has_field("height"));
        assert!(!structure.has_field("framerate"));

        let info =
            gstreamer_video::VideoInfo::builder(gstreamer_video::VideoFormat::I420, 1920, 1080)
                .fps(gst::Fraction::new(60, 1))
                .build()
                .unwrap();
        let caps = video_mitigation_caps(&info, 499_999, true, true);
        assert_eq!(
            caps.structure(0)
                .unwrap()
                .get::<gst::Fraction>("framerate")
                .unwrap(),
            gst::Fraction::new(30, 1)
        );
    }

    #[test]
    fn mitigation_scales_within_bitrate_limit_without_upscaling() {
        gst::init().unwrap();
        let info =
            gstreamer_video::VideoInfo::builder(gstreamer_video::VideoFormat::I420, 1920, 1080)
                .fps(gst::Fraction::new(30, 1))
                .build()
                .unwrap();
        for (source_width, source_height, bitrate, expected_width, expected_height) in [
            (1920, 1080, 900_000, 640, 360),
            (1440, 1080, 1_400_000, 960, 720),
            (640, 360, 2_000_000, 640, 360),
        ] {
            let description = format!(
                "videotestsrc num-buffers=1 ! video/x-raw,width={source_width},height={source_height},framerate=30/1 \
                 ! videoscale ! capsfilter name=limit ! fakesink"
            );
            let pipeline = gst::parse::launch(&description)
                .unwrap()
                .downcast::<gst::Pipeline>()
                .unwrap();
            let pipeline = RunningPipeline(pipeline);
            let filter = pipeline.0.by_name("limit").unwrap();
            filter.set_property("caps", video_mitigation_caps(&info, bitrate, true, true));
            pipeline.0.set_state(gst::State::Playing).unwrap();
            let message = pipeline
                .0
                .bus()
                .unwrap()
                .timed_pop_filtered(
                    gst::ClockTime::from_seconds(10),
                    &[gst::MessageType::Eos, gst::MessageType::Error],
                )
                .expect("scaling pipeline timed out");
            assert_eq!(message.type_(), gst::MessageType::Eos, "{message:?}");
            let caps = filter.static_pad("src").unwrap().current_caps().unwrap();
            let caps = caps.structure(0).unwrap();
            assert_eq!(caps.get::<i32>("width").unwrap(), expected_width);
            assert_eq!(caps.get::<i32>("height").unwrap(), expected_height);
            assert_eq!(
                caps.get::<gst::Fraction>("pixel-aspect-ratio").unwrap(),
                gst::Fraction::new(1, 1)
            );
        }
    }

    #[test]
    fn encoder_requests_keyframe_when_pixel_aspect_changes() {
        gst::init().unwrap();
        let pipeline = gst::parse::launch("identity name=encoder ! fakesink sync=false")
            .unwrap()
            .downcast::<gst::Pipeline>()
            .unwrap();
        let pipeline = RunningPipeline(pipeline);
        let encoder = pipeline.0.by_name("encoder").unwrap();
        let pad = encoder.static_pad("src").unwrap();
        let (sender, requests) = mpsc::channel();
        monitor_encoder_format(&encoder, sender).unwrap();
        pipeline.0.set_state(gst::State::Playing).unwrap();
        assert!(pad.push_event(gst::event::StreamStart::new("test")));
        let caps = |aspect| {
            gst::Caps::builder("video/x-h264")
                .field("width", 800_i32)
                .field("height", 600_i32)
                .field("pixel-aspect-ratio", aspect)
                .build()
        };
        assert!(pad.push_event(gst::event::Caps::new(&caps(gst::Fraction::new(1, 1)))));
        assert!(requests.try_recv().is_err());
        assert!(pad.push_event(gst::event::Caps::new(&caps(gst::Fraction::new(4, 9)))));
        assert_eq!(requests.try_recv().unwrap().unwrap(), pad);
        assert!(pad.push_event(gst::event::Caps::new(&caps(gst::Fraction::new(1, 1)))));
        assert_eq!(requests.try_recv().unwrap().unwrap(), pad);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn stalled_resize_is_recovered_once_per_size_change() {
        let mut progress = CaptureProgress::default();
        let start = Instant::now();
        progress.caps((1920, 1080), start);
        progress.frame(start);
        assert!(!progress.should_recover(start + Duration::from_secs(20)));

        let resized = start + Duration::from_secs(21);
        progress.caps((2560, 1440), resized);
        assert!(!progress.should_recover(resized + Duration::from_millis(1999)));
        assert!(progress.should_recover(resized + Duration::from_secs(2)));
        progress.caps((2560, 1440), resized + Duration::from_secs(2));
        assert!(!progress.should_recover(resized + Duration::from_secs(9)));

        let resized_again = resized + Duration::from_secs(10);
        progress.caps((1280, 720), resized_again);
        progress.frame(resized_again + Duration::from_secs(5));
        assert!(!progress.should_recover(resized_again + Duration::from_millis(6999)));
        assert!(progress.should_recover(resized_again + Duration::from_secs(7)));

        let resized_again = resized_again + Duration::from_secs(14);
        progress.caps((1920, 1080), resized_again);
        assert!(
            !progress
                .should_recover(resized_again + RESIZE_RECOVERY_WINDOW + Duration::from_secs(1))
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires PRIMULA_TEST_HWND and PRIMULA_TEST_PID for a visible window"]
    fn window_capture_restart_resumes_frames() {
        let hwnd = std::env::var("PRIMULA_TEST_HWND").unwrap().parse().unwrap();
        let pid = std::env::var("PRIMULA_TEST_PID").unwrap().parse().unwrap();
        let mut stream = Stream::start(
            capture::CaptureSource::Window { hwnd, pid },
            0,
            InputMode::None,
            None,
            None,
            None,
            StreamQuality::Standard,
            IceNetworks::All,
        )
        .unwrap();
        let progress = Arc::clone(stream.capture_progress.as_ref().unwrap());
        let wait_for_frame = |stream: &mut Stream, after: Instant| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !progress
                .lock()
                .unwrap()
                .last_frame
                .is_some_and(|frame| frame > after)
            {
                assert!(
                    Instant::now() < deadline,
                    "window capture did not produce a frame"
                );
                stream.check().unwrap();
            }
        };
        wait_for_frame(&mut stream, Instant::now());
        let source = stream.pipeline.0.by_name("video_source").unwrap();
        restart_video_source(&source).unwrap();
        wait_for_frame(&mut stream, Instant::now());
        stream.stop().unwrap();
    }

    #[test]
    fn pipeline_start_error_includes_the_element_diagnostic() {
        gst::init().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source = gst::ElementFactory::make("filesrc")
            .property(
                "location",
                directory.path().join("missing").to_str().unwrap(),
            )
            .build()
            .unwrap();
        let sink = gst::ElementFactory::make("fakesink").build().unwrap();
        let pipeline = gst::Pipeline::new();
        pipeline.add_many([&source, &sink]).unwrap();
        source.link(&sink).unwrap();
        let bus = pipeline.bus().unwrap();
        let error = start_pipeline(&pipeline, &bus).unwrap_err();
        assert!(error.is::<PipelineStartError>());
        let error = error.to_string();
        pipeline.set_state(gst::State::Null).unwrap();
        assert!(error.contains("WebRTC pipeline failed to start"), "{error}");
        assert!(error.contains("filesrc"), "{error}");
        assert!(
            !error.contains("Element failed to change its state"),
            "{error}"
        );
    }

    #[test]
    fn managed_stream_unpublishes_on_stop_and_failure() {
        let upstream = Arc::new(UpstreamRegistry::default());
        let audit = Arc::new(
            crate::audit::AuditLog::new(rusqlite::Connection::open_in_memory().unwrap()).unwrap(),
        );
        let mut manager = StreamManager::new(Arc::clone(&upstream), Some(Arc::clone(&audit)));
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": false, "error": null, "quality": null })
        );
        manager
            .start(
                capture::CaptureSource::Synthetic,
                InputMode::None,
                None,
                StreamQuality::Standard,
                IceNetworks::All,
            )
            .unwrap();
        assert!(upstream.available().unwrap());
        let (_, stopped) = upstream.subscribe().unwrap().unwrap();
        assert!(
            manager
                .start(
                    capture::CaptureSource::Synthetic,
                    InputMode::None,
                    None,
                    StreamQuality::Standard,
                    IceNetworks::All,
                )
                .is_err()
        );
        manager.stop().unwrap();
        assert!(!upstream.available().unwrap());
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::Stopped))
        );
        assert_eq!(*stopped.borrow(), Some(StreamEndReason::Stopped));
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": false, "error": null, "quality": null })
        );
        manager
            .start(
                capture::CaptureSource::Synthetic,
                InputMode::None,
                None,
                StreamQuality::Standard,
                IceNetworks::All,
            )
            .unwrap();
        manager
            .stream
            .as_ref()
            .unwrap()
            .bus
            .post(gst::message::Eos::new())
            .unwrap();
        manager.check().unwrap();
        assert!(!upstream.available().unwrap());
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::Failed))
        );
        assert_eq!(manager.status()["active"], false);
        assert!(
            manager.status()["error"]
                .as_str()
                .unwrap()
                .contains("ended unexpectedly")
        );
        manager
            .start(
                capture::CaptureSource::Synthetic,
                InputMode::None,
                None,
                StreamQuality::Saver,
                IceNetworks::All,
            )
            .unwrap();
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": true, "error": null, "quality": "saver" })
        );
        manager.stop().unwrap();
        // Stopping without a stream records nothing.
        manager.stop().unwrap();
        let reason = |reason: &str| Some(serde_json::json!({ "reason": reason }));
        assert_eq!(
            audit.details("stream_ended"),
            [reason("stopped"), reason("failed"), reason("stopped")]
        );
    }

    #[cfg(windows)]
    #[test]
    fn closed_window_ends_stream_without_reporting_a_failure() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SW_HIDE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
            ShowWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "Primula stream test\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                320,
                240,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let upstream = Arc::new(UpstreamRegistry::default());
        let mut manager = StreamManager::new(Arc::clone(&upstream), None);
        manager.start_synthetic().unwrap();
        manager.stream.as_mut().unwrap().source = capture::CaptureSource::Window {
            hwnd: hwnd as usize,
            pid: std::process::id(),
        };
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        manager.check().unwrap();
        assert_eq!(upstream.status().unwrap(), (true, None));
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": true, "error": null, "quality": "standard" })
        );
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        manager.check().unwrap();
        assert!(manager.stream.as_ref().unwrap().unavailable_since.is_none());
        unsafe { ShowWindow(hwnd, SW_SHOWMINNOACTIVE) };
        manager.check().unwrap();
        assert!(manager.stream.as_ref().unwrap().unavailable_since.is_none());
        assert!(manager.stream.as_ref().unwrap().video_suspended);
        assert_eq!(upstream.status().unwrap(), (true, None));
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        manager.check().unwrap();
        let stream = manager.stream.as_ref().unwrap();
        assert!(!stream.video_suspended);
        let source = stream.pipeline.0.by_name("video_source").unwrap();
        assert_eq!(source.current_state(), gst::State::Playing);
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        manager.check().unwrap();
        manager.stream.as_mut().unwrap().unavailable_since =
            Some(Instant::now() - WINDOW_UNAVAILABLE_GRACE);
        manager.check().unwrap();
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::Failed))
        );
        assert!(manager.status()["error"].is_string());
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        manager.start_synthetic().unwrap();
        manager.stream.as_mut().unwrap().source = capture::CaptureSource::Window {
            hwnd: hwnd as usize,
            pid: std::process::id(),
        };
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        manager.check().unwrap();
        assert_eq!(upstream.status().unwrap(), (true, None));
        assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
        manager.check().unwrap();
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::WindowClosed))
        );
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": false, "error": null, "quality": null })
        );
    }

    #[cfg(windows)]
    #[test]
    fn unused_stream_ends_at_its_idle_limit_without_reporting_a_failure() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "Primula stream test\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                320,
                240,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let (game, pid) = (hwnd as usize, std::process::id());
        let upstream = Arc::new(UpstreamRegistry::default());
        let mut manager = StreamManager::new(Arc::clone(&upstream), None);
        manager.start_synthetic().unwrap();
        let stream = manager.stream.as_mut().unwrap();
        let element = |name| stream.pipeline.0.by_name(name).unwrap();
        stream.data_input = Some(crate::data_input::DataInput::new(
            crate::input::WindowController::new(game, pid).unwrap(),
            &element("s"),
            element("stream_volume"),
            None,
            None,
            None,
            game,
            pid,
        ));
        thread::sleep(Duration::from_millis(50));
        manager.check().unwrap();
        assert!(manager.active());
        manager.stream.as_mut().unwrap().idle_limit = Some(Duration::from_secs(3600));
        manager.check().unwrap();
        assert!(manager.active());
        manager.stream.as_mut().unwrap().idle_limit = Some(Duration::from_millis(50));
        manager.check().unwrap();
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::Idle))
        );
        assert!(manager.ended_idle().unwrap());
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": false, "error": null, "quality": null })
        );
        assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
    }

    #[cfg(windows)]
    #[test]
    fn closed_window_takes_precedence_over_a_signalling_monitor_failure() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        fn stop_signalling(stream: &mut Stream) {
            stream.signalling.stop();
            let deadline = Instant::now() + Duration::from_secs(2);
            while stream.signalling.check().is_ok() {
                assert!(Instant::now() < deadline, "signalling monitor did not stop");
                thread::sleep(Duration::from_millis(5));
            }
        }
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "Primula stream test\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                320,
                240,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let upstream = Arc::new(UpstreamRegistry::default());
        let mut manager = StreamManager::new(Arc::clone(&upstream), None);
        manager.start_synthetic().unwrap();
        let stream = manager.stream.as_mut().unwrap();
        stream.source = capture::CaptureSource::Window {
            hwnd: hwnd as usize,
            pid: std::process::id(),
        };
        stop_signalling(stream);
        manager.check().unwrap();
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::Failed))
        );
        assert!(manager.status()["error"].is_string());
        manager.start_synthetic().unwrap();
        let stream = manager.stream.as_mut().unwrap();
        stream.source = capture::CaptureSource::Window {
            hwnd: hwnd as usize,
            pid: std::process::id(),
        };
        stop_signalling(stream);
        assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
        manager.check().unwrap();
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::WindowClosed))
        );
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": false, "error": null, "quality": null })
        );
    }

    #[cfg(windows)]
    #[test]
    fn window_closed_while_waiting_for_pipeline_is_not_a_stream_failure() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        let upstream = Arc::new(UpstreamRegistry::default());
        let mut manager = StreamManager::new(Arc::clone(&upstream), None);
        manager.start_synthetic().unwrap();
        let bus = manager.stream.as_ref().unwrap().bus.clone();
        let (window_tx, window_rx) = mpsc::channel();
        let (close_tx, close_rx) = mpsc::channel();
        let window_thread = thread::spawn(move || {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let title: Vec<u16> = "Primula stream test\0".encode_utf16().collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    0,
                    0,
                    320,
                    240,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            window_tx.send(hwnd as usize).unwrap();
            close_rx.recv().unwrap();
            thread::sleep(Duration::from_millis(30));
            assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
            bus.post(gst::message::Eos::new()).unwrap();
        });
        let hwnd = window_rx.recv().unwrap();
        manager.stream.as_mut().unwrap().source = capture::CaptureSource::Window {
            hwnd,
            pid: std::process::id(),
        };
        close_tx.send(()).unwrap();
        manager.check().unwrap();
        window_thread.join().unwrap();
        assert_eq!(
            upstream.status().unwrap(),
            (false, Some(StreamEndReason::WindowClosed))
        );
        assert_eq!(
            manager.status(),
            serde_json::json!({ "active": false, "error": null, "quality": null })
        );
    }

    /// Stops the video after the frames already sent, as capturing a window that does not change.
    fn stall_video_source(stream: &Stream) {
        stream
            .pipeline
            .0
            .by_name("video_source")
            .unwrap()
            .static_pad("src")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, |_, _| gst::PadProbeReturn::Drop)
            .unwrap();
    }

    #[test]
    fn stream_of_an_unchanging_window_accepts_viewers() {
        let mut stream = Stream::start(
            capture::CaptureSource::Synthetic,
            0,
            InputMode::None,
            None,
            None,
            None,
            StreamQuality::Standard,
            IceNetworks::All,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let source = stream.pipeline.0.by_name("video_source").unwrap();
        while source.static_pad("src").unwrap().current_caps().is_none() {
            assert!(Instant::now() < deadline, "video did not start");
            thread::sleep(Duration::from_millis(1));
        }
        // Lets at least one frame through at 30 FPS.
        thread::sleep(Duration::from_millis(50));
        stall_video_source(&stream);
        wait_for_producer(&stream.upstream().unwrap());
        stream.stop().unwrap();
    }

    /// A pipeline that watches the stream through a `webrtcsrc` named `receiver`.
    fn receiver_pipeline(upstream: &Upstream, description: &str) -> RunningPipeline {
        let pipeline = gst::parse::launch(description)
            .unwrap()
            .downcast::<gst::Pipeline>()
            .unwrap();
        let receiver = RunningPipeline(pipeline);
        let signaller = receiver
            .0
            .by_name("receiver")
            .unwrap()
            .property::<gst::glib::Object>("signaller");
        signaller.set_property("uri", format!("ws://127.0.0.1:{}", upstream.port));
        signaller.set_property(
            "headers",
            gst::Structure::builder("headers")
                .field("Authorization", format!("Bearer {}", upstream.token))
                .build(),
        );
        receiver
    }

    #[test]
    fn discovery_encodes_blank_frames_for_frames_of_another_size() {
        gst::init().unwrap();
        let format = gstreamer_video::VideoFormat::Nv12;
        let video = gstreamer_video::VideoInfo::builder(format, 64, 48)
            .build()
            .unwrap();
        let encoder = gst::ElementFactory::make("identity").build().unwrap();
        blank_mismatched_frames(&encoder).unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let buffers = Arc::clone(&received);
        let output = gst::Pad::builder(gst::PadDirection::Sink)
            .chain_function(move |_, _, buffer| {
                buffers.lock().unwrap().push((buffer.size(), buffer.pts()));
                Ok(gst::FlowSuccess::Ok)
            })
            .build();
        let input = gst::Pad::new(gst::PadDirection::Src);
        input.link(&encoder.static_pad("sink").unwrap()).unwrap();
        encoder.static_pad("src").unwrap().link(&output).unwrap();
        output.set_active(true).unwrap();
        encoder.set_state(gst::State::Playing).unwrap();
        input.set_active(true).unwrap();
        input.push_event(gst::event::StreamStart::new("video"));
        input.push_event(gst::event::Caps::new(&video.to_caps().unwrap()));
        input.push_event(gst::event::Segment::new(&gst::FormattedSegment::<
            gst::ClockTime,
        >::new()));
        for (index, (width, height)) in [(64, 48), (32, 24), (128, 96)].into_iter().enumerate() {
            let size = gstreamer_video::VideoInfo::builder(format, width, height)
                .build()
                .unwrap()
                .size();
            let mut buffer = gst::Buffer::with_size(size).unwrap();
            let frame = buffer.get_mut().unwrap();
            frame.set_pts(gst::ClockTime::from_seconds(index as u64));
            gstreamer_video::VideoMeta::add(
                frame,
                gstreamer_video::VideoFrameFlags::empty(),
                format,
                width,
                height,
            )
            .unwrap();
            input.push(buffer).unwrap();
        }
        encoder.set_state(gst::State::Null).unwrap();
        let expected: Vec<_> = (0..3)
            .map(|index| (video.size(), Some(gst::ClockTime::from_seconds(index))))
            .collect();
        assert_eq!(*received.lock().unwrap(), expected);
    }

    #[test]
    fn slow_encoding_does_not_delay_the_video() {
        let mut stream = Stream::start(
            capture::CaptureSource::Synthetic,
            0,
            InputMode::None,
            None,
            None,
            None,
            StreamQuality::Standard,
            IceNetworks::All,
        )
        .unwrap();
        let delays = Arc::new(Mutex::new(Vec::new()));
        let measured = Arc::clone(&delays);
        stream
            .pipeline
            .0
            .by_name("s")
            .unwrap()
            .connect("encoder-setup", false, move |values| {
                let consumer = values[1].get::<String>().unwrap();
                let pad_name = values[2].get::<String>().unwrap();
                if consumer != "discovery" && pad_name.starts_with("video_") {
                    let encoder = values[3].get::<gst::Element>().unwrap();
                    let element = encoder.clone();
                    let measured = Arc::clone(&measured);
                    encoder
                        .static_pad("sink")
                        .unwrap()
                        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                            if let Some(gst::PadProbeData::Buffer(buffer)) = &info.data
                                && let (Some(now), Some(pts)) =
                                    (element.current_running_time(), buffer.pts())
                            {
                                measured.lock().unwrap().push(now.saturating_sub(pts));
                            }
                            // Slower than the 60 FPS that the stream sends.
                            thread::sleep(Duration::from_millis(40));
                            gst::PadProbeReturn::Ok
                        })
                        .unwrap();
                }
                Some(false.to_value())
            });
        let upstream = stream.upstream().unwrap();
        wait_for_producer(&upstream);
        let receiver = receiver_pipeline(
            &upstream,
            "webrtcsrc name=receiver connect-to-first-producer=true stun-server=\"\" \
             receiver.video_0 ! queue ! fakesink sync=false \
             receiver.audio_0 ! queue ! fakesink sync=false",
        );
        receiver.0.set_state(gst::State::Playing).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while delays.lock().unwrap().len() < 60 {
            assert!(Instant::now() < deadline, "stream video was not encoded");
            stream.check().unwrap();
            thread::sleep(Duration::from_millis(100));
        }
        let mut latest = delays.lock().unwrap().split_off(40);
        latest.sort();
        let median = latest[latest.len() / 2];
        assert!(
            median < gst::ClockTime::from_mseconds(150),
            "video reached the encoder {median} late"
        );
        stream.stop().unwrap();
    }

    /// Waits until the stream's producer has registered with its signalling server.
    fn wait_for_producer(upstream: &Upstream) {
        use futures_util::StreamExt;
        use gst_plugin_webrtc_signalling::server::async_tungstenite::{
            tokio::connect_async,
            tungstenite::{
                Message,
                client::IntoClientRequest,
                http::{HeaderValue, header::AUTHORIZATION},
            },
        };

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut request = format!("ws://127.0.0.1:{}", upstream.port)
                .into_client_request()
                .unwrap();
            request.headers_mut().insert(
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {}", upstream.token)).unwrap(),
            );
            let (mut socket, _) = connect_async(request).await.unwrap();
            socket.next().await.unwrap().unwrap();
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
                let message = tokio::time::timeout(Duration::from_secs(3), socket.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                let message: serde_json::Value =
                    serde_json::from_str(message.to_text().unwrap()).unwrap();
                if message["type"] == "list"
                    && message["producers"]
                        .as_array()
                        .is_some_and(|peers| !peers.is_empty())
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            socket.close(None).await.unwrap();
        });
    }

    #[test]
    fn stream_stops_and_restarts_with_new_signalling_credentials() {
        use futures_util::StreamExt;
        use gst_plugin_webrtc_signalling::server::async_tungstenite::{
            tokio::connect_async,
            tungstenite::{
                client::IntoClientRequest,
                http::{HeaderValue, header::AUTHORIZATION},
            },
        };
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        fn receive_media(stream: &mut Stream, stop_after_receiving: bool) {
            assert_eq!(
                stream
                    .pipeline
                    .0
                    .by_name("s")
                    .unwrap()
                    .property::<u32>("max-bitrate"),
                40_000_000
            );
            let upstream = stream.upstream().unwrap();
            stream
                .pipeline
                .0
                .by_name("video_source")
                .unwrap()
                .set_property_from_str("pattern", "white");
            let non_square = Arc::new(AtomicUsize::new(0));
            let reported = Arc::clone(&non_square);
            let audio_encoder = Arc::new(Mutex::new(None));
            let configured_audio_encoder = Arc::clone(&audio_encoder);
            stream.pipeline.0.by_name("s").unwrap().connect(
                "encoder-setup",
                false,
                move |values| {
                    let consumer = values[1].get::<String>().unwrap();
                    let pad_name = values[2].get::<String>().unwrap();
                    if consumer != "discovery" && pad_name.starts_with("audio_") {
                        *configured_audio_encoder.lock().unwrap() =
                            Some(values[3].get::<gst::Element>().unwrap());
                    }
                    if consumer != "discovery" && pad_name.starts_with("video_") {
                        let encoder = values[3].get::<gst::Element>().unwrap();
                        let reported = Arc::clone(&reported);
                        encoder
                            .static_pad("src")
                            .unwrap()
                            .add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                                if let Some(gst::PadProbeData::Event(event)) = &info.data
                                    && let gst::EventView::Caps(event) = event.view()
                                    && let Some(caps) = event.caps().structure(0)
                                    && let Ok(par) = caps.get::<gst::Fraction>("pixel-aspect-ratio")
                                    && par != gst::Fraction::new(1, 1)
                                {
                                    reported.fetch_add(1, Ordering::Relaxed);
                                }
                                gst::PadProbeReturn::Ok
                            })
                            .unwrap();
                    }
                    Some(false.to_value())
                },
            );
            let receiver = receiver_pipeline(
                &upstream,
                "webrtcsrc name=receiver connect-to-first-producer=true stun-server=\"\" \
                 receiver.video_0 ! queue ! videoconvert ! video/x-raw,format=RGB ! fakesink name=video signal-handoffs=true sync=false \
                 receiver.audio_0 ! queue ! audio/x-raw ! fakesink name=audio signal-handoffs=true sync=false",
            );
            let video = Arc::new(AtomicUsize::new(0));
            let audio = Arc::new(AtomicUsize::new(0));
            let video_size = Arc::new(Mutex::new(None));
            for (name, count) in [("video", video.clone()), ("audio", audio.clone())] {
                let video_size = Arc::clone(&video_size);
                receiver
                    .0
                    .by_name(name)
                    .unwrap()
                    .connect("handoff", false, move |values| {
                        count.fetch_add(1, Ordering::Relaxed);
                        if name == "video"
                            && let Ok(pad) = values[2].get::<gst::Pad>()
                            && let Some(caps) = pad.current_caps()
                            && let Some(caps) = caps.structure(0)
                            && let (Ok(width), Ok(height)) =
                                (caps.get::<i32>("width"), caps.get::<i32>("height"))
                            && let Ok(buffer) = values[1].get::<gst::Buffer>()
                            && let Ok(map) = buffer.map_readable()
                        {
                            let par = caps
                                .get::<gst::Fraction>("pixel-aspect-ratio")
                                .unwrap_or(gst::Fraction::new(1, 1));
                            let stride = (width as usize * 3 + 3) & !3;
                            let pixel = |x: usize, y: usize| {
                                map.as_slice().get(y * stride + x * 3).copied()
                            };
                            let w = width as usize;
                            let h = height as usize;
                            let edges = [
                                pixel(w / 2, h / 20),
                                pixel(w / 2, h * 19 / 20),
                                pixel(w / 20, h / 2),
                                pixel(w * 19 / 20, h / 2),
                            ];
                            *video_size.lock().unwrap() = Some((width, height, par, edges));
                        }
                        None
                    });
            }
            receiver.0.set_state(gst::State::Playing).unwrap();
            let bus = receiver.0.bus().unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while video.load(Ordering::Relaxed) < 10 || audio.load(Ordering::Relaxed) < 10 {
                assert!(
                    Instant::now() < deadline,
                    "stream media reception timed out: video={} audio={}",
                    video.load(Ordering::Relaxed),
                    audio.load(Ordering::Relaxed)
                );
                stream.check().unwrap();
                if let Some(message) = bus.timed_pop_filtered(
                    gst::ClockTime::from_mseconds(100),
                    &[gst::MessageType::Error, gst::MessageType::Eos],
                ) {
                    panic!("receiver stopped: {message:?}");
                }
            }
            let encoder = audio_encoder
                .lock()
                .unwrap()
                .clone()
                .expect("audio encoder was not configured");
            assert_eq!(encoder.factory().unwrap().name(), "opusenc");
            assert_eq!(encoder.property::<i32>("bitrate"), 256_000);
            if !stop_after_receiving {
                let source = stream.pipeline.0.by_name("video_source").unwrap();
                let progress = monitor_video_source(&source).unwrap();
                stream.capture_progress = Some(Arc::clone(&progress));
                let filter = source
                    .static_pad("src")
                    .unwrap()
                    .peer()
                    .unwrap()
                    .parent_element()
                    .unwrap();
                filter.set_property(
                    "caps",
                    gst::Caps::builder("video/x-raw")
                        .field("width", 800_i32)
                        .field("height", 600_i32)
                        .field("framerate", gst::Fraction::new(30, 1))
                        .build(),
                );
                let deadline = Instant::now() + Duration::from_secs(10);
                while progress.lock().unwrap().size != Some((800, 600)) {
                    assert!(
                        Instant::now() < deadline,
                        "video size change was not observed"
                    );
                    stream.check().unwrap();
                }
                source.set_state(gst::State::Null).unwrap();
                let deadline = Instant::now() + RESIZE_STALL_TIMEOUT + Duration::from_secs(10);
                while !progress.lock().unwrap().recovery_attempted {
                    assert!(
                        Instant::now() < deadline,
                        "stalled capture was not restarted"
                    );
                    stream.check().unwrap();
                }
                let video_target = video.load(Ordering::Relaxed) + 60;
                let audio_target = audio.load(Ordering::Relaxed) + 60;
                let deadline = Instant::now() + Duration::from_secs(20);
                while video.load(Ordering::Relaxed) < video_target
                    || audio.load(Ordering::Relaxed) < audio_target
                {
                    assert!(
                        Instant::now() < deadline,
                        "media reception after capture restart timed out: video={} audio={}",
                        video.load(Ordering::Relaxed),
                        audio.load(Ordering::Relaxed)
                    );
                    stream.check().unwrap();
                    if let Some(message) = bus.timed_pop_filtered(
                        gst::ClockTime::from_mseconds(100),
                        &[gst::MessageType::Error, gst::MessageType::Eos],
                    ) {
                        panic!("receiver stopped: {message:?}");
                    }
                }
                assert_eq!(stream.upstream().unwrap().token, upstream.token);
                for (width, height) in [
                    (640, 360),
                    (640, 1080),
                    (1920, 1080),
                    (1440, 1080),
                    (640, 1080),
                    (800, 600),
                ] {
                    filter.set_property(
                        "caps",
                        gst::Caps::builder("video/x-raw")
                            .field("width", width)
                            .field("height", height)
                            .field("framerate", gst::Fraction::new(30, 1))
                            .build(),
                    );
                    thread::sleep(Duration::from_millis(50));
                    stream.check().unwrap();
                }
                for (width, height) in [(800, 600), (640, 360), (800, 600), (640, 360)] {
                    let start_video = video.load(Ordering::Relaxed);
                    filter.set_property(
                        "caps",
                        gst::Caps::builder("video/x-raw")
                            .field("width", width)
                            .field("height", height)
                            .field("framerate", gst::Fraction::new(30, 1))
                            .build(),
                    );
                    let start_audio = audio.load(Ordering::Relaxed);
                    let deadline = Instant::now() + Duration::from_secs(10);
                    loop {
                        let size = *video_size.lock().unwrap();
                        if progress.lock().unwrap().size == Some((width, height))
                            && video.load(Ordering::Relaxed) > start_video
                            && size.is_some_and(|(w, h, par, edges)| {
                                par == gst::Fraction::new(1, 1)
                                    && w <= width
                                    && h <= height
                                    && (i64::from(w) * i64::from(par.numer()) * i64::from(height)
                                        - i64::from(h) * i64::from(par.denom()) * i64::from(width))
                                    .abs()
                                        <= i64::from(height) * i64::from(par.denom()) * 2
                                    && edges
                                        .iter()
                                        .all(|edge| edge.is_some_and(|value| value > 180))
                            })
                            && audio.load(Ordering::Relaxed) > start_audio
                        {
                            break;
                        }
                        assert_eq!(
                            non_square.load(Ordering::Relaxed),
                            0,
                            "encoder emitted non-square pixel aspect"
                        );
                        assert!(
                            Instant::now() < deadline,
                            "incorrect received aspect ratio: {size:?}, expected {width}x{height}"
                        );
                        stream.check().unwrap();
                    }
                }
            }
            if stop_after_receiving {
                stream.stop().unwrap();
            }
        }

        fn verify_media(stream: &mut Stream, stop_after_receiving: bool) {
            wait_for_producer(&stream.upstream().unwrap());
            receive_media(stream, stop_after_receiving);
        }

        let mut first = Stream::start(
            capture::CaptureSource::Synthetic,
            0,
            InputMode::None,
            None,
            None,
            None,
            StreamQuality::Standard,
            IceNetworks::All,
        )
        .unwrap();
        let upstream = first.upstream().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut socket = runtime.block_on(async {
            let mut request = format!("ws://127.0.0.1:{}", upstream.port)
                .into_client_request()
                .unwrap();
            request.headers_mut().insert(
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {}", upstream.token)).unwrap(),
            );
            let (mut socket, _) = connect_async(request).await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            socket
        });
        // A viewer that joins while the window does not change still receives video.
        wait_for_producer(&upstream);
        stall_video_source(&first);
        verify_media(&mut first, true);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(Ok(message)) = socket.next().await {
                    if message.is_close() {
                        break;
                    }
                }
            })
            .await
            .unwrap();
        });
        assert!(first.check().is_err());
        assert!(first.upstream().is_err());
        first.stop().unwrap();
        let mut second = Stream::start(
            capture::CaptureSource::Synthetic,
            0,
            InputMode::None,
            None,
            None,
            None,
            StreamQuality::Standard,
            IceNetworks::All,
        )
        .unwrap();
        assert_ne!(second.upstream().unwrap().token, upstream.token);
        verify_media(&mut second, false);
        second.stop().unwrap();
    }

    #[test]
    fn ice_addresses_keep_only_tailscale_addresses_once() {
        let parse = |addresses: &[&str]| -> Vec<IpAddr> {
            addresses
                .iter()
                .map(|address| address.parse().unwrap())
                .collect()
        };
        let local = parse(&[
            "192.168.1.2",
            "100.64.0.1",
            "fd7a:115c:a1e0::1",
            "10.0.0.2",
            "172.16.0.2",
            "fd00::2",
            "203.0.113.5",
            "2001:db8::5",
            "127.0.0.1",
            "::1",
            "169.254.1.2",
            "fe80::2",
            "100.64.0.1",
        ]);
        assert_eq!(ice_addresses(IceNetworks::All, local.clone()), None);
        assert_eq!(
            ice_addresses(IceNetworks::Tailnet, local),
            Some(parse(&["100.64.0.1", "fd7a:115c:a1e0::1"]))
        );
        assert_eq!(
            ice_addresses(IceNetworks::Tailnet, parse(&["192.168.1.2"])),
            Some(Vec::new())
        );
    }

    #[test]
    #[ignore = "requires Tailscale to be running on this PC"]
    fn tailnet_stream_offers_only_tailscale_candidates_and_delivers_media() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut stream = Stream::start(
            capture::CaptureSource::Synthetic,
            0,
            InputMode::None,
            None,
            None,
            None,
            StreamQuality::Standard,
            IceNetworks::Tailnet,
        )
        .unwrap();
        let candidates = Arc::new(Mutex::new(Vec::new()));
        let gathered = Arc::clone(&candidates);
        stream
            .pipeline
            .0
            .by_name("s")
            .unwrap()
            .connect("consumer-added", false, move |values| {
                let webrtcbin = values[2].get::<gst::Element>().unwrap();
                let gathered = Arc::clone(&gathered);
                webrtcbin.connect("on-ice-candidate", false, move |values| {
                    gathered
                        .lock()
                        .unwrap()
                        .push(values[2].get::<String>().unwrap());
                    None
                });
                None
            });
        let upstream = stream.upstream().unwrap();
        wait_for_producer(&upstream);
        let receiver = receiver_pipeline(
            &upstream,
            "webrtcsrc name=receiver connect-to-first-producer=true stun-server=\"\"              receiver.video_0 ! queue ! fakesink name=video signal-handoffs=true sync=false              receiver.audio_0 ! queue ! fakesink sync=false",
        );
        let video = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&video);
        receiver
            .0
            .by_name("video")
            .unwrap()
            .connect("handoff", false, move |_| {
                counted.fetch_add(1, Ordering::Relaxed);
                None
            });
        receiver.0.set_state(gst::State::Playing).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while video.load(Ordering::Relaxed) < 10 {
            assert!(
                Instant::now() < deadline,
                "stream media reception timed out"
            );
            stream.check().unwrap();
            thread::sleep(Duration::from_millis(100));
        }
        let candidates = candidates.lock().unwrap();
        assert!(!candidates.is_empty());
        // An empty candidate marks the end of gathering.
        for candidate in candidates.iter().filter(|candidate| !candidate.is_empty()) {
            let address: IpAddr = candidate
                .split_whitespace()
                .nth(4)
                .and_then(|address| address.parse().ok())
                .unwrap_or_else(|| panic!("unexpected candidate: {candidate}"));
            assert!(
                crate::tailscale::is_tailnet_address(address),
                "candidate outside the tailnet: {candidate}"
            );
        }
        drop(candidates);
        stream.stop().unwrap();
    }

    #[test]
    fn disables_unapproved_encoders_and_prioritizes_hardware() {
        assert_eq!(video_encoder_rank("x264enc"), gst::Rank::NONE);
        assert_eq!(video_encoder_rank("openh264enc"), gst::Rank::NONE);
        assert!(video_encoder_rank("nvh264enc") > video_encoder_rank("qsvh264enc"));
        assert!(video_encoder_rank("qsvh264enc") > video_encoder_rank("amfh264enc"));
        assert!(video_encoder_rank("amfh264enc") > video_encoder_rank("mfh264enc"));
        assert!(video_encoder_rank("mfh264enc") > gst::Rank::NONE);
    }

    #[cfg(windows)]
    #[test]
    fn input_reader_rejects_oversized_commands() {
        let input = vec![b'x'; crate::input::MAX_COMMAND_BYTES as usize + 1];
        let (sender, receiver) = mpsc::sync_channel(1);
        read_input_commands(input.as_slice(), sender);
        let error = receiver.recv().unwrap().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
