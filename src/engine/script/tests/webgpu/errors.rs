//! Error scopes, uncaptured errors, compilation messages and pipelines.
use super::*;

#[test]
fn error_scopes_nest_and_uncaptured_errors_dispatch_events() {
    run(r#"
        const device=await newDevice(),bad=()=>device.createBuffer({size:4,usage:0});
        device.pushErrorScope('out-of-memory');device.pushErrorScope('validation');bad();
        const inner=await device.popErrorScope(),outer=await device.popErrorScope();
        assert(inner instanceof GPUValidationError && inner instanceof GPUError && inner.message,'inner');equal(outer,null,'outer');
        await rejects('OperationError',device.popErrorScope(),'empty stack');
        const events=[];let handled=0;
        device.onuncapturederror=event=>{handled++;event.preventDefault()};
        equal(typeof device.onuncapturederror,'function','handler');
        const seen=new Promise(resolve=>device.addEventListener('uncapturederror',event=>{events.push(event);resolve()}));
        bad();await seen;
        const [event]=events;
        assert(event instanceof GPUUncapturedErrorEvent && event.isTrusted && event.cancelable && event.defaultPrevented,'event');
        assert(event.error instanceof GPUValidationError && event.target===device,'error');equal(handled,1,'handler count');
        device.onuncapturederror=null;equal(device.onuncapturederror,null,'cleared');
        const made=new GPUInternalError('text');equal(made.message,'text','constructor');
        throws('TypeError',()=>GPUValidationError('x'),'call');throws('TypeError',()=>new GPUError('x'),'abstract');
        throws('TypeError',()=>device.pushErrorScope('other'),'filter');
    "#);
}

#[test]
fn shader_and_pipeline_failures_are_reported_with_positions() {
    run(r#"
        const device=await newDevice();device.pushErrorScope('validation');
        const module=device.createShaderModule({code:'// é\nfn main( {'});
        assert(await device.popErrorScope() instanceof GPUValidationError,'module');
        const info=await module.getCompilationInfo();assert(info instanceof GPUCompilationInfo,'info');
        const [message]=info.messages;assert(message instanceof GPUCompilationMessage,'message');
        equal([message.type,message.lineNum],['error',2],'position');assert(Object.isFrozen(info.messages),'frozen');
        const good=device.createShaderModule({code:'@compute @workgroup_size(1) fn main(){}'});
        equal((await good.getCompilationInfo()).messages.length,0,'clean');
        const error=await rejects('GPUPipelineError',device.createComputePipelineAsync({layout:'auto',compute:{module:good,entryPoint:'none'}}),'async');
        assert(error instanceof GPUPipelineError && error instanceof DOMException,'type');equal(error.reason,'validation','reason');
        const made=new GPUPipelineError('m',{reason:'internal'});equal([made.message,made.reason,made.name],['m','internal','GPUPipelineError'],'made');
        const sync=await scoped(device,()=>device.createComputePipeline({layout:'auto',compute:{module:good,entryPoint:'none'}}));
        assert(sync instanceof GPUValidationError,'sync');
        throws('TypeError',()=>device.createComputePipeline({layout:'other',compute:{module:good}}),'layout');
        throws('TypeError',()=>device.createTexture({size:[4],format:'bc1-rgba-unorm',usage:4,...device.features.has('texture-compression-bc')?{format:'x'}:{}}),'gated format');
        throws('TypeError',()=>device.createQuerySet({type:'timestamp',count:2}),'timestamp');
        throws('TypeError',()=>device.createTexture({size:[],format:'rgba8unorm',usage:4}),'empty extent');
    "#);
}

#[test]
fn promises_settle_in_queue_order_and_objects_of_other_devices_fail() {
    run(r#"
        const a=await newDevice(),b=await newDevice(),order=[];
        const buffer=a.createBuffer({size:4,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST});
        // A mapping settles before work observed after it; later queue
        // observations never overtake earlier ones.
        const work=[buffer.mapAsync(1).then(()=>order.push(1)),a.queue.onSubmittedWorkDone().then(()=>order.push(2)),
            a.queue.onSubmittedWorkDone().then(()=>order.push(3))];
        await Promise.all(work);equal(order,[1,2,3],'order');
        const foreign=b.createBuffer({size:4,usage:GPUBufferUsage.COPY_DST});
        assert(await scoped(a,()=>a.queue.writeBuffer(foreign,0,new Uint32Array(1))) instanceof GPUValidationError,'other device');
        a.destroy();equal((await a.lost).reason,'destroyed','a');
        assert(await scoped(b,()=>b.queue.writeBuffer(foreign,0,new Uint32Array(1)))===null,'b lives');
        equal(await scoped(a,()=>a.createBuffer({size:4,usage:0})),null,'lost devices stay silent');
    "#);
}
