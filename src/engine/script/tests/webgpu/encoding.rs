//! Pipelines, command recording and render bundles.
use super::*;

const COMPUTE: &str = r#"
    const device=await newDevice();const done=await clean(device);
    const module=device.createShaderModule({code:`
        @group(0) @binding(0) var<storage,read_write> data:array<u32>;
        override factor:u32=2;
        @compute @workgroup_size(4) fn main(@builtin(global_invocation_id) id:vec3u){data[id.x]=data[id.x]*factor+id.x;}`});
    const pipeline=await device.createComputePipelineAsync({layout:'auto',compute:{module,constants:{factor:3}}});
    assert(pipeline instanceof GPUComputePipeline,'pipeline');
    const buffer=device.createBuffer({size:32,usage:GPUBufferUsage.STORAGE|GPUBufferUsage.COPY_SRC,mappedAtCreation:true});
    new Uint32Array(buffer.getMappedRange()).set([1,2,3,4,5,6,7,8]);buffer.unmap();
    const group=device.createBindGroup({layout:pipeline.getBindGroupLayout(0),entries:[{binding:0,resource:{buffer}}]});
    const encoder=device.createCommandEncoder({label:'work'});const pass=encoder.beginComputePass();
    pass.setPipeline(pipeline);pass.setBindGroup(0,group);pass.pushDebugGroup('go');pass.dispatchWorkgroups(2);pass.popDebugGroup();pass.end();
    device.queue.submit([encoder.finish()]);
    equal([...new Uint32Array(await readBuffer(device,buffer))],[3,7,11,15,19,23,27,31],'results');await done();
"#;

#[test]
fn compute_runs_in_a_window() {
    run(COMPUTE);
}

#[test]
fn compute_runs_in_a_worker() {
    run_worker(COMPUTE);
}

#[test]
fn render_passes_and_bundles_draw_exact_pixels() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const module=device.createShaderModule({code:`
            struct Out{@builtin(position) at:vec4f,@location(0) color:vec4f};
            @group(0) @binding(0) var<uniform> tint:vec4f;
            @vertex fn vs(@location(0) at:vec2f,@builtin(instance_index) i:u32)->Out{
                return Out(vec4f(at,0,1),select(tint,vec4f(0,0,1,1),i==1));}
            @fragment fn fs(in:Out)->@location(0) vec4f{return in.color;}`});
        const vertices=device.createBuffer({size:48,usage:GPUBufferUsage.VERTEX|GPUBufferUsage.COPY_DST});
        // Two triangles: the left half and the right half of the target.
        device.queue.writeBuffer(vertices,0,new Float32Array([-1,3,-1,-3,0,-3, 0,3,0,-3,3,3]));
        const layout=device.createBindGroupLayout({entries:[{binding:0,visibility:3,buffer:{hasDynamicOffset:true}}]});
        const pipeline=device.createRenderPipeline({layout:device.createPipelineLayout({bindGroupLayouts:[layout]}),
            vertex:{module,buffers:[{arrayStride:8,attributes:[{shaderLocation:0,offset:0,format:'float32x2'}]}]},
            fragment:{module,targets:[{format:'rgba8unorm'}]}});
        const uniforms=device.createBuffer({size:512,usage:GPUBufferUsage.UNIFORM|GPUBufferUsage.COPY_DST});
        device.queue.writeBuffer(uniforms,256,new Float32Array([1,0,0,1]));
        const group=device.createBindGroup({layout,entries:[{binding:0,resource:{buffer:uniforms,size:16}}]});
        const target=device.createTexture({size:[4,2],format:'rgba8unorm',usage:GPUTextureUsage.RENDER_ATTACHMENT|GPUTextureUsage.COPY_SRC});
        equal([target.width,target.height,target.depthOrArrayLayers,target.dimension],[4,2,1,'2d'],'texture');
        const bundler=device.createRenderBundleEncoder({colorFormats:['rgba8unorm']});
        bundler.setPipeline(pipeline);bundler.setVertexBuffer(0,vertices);
        bundler.setBindGroup(0,group,new Uint32Array([1,256]),1,1);bundler.draw(3,1,0,1);
        const bundle=bundler.finish();
        const encoder=device.createCommandEncoder();
        const pass=encoder.beginRenderPass({colorAttachments:[{view:target.createView(),loadOp:'clear',storeOp:'store',clearValue:{r:0,g:1,b:0,a:1}}]});
        pass.setViewport(0,0,4,2,0,1);pass.setScissorRect(1,0,3,2);
        pass.setPipeline(pipeline);pass.setVertexBuffer(0,vertices);pass.setBindGroup(0,group,[256]);pass.draw(3,1,3);pass.end();
        const second=encoder.beginRenderPass({colorAttachments:[{view:target,loadOp:'load',storeOp:'store'}]});
        second.setScissorRect(0,0,1,2);second.executeBundles([]);second.end();
        const read=device.createBuffer({size:512,usage:GPUBufferUsage.COPY_SRC|GPUBufferUsage.COPY_DST});
        encoder.copyTextureToBuffer({texture:target},{buffer:read,bytesPerRow:256},[4,2]);
        device.queue.submit([encoder.finish()]);
        const row=new Uint8Array(await readBuffer(device,read)).slice(256,272);
        equal([...row],[0,255,0,255, 0,255,0,255, 255,0,0,255, 255,0,0,255],'pixels');
        const again=device.createCommandEncoder();
        const third=again.beginRenderPass({colorAttachments:[{view:target,loadOp:'load',storeOp:'store'}]});
        third.executeBundles([bundle]);third.end();
        again.copyTextureToBuffer({texture:target},{buffer:read,bytesPerRow:256},{width:4,height:2});
        device.queue.submit([again.finish()]);
        equal([...new Uint8Array(await readBuffer(device,read)).slice(0,4)],[0,0,255,255],'bundle');await done();
    "#);
}

#[test]
fn command_buffers_are_single_use_and_ended_passes_reject_commands() {
    run(r#"
        const device=await newDevice();const encoder=device.createCommandEncoder(),commands=encoder.finish();
        assert(await scoped(device,()=>device.queue.submit([commands]))===null,'first submit');
        assert(await scoped(device,()=>device.queue.submit([commands])) instanceof GPUValidationError,'second submit');
        assert(await scoped(device,()=>encoder.finish()) instanceof GPUValidationError,'second finish');
        assert(await scoped(device,()=>encoder.clearBuffer(device.createBuffer({size:4,usage:8}))) instanceof GPUValidationError,'late command');
        const other=device.createCommandEncoder(),pass=other.beginComputePass();pass.end();
        assert(await scoped(device,()=>pass.end()) instanceof GPUValidationError,'ended pass');
        const open=device.createCommandEncoder();open.beginComputePass();
        assert(await scoped(device,()=>open.finish()) instanceof GPUValidationError,'open pass');
        throws('TypeError',()=>device.queue.submit([{}]),'brand');throws('TypeError',()=>device.queue.submit(),'arguments');
        throws('TypeError',()=>open.beginRenderPass({}),'required member');
        throws('TypeError',()=>pass.dispatchWorkgroups(-1),'EnforceRange');
    "#);
}

#[test]
fn long_recordings_grow_their_packet_and_keep_dropped_objects() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const target=device.createBuffer({size:4*2000,usage:GPUBufferUsage.COPY_DST|GPUBufferUsage.COPY_SRC});
        const encoder=device.createCommandEncoder();
        for(let index=0;index<2000;index++){
            const source=device.createBuffer({size:4,usage:GPUBufferUsage.COPY_SRC,mappedAtCreation:true});
            new Uint32Array(source.getMappedRange())[0]=index;source.unmap();
            encoder.copyBufferToBuffer(source,0,target,index*4,4);
        }
        device.queue.submit([encoder.finish()]);
        const values=new Uint32Array(await readBuffer(device,target));
        assert(values.every((value,index)=>value===index),'order');await done();
    "#);
}
