//! Canvas contexts and page presentation.
use super::*;

const CLEAR: &str = r#"
    globalThis.clearTo=(context,device,color)=>{const encoder=device.createCommandEncoder();
        encoder.beginRenderPass({colorAttachments:[{view:context.getCurrentTexture().createView(),loadOp:'clear',storeOp:'store',clearValue:color}]}).end();
        device.queue.submit([encoder.finish()])};
    globalThis.pixel=source=>{const copy=new OffscreenCanvas(1,1),ctx=copy.getContext('2d');ctx.drawImage(source,0,0);return [...ctx.getImageData(0,0,1,1).data]};
"#;

fn page(code: &str) -> Page {
    Page::new("https://example.test/", "", &format!("{CLEAR}{code}"))
}

#[test]
fn configuration_controls_the_current_texture() {
    page(r#"
        const canvas=document.querySelector('canvas'),context=canvas.getContext('webgpu');
        assert(context instanceof GPUCanvasContext && canvas.getContext('webgpu')===context && canvas.getContext('2d')===null,'context');
        assert(context.canvas===canvas,'canvas');equal(context.getConfiguration(),null,'unconfigured');
        throws('InvalidStateError',()=>context.getCurrentTexture(),'unconfigured texture');
        const device=await newDevice();
        throws('TypeError',()=>context.configure({device,format:'rgba8snorm'}),'format');
        context.configure({device,format:'rgba8unorm',alphaMode:'premultiplied'});
        const configuration=context.getConfiguration();
        equal([configuration.format,configuration.alphaMode,configuration.usage,configuration.toneMapping.mode],['rgba8unorm','premultiplied',16,'standard'],'configuration');
        assert(configuration.device===device,'device');
        const texture=context.getCurrentTexture();assert(texture===context.getCurrentTexture(),'same frame');
        equal([texture.width,texture.height,texture.format,texture.usage],[4,4,'rgba8unorm',16],'texture');
        canvas.width=6;const next=context.getCurrentTexture();assert(next!==texture,'resized');equal([next.width,next.height],[6,4],'size');
        clearTo(context,device,[1,0,0,1]);equal(pixel(canvas),[255,0,0,255],'drawImage');
        assert(canvas.toDataURL().length>50,'export');
        context.unconfigure();equal(pixel(canvas),[0,0,0,0],'unconfigured pixels');
        assert(await scoped(device,()=>context.configure({device,format:'rgba8unorm',usage:0})) instanceof GPUValidationError,'bad usage');
    "#)
    .finish();
}

#[test]
fn offscreen_canvases_transfer_bitmaps_in_both_realms() {
    const CODE: &str = r#"
        const device=await newDevice();const done=await clean(device);
        const canvas=new OffscreenCanvas(3,2),context=canvas.getContext('webgpu');
        context.configure({device,format:navigator.gpu.getPreferredCanvasFormat()});
        clearTo(context,device,[0,1,0,1]);
        const bitmap=canvas.transferToImageBitmap();equal([bitmap.width,bitmap.height],[3,2],'size');
        equal(pixel(bitmap),[0,255,0,255],'bitmap');
        const before=context.getCurrentTexture();clearTo(context,device,[0,0,1,1]);
        const blob=await canvas.convertToBlob();equal(blob.type,'image/png','blob');
        await new Promise(done=>setTimeout(done,40));
        assert(context.getCurrentTexture()!==before,'frames end without a paint');await done();
    "#;
    page(CODE).finish();
    run_worker(&format!("{CLEAR}{CODE}"));
}

#[test]
fn paint_checkpoints_present_frames_and_expire_textures() {
    let mut page = page(
        r#"
        const canvas=document.querySelector('canvas'),context=canvas.getContext('webgpu'),device=await newDevice();
        globalThis.gpu={canvas,context,device};
        context.configure({device,format:'bgra8unorm',alphaMode:'premultiplied'});
        clearTo(context,device,[0.25,0.5,0,0.5]);gpu.texture=context.getCurrentTexture();
    "#,
    );
    page.finish();
    let frames = page.runtime.take_canvas_presentation().unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!((frames[0].width, frames[0].height), (4, 4));
    let pixels = frames[0].pixels.as_deref().unwrap();
    // Paint receives straight alpha: 0.25 / 0.5 and 0.5 / 0.5.
    assert!(pixels[0].abs_diff(128) <= 2 && pixels[1] >= 253 && pixels[2] == 0);
    assert_eq!(pixels[3], 128);
    // Nothing new was drawn, so the next checkpoint repeats nothing.
    assert!(page.runtime.take_canvas_presentation().unwrap().is_empty());
}

#[test]
fn a_resized_canvas_goes_on_sharing_frames_without_reading_pixels() {
    let mut page = page(
        r#"
        const canvas=document.querySelector('canvas'),context=canvas.getContext('webgpu'),device=await newDevice();
        context.configure({device,format:'bgra8unorm'});clearTo(context,device,[0,1,0,1]);
        setTimeout(()=>clearTo(context,device,[0,1,0,1]),100000);
        setTimeout(()=>{canvas.width=6;clearTo(context,device,[0,0,1,1])},200000);
    "#,
    );
    page.finish();
    let runtime = &mut page.runtime;
    assert_eq!(runtime.take_canvas_presentation().unwrap().len(), 1);
    runtime.set_gpu_canvas_enabled(true);
    runtime.advance_time(Duration::from_secs(100), 64);
    let deadline = Instant::now() + TIMEOUT;
    while !runtime
        .take_canvas_presentation()
        .unwrap()
        .iter()
        .any(|frame| frame.gpu_frame.is_some())
    {
        assert!(Instant::now() < deadline, "no shared frame");
        std::thread::sleep(Duration::from_millis(1));
    }
    runtime.advance_time(Duration::from_secs(100), 64);
    let frame = loop {
        // Until the new size is ready no checkpoint repeats the old one.
        if let Some(frame) = runtime.take_canvas_presentation().unwrap().pop() {
            break frame;
        }
        assert!(Instant::now() < deadline, "no resized frame");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!((frame.width, frame.height), (6, 4));
    assert!(frame.pixels.is_none() && frame.gpu_frame.is_some());
    // Software presentation still reads the real pixels.
    runtime.set_gpu_canvas_enabled(false);
    let frames = runtime.take_canvas_presentation().unwrap();
    assert_eq!(
        frames[0].pixels.as_deref().unwrap(),
        [0, 0, 255, 255].repeat(24)
    );
}
