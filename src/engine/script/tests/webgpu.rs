//! WebGPU bindings against the software adapter, in both realms.
use super::*;
use crate::engine::script::WorkerRuntime;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

mod bindings;
mod buffers;
mod canvas;
mod conformance;
mod encoding;
mod errors;
mod images;
mod rules;

const TIMEOUT: Duration = Duration::from_secs(20);

/// Helpers every test page starts with.
const PRELUDE: &str = r#"
    const assert=(value,label)=>{if(!value)throw Error(label)};
    const equal=(actual,expected,label)=>{actual=JSON.stringify(actual);expected=JSON.stringify(expected);
        if(actual!==expected)throw Error(`${label}: ${actual} instead of ${expected}`)};
    const throws=(name,run,label)=>{try{run()}catch(error){
        if(error.name!==name)throw Error(`${label}: ${error.name}: ${error.message}`);return error}
        throw Error(`${label}: nothing thrown`)};
    const rejects=async(name,promise,label)=>{try{await promise}catch(error){
        if(error.name!==name)throw Error(`${label}: ${error.name}: ${error.message}`);return error}
        throw Error(`${label}: resolved`)};
    const newDevice=async options=>(await navigator.gpu.requestAdapter()).requestDevice(options);
    // Every device in a passing test must be free of uncaptured errors.
    const clean=async device=>{let seen=null;device.addEventListener('uncapturederror',event=>{seen??=event.error.message});
        return async()=>{await device.queue.onSubmittedWorkDone();await new Promise(done=>setTimeout(done,5));
            assert(seen===null,`uncaptured: ${seen}`)}};
    const scoped=async(device,run,filter='validation')=>{device.pushErrorScope(filter);run();return device.popErrorScope()};
    const readBuffer=async(device,source,size=source.size)=>{
        const staging=device.createBuffer({size,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST});
        const encoder=device.createCommandEncoder();encoder.copyBufferToBuffer(source,0,staging,0,size);
        device.queue.submit([encoder.finish()]);await staging.mapAsync(GPUMapMode.READ);
        const result=staging.getMappedRange().slice(0);staging.unmap();return result};
"#;

struct Page {
    dom: dom::Dom,
    runtime: ScriptRuntime,
}

impl Page {
    fn new(url: &str, body: &str, code: &str) -> Self {
        let dom = dom::parse_with_scripting(
            &format!(
                "<canvas id=c width=4 height=4></canvas>{body}<script>{PRELUDE}(async()=>{{{code}\n}})().then(\
                 ()=>document.documentElement.dataset.result='pass',\
                 error=>document.documentElement.dataset.result=`${{error?.name}}: ${{error?.message}} ${{error?.stack}}`)</script>"
            ),
            true,
        );
        let script = dom.elements_named("script").next().unwrap();
        let input = ScriptInput {
            source_url: format!("{url}webgpu"),
            code: script.text_content(),
            node: script,
            kind: ScriptKind::Classic,
            fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
            finish_lifecycle: false,
        };
        let mut runtime = ScriptRuntime::new(dom.document.clone(), url);
        let initial = runtime.execute_initial(&[input]);
        assert!(initial.errors.is_empty(), "{:?}", initial.errors);
        Self { dom, runtime }
    }

    fn attribute(&self, name: &str) -> Option<String> {
        self.dom.elements_named("html").next().unwrap().attr(name)
    }

    /// Run tasks until the page sets `data-<name>` on its root element.
    fn wait(&mut self, name: &str) -> String {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(value) = self.attribute(name) {
                return value;
            }
            assert!(Instant::now() < deadline, "the page never set {name}");
            std::thread::sleep(Duration::from_millis(1));
            let later = self.runtime.advance_time(Duration::from_millis(4), 64);
            assert!(later.errors.is_empty(), "{:?}", later.errors);
        }
    }

    fn finish(&mut self) {
        assert_eq!(self.wait("data-result"), "pass");
    }
}

/// GPU memory has one budget per process, so a test that fills it excludes the others.
static MEMORY: RwLock<()> = RwLock::new(());

fn run(code: &str) {
    let _shared = MEMORY.read().unwrap_or_else(PoisonError::into_inner);
    Page::new("https://example.test/", "", code).finish();
}

fn run_alone(code: &str) {
    let _exclusive = MEMORY.write().unwrap_or_else(PoisonError::into_inner);
    Page::new("https://example.test/", "", code).finish();
}

fn run_worker(code: &str) {
    let _shared = MEMORY.read().unwrap_or_else(PoisonError::into_inner);
    let source = format!(
        "{PRELUDE}(async()=>{{{code}\n}})().then(()=>console.log('worker passed'),error=>console.log('worker failed: '+error+' '+error?.stack))"
    );
    let (runtime, initial) = WorkerRuntime::start(
        "https://example.test/worker.js",
        &source,
        "gpu",
        ScriptKind::Classic,
        Arc::new(|_, _| Err("unexpected import".into())),
    );
    assert!(initial.errors.is_empty(), "{:?}", initial.errors);
    let mut runtime = runtime.unwrap();
    let mut console = initial.console;
    let deadline = Instant::now() + TIMEOUT;
    while !console.iter().any(|line| line.contains("worker ")) {
        assert!(Instant::now() < deadline, "worker stalled: {console:?}");
        std::thread::sleep(Duration::from_millis(1));
        let outcome = runtime.advance_time(Duration::from_millis(4), 64);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        console.extend(outcome.console);
    }
    assert!(
        console.iter().any(|line| line.contains("worker passed")),
        "{console:?}"
    );
}
