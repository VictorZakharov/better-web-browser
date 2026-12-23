//! Lends script the memory of the document change count. The bootstrap keeps the array
//! private, so author code can neither write nor detach it.
use crate::engine::dom::node::change_count::change_count;

unsafe extern "C" fn keep(_: *mut std::ffi::c_void, _: usize, _: *mut std::ffi::c_void) {}

thread_local! {
    static MEMORY: v8::SharedRef<v8::BackingStore> = {
        let count = change_count();
        // SAFETY: the count is never freed, and only this thread's isolates get the buffer.
        unsafe {
            v8::ArrayBuffer::new_backing_store_from_ptr(
                count.as_ptr().cast(),
                size_of_val(count),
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
