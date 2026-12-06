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

fn leak_kstr(mut bytes: Vec<u8>) -> *mut KStr {
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    std::mem::forget(bytes);
    Box::into_raw(Box::new(KStr { ptr, len }))
}

/// # Safety
/// `s` must be non-null. A null data pointer, a zero length, or a length that
/// cannot form a slice yields an empty view and is not read.
unsafe fn kstr_bytes<'a>(s: *const KStr) -> &'a [u8] {
    let s = unsafe { &*s };
    if s.ptr.is_null() || s.len == 0 || s.len > isize::MAX as usize {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(s.ptr, s.len) }
    }
}

/// # Safety
/// If `ptr` is non-null and `len` is positive, `ptr` must be readable for `len` bytes.
/// A null `ptr` or a non-positive `len` yields an empty string and does not read `ptr`.
/// If those bytes cannot be allocated, the function returns null and does not read `ptr`.
#[no_mangle]
pub unsafe extern "C" fn korr_str_new(ptr: *const u8, len: i64) -> *mut KStr {
    if ptr.is_null() || len <= 0 {
        return leak_kstr(Vec::new());
    }
    let Ok(n) = usize::try_from(len) else {
        return std::ptr::null_mut();
    };
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(n).is_err() || bytes.capacity() < n {
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::copy_nonoverlapping(ptr, bytes.as_mut_ptr(), n);
        bytes.set_len(n);
    }
    leak_kstr(bytes)
}

/// # Safety
/// `a` and `b` must each be null or point to a live `KStr`.
/// A null operand yields 0. A null data pointer is an empty string and is not read.
#[no_mangle]
pub unsafe extern "C" fn korr_str_eq(a: *const KStr, b: *const KStr) -> i64 {
    if a.is_null() || b.is_null() {
        return 0;
    }
    unsafe { i64::from(kstr_bytes(a) == kstr_bytes(b)) }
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

fn vec_i64_parts(ptr: *mut u8, len: usize, cap: usize) -> Option<(*mut i64, usize, usize)> {
    if ptr.is_null() || len > cap || ptr.align_offset(std::mem::align_of::<i64>()) != 0 {
        return None;
    }
    let bytes = cap.checked_mul(std::mem::size_of::<i64>())?;
    if bytes > isize::MAX as usize {
        return None;
    }
    Some((ptr as *mut i64, len, cap))
}

fn i64_index(vec: &KVec, i: i64) -> Option<usize> {
    if i < 0 || vec.ptr.is_null() || vec.len > vec.cap {
        return None;
    }
    if vec.ptr.align_offset(std::mem::align_of::<i64>()) != 0 {
        return None;
    }
    let bytes = vec.len.checked_mul(std::mem::size_of::<i64>())?;
    if bytes > isize::MAX as usize {
        return None;
    }
    let idx = usize::try_from(i).ok()?;
    if idx >= vec.len {
        None
    } else {
        Some(idx)
    }
}

/// # Safety
/// `v` must be null or point to a live `KVec`.
/// A null `v` yields 0. If `len` does not fit in `i64`, the result is `i64::MAX`.
#[no_mangle]
pub unsafe extern "C" fn korr_vec_len(v: *const KVec) -> i64 {
    if v.is_null() {
        return 0;
    }
    let len = unsafe { (*v).len };
    i64::try_from(len).unwrap_or(i64::MAX)
}

/// # Safety
/// `v` must be null or point to a live `KVec` of 8-byte elements.
/// The buffer is rebuilt only when `ptr` is non-null, aligned, `len <= cap`, and
/// the byte size fits an allocation. Otherwise the push starts empty and does not
/// free `ptr`. Allocation failure leaves `v` unchanged.
#[no_mangle]
pub unsafe extern "C" fn korr_vec_push_i64(v: *mut KVec, x: i64) {
    if v.is_null() {
        return;
    }
    unsafe {
        let vec = &mut *v;
        let mut buf = match vec_i64_parts(vec.ptr, vec.len, vec.cap) {
            Some((p, len, cap)) => Vec::from_raw_parts(p, len, cap),
            None => Vec::new(),
        };
        if buf.try_reserve(1).is_err() {
            std::mem::forget(buf);
            return;
        }
        buf.push(x);
        vec.ptr = buf.as_mut_ptr() as *mut u8;
        vec.len = buf.len();
        vec.cap = buf.capacity();
        vec.elem = 8;
        std::mem::forget(buf);
    }
}

/// # Safety
/// `v` must be null or point to a live `KVec` of 8-byte elements.
/// A null `v`, a null or misaligned data pointer, `len > cap`, a negative index,
/// or an out-of-range index does not write.
#[no_mangle]
pub unsafe extern "C" fn korr_vec_set_i64(v: *mut KVec, i: i64, x: i64) {
    if v.is_null() {
        return;
    }
    unsafe {
        let vec = &*v;
        let Some(idx) = i64_index(vec, i) else {
            return;
        };
        *(vec.ptr as *mut i64).add(idx) = x;
    }
}

/// # Safety
/// `v` must be null or point to a live `KVec` of 8-byte elements.
/// A null `v`, a null or misaligned data pointer, `len > cap`, a negative index,
/// or an out-of-range index yields 0.
#[no_mangle]
pub unsafe extern "C" fn korr_vec_get_i64(v: *const KVec, i: i64) -> i64 {
    if v.is_null() {
        return 0;
    }
    unsafe {
        let vec = &*v;
        let Some(idx) = i64_index(vec, i) else {
            return 0;
        };
        *(vec.ptr as *const i64).add(idx)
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
/// `s` must be null or point to a live `KStr`.
/// A null `s` or a null data pointer prints an empty line. Bytes need not be valid UTF-8.
#[no_mangle]
pub unsafe extern "C" fn korr_print_str(s: *const KStr) {
    if s.is_null() {
        println!();
        return;
    }
    let bytes = unsafe { kstr_bytes(s) };
    println!("{}", String::from_utf8_lossy(bytes));
}

#[no_mangle]
pub extern "C" fn korr_alloc(size: i64) -> *mut u8 {
    let size = if size <= 0 {
        1
    } else {
        match usize::try_from(size) {
            Ok(n) => n,
            Err(_) => return std::ptr::null_mut(),
        }
    };
    let mut buf = Vec::new();
    if buf.try_reserve_exact(size).is_err() || buf.capacity() < size {
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::write_bytes(buf.as_mut_ptr(), 0, size);
        buf.set_len(size);
    }
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;

    /// # Safety
    /// `s` must be non-null.
    unsafe fn kstr_len(s: *const KStr) -> usize {
        unsafe { (*s).len }
    }

    #[test]
    fn str_new_empty_null_and_copy() {
        unsafe {
            let dang = std::ptr::NonNull::<u8>::dangling().as_ptr();
            let empty = korr_str_new(dang, 0);
            assert!(!empty.is_null());
            assert_eq!(kstr_len(empty), 0);

            let n0 = korr_str_new(std::ptr::null(), 0);
            assert!(!n0.is_null());
            assert_eq!(kstr_len(n0), 0);

            let npos = korr_str_new(std::ptr::null(), 4);
            assert!(!npos.is_null());
            assert_eq!(kstr_len(npos), 0);

            let neg = korr_str_new(b"ab".as_ptr(), -8);
            assert!(!neg.is_null());
            assert_eq!(kstr_len(neg), 0);

            let mut src = *b"xyz";
            let copied = korr_str_new(src.as_ptr(), 3);
            src[0] = b'Q';
            assert_eq!(src[0], b'Q');
            let again = korr_str_new(b"xyz".as_ptr(), 3);
            assert_eq!(korr_str_eq(copied, again), 1);
            assert_eq!(korr_str_eq(copied, empty), 0);
            let bytes = std::slice::from_raw_parts((*copied).ptr, (*copied).len);
            assert_eq!(bytes, b"xyz");
        }
    }

    #[test]
    fn str_new_huge_len_returns_null() {
        unsafe {
            assert!(korr_str_new(b"hi".as_ptr(), i64::MAX).is_null());
        }
    }

    #[test]
    fn str_eq_equal_unequal_and_null() {
        unsafe {
            let a = korr_str_new(b"hi".as_ptr(), 2);
            let b = korr_str_new(b"hi".as_ptr(), 2);
            let c = korr_str_new(b"ho".as_ptr(), 2);
            let d = korr_str_new(b"h".as_ptr(), 1);
            assert_eq!(korr_str_eq(a, b), 1);
            assert_eq!(korr_str_eq(a, c), 0);
            assert_eq!(korr_str_eq(a, d), 0);
            assert_eq!(korr_str_eq(std::ptr::null(), a), 0);
            assert_eq!(korr_str_eq(a, std::ptr::null()), 0);
            assert_eq!(korr_str_eq(std::ptr::null(), std::ptr::null()), 0);

            let null_data = KStr {
                ptr: std::ptr::null_mut(),
                len: 0,
            };
            let null_data_len = KStr {
                ptr: std::ptr::null_mut(),
                len: 6,
            };
            let empty = korr_str_new(std::ptr::null(), 0);
            assert_eq!(korr_str_eq(&null_data, &null_data_len), 1);
            assert_eq!(korr_str_eq(&null_data, empty), 1);
            assert_eq!(korr_str_eq(&null_data_len, a), 0);
        }
    }

    #[test]
    fn str_utf8_eq_and_print() {
        let hello = "héllo".as_bytes();
        let emoji = "hi 😀".as_bytes();
        unsafe {
            let a = korr_str_new(hello.as_ptr(), i64::try_from(hello.len()).unwrap());
            let b = korr_str_new(hello.as_ptr(), i64::try_from(hello.len()).unwrap());
            let e = korr_str_new(emoji.as_ptr(), i64::try_from(emoji.len()).unwrap());
            let plain = korr_str_new(b"hello".as_ptr(), 5);
            assert_eq!(korr_str_eq(a, b), 1);
            assert_eq!(korr_str_eq(a, e), 0);
            assert_eq!(korr_str_eq(a, plain), 0);
            assert_eq!(std::slice::from_raw_parts((*a).ptr, (*a).len), hello);
            assert_eq!(std::slice::from_raw_parts((*e).ptr, (*e).len), emoji);
            korr_print_str(a);
            korr_print_str(e);
            korr_print_str(std::ptr::null());
            let null_data = KStr {
                ptr: std::ptr::null_mut(),
                len: 3,
            };
            korr_print_str(&null_data);
        }
    }

    #[test]
    fn str_invalid_utf8_prints_and_compares_bytes() {
        let bad = [0xff_u8, 0xfe, b'a'];
        let same = [0xff_u8, 0xfe, b'a'];
        let other = [0xff_u8, 0xfe, b'b'];
        unsafe {
            let a = korr_str_new(bad.as_ptr(), 3);
            let b = korr_str_new(same.as_ptr(), 3);
            let c = korr_str_new(other.as_ptr(), 3);
            assert_eq!(korr_str_eq(a, b), 1);
            assert_eq!(korr_str_eq(a, c), 0);
            korr_print_str(a);
            let local = KStr {
                ptr: bad.as_ptr() as *mut u8,
                len: bad.len(),
            };
            korr_print_str(&local);
        }
    }

    #[test]
    fn vec_push_get_set_len_in_order() {
        unsafe {
            let v = korr_vec_new(8);
            assert!(!v.is_null());
            assert_eq!(korr_vec_len(v), 0);
            assert_eq!(korr_vec_get_i64(v, 0), 0);
            let vals = [i64::MIN, -1, 0, 1, 42, i64::MAX, 7, 8, 9];
            for x in vals {
                korr_vec_push_i64(v, x);
            }
            assert_eq!(korr_vec_len(v), i64::try_from(vals.len()).unwrap());
            assert_eq!((*v).elem, 8);
            for (i, x) in vals.iter().enumerate() {
                assert_eq!(korr_vec_get_i64(v, i64::try_from(i).unwrap()), *x);
            }
            korr_vec_set_i64(v, 4, 99);
            assert_eq!(korr_vec_get_i64(v, 4), 99);
            assert_eq!(korr_vec_get_i64(v, 3), 1);
            assert_eq!(korr_vec_get_i64(v, 5), i64::MAX);
            assert_eq!(korr_vec_len(v), i64::try_from(vals.len()).unwrap());
        }
    }

    #[test]
    fn vec_bounds_empty_and_null() {
        unsafe {
            let v = korr_vec_new(8);
            assert_eq!(korr_vec_get_i64(v, 0), 0);
            assert_eq!(korr_vec_get_i64(v, -1), 0);
            korr_vec_set_i64(v, 0, 5);
            korr_vec_set_i64(v, -1, 5);
            assert_eq!(korr_vec_len(v), 0);
            korr_vec_push_i64(v, 7);
            assert_eq!(korr_vec_get_i64(v, 1), 0);
            assert_eq!(korr_vec_get_i64(v, -3), 0);
            assert_eq!(korr_vec_get_i64(v, i64::MAX), 0);
            korr_vec_set_i64(v, 5, 1);
            korr_vec_set_i64(v, -1, 1);
            assert_eq!(korr_vec_get_i64(v, 0), 7);
            assert_eq!(korr_vec_len(v), 1);

            assert_eq!(korr_vec_len(std::ptr::null()), 0);
            assert_eq!(korr_vec_get_i64(std::ptr::null(), 0), 0);
            korr_vec_push_i64(std::ptr::null_mut(), 1);
            korr_vec_set_i64(std::ptr::null_mut(), 0, 1);

            let hole = KVec {
                ptr: std::ptr::null_mut(),
                len: 4,
                cap: 4,
                elem: 8,
            };
            assert_eq!(korr_vec_len(&hole), 4);
            assert_eq!(korr_vec_get_i64(&hole, 0), 0);
            assert_eq!(korr_vec_get_i64(&hole, 3), 0);
            let hole_mut = Box::into_raw(Box::new(hole));
            korr_vec_set_i64(hole_mut, 1, 12);
            assert_eq!(korr_vec_len(hole_mut), 4);
            assert_eq!((*hole_mut).ptr, std::ptr::null_mut());
        }
    }

    #[test]
    fn vec_len_saturates_past_i64() {
        unsafe {
            assert_eq!(korr_vec_len(std::ptr::null()), 0);
            let max_fit = KVec {
                ptr: std::ptr::null_mut(),
                len: i64::MAX as usize,
                cap: i64::MAX as usize,
                elem: 8,
            };
            assert_eq!(korr_vec_len(&max_fit), i64::MAX);
            let overflow = KVec {
                ptr: std::ptr::null_mut(),
                len: (i64::MAX as usize).saturating_add(1),
                cap: (i64::MAX as usize).saturating_add(1),
                elem: 8,
            };
            assert_eq!(korr_vec_len(&overflow), i64::MAX);
            let huge = KVec {
                ptr: std::ptr::null_mut(),
                len: usize::MAX,
                cap: usize::MAX,
                elem: 8,
            };
            assert_eq!(korr_vec_len(&huge), i64::MAX);
        }
    }

    #[test]
    fn vec_push_skips_bogus_buffer() {
        unsafe {
            let v = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::without_provenance_mut(0x1000),
                len: 5,
                cap: 1,
                elem: 8,
            }));
            korr_vec_push_i64(v, 42);
            korr_vec_push_i64(v, 43);
            assert_eq!(korr_vec_len(v), 2);
            assert_eq!(korr_vec_get_i64(v, 0), 42);
            assert_eq!(korr_vec_get_i64(v, 1), 43);
            assert_eq!((*v).elem, 8);

            let mis = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::without_provenance_mut(0x1001),
                len: 1,
                cap: 1,
                elem: 8,
            }));
            korr_vec_push_i64(mis, 5);
            assert_eq!(korr_vec_len(mis), 1);
            assert_eq!(korr_vec_get_i64(mis, 0), 5);

            let wide = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::without_provenance_mut(0x1000),
                len: 0,
                cap: usize::MAX,
                elem: 8,
            }));
            korr_vec_push_i64(wide, 6);
            assert_eq!(korr_vec_len(wide), 1);
            assert_eq!(korr_vec_get_i64(wide, 0), 6);

            let null_data = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::null_mut(),
                len: 9,
                cap: 9,
                elem: 4,
            }));
            korr_vec_push_i64(null_data, 11);
            assert_eq!(korr_vec_len(null_data), 1);
            assert_eq!(korr_vec_get_i64(null_data, 0), 11);
            assert_eq!((*null_data).elem, 8);
        }
    }

    #[test]
    fn alloc_small_tiny_and_huge() {
        let p = korr_alloc(8);
        assert!(!p.is_null());
        unsafe {
            assert_eq!(std::slice::from_raw_parts(p, 8), &[0; 8]);
            let src = [1u8, 2, 3, 4, 5, 6, 7, 8];
            std::ptr::copy_nonoverlapping(src.as_ptr(), p, 8);
            assert_eq!(std::slice::from_raw_parts(p, 8), &src);
        }
        for n in [0_i64, -1, i64::MIN] {
            let tiny = korr_alloc(n);
            assert!(!tiny.is_null(), "size {n}");
            unsafe {
                assert_eq!(*tiny, 0);
                *tiny = 3;
                assert_eq!(*tiny, 3);
            }
        }
        assert!(korr_alloc(i64::MAX).is_null());
    }

    #[test]
    fn assert_flag_set_and_reset() {
        reset_assert();
        assert!(!assert_failed());
        korr_assert(1);
        korr_assert(-5);
        assert!(!assert_failed());
        korr_assert(0);
        assert!(assert_failed());
        korr_assert(2);
        assert!(assert_failed());
        reset_assert();
        assert!(!assert_failed());
        korr_assert(0);
        assert!(assert_failed());
        reset_assert();
    }
}
