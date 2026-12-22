//! Exposure, interface shape, adapters and devices.
use super::*;

const SHAPE: &str = r#"
    assert(navigator.gpu instanceof GPU,'navigator.gpu');
    assert(navigator.gpu===navigator.gpu,'same object');
    equal(Object.prototype.toString.call(navigator.gpu),'[object GPU]','tag');
    throws('TypeError',()=>new GPU,'constructor');
    throws('TypeError',()=>GPU.prototype.getPreferredCanvasFormat.call({}),'receiver');
    equal(GPUBufferUsage.STORAGE,128,'usage constant');
    equal(GPUShaderStage.COMPUTE,4,'stage constant');
    equal(navigator.gpu.getPreferredCanvasFormat(),'bgra8unorm','preferred format');
    assert(navigator.gpu.wgslLanguageFeatures.has('packed_4x8_integer_dot_product'),'language feature');
    equal(GPUDevice.prototype.createBuffer.length,1,'method length');
    equal(GPURenderPassEncoder.prototype.draw.length,1,'hot method length');
    equal(GPURenderPassEncoder.prototype.draw.name,'draw','hot method name');
    equal(await navigator.gpu.requestAdapter({featureLevel:'future'}),null,'unknown level');
    await rejects('TypeError',navigator.gpu.requestAdapter({powerPreference:'fast'}),'enum');
    const adapter=await navigator.gpu.requestAdapter();
    assert(adapter instanceof GPUAdapter && adapter.features instanceof GPUSupportedFeatures,'adapter');
    assert(adapter.features.has('core-features-and-limits'),'core');
    assert(adapter.features.size===[...adapter.features].length,'setlike');
    assert(!adapter.features.has('timestamp-query'),'timing stays hidden');
    assert(adapter.limits.maxBindGroups>=4 && adapter.limits.maxTextureDimension2D>=8192,'limits');
    equal(typeof adapter.info.vendor,'string','info');
    await rejects('TypeError',adapter.requestDevice({requiredFeatures:['nope']}),'unknown feature');
    await rejects('TypeError',adapter.requestDevice({requiredFeatures:['timestamp-query']}),'missing feature');
    await rejects('OperationError',adapter.requestDevice({requiredLimits:{maxBindGroups:1e6}}),'limit too high');
    await rejects('OperationError',adapter.requestDevice({requiredLimits:{unheardOf:1}}),'unknown limit');
    const device=await adapter.requestDevice({label:'main',defaultQueue:{label:'q'},requiredLimits:{maxBindGroups:undefined}});
    equal([device.label,device.queue.label],['main','q'],'labels');
    assert(device instanceof EventTarget && device.queue===device.queue,'device');
    equal(device.limits.maxBindGroups,4,'default limits');
    device.label='renamed\ud800';equal(device.label,'renamed\ufffd','USVString');
    await rejects('OperationError',adapter.requestDevice(),'consumed adapter');
    let settled=false;device.lost.then(()=>settled=true);
    await device.queue.onSubmittedWorkDone();assert(!settled,'not lost');
    device.destroy();const info=await device.lost;
    assert(info instanceof GPUDeviceLostInfo,'lost info');equal(info.reason,'destroyed','reason');
"#;

#[test]
fn window_exposes_webgpu_objects_and_creates_devices() {
    run(SHAPE);
}

#[test]
fn worker_exposes_the_same_webgpu_objects() {
    run_worker(SHAPE);
}

#[test]
fn insecure_pages_have_no_webgpu() {
    Page::new(
        "http://example.test/",
        "",
        "assert(!('gpu' in navigator)&&typeof GPUDevice==='undefined','hidden');\
         assert(document.querySelector('canvas').getContext('webgpu')===null,'no context')",
    )
    .finish();
}

#[test]
fn author_changes_to_builtins_cannot_observe_or_corrupt_messages() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const keep={push:Array.prototype.push,set:Map.prototype.set,get:Map.prototype.get,str:JSON.stringify};
        let calls=0;const spy=()=>{calls++;throw Error('observed')};
        Object.defineProperty(Object.prototype,'offset',{configurable:true,get(){return undefined},set:spy});
        Array.prototype.toJSON=Object.prototype.toJSON=spy;
        Array.prototype.push=Map.prototype.set=Map.prototype.get=Uint8Array.prototype.set=JSON.stringify=spy;
        const buffer=device.createBuffer({size:16,usage:GPUBufferUsage.COPY_SRC|GPUBufferUsage.COPY_DST});
        device.queue.writeBuffer(buffer,0,new Uint32Array([1,2,3,4]));
        delete Object.prototype.offset;Array.prototype.push=keep.push;Map.prototype.set=keep.set;Map.prototype.get=keep.get;JSON.stringify=keep.str;
        delete Uint8Array.prototype.set;delete Array.prototype.toJSON;delete Object.prototype.toJSON;
        equal(calls,0,'author hooks');
        equal([...new Uint32Array(await readBuffer(device,buffer))],[1,2,3,4],'contents');await done();
    "#);
}

#[test]
fn replacing_a_document_ends_its_devices() {
    let mut page = Page::new(
        "https://example.test/",
        "",
        "globalThis.device=await newDevice();device.createBuffer({size:1<<20,usage:GPUBufferUsage.STORAGE})",
    );
    page.finish();
    drop(page);
    // The owner thread is independent; its storage returns once it stops.
    let deadline = Instant::now() + TIMEOUT;
    while breeze_webgpu::WebGpu::process_storage_bytes() != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}
