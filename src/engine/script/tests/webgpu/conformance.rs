//! Rules the published WebGPU conformance suite found missing.
use super::*;

#[test]
fn mapped_memory_only_detaches_at_unmap() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const buffer=device.createBuffer({size:8,usage:GPUBufferUsage.COPY_SRC,mappedAtCreation:true});
        const range=buffer.getMappedRange();new Uint32Array(range)[0]=7;
        throws('TypeError',()=>range.transfer(),'transfer()');
        throws('TypeError',()=>structuredClone(range,{transfer:[range]}),'clone');
        const {port1,port2}=new MessageChannel();let received=0;port2.onmessage=()=>received++;
        throws('TypeError',()=>port1.postMessage(range,[range]),'message');
        await new Promise(done=>setTimeout(done,20));equal(received,0,'nothing was sent');port1.close();
        equal(range.byteLength,8,'still attached');buffer.unmap();equal(range.byteLength,0,'detached');
        equal(new Uint32Array(await readBuffer(device,buffer))[0],7,'contents');await done();
    "#);
}

#[test]
fn a_cleared_error_handler_moves_behind_later_listeners() {
    run(r#"
        const device=await newDevice(),order=[];
        const fail=async()=>{device.createBuffer({size:4,usage:0});await device.queue.onSubmittedWorkDone();
            await new Promise(done=>setTimeout(done,20))};
        device.onuncapturederror=()=>order.push('first');
        device.addEventListener('uncapturederror',()=>order.push('listener'));
        device.onuncapturederror=()=>order.push('second');await fail();
        device.onuncapturederror=null;device.onuncapturederror=()=>order.push('third');await fail();
        equal(order,['second','listener','listener','third'],'order');
    "#);
}

#[test]
fn passes_start_with_a_zero_blend_constant_and_enforce_max_draw_count() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const module=device.createShaderModule({code:`
            @vertex fn v(@builtin(vertex_index) i:u32)->@builtin(position) vec4f{
                return vec4f(array(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3))[i],0,1);}
            @fragment fn f()->@location(0) vec4f{return vec4f(1);}`});
        const part={srcFactor:'constant',dstFactor:'zero'};
        const pipeline=device.createRenderPipeline({layout:'auto',vertex:{module},fragment:{module,
            targets:[{format:'rgba8unorm',blend:{color:part,alpha:part}}]}});
        const target=device.createTexture({size:[1,1],format:'rgba8unorm',usage:17});
        const record=(draws,maxDrawCount,bundled)=>{
            const encoder=device.createCommandEncoder(),pass=encoder.beginRenderPass({maxDrawCount,
                colorAttachments:[{view:target,loadOp:'clear',storeOp:'store',clearValue:[1,1,1,1]}]});
            const bundle=device.createRenderBundleEncoder({colorFormats:['rgba8unorm']});
            for(const recorder of [bundle,pass]){recorder.setPipeline(pipeline)}
            for(let i=0;i<draws;i++)(bundled?bundle:pass).draw(3);
            pass.executeBundles([bundle.finish()]);pass.end();return encoder.finish()};
        device.queue.submit([record(1)]);
        const output=device.createBuffer({size:256,usage:GPUBufferUsage.COPY_DST|GPUBufferUsage.COPY_SRC});
        const encoder=device.createCommandEncoder();
        encoder.copyTextureToBuffer({texture:target},{buffer:output},[1,1]);device.queue.submit([encoder.finish()]);
        equal([...new Uint8Array(await readBuffer(device,output,4))],[0,0,0,0],'transparent constant');
        for(const bundled of [false,true]){
            equal(await scoped(device,()=>record(2,2,bundled)),null,'at the limit');
            let commands;const error=await scoped(device,()=>{commands=record(3,2,bundled)});
            assert(error instanceof GPUValidationError,'over the limit');
            assert(await scoped(device,()=>device.queue.submit([commands])) instanceof GPUValidationError,'invalid commands');
        }
        await done();
    "#);
}

#[test]
fn alpha_to_coverage_needs_samples_alpha_and_no_sample_mask() {
    run(r#"
        const device=await newDevice();
        const module=device.createShaderModule({code:`
            @vertex fn v()->@builtin(position) vec4f{return vec4f(0);}
            @fragment fn f()->@location(0) vec4f{return vec4f(1);}
            struct Masked{@location(0) color:vec4f,@builtin(sample_mask) mask:u32}
            @fragment fn m()->Masked{return Masked(vec4f(1),1);}`});
        const make=(count,format,entryPoint='f')=>({layout:'auto',vertex:{module},multisample:{count,alphaToCoverageEnabled:true},
            fragment:{module,entryPoint,targets:[format&&{format}]}});
        equal(await scoped(device,()=>device.createRenderPipeline(make(4,'rgba8unorm'))),null,'valid');
        for(const bad of [make(1,'rgba8unorm'),make(4,'r8unorm'),make(4,'rgba8uint'),make(4,'rgba8unorm','m')]){
            const error=await scoped(device,()=>device.createRenderPipeline(bad));
            assert(error?.message.includes('alpha-to-coverage'),error?.message);
            const reason=(await rejects('GPUPipelineError',device.createRenderPipelineAsync(bad),'async')).reason;
            equal(reason,'validation','reason');
        }
    "#);
}

#[test]
fn lost_devices_abort_mappings_and_still_create_pipelines() {
    run(r#"
        const device=await newDevice();
        const buffer=device.createBuffer({size:4,usage:GPUBufferUsage.MAP_READ});
        const module=device.createShaderModule({code:'@compute @workgroup_size(1) fn c(){}'});
        device.destroy();await device.lost;
        await rejects('AbortError',buffer.mapAsync(1),'mapping');
        const pipeline=await device.createComputePipelineAsync({layout:'auto',compute:{module,entryPoint:'missing'}});
        assert(pipeline instanceof GPUComputePipeline,'pipeline');
    "#);
}

#[test]
fn views_queries_bundles_and_reflection_follow_the_specification() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const texture=device.createTexture({size:[4,4],format:'rgba8unorm',usage:4,textureBindingViewDimension:'2d'});
        equal(texture.textureBindingViewDimension,undefined,'core reflection');
        throws('TypeError',()=>texture.createView({swizzle:'rgbA'}),'swizzle spelling');
        assert(await scoped(device,()=>texture.createView({swizzle:'bgra'})) instanceof GPUValidationError,'swizzle feature');
        texture.destroy();let view;
        equal(await scoped(device,()=>{view=texture.createView()}),null,'destroyed view');
        const layout=device.createBindGroupLayout({entries:[{binding:0,visibility:4,texture:{}}]});
        equal(await scoped(device,()=>device.createBindGroup({layout,entries:[{binding:0,resource:view}]})),
            null,'destroyed binding');
        equal(device.createQuerySet({type:'occlusion',count:0}).count,0,'empty query set');
        for(const bad of [{colorFormats:[]},{colorFormats:[null]},{colorFormats:[],depthStencilFormat:'r8unorm'}])
            assert(await scoped(device,()=>device.createRenderBundleEncoder(bad)) instanceof GPUValidationError,'bundle');
        throws('OperationError',()=>device.queue.copyExternalImageToTexture({source:new OffscreenCanvas(1,1)},
            {texture},[1,1]),'canvas without a context');
        await done();
    "#);
}

#[test]
fn image_copies_flip_only_the_copied_rows() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const image=new ImageData(1,3);for(let row=0;row<3;row++)image.data.set([row,0,0,255],row*4);
        const texture=device.createTexture({size:[1,2],format:'rgba8unorm',usage:1|2|16});
        device.queue.copyExternalImageToTexture({source:image,origin:[0,1],flipY:true},{texture},[1,2]);
        const output=device.createBuffer({size:512,usage:GPUBufferUsage.COPY_DST|GPUBufferUsage.COPY_SRC});
        const encoder=device.createCommandEncoder();
        encoder.copyTextureToBuffer({texture},{buffer:output,bytesPerRow:256},[1,2]);device.queue.submit([encoder.finish()]);
        const bytes=new Uint8Array(await readBuffer(device,output));
        equal([bytes[0],bytes[256]],[2,1],'rows');await done();
    "#);
}

#[test]
fn canvas_descriptors_are_validated_by_configure_and_every_frame() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const canvas=new OffscreenCanvas(0,1),context=canvas.getContext('webgpu');
        const invalid=async(run,label)=>assert(await scoped(device,run) instanceof GPUValidationError,label);
        await invalid(()=>context.configure({device,format:'bgra8unorm'}),'empty canvas');
        canvas.width=1;equal(await scoped(device,()=>context.getCurrentTexture()),null,'repaired');
        canvas.width=0;let texture;await invalid(()=>{texture=context.getCurrentTexture()},'empty frame');
        equal(texture.width,0,'width');await invalid(()=>texture.createView(),'invalid texture');
        canvas.width=2;await invalid(()=>context.configure({device,format:'bgra8unorm',usage:0}),'usage');
        await invalid(()=>context.getCurrentTexture(),'frame usage');await done();
    "#);
}

#[test]
fn detached_canvases_end_their_frame_with_the_animation_frame() {
    run(r#"
        const device=await newDevice(),canvas=document.createElement('canvas'),context=canvas.getContext('webgpu');
        context.configure({device,format:'bgra8unorm'});
        const first=context.getCurrentTexture();await null;assert(first===context.getCurrentTexture(),'same frame');
        await new Promise(done=>requestAnimationFrame(()=>setTimeout(done)));
        assert(first!==context.getCurrentTexture(),'next frame');
        let view;equal(await scoped(device,()=>{view=first.createView()}),null,'an expired texture still makes views');
        const layout=device.createBindGroupLayout({entries:[{binding:0,visibility:4,texture:{}}]});
        assert(await scoped(device,()=>device.createBindGroup({layout,entries:[{binding:0,resource:view}]}))
            instanceof GPUValidationError,'using one fails');
    "#);
}

#[test]
fn a_collected_device_still_settles_its_lost_promise() {
    run(r#"
        const kept=await newDevice();const done=await clean(kept);
        let lost,reference;
        await (async()=>{const device=await newDevice();reference=new WeakRef(device);lost=device.lost;device.destroy()})();
        // Allocate until the collector runs; the loss is delivered by a later task, which waits
        // behind whatever else this process asked of the GPU.
        for(const start=performance.now();performance.now()-start<20000&&reference.deref();){
            for(let i=0;i<8;i++)new Uint8Array(8<<20)[0]=1;
            await new Promise(done=>setTimeout(done))}
        assert(!reference.deref(),'the wrapper was collected');
        equal((await lost).reason,'destroyed','reason');await done();
    "#);
}

#[test]
fn dropped_textures_are_collected_before_memory_runs_out() {
    run_alone(
        r#"
        const device=await newDevice();const done=await clean(device);
        // Twice the process budget, kept only by unreachable wrappers.
        for(let i=0;i<256;i++){
            device.createTexture({size:[1024,1024],format:'rgba8unorm',usage:GPUTextureUsage.COPY_DST});
            await device.queue.onSubmittedWorkDone();await new Promise(done=>setTimeout(done,2))}
        await done();
    "#,
    );
}

#[test]
fn bundles_use_the_stencil_reference_of_their_pass() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const module=device.createShaderModule({code:`
            @vertex fn v(@builtin(vertex_index) i:u32)->@builtin(position) vec4f{
                return vec4f(array(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3))[i],0,1);}
            @fragment fn f()->@location(0) vec4f{return vec4f(1);}`});
        const pipeline=await device.createRenderPipelineAsync({layout:'auto',vertex:{module},fragment:{module,
            targets:[{format:'rgba8unorm'}]},depthStencil:{format:'stencil8',stencilFront:{compare:'equal'}}});
        const bundler=device.createRenderBundleEncoder({colorFormats:['rgba8unorm'],depthStencilFormat:'stencil8'});
        bundler.setPipeline(pipeline);bundler.draw(3);const bundle=bundler.finish();
        const target=device.createTexture({size:[1,1],format:'rgba8unorm',usage:17});
        const stencil=device.createTexture({size:[1,1],format:'stencil8',usage:16});
        for(const reference of [0,1]){
            const encoder=device.createCommandEncoder(),pass=encoder.beginRenderPass({
                colorAttachments:[{view:target,loadOp:'clear',storeOp:'store'}],
                depthStencilAttachment:{view:stencil,stencilLoadOp:'clear',stencilStoreOp:'store',stencilClearValue:0}});
            pass.setStencilReference(reference);pass.executeBundles([bundle]);pass.end();
            const output=device.createBuffer({size:256,usage:GPUBufferUsage.COPY_DST|GPUBufferUsage.COPY_SRC});
            encoder.copyTextureToBuffer({texture:target},{buffer:output},[1,1]);device.queue.submit([encoder.finish()]);
            equal(new Uint8Array(await readBuffer(device,output,4))[0],reference===0?255:0,`reference ${reference}`);
        }
        await done();
    "#);
}
