//! Process-lifetime runtime for Korr `String`, `Vec`, assert, and print.

use std::sync::atomic::{AtomicBool, Ordering};

// ============================================================================
//  FFI TYPES & ASSERT STATE — C-layout headers and the global test-failure latch
// ============================================================================

/// Heap-allocated Korr string header (`ptr` + byte `len`). Leaked for the process lifetime.
#[repr(C)]
pub struct KStr {
    pub ptr: *mut u8,
    pub len: usize,
}

/// Heap-allocated Korr vector header (`ptr`, `len`, `cap`, and element stride in bytes).
#[repr(C)]
pub struct KVec {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
    pub elem: usize,
}

// Sticky flag flipped by `korr_assert(0)` so JIT/VM tests can report failure without aborting.
static ASSERT_FAILED: AtomicBool = AtomicBool::new(false);

pub fn reset_assert() {
    ASSERT_FAILED.store(false, Ordering::Relaxed);
}

pub fn assert_failed() -> bool {
    ASSERT_FAILED.load(Ordering::Relaxed)
}

// ============================================================================
//  STRINGS (KStr) — process-leaked byte buffers with defensive UTF-8 / raw-byte ops
// ============================================================================

// Hand ownership of both the byte buffer and the `KStr` header to the process heap.
// No GC, no refcounts — test runs are short-lived and the OS cleans up on exit.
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
    // SAFETY: `s` is non-null per caller contract; null `ptr`, zero `len`, or >isize::MAX
    // short-circuit to `&[]` before `from_raw_parts` ever touches memory.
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
    // SAFETY: `try_reserve_exact` succeeded for `n` bytes and `ptr` is non-null/readable for `n`.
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

/// # Safety
/// `s` must be null or point to a live `KStr`.
/// A null `s` is an empty view and is not read.
unsafe fn kstr_view<'a>(s: *const KStr) -> &'a [u8] {
    if s.is_null() {
        &[]
    } else {
        unsafe { kstr_bytes(s) }
    }
}

fn kstr_from_bytes(bytes: &[u8]) -> *mut KStr {
    if bytes.len() > isize::MAX as usize {
        return std::ptr::null_mut();
    }
    let mut buf = Vec::new();
    if buf.try_reserve_exact(bytes.len()).is_err() || buf.capacity() < bytes.len() {
        return std::ptr::null_mut();
    }
    if !bytes.is_empty() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.as_mut_ptr(), bytes.len());
            buf.set_len(bytes.len());
        }
    }
    leak_kstr(buf)
}

// Fast path on valid UTF-8 so Unicode whitespace/case rules work as expected;
// if someone feeds us raw binary bytes, fall back to ASCII/byte semantics instead of panicking.
fn utf8_pair<'a>(hay: &'a [u8], needle: &'a [u8]) -> Option<(&'a str, &'a str)> {
    Some((
        std::str::from_utf8(hay).ok()?,
        std::str::from_utf8(needle).ok()?,
    ))
}

fn bytes_contains(hay: &[u8], needle: &[u8]) -> bool {
    if let Some((hay, needle)) = utf8_pair(hay, needle) {
        return hay.contains(needle);
    }
    needle.is_empty() || hay.windows(needle.len()).any(|window| window == needle)
}

fn bytes_starts_with(hay: &[u8], needle: &[u8]) -> bool {
    if let Some((hay, needle)) = utf8_pair(hay, needle) {
        return hay.starts_with(needle);
    }
    hay.get(..needle.len()) == Some(needle)
}

fn bytes_ends_with(hay: &[u8], needle: &[u8]) -> bool {
    if let Some((hay, needle)) = utf8_pair(hay, needle) {
        return hay.ends_with(needle);
    }
    let Some(start) = hay.len().checked_sub(needle.len()) else {
        return false;
    };
    hay.get(start..) == Some(needle)
}

fn trim_bytes(bytes: &[u8]) -> &[u8] {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.trim().as_bytes();
    }
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &bytes[start..end]
}

fn map_case(bytes: &[u8], upper: bool) -> *mut KStr {
    if let Ok(text) = std::str::from_utf8(bytes) {
        let folded = if upper {
            text.to_uppercase()
        } else {
            text.to_lowercase()
        };
        return leak_kstr(folded.into_bytes());
    }
    let mut out = Vec::new();
    if out.try_reserve_exact(bytes.len()).is_err() || out.capacity() < bytes.len() {
        return std::ptr::null_mut();
    }
    out.extend(bytes.iter().map(|byte| {
        if upper {
            byte.to_ascii_uppercase()
        } else {
            byte.to_ascii_lowercase()
        }
    }));
    leak_kstr(out)
}

/// # Safety
/// `s` must be null or point to a live `KStr`.
/// A null `s`, a null data pointer, a zero length, or a length that cannot form a
/// slice yields 0 and is not read. Valid UTF-8 is counted in scalar values.
/// Invalid UTF-8 yields the byte length.
#[no_mangle]
pub unsafe extern "C" fn korr_str_len(s: *const KStr) -> i64 {
    let bytes = unsafe { kstr_view(s) };
    let n = match std::str::from_utf8(bytes) {
        Ok(text) => text.chars().count(),
        Err(_) => bytes.len(),
    };
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// # Safety
/// `hay` and `needle` must each be null or point to a live `KStr`.
/// A null pointer, a null data pointer, a zero length, or a length that cannot
/// form a slice is an empty string and is not read. The result is 1 or 0.
#[no_mangle]
pub unsafe extern "C" fn korr_str_contains(hay: *const KStr, needle: *const KStr) -> i64 {
    unsafe { i64::from(bytes_contains(kstr_view(hay), kstr_view(needle))) }
}

/// # Safety
/// `hay` and `needle` must each be null or point to a live `KStr`.
/// A null pointer, a null data pointer, a zero length, or a length that cannot
/// form a slice is an empty string and is not read. The result is 1 or 0.
#[no_mangle]
pub unsafe extern "C" fn korr_str_starts_with(hay: *const KStr, needle: *const KStr) -> i64 {
    unsafe { i64::from(bytes_starts_with(kstr_view(hay), kstr_view(needle))) }
}

/// # Safety
/// `hay` and `needle` must each be null or point to a live `KStr`.
/// A null pointer, a null data pointer, a zero length, or a length that cannot
/// form a slice is an empty string and is not read. The result is 1 or 0.
#[no_mangle]
pub unsafe extern "C" fn korr_str_ends_with(hay: *const KStr, needle: *const KStr) -> i64 {
    unsafe { i64::from(bytes_ends_with(kstr_view(hay), kstr_view(needle))) }
}

/// # Safety
/// `s` must be null or point to a live `KStr`.
/// A null `s`, a null data pointer, a zero length, or a length that cannot form a
/// slice trims as empty and is not read. Returns a new string, or null if the
/// trimmed bytes cannot be allocated.
#[no_mangle]
pub unsafe extern "C" fn korr_str_trim(s: *const KStr) -> *mut KStr {
    let bytes = unsafe { kstr_view(s) };
    kstr_from_bytes(trim_bytes(bytes))
}

/// # Safety
/// `s` must be null or point to a live `KStr`.
/// A null `s`, a null data pointer, a zero length, or a length that cannot form a
/// slice folds as empty and is not read. Returns a new string, or null if the
/// result cannot be allocated.
#[no_mangle]
pub unsafe extern "C" fn korr_str_to_upper(s: *const KStr) -> *mut KStr {
    unsafe { map_case(kstr_view(s), true) }
}

/// # Safety
/// `s` must be null or point to a live `KStr`.
/// A null `s`, a null data pointer, a zero length, or a length that cannot form a
/// slice folds as empty and is not read. Returns a new string, or null if the
/// result cannot be allocated.
#[no_mangle]
pub unsafe extern "C" fn korr_str_to_lower(s: *const KStr) -> *mut KStr {
    unsafe { map_case(kstr_view(s), false) }
}

// ============================================================================
//  VECTORS (KVec) — 8-byte-slot growable arrays with paranoia-grade bounds checks
// ============================================================================

#[no_mangle]
pub extern "C" fn korr_vec_new(elem: i64) -> *mut KVec {
    Box::into_raw(Box::new(KVec {
        ptr: std::ptr::null_mut(),
        len: 0,
        cap: 0,
        elem: elem.max(1) as usize,
    }))
}

// Reconstruct a `Vec<i64>` only if the raw header passes alignment, bounds, and
// `isize::MAX` byte-size sanity checks. Garbage headers get treated as empty.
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
    // SAFETY: `v` is non-null; `vec_i64_parts` already verified alignment, len <= cap, and size.
    // `mem::forget(buf)` hands the buffer back to `KVec` instead of freeing it on return.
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

/// # Safety
/// `v` must be null or point to a live `KVec` of 8-byte elements.
/// A null `v`, an empty vector, a null or misaligned data pointer, `len > cap`,
/// or a byte length that does not fit a slice yields 0 and does not read or write
/// the buffer. A successful pop reads the last element and shortens `len` by one.
#[no_mangle]
pub unsafe extern "C" fn korr_vec_pop_i64(v: *mut KVec) -> i64 {
    if v.is_null() {
        return 0;
    }
    // SAFETY: `v` is non-null and we validate ptr, alignment, len <= cap, and byte size
    // before reading `vec.ptr.add(len - 1)`.
    unsafe {
        let vec = &mut *v;
        if vec.ptr.is_null() || vec.len == 0 || vec.len > vec.cap {
            return 0;
        }
        if vec.ptr.align_offset(std::mem::align_of::<i64>()) != 0 {
            return 0;
        }
        let Some(bytes) = vec.len.checked_mul(std::mem::size_of::<i64>()) else {
            return 0;
        };
        if bytes > isize::MAX as usize {
            return 0;
        }
        let idx = vec.len - 1;
        let val = *(vec.ptr as *const i64).add(idx);
        vec.len = idx;
        val
    }
}

// ============================================================================
//  ASSERT, PRINT & ARENA ALLOC — minimal host hooks and zeroed bump-style leaks
// ============================================================================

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
    // SAFETY: `try_reserve_exact` succeeded for `size` bytes, so zero-initializing and
    // leaking `buf` hands the JIT a clean, zeroed `size`-byte slab.
    unsafe {
        std::ptr::write_bytes(buf.as_mut_ptr(), 0, size);
        buf.set_len(size);
    }
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

// ============================================================================
//  HASH MAPS (KMap) — boxed Rust HashMaps behind an opaque i64/String tag
// ============================================================================

/// Backing map variant selected once at `korr_map_new` time; mismatched ops are silent no-ops.
enum KMapKind {
    I64(std::collections::HashMap<i64, i64>),
    Str(std::collections::HashMap<String, i64>),
}

/// Opaque handle to a heap-leaked `HashMap` passed as an `i64` pointer in JIT code.
pub struct KMap {
    kind: KMapKind,
}

fn kstr_key(s: *const KStr) -> String {
    if s.is_null() {
        return String::new();
    }
    String::from_utf8_lossy(unsafe { kstr_bytes(s) }).into_owned()
}

/// # Safety
/// `kind` selects the map. `1` is `String → i64`. Any other value is `i64 → i64`.
/// The returned pointer is process-owned and must not be freed.
#[no_mangle]
pub unsafe extern "C" fn korr_map_new(kind: i64) -> *mut KMap {
    let kind = if kind == 1 {
        KMapKind::Str(std::collections::HashMap::new())
    } else {
        KMapKind::I64(std::collections::HashMap::new())
    };
    Box::into_raw(Box::new(KMap { kind }))
}

/// # Safety
/// `m` must be null or point to a live `i64 → i64` map from `korr_map_new`.
/// A null pointer or a string map does not insert.
#[no_mangle]
pub unsafe extern "C" fn korr_map_insert_i64(m: *mut KMap, k: i64, v: i64) {
    if m.is_null() {
        return;
    }
    if let KMapKind::I64(map) = &mut unsafe { &mut *m }.kind {
        map.insert(k, v);
    }
}

/// # Safety
/// `m` must be null or point to a live `String → i64` map from `korr_map_new`.
/// `k` must be null or point to a live `KStr`. A null key is the empty string.
/// A null map or an `i64` map does not insert.
#[no_mangle]
pub unsafe extern "C" fn korr_map_insert_str(m: *mut KMap, k: *const KStr, v: i64) {
    if m.is_null() {
        return;
    }
    if let KMapKind::Str(map) = &mut unsafe { &mut *m }.kind {
        map.insert(kstr_key(k), v);
    }
}

/// # Safety
/// `m` must be null or point to a live `i64 → i64` map. A miss, a null map, or a
/// string map yields 0.
#[no_mangle]
pub unsafe extern "C" fn korr_map_get_i64(m: *const KMap, k: i64) -> i64 {
    if m.is_null() {
        return 0;
    }
    match &unsafe { &*m }.kind {
        KMapKind::I64(map) => map.get(&k).copied().unwrap_or(0),
        KMapKind::Str(_) => 0,
    }
}

/// # Safety
/// `m` must be null or point to a live `String → i64` map.
/// `k` must be null or point to a live `KStr`. A miss, a null map, or an `i64`
/// map yields 0.
#[no_mangle]
pub unsafe extern "C" fn korr_map_get_str(m: *const KMap, k: *const KStr) -> i64 {
    if m.is_null() {
        return 0;
    }
    match &unsafe { &*m }.kind {
        KMapKind::Str(map) => map.get(&kstr_key(k)).copied().unwrap_or(0),
        KMapKind::I64(_) => 0,
    }
}

/// # Safety
/// `m` must be null or point to a live `i64 → i64` map. A null map or a string
/// map yields 0.
#[no_mangle]
pub unsafe extern "C" fn korr_map_has_i64(m: *const KMap, k: i64) -> i64 {
    if m.is_null() {
        return 0;
    }
    match &unsafe { &*m }.kind {
        KMapKind::I64(map) => i64::from(map.contains_key(&k)),
        KMapKind::Str(_) => 0,
    }
}

/// # Safety
/// `m` must be null or point to a live `String → i64` map.
/// `k` must be null or point to a live `KStr`. A null map or an `i64` map yields 0.
#[no_mangle]
pub unsafe extern "C" fn korr_map_has_str(m: *const KMap, k: *const KStr) -> i64 {
    if m.is_null() {
        return 0;
    }
    match &unsafe { &*m }.kind {
        KMapKind::Str(map) => i64::from(map.contains_key(&kstr_key(k))),
        KMapKind::I64(_) => 0,
    }
}

/// # Safety
/// `m` must be null or point to a live `i64 → i64` map. A miss, a null map, or a
/// string map yields 0 and does not remove.
#[no_mangle]
pub unsafe extern "C" fn korr_map_remove_i64(m: *mut KMap, k: i64) -> i64 {
    if m.is_null() {
        return 0;
    }
    match &mut unsafe { &mut *m }.kind {
        KMapKind::I64(map) => map.remove(&k).unwrap_or(0),
        KMapKind::Str(_) => 0,
    }
}

/// # Safety
/// `m` must be null or point to a live `String → i64` map.
/// `k` must be null or point to a live `KStr`. A miss, a null map, or an `i64`
/// map yields 0 and does not remove.
#[no_mangle]
pub unsafe extern "C" fn korr_map_remove_str(m: *mut KMap, k: *const KStr) -> i64 {
    if m.is_null() {
        return 0;
    }
    match &mut unsafe { &mut *m }.kind {
        KMapKind::Str(map) => map.remove(&kstr_key(k)).unwrap_or(0),
        KMapKind::I64(_) => 0,
    }
}

/// # Safety
/// `m` must be null or point to a live map from `korr_map_new`. A null map yields 0.
/// Length saturates at `i64::MAX`.
#[no_mangle]
pub unsafe extern "C" fn korr_map_len(m: *const KMap) -> i64 {
    if m.is_null() {
        return 0;
    }
    let n = match &unsafe { &*m }.kind {
        KMapKind::I64(map) => map.len(),
        KMapKind::Str(map) => map.len(),
    };
    i64::try_from(n).unwrap_or(i64::MAX)
}

// ============================================================================
//  TESTS — torturing every null pointer, misaligned buffer, and bad UTF-8 edge case
// ============================================================================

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

    fn hosted(bytes: &[u8]) -> *mut KStr {
        let Ok(len) = i64::try_from(bytes.len()) else {
            return std::ptr::null_mut();
        };
        unsafe { korr_str_new(bytes.as_ptr(), len) }
    }

    fn hosted_str(text: &str) -> *mut KStr {
        hosted(text.as_bytes())
    }

    #[test]
    fn str_len_null_empty_utf8_huge_and_bounds() {
        unsafe {
            assert_eq!(korr_str_len(std::ptr::null()), 0);
            let empty = korr_str_new(std::ptr::null(), 0);
            assert_eq!(korr_str_len(empty), 0);
            assert_eq!(korr_str_len(hosted_str("")), 0);
            assert_eq!(korr_str_len(hosted_str("héllo")), 5);
            assert_eq!(korr_str_len(hosted_str("😀")), 1);
            assert_eq!(korr_str_len(hosted_str("hi 😀")), 4);
            assert_eq!(korr_str_len(hosted(&[0xff, 0xfe, b'a'])), 3);

            let huge = KStr {
                ptr: std::ptr::NonNull::<u8>::dangling().as_ptr(),
                len: usize::MAX,
            };
            assert_eq!(korr_str_len(&huge), 0);

            let buf = *b"abcd";
            let short = KStr {
                ptr: buf.as_ptr() as *mut u8,
                len: 2,
            };
            assert_eq!(korr_str_len(&short), 2);
            assert_eq!(korr_str_eq(&short, hosted(b"ab")), 1);
            assert_eq!(korr_str_eq(&short, hosted(b"abcd")), 0);
            let null_data = KStr {
                ptr: std::ptr::null_mut(),
                len: 8,
            };
            assert_eq!(korr_str_len(&null_data), 0);
        }
    }

    #[test]
    fn str_search_null_empty_utf8_invalid_and_bounds() {
        unsafe {
            let hello = hosted_str("héllo");
            let empty = hosted_str("");
            assert_eq!(korr_str_contains(std::ptr::null(), std::ptr::null()), 1);
            assert_eq!(korr_str_contains(hello, std::ptr::null()), 1);
            assert_eq!(korr_str_contains(std::ptr::null(), hello), 0);
            assert_eq!(korr_str_starts_with(std::ptr::null(), std::ptr::null()), 1);
            assert_eq!(korr_str_ends_with(hello, std::ptr::null()), 1);
            assert_eq!(korr_str_starts_with(std::ptr::null(), hello), 0);
            assert_eq!(korr_str_ends_with(std::ptr::null(), hello), 0);

            assert_eq!(korr_str_contains(empty, empty), 1);
            assert_eq!(korr_str_contains(hello, empty), 1);
            assert_eq!(korr_str_contains(empty, hello), 0);
            assert_eq!(korr_str_starts_with(empty, empty), 1);
            assert_eq!(korr_str_ends_with(empty, empty), 1);
            assert_eq!(korr_str_starts_with(hello, empty), 1);
            assert_eq!(korr_str_ends_with(hello, empty), 1);

            assert_eq!(korr_str_contains(hello, hosted_str("él")), 1);
            assert_eq!(korr_str_starts_with(hello, hosted_str("hé")), 1);
            assert_eq!(korr_str_ends_with(hello, hosted_str("lo")), 1);
            assert_eq!(korr_str_contains(hello, hosted_str("hello")), 0);
            assert_eq!(korr_str_starts_with(hello, hosted_str("lo")), 0);
            assert_eq!(korr_str_ends_with(hello, hosted_str("hé")), 0);
            assert_eq!(korr_str_contains(hosted_str("ab"), hosted_str("abc")), 0);
            assert_eq!(korr_str_starts_with(hosted_str("ab"), hosted_str("abc")), 0);
            assert_eq!(korr_str_ends_with(hosted_str("ab"), hosted_str("abc")), 0);

            let mixed = [b'a', 0xff];
            assert_eq!(korr_str_contains(hosted(&mixed), hosted(&[0xff])), 1);
            assert_eq!(korr_str_starts_with(hosted(&mixed), hosted(b"a")), 1);
            assert_eq!(korr_str_ends_with(hosted(&mixed), hosted(&[0xff])), 1);
            assert_eq!(korr_str_contains(hosted(&mixed), hosted(&[0xff, b'b'])), 0);

            let buf = *b"abcd";
            let short = KStr {
                ptr: buf.as_ptr() as *mut u8,
                len: 2,
            };
            assert_eq!(korr_str_contains(&short, hosted(b"ab")), 1);
            assert_eq!(korr_str_contains(&short, hosted(b"cd")), 0);
            assert_eq!(korr_str_contains(&short, hosted(b"abcd")), 0);
            assert_eq!(korr_str_starts_with(&short, hosted(b"ab")), 1);
            assert_eq!(korr_str_ends_with(&short, hosted(b"cd")), 0);

            let huge = KStr {
                ptr: std::ptr::NonNull::<u8>::dangling().as_ptr(),
                len: usize::MAX,
            };
            assert_eq!(korr_str_contains(&huge, empty), 1);
            assert_eq!(korr_str_contains(&huge, hosted_str("a")), 0);
            assert_eq!(korr_str_starts_with(&huge, hosted_str("a")), 0);
            assert_eq!(korr_str_ends_with(&huge, empty), 1);
            assert_eq!(korr_str_ends_with(&huge, hosted_str("a")), 0);
        }
    }

    #[test]
    fn str_trim_and_case_null_empty_utf8_invalid_and_huge() {
        unsafe {
            let empty = hosted_str("");
            assert!(!korr_str_trim(std::ptr::null()).is_null());
            assert_eq!(korr_str_eq(korr_str_trim(std::ptr::null()), empty), 1);
            assert_eq!(korr_str_eq(korr_str_to_upper(std::ptr::null()), empty), 1);
            assert_eq!(korr_str_eq(korr_str_to_lower(std::ptr::null()), empty), 1);
            assert_eq!(korr_str_eq(korr_str_trim(empty), empty), 1);
            assert_eq!(korr_str_eq(korr_str_to_upper(empty), empty), 1);
            assert_eq!(korr_str_eq(korr_str_to_lower(empty), empty), 1);

            for sample in ["héllo", "É", "ß", "İ", "abcXYZ", "  héllo\n"] {
                let upper = korr_str_to_upper(hosted_str(sample));
                let lower = korr_str_to_lower(hosted_str(sample));
                assert_eq!(
                    korr_str_eq(upper, hosted_str(&sample.to_uppercase())),
                    1,
                    "{sample}"
                );
                assert_eq!(
                    korr_str_eq(lower, hosted_str(&sample.to_lowercase())),
                    1,
                    "{sample}"
                );
                let trimmed = korr_str_trim(hosted_str(sample));
                assert_eq!(
                    korr_str_eq(trimmed, hosted_str(sample.trim())),
                    1,
                    "{sample:?}"
                );
            }
            let nbsp = "\u{00A0}héllo\u{00A0}";
            assert_eq!(
                korr_str_eq(korr_str_trim(hosted_str(nbsp)), hosted_str(nbsp.trim())),
                1
            );
            assert_eq!(
                korr_str_eq(korr_str_to_upper(hosted_str("héllo")), hosted_str("HÉLLO")),
                1
            );
            assert_eq!(
                korr_str_eq(korr_str_to_lower(hosted_str("HÉLLO")), hosted_str("héllo")),
                1
            );
            assert_eq!(korr_str_len(korr_str_to_upper(hosted_str("ß"))), 2);

            let padded = [b' ', 0xff, b'a', b' '];
            assert_eq!(
                korr_str_eq(korr_str_trim(hosted(&padded)), hosted(&[0xff, b'a'])),
                1
            );
            assert_eq!(
                korr_str_eq(
                    korr_str_to_upper(hosted(&[b'a', 0xff])),
                    hosted(&[b'A', 0xff])
                ),
                1
            );
            assert_eq!(
                korr_str_eq(
                    korr_str_to_lower(hosted(&[b'Z', 0xff])),
                    hosted(&[b'z', 0xff])
                ),
                1
            );

            let buf = *b"  x y";
            let short = KStr {
                ptr: buf.as_ptr() as *mut u8,
                len: 3,
            };
            assert_eq!(korr_str_eq(korr_str_trim(&short), hosted(b"x")), 1);

            let huge = KStr {
                ptr: std::ptr::NonNull::<u8>::dangling().as_ptr(),
                len: usize::MAX,
            };
            assert_eq!(korr_str_eq(korr_str_trim(&huge), empty), 1);
            assert_eq!(korr_str_eq(korr_str_to_upper(&huge), empty), 1);
            assert_eq!(korr_str_eq(korr_str_to_lower(&huge), empty), 1);
        }
    }

    #[test]
    fn vec_pop_lifo_empty_null_and_oob() {
        unsafe {
            assert_eq!(korr_vec_pop_i64(std::ptr::null_mut()), 0);

            let v = korr_vec_new(8);
            assert_eq!(korr_vec_pop_i64(v), 0);
            assert_eq!(korr_vec_len(v), 0);
            korr_vec_push_i64(v, 0);
            korr_vec_push_i64(v, i64::MIN);
            korr_vec_push_i64(v, 20);
            assert_eq!(korr_vec_pop_i64(v), 20);
            assert_eq!(korr_vec_len(v), 2);
            assert_eq!(korr_vec_get_i64(v, 0), 0);
            assert_eq!(korr_vec_get_i64(v, 1), i64::MIN);
            korr_vec_push_i64(v, 3);
            assert_eq!(korr_vec_len(v), 3);
            assert_eq!(korr_vec_get_i64(v, 2), 3);
            assert_eq!(korr_vec_pop_i64(v), 3);
            assert_eq!(korr_vec_pop_i64(v), i64::MIN);
            assert_eq!(korr_vec_pop_i64(v), 0);
            assert_eq!(korr_vec_len(v), 0);
            assert_eq!(korr_vec_pop_i64(v), 0);
            assert_eq!(korr_vec_len(v), 0);
            assert_eq!(korr_vec_get_i64(v, 0), 0);

            let bogus = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::without_provenance_mut(0x1000),
                len: 5,
                cap: 1,
                elem: 8,
            }));
            assert_eq!(korr_vec_pop_i64(bogus), 0);
            assert_eq!(korr_vec_len(bogus), 5);

            let mis = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::without_provenance_mut(0x1001),
                len: 1,
                cap: 1,
                elem: 8,
            }));
            assert_eq!(korr_vec_pop_i64(mis), 0);
            assert_eq!(korr_vec_len(mis), 1);

            let hole = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::null_mut(),
                len: 4,
                cap: 4,
                elem: 8,
            }));
            assert_eq!(korr_vec_pop_i64(hole), 0);
            assert_eq!(korr_vec_len(hole), 4);
            assert_eq!((*hole).ptr, std::ptr::null_mut());

            let wide = Box::into_raw(Box::new(KVec {
                ptr: std::ptr::without_provenance_mut(0x1000),
                len: usize::MAX,
                cap: usize::MAX,
                elem: 8,
            }));
            assert_eq!(korr_vec_pop_i64(wide), 0);
            assert_eq!((*wide).len, usize::MAX);
        }
    }

    #[test]
    fn map_i64_and_string_keys() {
        unsafe {
            assert!(korr_map_get_i64(std::ptr::null(), 1) == 0);
            assert!(korr_map_len(std::ptr::null()) == 0);
            korr_map_insert_i64(std::ptr::null_mut(), 1, 2);

            let m = korr_map_new(0);
            assert!(!m.is_null());
            assert_eq!(korr_map_len(m), 0);
            korr_map_insert_i64(m, 3, 9);
            korr_map_insert_i64(m, 0, 4);
            assert_eq!(korr_map_get_i64(m, 3), 9);
            assert_eq!(korr_map_get_i64(m, 1), 0);
            assert_eq!(korr_map_has_i64(m, 0), 1);
            assert_eq!(korr_map_has_i64(m, 8), 0);
            assert_eq!(korr_map_remove_i64(m, 3), 9);
            assert_eq!(korr_map_get_i64(m, 3), 0);
            assert_eq!(korr_map_len(m), 1);
            assert_eq!(korr_map_get_str(m, std::ptr::null()), 0);

            let s = korr_map_new(1);
            let key = korr_str_new(b"a".as_ptr(), 1);
            let missing = korr_str_new(b"z".as_ptr(), 1);
            korr_map_insert_str(s, key, 5);
            korr_map_insert_str(s, std::ptr::null(), 7);
            assert_eq!(korr_map_get_str(s, key), 5);
            assert_eq!(korr_map_get_str(s, std::ptr::null()), 7);
            assert_eq!(korr_map_get_str(s, missing), 0);
            assert_eq!(korr_map_has_str(s, key), 1);
            assert_eq!(korr_map_has_str(s, missing), 0);
            assert_eq!(korr_map_len(s), 2);
            assert_eq!(korr_map_remove_str(s, key), 5);
            assert_eq!(korr_map_get_str(s, key), 0);
            assert_eq!(korr_map_len(s), 1);
            korr_map_insert_i64(s, 1, 2);
            assert_eq!(korr_map_get_i64(s, 1), 0);
        }
    }
}
