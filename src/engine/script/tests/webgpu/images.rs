//! Copies from web images into textures.
use super::*;

const COPY: &str = r#"
    const device=await newDevice();const done=await clean(device);
    const source=new OffscreenCanvas(2,2),ctx=source.getContext('2d');
    ctx.fillStyle='rgb(255,0,0)';ctx.fillRect(0,0,2,1);ctx.fillStyle='rgb(0,0,255)';ctx.fillRect(0,1,2,1);
    const texture=device.createTexture({size:[2,2],format:'rgba8unorm',usage:GPUTextureUsage.COPY_SRC|GPUTextureUsage.COPY_DST|GPUTextureUsage.RENDER_ATTACHMENT});
    const read=async()=>{const buffer=device.createBuffer({size:512,usage:GPUBufferUsage.COPY_SRC|GPUBufferUsage.COPY_DST});
        const encoder=device.createCommandEncoder();encoder.copyTextureToBuffer({texture},{buffer,bytesPerRow:256},[2,2]);
        device.queue.submit([encoder.finish()]);const bytes=new Uint8Array(await readBuffer(device,buffer));
        return [[...bytes.slice(0,4)],[...bytes.slice(256,260)]]};
    device.queue.copyExternalImageToTexture({source},{texture},[2,2]);
    equal(await read(),[[255,0,0,255],[0,0,255,255]],'canvas');
    device.queue.copyExternalImageToTexture({source:await createImageBitmap(source),flipY:true},{texture},{width:2,height:2});
    equal(await read(),[[0,0,255,255],[255,0,0,255]],'flipped bitmap');
    const data=new ImageData(new Uint8ClampedArray([0,255,0,128,0,255,0,128]),2,1);
    device.queue.copyExternalImageToTexture({source:data},{texture,premultipliedAlpha:true},[2,1]);
    equal((await read())[0],[0,128,0,128],'premultiplied');
    device.queue.writeTexture({texture,origin:[0,1]},new Uint8Array([9,9,9,9,1,2,3,4,5,6,7,8]),{offset:4},[2]);
    equal((await read())[1],[1,2,3,4],'writeTexture');
    throws('OperationError',()=>device.queue.copyExternalImageToTexture({source},{texture},[3,1]),'size');
    throws('TypeError',()=>device.queue.copyExternalImageToTexture({source:{}},{texture},[1,1]),'type');await done();
"#;

#[test]
fn window_images_upload_with_orientation_and_alpha() {
    run(COPY);
}

#[test]
fn worker_images_upload_with_orientation_and_alpha() {
    run_worker(COPY);
}

#[test]
fn video_frames_import_as_external_textures() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const canvas=new OffscreenCanvas(2,2),ctx=canvas.getContext('2d');ctx.fillStyle='rgb(0,255,0)';ctx.fillRect(0,0,2,2);
        const frame=new VideoFrame(canvas,{timestamp:0});
        const texture=device.importExternalTexture({source:frame});assert(texture instanceof GPUExternalTexture,'type');
        const module=device.createShaderModule({code:`
            @group(0) @binding(0) var image:texture_external;@group(0) @binding(1) var<storage,read_write> out:vec4f;
            @compute @workgroup_size(1) fn main(){out=textureLoad(image,vec2u(1,1));}`});
        const pipeline=device.createComputePipeline({layout:'auto',compute:{module}});
        const buffer=device.createBuffer({size:16,usage:GPUBufferUsage.STORAGE|GPUBufferUsage.COPY_SRC});
        const encoder=device.createCommandEncoder(),pass=encoder.beginComputePass();pass.setPipeline(pipeline);
        pass.setBindGroup(0,device.createBindGroup({layout:pipeline.getBindGroupLayout(0),entries:[{binding:0,resource:texture},{binding:1,resource:buffer}]}));
        pass.dispatchWorkgroups(1);pass.end();device.queue.submit([encoder.finish()]);
        const color=[...new Float32Array(await readBuffer(device,buffer))].map(value=>Math.round(value*100)/100);
        equal(color,[0,1,0,1],'color');frame.close();
        throws('TypeError',()=>device.importExternalTexture({source:canvas}),'canvas source');await done();
    "#);
}
