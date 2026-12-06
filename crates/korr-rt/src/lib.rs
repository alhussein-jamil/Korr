//! Process-lifetime runtime for Korr `String`, `Vec`, assert, and print.

use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
pub struct KStr {
    pub ptr: *mut u8,
    pub len: usize,
}

#[repr(C)]
pub struct KVec {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
    pub elem: usize,
}

static ASSERT_FAILED: AtomicBool = AtomicBool::new(false);

pub fn reset_assert() {
    ASSERT_FAILED.store(false, Ordering::Relaxed);
}

pub fn assert_failed() -> bool {
    ASSERT_FAILED.load(Ordering::Relaxed)
}

/// # Safety
/// `ptr` must be readable for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn korr_str_new(ptr: *const u8, len: i64) -> *mut KStr {
    let len = len.max(0) as usize;
    let bytes = if ptr.is_null() {
        Vec::<u8>::new()
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len).to_vec() }
    };
    let leaked = Box::leak(bytes.into_boxed_slice());
    Box::into_raw(Box::new(KStr {
        ptr: leaked.as_mut_ptr(),
        len: leaked.len(),
    }))
}

#[no_mangle]
pub extern "C" fn korr_str_eq(a: *const KStr, b: *const KStr) -> i64 {
    if a.is_null() || b.is_null() {
        return 0;
    }
    unsafe {
        let a = &*a;
        let b = &*b;
        let as_ = std::slice::from_raw_parts(a.ptr, a.len);
        let bs = std::slice::from_raw_parts(b.ptr, b.len);
        i64::from(as_ == bs)
    }
}

#[no_mangle]
pub extern "C" fn korr_vec_new(elem: i64) -> *mut KVec {
    Box::into_raw(Box::new(KVec {
        ptr: std::ptr::null_mut(),
        len: 0,
        cap: 0,
        elem: elem.max(1) as usize,
    }))
}

#[no_mangle]
pub extern "C" fn korr_vec_len(v: *const KVec) -> i64 {
    if v.is_null() {
        0
    } else {
        unsafe { (*v).len as i64 }
    }
}

/// # Safety
/// `v` must be a live vector or null. Elements are 8-byte values.
#[no_mangle]
pub unsafe extern "C" fn korr_vec_push_i64(v: *mut KVec, x: i64) {
    if v.is_null() {
        return;
    }
    unsafe {
        let vec = &mut *v;
        let mut buf = if vec.ptr.is_null() {
            Vec::new()
        } else {
            Vec::from_raw_parts(vec.ptr as *mut i64, vec.len, vec.cap)
        };
        buf.push(x);
        vec.len = buf.len();
        vec.cap = buf.capacity();
        vec.ptr = buf.as_mut_ptr() as *mut u8;
        vec.elem = 8;
        std::mem::forget(buf);
    }
}

/// # Safety
/// `v` must be a live vector or null. `i` is an element index.
#[no_mangle]
pub unsafe extern "C" fn korr_vec_set_i64(v: *mut KVec, i: i64, x: i64) {
    if v.is_null() || i < 0 {
        return;
    }
    unsafe {
        let vec = &*v;
        if (i as usize) >= vec.len || vec.ptr.is_null() {
            return;
        }
        *(vec.ptr as *mut i64).add(i as usize) = x;
    }
}

#[no_mangle]
pub extern "C" fn korr_vec_get_i64(v: *const KVec, i: i64) -> i64 {
    if v.is_null() || i < 0 {
        return 0;
    }
    unsafe {
        let vec = &*v;
        if (i as usize) >= vec.len || vec.ptr.is_null() {
            return 0;
        }
        *(vec.ptr as *const i64).add(i as usize)
    }
}

#[no_mangle]
pub extern "C" fn korr_assert(cond: i64) {
    if cond == 0 {
        ASSERT_FAILED.store(true, Ordering::Relaxed);
    }
}

#[no_mangle]
pub extern "C" fn korr_print_i64(x: i64) {
    println!("{x}");
}

/// # Safety
/// `s` must be a live `KStr` or null.
#[no_mangle]
pub unsafe extern "C" fn korr_print_str(s: *const KStr) {
    if s.is_null() {
        println!();
        return;
    }
    unsafe {
        let s = &*s;
        let bytes = std::slice::from_raw_parts(s.ptr, s.len);
        println!("{}", String::from_utf8_lossy(bytes));
    }
}

#[no_mangle]
pub extern "C" fn korr_alloc(size: i64) -> *mut u8 {
    let size = size.max(1) as usize;
    let mut buf = vec![0u8; size];
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}
