//! Lends script the memory of the change counts of this thread's nodes. The bootstrap keeps
//! the array private, so author code can neither write nor detach it.
use crate::engine::dom::node::change_count::node_change_counts;

unsafe extern "C" fn keep(_: *mut std::ffi::c_void, _: usize, _: *mut std::ffi::c_void) {}

thread_local! {
    static MEMORY: v8::SharedRef<v8::BackingStore> = {
        let counts = node_change_counts();
        // SAFETY: the counts are never freed, and only this thread's isolates get the buffer.
        unsafe {
            v8::ArrayBuffer::new_backing_store_from_ptr(
                counts.as_ptr().cast_mut().cast(),
                size_of_val(counts),
                keep,
                std::ptr::null_mut(),
            )
        }
        .make_shared()
    };
}

pub(super) fn dispatch(scope: &mut v8::PinScope, mut output: v8::ReturnValue) {
    let buffer = MEMORY.with(|memory| v8::ArrayBuffer::with_backing_store(scope, memory));
    output.set(buffer.into());
}
