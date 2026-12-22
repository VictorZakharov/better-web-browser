//! Buffer mapping and queue uploads.
use super::*;

#[test]
fn mapped_at_creation_writes_reach_the_gpu_and_detach_views() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const buffer=device.createBuffer({size:32,usage:GPUBufferUsage.COPY_SRC,mappedAtCreation:true});
        equal(buffer.mapState,'mapped','state');
        const first=buffer.getMappedRange(0,8),second=buffer.getMappedRange(16,16);
        throws('OperationError',()=>buffer.getMappedRange(4,4),'alignment');
        throws('OperationError',()=>buffer.getMappedRange(0,4),'overlap');
        throws('OperationError',()=>buffer.getMappedRange(24,16),'bounds');
        new Uint32Array(first).set([7,8]);new Float32Array(second).fill(1.5);
        buffer.unmap();
        equal([first.byteLength,second.byteLength,buffer.mapState],[0,0,'unmapped'],'detached');
        const data=await readBuffer(device,buffer);
        equal([...new Uint32Array(data,0,4)],[7,8,0,0],'first');equal([...new Float32Array(data,16)],[1.5,1.5,1.5,1.5],'second');
        throws('RangeError',()=>device.createBuffer({size:6,usage:4,mappedAtCreation:true}),'size');
        throws('RangeError',()=>device.createBuffer({size:2**50,usage:4,mappedAtCreation:true}),'huge');
        throws('TypeError',()=>device.createBuffer({usage:4}),'required');await done();
    "#);
}

#[test]
fn mapping_states_follow_promises_and_cancellation() {
    run(r#"
        const device=await newDevice();
        const buffer=device.createBuffer({size:16,usage:GPUBufferUsage.MAP_READ|GPUBufferUsage.COPY_DST});
        throws('OperationError',()=>buffer.getMappedRange(),'unmapped');
        const pending=buffer.mapAsync(GPUMapMode.READ);equal(buffer.mapState,'pending','pending');
        const error=await scoped(device,()=>buffer.mapAsync(GPUMapMode.READ).catch(()=>{}));
        assert(error instanceof GPUValidationError,'double map');
        await pending;equal(buffer.mapState,'mapped','mapped');
        const range=buffer.getMappedRange();equal(range.byteLength,16,'length');buffer.unmap();equal(range.byteLength,0,'gone');
        const cancelled=buffer.mapAsync(GPUMapMode.READ);buffer.unmap();
        await rejects('AbortError',cancelled,'cancelled');equal(buffer.mapState,'unmapped','after cancel');
        await buffer.mapAsync(GPUMapMode.READ,8,8);
        throws('OperationError',()=>buffer.getMappedRange(0,8),'outside');equal(buffer.getMappedRange(8).byteLength,8,'part');
        device.pushErrorScope('validation');const wrong=device.createBuffer({size:4,usage:4});await rejects('OperationError',wrong.mapAsync(GPUMapMode.WRITE),'usage');await device.popErrorScope();
        const held=buffer.mapState;device.destroy();equal([held,buffer.mapState],['mapped','unmapped'],'device destroy');
        await rejects('AbortError',buffer.mapAsync(GPUMapMode.READ),'lost device');
    "#);
}

#[test]
fn repeated_write_mappings_keep_untouched_contents() {
    run(r#"
        const device=await newDevice();const done=await clean(device);
        const buffer=device.createBuffer({size:16,usage:GPUBufferUsage.MAP_WRITE|GPUBufferUsage.COPY_SRC});
        await buffer.mapAsync(GPUMapMode.WRITE);new Uint32Array(buffer.getMappedRange()).set([1,2,3,4]);buffer.unmap();
        await buffer.mapAsync(GPUMapMode.WRITE,8,8);const part=new Uint32Array(buffer.getMappedRange(8,8));
        equal([...part],[3,4],'previous contents');part[1]=9;buffer.unmap();
        equal([...new Uint32Array(await readBuffer(device,buffer))],[1,2,3,9],'result');await done();
    "#);
}

#[test]
fn queue_writes_honor_element_offsets_and_validate_ranges() {
    run(r#"
        const device=await newDevice();const done=await clean(device),queue=device.queue;
        const buffer=device.createBuffer({size:16,usage:GPUBufferUsage.COPY_DST|GPUBufferUsage.COPY_SRC});
        const words=new Uint32Array([9,10,11,12,13]);
        queue.writeBuffer(buffer,0,words,1,2);queue.writeBuffer(buffer,8,words.buffer,12,4);
        queue.writeBuffer(buffer,12,new DataView(words.buffer,16));
        equal([...new Uint32Array(await readBuffer(device,buffer))],[10,11,12,13],'contents');
        throws('OperationError',()=>queue.writeBuffer(buffer,0,words,4,2),'range');
        throws('OperationError',()=>queue.writeBuffer(buffer,0,new Uint8Array(3)),'multiple of four');
        throws('TypeError',()=>queue.writeBuffer(buffer,0,'text'),'source type');
        throws('TypeError',()=>queue.writeBuffer(buffer,-1,words),'EnforceRange');await done();
        const error=await scoped(device,()=>queue.writeBuffer(buffer,8,words,0,4));
        assert(error instanceof GPUValidationError,'past the end');
    "#);
}
