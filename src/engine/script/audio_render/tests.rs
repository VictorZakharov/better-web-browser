//! The document agent is deliberately idle while the DSP agent drives output.
use super::*;
use crate::engine::{
    dom,
    script::{ScriptFetchOptions, ScriptGraphAudioAction, ScriptInput, ScriptKind, ScriptRuntime},
};
use std::sync::Condvar;
use std::time::Instant;

#[derive(Default)]
struct Capture {
    samples: Mutex<Vec<Vec<u8>>>,
    ready: Condvar,
    epoch: Mutex<Option<Instant>>,
    submitted: AtomicU64,
    closed: Mutex<Vec<u32>>,
}

impl Capture {
    fn wait_chunks(&self, count: usize) -> Vec<Vec<u8>> {
        let samples = self.samples.lock().unwrap();
        let (samples, timeout) = self
            .ready
            .wait_timeout_while(samples, Duration::from_secs(20), |samples| {
                samples.len() < count
            })
            .unwrap();
        assert!(
            !timeout.timed_out(),
            "DSP agent failed to continue without document tasks"
        );
        samples.clone()
    }
}

impl AudioRenderOutput for Capture {
    fn queue(&self, _: u32, _: GraphPcmFormat, pcm: Vec<u8>) -> Result<bool, String> {
        self.epoch.lock().unwrap().get_or_insert_with(Instant::now);
        self.submitted
            .fetch_add(pcm.len() as u64 / 4, Ordering::Release);
        self.samples.lock().unwrap().push(pcm);
        self.ready.notify_all();
        Ok(true)
    }
    fn health(&self, _: u32) -> Option<GraphPcmHealth> {
        let submitted_frames = self.submitted.load(Ordering::Acquire);
        let played_frames = self
            .epoch
            .lock()
            .unwrap()
            .map_or(0, |epoch| (epoch.elapsed().as_secs_f64() * 48000.0) as u64)
            .min(submitted_frames);
        Some(GraphPcmHealth {
            submitted_frames,
            played_frames,
            playing: true,
            ..Default::default()
        })
    }
    fn started(&self, _: u32) -> Result<bool, String> {
        Ok(self.submitted.load(Ordering::Acquire) > 0)
    }
    fn close(&self, stream: u32) {
        self.closed.lock().unwrap().push(stream);
    }
}

#[test]
fn acquired_loop_and_graph_edits_continue_without_document_clock_ticks() {
    let dom = dom::parse_with_scripting("<body><script></script></body>", true);
    let node = dom.elements_named("script").next().unwrap();
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    runtime.enable_audio_render_thread();
    runtime.set_audio_activation(true);
    let make_script = |code: &str| ScriptInput {
        source_url: "https://example.com/audio.js".into(),
        code: code.into(),
        node: node.clone(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: true,
    };
    let initial = runtime.execute_initial(&[make_script(
        "window.context = new AudioContext(); window.gain = context.createGain(); gain.gain.value = .5;
         const buffer = context.createBuffer(1, 1024, 48000);
         buffer.getChannelData(0).forEach((_, i, samples) => samples[i] = (i % 64) / 128 - .25);
         const source = context.createBufferSource(); source.buffer = buffer; source.loop = true;
         source.connect(gain).connect(context.destination); source.start();
         buffer.getChannelData(0).fill(.9);")]);
    assert!(initial.errors.is_empty(), "{:?}", initial.errors);
    let mut actions = initial.graph_audio_actions;
    for _ in 0..10 {
        if !actions.is_empty() {
            break;
        }
        let outcome = runtime.advance_time(Duration::from_millis(10), 4);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        actions.extend(outcome.graph_audio_actions);
    }
    let ScriptGraphAudioAction::Render { renderer, .. } = actions.pop().expect("render stream")
    else {
        panic!("native binding used document-thread sample generation");
    };
    let output = Arc::new(Capture::default());
    renderer.attach(output.clone());
    // No runtime.advance_time(), layout callback, status delivery or main-thread
    // sample generation is allowed between attachment and these device chunks.
    let samples = output.wait_chunks(20);
    for chunk in samples.iter().take(20) {
        for (frame, stereo) in chunk.chunks_exact(4).enumerate() {
            let value = ((frame % 64) as f64 / 128.0 - 0.25) * 0.5;
            let expected = (value * if value < 0.0 { 32768.0 } else { 32767.0 }).round() as i16;
            assert_eq!(i16::from_le_bytes([stereo[0], stereo[1]]), expected);
            assert_eq!(stereo[0..2], stereo[2..4]);
        }
    }
    let before = renderer.frame();
    let updated =
        runtime.execute_additional_with_loader(&[make_script("gain.gain.value = 0;")], None);
    assert!(updated.errors.is_empty(), "{:?}", updated.errors);
    let chunks = output.samples.lock().unwrap().len();
    let samples = output.wait_chunks(chunks + 10);
    assert!(samples.last().unwrap().iter().all(|sample| *sample == 0));
    assert!(
        renderer.frame() > before,
        "graph edits reset the rendering clock"
    );
}

/// A document whose live context has started its rendering agent.
struct Session {
    runtime: ScriptRuntime,
    node: dom::NodeRef,
    renderer: AudioRenderControl,
    output: Arc<Capture>,
}

impl Session {
    fn start(code: &str) -> Self {
        let dom = dom::parse_with_scripting("<body><script></script></body>", true);
        let node = dom.elements_named("script").next().unwrap();
        let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
        runtime.enable_audio_render_thread();
        runtime.set_audio_activation(true);
        let initial = runtime.execute_initial(&[script(&node, code)]);
        assert!(initial.errors.is_empty(), "{:?}", initial.errors);
        let mut actions = initial.graph_audio_actions;
        for _ in 0..10 {
            if !actions.is_empty() {
                break;
            }
            let outcome = runtime.advance_time(Duration::from_millis(10), 4);
            assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
            actions.extend(outcome.graph_audio_actions);
        }
        let Some(ScriptGraphAudioAction::Render { renderer, .. }) = actions.pop() else {
            panic!("no rendering stream was started");
        };
        let output = Arc::new(Capture::default());
        renderer.attach(output.clone());
        output.wait_chunks(4);
        Self {
            runtime,
            node,
            renderer,
            output,
        }
    }

    fn run(&mut self, code: &str) {
        let outcome = self
            .runtime
            .execute_additional_with_loader(&[script(&self.node, code)], None);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    }

    /// Lets the rendering agent play on, then delivers its reports.
    fn play(&mut self, chunks: usize) {
        let played = self.output.samples.lock().unwrap().len();
        self.output.wait_chunks(played + chunks);
        let outcome = self.runtime.advance_time(Duration::from_millis(20), 8);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    }

    fn published(&self) -> Vec<(String, usize)> {
        std::mem::take(&mut self.renderer.0.state.lock().unwrap().published)
    }
}

fn script(node: &dom::NodeRef, code: &str) -> ScriptInput {
    ScriptInput {
        source_url: "https://example.com/audio.js".into(),
        code: code.into(),
        node: node.clone(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: true,
    }
}

const VOICES: &str = "window.context = new AudioContext(); window.gains = [];
    window.clip = context.createBuffer(1, 4800, 48000); clip.getChannelData(0).fill(.001);
    window.shoot = when => { const source = context.createBufferSource(); source.buffer = clip;
        const gain = context.createGain(); source.connect(gain).connect(context.destination);
        source.start(when); gains.push(gain); return source; };
    for (let i = 0; i < 150; i++) shoot(1000);";

#[test]
fn an_edit_publishes_only_the_nodes_it_changed() {
    let mut session = Session::start(VOICES);
    let initial = session.published();
    assert_eq!(initial.iter().map(|(_, assets)| assets).sum::<usize>(), 1);
    assert!(initial[0].0.len() > 40_000, "the whole graph goes out once");
    session.run("window.idle = 1;");
    assert!(session.published().is_empty(), "nothing changed");
    session.run("gains[7].gain.value = .5; shoot(1000);");
    let edit = session.published();
    assert_eq!(edit.len(), 1);
    assert_eq!(
        edit[0].1, 0,
        "the second shot reuses the first shot's samples"
    );
    let changes: serde_json::Value = serde_json::from_str(&edit[0].0).unwrap();
    assert_eq!(changes["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(changes["edges"].as_array().unwrap().len(), 2);
    assert_eq!(changes["removed"].as_array().unwrap().len(), 0);
}

#[test]
fn samples_changed_after_a_shot_are_heard_in_the_next_one() {
    let mut session = Session::start(
        "window.context = new AudioContext(); window.clip = context.createBuffer(1, 48000, 48000);
         window.shoot = level => { clip.getChannelData(0).fill(level); window.source?.stop();
             source = context.createBufferSource(); source.buffer = clip; source.loop = true;
             source.connect(context.destination); source.start(); }; shoot(.25);",
    );
    let level = |session: &Session| {
        let samples = session.output.samples.lock().unwrap();
        let chunk = samples.last().unwrap();
        i16::from_le_bytes([chunk[chunk.len() - 2], chunk[chunk.len() - 1]])
    };
    assert_eq!(level(&session), 8192);
    session.run("shoot(.5);");
    session.play(10);
    assert_eq!(level(&session), 16384);
}

#[test]
fn a_gain_given_a_new_source_survives_the_report_that_its_last_one_ended() {
    let mut session = Session::start(
        "window.context = new AudioContext(); window.gain = context.createGain();
         gain.connect(context.destination); window.tone = duration => {
             const source = context.createConstantSource(); source.offset.value = .25;
             source.connect(gain); source.start();
             if (duration) source.stop(context.currentTime + duration); }; tone(.05);",
    );
    // Wait until the rendering agent has retired the voice, without telling the document.
    let played = session.output.samples.lock().unwrap().len();
    session.output.wait_chunks(played + 10);
    session.run("tone(0);");
    session.play(4);
    session.play(10);
    session.run("gain.gain.value = 1;");
    session.play(10);
    let samples = session.output.samples.lock().unwrap();
    let chunk = samples.last().unwrap();
    assert_eq!(i16::from_le_bytes([chunk[0], chunk[1]]), 8192);
}

#[test]
fn a_long_lived_parameter_forgets_ramps_that_are_over() {
    let mut session = Session::start(
        "window.context = new AudioContext(); window.gain = context.createGain();
         const source = context.createConstantSource(); source.connect(gain).connect(context.destination);
         source.start(); window.fade = value => { for (let i = 0; i < 30; i++)
             gain.gain.linearRampToValueAtTime(value, context.currentTime); }; fade(.25);",
    );
    session.play(10);
    session.published();
    session.run("fade(.5);");
    let edit = session.published();
    let changes: serde_json::Value = serde_json::from_str(&edit[0].0).unwrap();
    let events = &changes["nodes"][0]["parameters"]["gain"]["events"];
    assert_eq!(events.as_array().unwrap().len(), 31);
    session.play(10);
    let samples = session.output.samples.lock().unwrap();
    let chunk = samples.last().unwrap();
    assert_eq!(i16::from_le_bytes([chunk[0], chunk[1]]), 16384);
}
