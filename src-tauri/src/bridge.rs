//! Calls into the Swift bridges (`native/`) that take a C string and hand back JSON.
use std::ffi::{c_char, CStr, CString};

/// Calls a bridge function with `input` as a C string and returns the JSON it handed back,
/// freed by the bridge's own `free`. None when `input` holds a NUL or the bridge returned null.
///
/// # Safety
///
/// `call` must only read its argument during the call and return null or a NUL-terminated
/// string that `free` frees, as the bridges' `strdup` results and `free` functions do.
pub(crate) unsafe fn bridge_json(
    input: &str,
    call: impl FnOnce(*const c_char) -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_char),
) -> Option<String> {
    let input = CString::new(input).ok()?;
    // `input` outlives the call, which only reads it.
    let output = call(input.as_ptr());
    if output.is_null() {
        return None;
    }
    // SAFETY: a non-null result is a NUL-terminated string the bridge handed over, read before
    // it is freed.
    let text = unsafe { CStr::from_ptr(output) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: freed once, by the bridge's own `free`, and never read again.
    unsafe { free(output) };
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static FREED: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn free(value: *mut c_char) {
        FREED.fetch_add(1, Ordering::SeqCst);
        // SAFETY: `value` came from `CString::into_raw` below.
        drop(unsafe { CString::from_raw(value) });
    }

    #[test]
    fn a_bridge_result_is_read_then_freed_once() {
        let echo = |input: *const c_char| {
            // SAFETY: `bridge_json` passes a NUL-terminated string alive for the call.
            let text = unsafe { CStr::from_ptr(input) }.to_str().unwrap();
            CString::new(format!("[{text}]")).unwrap().into_raw()
        };
        // SAFETY: `echo` returns a string `free` frees, or null.
        unsafe {
            assert_eq!(bridge_json("1", echo, free).as_deref(), Some("[1]"));
            assert_eq!(bridge_json("1", |_| std::ptr::null_mut(), free), None);
            assert_eq!(bridge_json("a\0b", |_| unreachable!(), free), None);
        }
        assert_eq!(FREED.load(Ordering::SeqCst), 1);
    }
}
