//! Validation rules and formats that the pinned wgpu fork adds. See `docs/webgpu.md`.
use super::*;

#[test]
fn destroyed_resources_can_be_bound_but_not_submitted() {
    run(r#"
        const device=await newDevice();
        const layout=device.createBindGroupLayout({entries:[{binding:0,visibility:4,buffer:{type:'storage'}},
            {binding:1,visibility:4,texture:{}}]});
        const pipeline=device.createComputePipeline({layout:device.createPipelineLayout({bindGroupLayouts:[layout]}),
            compute:{module:device.createShaderModule({code:'@compute @workgroup_size(1) fn main(){}'})}});
        for(const victim of ['buffer','texture','none']){
            const buffer=device.createBuffer({size:16,usage:GPUBufferUsage.STORAGE});
            const texture=device.createTexture({size:[1],format:'rgba8unorm',usage:GPUTextureUsage.TEXTURE_BINDING});
            ({buffer,texture})[victim]?.destroy();
            let group,commands;
            equal(await scoped(device,()=>{group=device.createBindGroup({layout,entries:[
                {binding:0,resource:{buffer}},{binding:1,resource:texture.createView()}]})}),null,`${victim}: bind group`);
            equal(await scoped(device,()=>{const encoder=device.createCommandEncoder(),pass=encoder.beginComputePass();
                pass.setPipeline(pipeline);pass.setBindGroup(0,group);pass.dispatchWorkgroups(1);pass.end();
                commands=encoder.finish()}),null,`${victim}: encoding`);
            const error=await scoped(device,()=>device.queue.submit([commands]));
            equal(error instanceof GPUValidationError,victim!=='none',`${victim}: submit`);
        }
    "#);
}

#[test]
fn a_stage_cannot_write_one_range_through_two_bindings() {
    run(r#"
        const device=await newDevice();
        const layout=device.createBindGroupLayout({entries:[0,1].map(binding=>
            ({binding,visibility:4,buffer:{type:'storage',hasDynamicOffset:true}}))});
        const pipeline=device.createComputePipeline({layout:device.createPipelineLayout({bindGroupLayouts:[layout]}),
            compute:{module:device.createShaderModule({code:`@group(0) @binding(0) var<storage,read_write> a:u32;
                @group(0) @binding(1) var<storage,read_write> b:u32;
                @compute @workgroup_size(1) fn main(){a=b;}`})}});
        const buffer=device.createBuffer({size:1024,usage:GPUBufferUsage.STORAGE});
        const group=device.createBindGroup({layout,entries:[0,1].map(binding=>({binding,resource:{buffer,size:16}}))});
        const dispatch=offsets=>scoped(device,()=>{const encoder=device.createCommandEncoder(),pass=encoder.beginComputePass();
            pass.setPipeline(pipeline);pass.setBindGroup(0,group,offsets);pass.dispatchWorkgroups(1);pass.end();encoder.finish()});
        assert(await dispatch([0,0]) instanceof GPUValidationError,'same range');
        equal(await dispatch([0,256]),null,'separate ranges');
        assert(await dispatch([256,256]) instanceof GPUValidationError,'same offset');
    "#);
}

#[test]
fn depth_textures_need_a_non_filtering_sampler() {
    run(r#"
        const device=await newDevice();
        const module=device.createShaderModule({code:`@group(0) @binding(0) var image:texture_depth_2d;
            @group(0) @binding(1) var point:sampler;
            @compute @workgroup_size(1) fn main(){_=textureGather(image,point,vec2f());}`});
        const make=layout=>device.createComputePipeline({layout,compute:{module}});
        for(const type of ['filtering','non-filtering']){
            const layout=device.createBindGroupLayout({entries:[{binding:0,visibility:4,texture:{sampleType:'depth'}},
                {binding:1,visibility:4,sampler:{type}}]});
            const error=await scoped(device,()=>make(device.createPipelineLayout({bindGroupLayouts:[layout]})));
            equal(error instanceof GPUValidationError,type==='filtering',type);
        }
        const resource=device.createTexture({size:[1],format:'depth32float',usage:GPUTextureUsage.TEXTURE_BINDING}).createView();
        const layout=make('auto').getBindGroupLayout(0);
        for(const minFilter of ['linear','nearest']){
            const error=await scoped(device,()=>device.createBindGroup({layout,entries:[{binding:0,resource},
                {binding:1,resource:device.createSampler({minFilter})}]}));
            equal(error instanceof GPUValidationError,minFilter==='linear',minFilter);
        }
    "#);
}

#[test]
fn unknown_diagnostic_rules_are_warnings() {
    run(r#"
        const device=await newDevice();
        const messages=async code=>(await device.createShaderModule({code}).getCompilationInfo()).messages;
        equal((await messages('diagnostic(off,derivative_uniformity);')).length,0,'known rule');
        const [warning,...others]=await messages('\n  diagnostic(off,derivative_uniform);');
        equal(others.length,0,'one message');
        equal([warning.type,warning.lineNum].join(),'warning,2','position');
    "#);
}

#[test]
fn passes_and_bundles_compare_read_only_flags_of_missing_aspects() {
    run(r#"
        const device=await newDevice(),depthStencilFormat='stencil8';
        const view=device.createTexture({size:[1],format:depthStencilFormat,usage:GPUTextureUsage.RENDER_ATTACHMENT}).createView();
        for(const passReadOnly of [false,true])for(const bundleReadOnly of [false,true]){
            const bundle=device.createRenderBundleEncoder({colorFormats:[],depthStencilFormat,
                depthReadOnly:bundleReadOnly,stencilReadOnly:true}).finish();
            const error=await scoped(device,()=>{const encoder=device.createCommandEncoder();
                const pass=encoder.beginRenderPass({colorAttachments:[],
                    depthStencilAttachment:{view,depthReadOnly:passReadOnly,stencilReadOnly:true}});
                pass.executeBundles([bundle]);pass.end();encoder.finish()});
            equal(error instanceof GPUValidationError,passReadOnly&&!bundleReadOnly,`${passReadOnly} ${bundleReadOnly}`);
        }
    "#);
}

#[test]
fn packed_snorm_vertices_reach_the_shader_as_signed_values() {
    run(r#"
        const device=await newDevice();
        const module=device.createShaderModule({code:`struct Out{@builtin(position) position:vec4f,@location(0) @interpolate(flat) value:vec4f}
            @vertex fn vertex(@location(2) packed:vec4f)->Out{return Out(vec4f(0,0,0,1),packed);}
            @fragment fn fragment(in:Out)->@location(0) vec4f{return in.value;}`});
        const pipeline=device.createRenderPipeline({layout:'auto',primitive:{topology:'point-list'},
            vertex:{module,buffers:[{arrayStride:4,attributes:[{shaderLocation:2,offset:0,format:'snorm10-10-10-2'}]}]},
            fragment:{module,targets:[{format:'rgba32float'}]}});
        const bits=(x,y,z,w)=>((x&1023)|(y&1023)<<10|(z&1023)<<20|(w&3)<<30)>>>0;
        const vertices=device.createBuffer({size:4,usage:GPUBufferUsage.VERTEX|GPUBufferUsage.COPY_DST});
        device.queue.writeBuffer(vertices,0,new Uint32Array([bits(511,-512,-511,-2)]));
        const target=device.createTexture({size:[1],format:'rgba32float',usage:GPUTextureUsage.RENDER_ATTACHMENT|GPUTextureUsage.COPY_SRC});
        const result=device.createBuffer({size:16,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST});
        const encoder=device.createCommandEncoder();
        const pass=encoder.beginRenderPass({colorAttachments:[{view:target.createView(),loadOp:'clear',storeOp:'store'}]});
        pass.setPipeline(pipeline);pass.setVertexBuffer(0,vertices);pass.draw(1);pass.end();
        encoder.copyTextureToBuffer({texture:target},{buffer:result},[1]);
        device.queue.submit([encoder.finish()]);
        await result.mapAsync(GPUMapMode.READ);
        equal([...new Float32Array(result.getMappedRange())],[1,-1,-1,-1],'values');
    "#);
}
