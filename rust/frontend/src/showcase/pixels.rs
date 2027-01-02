// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The pixel loops the art-led views and the cover resizer are built from.
//! Each has a plain version, used everywhere, and on the `MiSTer` a version
//! for its vector unit that gives the same pixels: the build does not turn
//! that unit on, so the compiler never uses it by itself.

/// Whether the vector versions run. The test turns them off to compare.
#[cfg(all(feature = "mister", target_arch = "arm"))]
#[inline(always)]
fn vector() -> bool {
    #[cfg(test)]
    let on = !tests::PLAIN.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    let on = true;
    on
}

#[cfg(all(feature = "mister", target_arch = "arm"))]
std::arch::global_asm!(
    ".fpu neon",
    ".text",
    ".arm",
    ".p2align 4",
    ".global zs_copy",
    ".type zs_copy,%function",
    "zs_copy:",
    "1: pld [r1, #192]",
    "vld1.16 {{d0-d3}}, [r1]!",
    "subs r2, r2, #16",
    "vst1.16 {{d0-d3}}, [r0]!",
    "bgt 1b",
    "bx lr",
    // r0 out, r1 off, r2 step, r3 u, then n, y, stride, last row (bytes).
    ".p2align 4",
    ".global zs_index",
    ".type zs_index,%function",
    "zs_index:",
    "ldr r12, [sp, #4]",
    "vmov.32 d6[0], r12",
    "ldr r12, [sp, #8]",
    "vmov.32 d7[0], r12",
    "ldr r12, [sp, #12]",
    "vdup.32 q10, r12",
    "vmov.i32 q9, #0",
    "ldr r12, [sp]",
    "1: vld1.32 {{q0}}, [r1]!",
    "vld1.32 {{q1}}, [r2]!",
    "subs r12, r12, #4",
    "vmla.i32 q0, q1, d6[0]",
    "vld1.32 {{q2}}, [r3]!",
    "vshr.s32 q0, q0, #16",
    "vmax.s32 q0, q0, q9",
    "vmin.s32 q0, q0, q10",
    "vmla.i32 q2, q0, d7[0]",
    "vst1.32 {{q2}}, [r0]!",
    "bgt 1b",
    "bx lr",
    // r0 dst, r1 picture, r2 byte offsets, r3 pixels (a multiple of 8).
    ".p2align 4",
    ".global zs_gather",
    ".type zs_gather,%function",
    "zs_gather:",
    "push {{r4-r11, lr}}",
    "1: ldmia r2!, {{r4-r11}}",
    "ldrh r4, [r1, r4]",
    "ldrh r5, [r1, r5]",
    "ldrh r6, [r1, r6]",
    "ldrh r7, [r1, r7]",
    "ldrh r8, [r1, r8]",
    "ldrh r9, [r1, r9]",
    "ldrh r10, [r1, r10]",
    "ldrh r11, [r1, r11]",
    "orr r4, r4, r5, lsl #16",
    "orr r6, r6, r7, lsl #16",
    "str r4, [r0], #4",
    "orr r8, r8, r9, lsl #16",
    "str r6, [r0], #4",
    "orr r10, r10, r11, lsl #16",
    "str r8, [r0], #4",
    "subs r3, r3, #8",
    "str r10, [r0], #4",
    "bgt 1b",
    "pop {{r4-r11, pc}}",
    // r0 out, r1 bytes between output rows, r2 eight row pointers: an 8 by 8
    // block of pixels, rows to columns.
    ".p2align 4",
    ".global zs_turn",
    ".type zs_turn,%function",
    "zs_turn:",
    "push {{r4-r11}}",
    "ldm r2, {{r4-r11}}",
    "vld1.16 {{q0}}, [r4]",
    "vld1.16 {{q1}}, [r5]",
    "vld1.16 {{q2}}, [r6]",
    "vld1.16 {{q3}}, [r7]",
    "vld1.16 {{q8}}, [r8]",
    "vld1.16 {{q9}}, [r9]",
    "vld1.16 {{q10}}, [r10]",
    "vld1.16 {{q11}}, [r11]",
    "vtrn.16 q0, q1",
    "vtrn.16 q2, q3",
    "vtrn.16 q8, q9",
    "vtrn.16 q10, q11",
    "vtrn.32 q0, q2",
    "vtrn.32 q1, q3",
    "vtrn.32 q8, q10",
    "vtrn.32 q9, q11",
    "vswp d1, d16",
    "vswp d3, d18",
    "vswp d5, d20",
    "vswp d7, d22",
    "vst1.16 {{q0}}, [r0], r1",
    "vst1.16 {{q1}}, [r0], r1",
    "vst1.16 {{q2}}, [r0], r1",
    "vst1.16 {{q3}}, [r0], r1",
    "vst1.16 {{q8}}, [r0], r1",
    "vst1.16 {{q9}}, [r0], r1",
    "vst1.16 {{q10}}, [r0], r1",
    "vst1.16 {{q11}}, [r0], r1",
    "pop {{r4-r11}}",
    "bx lr",
    ".p2align 4",
    ".global zs_store",
    ".type zs_store,%function",
    "zs_store:",
    "1: vld1.16 {{d0-d3}}, [r1]!",
    "subs r2, r2, #16",
    "vst1.16 {{d0-d3}}, [r0:128]!",
    "bgt 1b",
    "bx lr",
    ".p2align 4",
    ".global zs_mix",
    ".type zs_mix,%function",
    "zs_mix:",
    "ldr r12, [sp]",
    "vdup.16 q14, r12",
    "rsb r12, r12, #32",
    "vdup.16 q15, r12",
    "1: vld1.16 {{q0}}, [r1]!",
    "vld1.16 {{q1}}, [r2]!",
    "pld [r1, #128]",
    "pld [r2, #128]",
    "vshr.u16 q2, q0, #11",
    "vshr.u16 q3, q1, #11",
    "vmul.i16 q2, q2, q15",
    "vmla.i16 q2, q3, q14",
    "vshl.i16 q8, q0, #5",
    "vshl.i16 q9, q1, #5",
    "vshr.u16 q8, q8, #10",
    "vshr.u16 q9, q9, #10",
    "vmul.i16 q8, q8, q15",
    "vmla.i16 q8, q9, q14",
    "vshl.i16 q0, q0, #11",
    "vshl.i16 q1, q1, #11",
    "vshr.u16 q0, q0, #11",
    "vshr.u16 q1, q1, #11",
    "vmul.i16 q0, q0, q15",
    "vmla.i16 q0, q1, q14",
    "vshr.u16 q2, q2, #5",
    "vshr.u16 q8, q8, #5",
    "vshr.u16 q0, q0, #5",
    "vsli.16 q0, q8, #5",
    "vsli.16 q0, q2, #11",
    "subs r3, r3, #8",
    "vst1.16 {{q0}}, [r0]!",
    "bgt 1b",
    "bx lr",
    ".p2align 4",
    ".global zs_scale",
    ".type zs_scale,%function",
    "zs_scale:",
    "vdup.16 q15, r2",
    "1: vld1.16 {{q0}}, [r0]",
    "vshr.u16 q2, q0, #11",
    "vshl.i16 q8, q0, #5",
    "vshl.i16 q0, q0, #11",
    "vshr.u16 q8, q8, #10",
    "vshr.u16 q0, q0, #11",
    "vmul.i16 q2, q2, q15",
    "vmul.i16 q8, q8, q15",
    "vmul.i16 q0, q0, q15",
    "vshr.u16 q2, q2, #5",
    "vshr.u16 q8, q8, #5",
    "vshr.u16 q0, q0, #5",
    "vsli.16 q0, q8, #5",
    "vsli.16 q0, q2, #11",
    "subs r1, r1, #8",
    "vst1.16 {{q0}}, [r0]!",
    "bgt 1b",
    "bx lr",
    // One row out of n: r0 out, r1 first row, r2 stride in bytes, r3 weights,
    // then n and the pixels, a multiple of 4.
    ".p2align 4",
    ".global zs_down",
    ".type zs_down,%function",
    "zs_down:",
    "push {{r4-r8, lr}}",
    "ldr r4, [sp, #24]",
    "ldr r5, [sp, #28]",
    "1: mov r6, r1",
    "mov r7, r3",
    "mov r8, r4",
    "vmov.i16 q8, #128",
    "vmov.i16 q9, #128",
    "2: pld [r6, #64]",
    "vld1.8 {{q0}}, [r6], r2",
    "vld1.8 {{d2[]}}, [r7]!",
    "subs r8, r8, #1",
    "vmlal.u8 q8, d0, d2",
    "vmlal.u8 q9, d1, d2",
    "bgt 2b",
    "add r1, r1, #16",
    "subs r5, r5, #4",
    "vshrn.u16 d4, q8, #8",
    "vshrn.u16 d5, q9, #8",
    "vst1.8 {{q2}}, [r0]!",
    "bgt 1b",
    "pop {{r4-r8, pc}}",
    // One row narrowed: r0 out, r1 row, r2 first pixels, r3 weights (each four
    // times over), then n (even) and the pixels out.
    ".p2align 4",
    ".global zs_across",
    ".type zs_across,%function",
    "zs_across:",
    "push {{r4-r7, lr}}",
    "ldr r4, [sp, #20]",
    "ldr r5, [sp, #24]",
    "vmov.i16 d6, #128",
    "1: ldr r6, [r2], #4",
    "vmov.i16 q8, #0",
    "add r6, r1, r6, lsl #2",
    "mov r7, r4",
    "2: vld1.8 {{d0}}, [r6]!",
    "vld1.8 {{d1}}, [r3:64]!",
    "subs r7, r7, #2",
    "vmlal.u8 q8, d0, d1",
    "bgt 2b",
    "vadd.i16 d16, d16, d17",
    "subs r5, r5, #1",
    "vadd.i16 d16, d16, d6",
    "vshrn.u16 d4, q8, #8",
    "vst1.32 {{d4[0]}}, [r0]!",
    "bgt 1b",
    "pop {{r4-r7, pc}}",
    // Dimmed and packed: r0 out, r1 row, r2 pixels, a multiple of 8, r3 dither
    // (8 for red and blue, 8 for green), then the two factors.
    ".p2align 4",
    ".global zs_pack",
    ".type zs_pack,%function",
    "zs_pack:",
    "vld1.16 {{q12, q13}}, [r3]",
    "ldr r12, [sp]",
    "vdup.8 d30, r12",
    "ldr r12, [sp, #4]",
    "vdup.8 d31, r12",
    "1: vld4.8 {{d0-d3}}, [r1]!",
    "vmov q8, q12",
    "vmov q9, q13",
    "vmov q10, q12",
    "vmlal.u8 q8, d0, d30",
    "vmlal.u8 q9, d1, d31",
    "vmlal.u8 q10, d2, d30",
    "subs r2, r2, #8",
    "vsri.16 q8, q9, #5",
    "vsri.16 q8, q10, #11",
    "vst1.16 {{q8}}, [r0]!",
    "bgt 1b",
    "bx lr",
);

#[cfg(all(feature = "mister", target_arch = "arm"))]
extern "C" {
    fn zs_index(
        out: *mut u32,
        off: *const i32,
        step: *const i32,
        u: *const i32,
        n: usize,
        y: i32,
        stride: usize,
        last: i32,
    );
    fn zs_gather(dst: *mut u16, px: *const u16, at: *const u32, n: usize);
    fn zs_turn(dst: *mut u16, stride: usize, rows: *const *const u16);
    fn zs_store(dst: *mut u16, src: *const u16, n: usize);
    fn zs_copy(dst: *mut u16, src: *const u16, n: usize);
    fn zs_mix(dst: *mut u16, a: *const u16, b: *const u16, n: usize, w: u32);
    fn zs_scale(dst: *mut u16, n: usize, w: u32);
    fn zs_down(out: *mut u32, rows: *const u32, stride: usize, w: *const u8, n: usize, px: usize);
    fn zs_across(
        out: *mut u32,
        row: *const u32,
        from: *const u32,
        w: *const u64,
        n: usize,
        px: usize,
    );
    fn zs_pack(out: *mut u16, row: *const u32, px: usize, dither: *const u16, rb: u32, g: u32);
}

/// The three channels of a 565 pixel with room between them.
pub(crate) const MASK: u32 = 0x07e0_f81f;

#[inline(always)]
pub(crate) fn spread(c: u16) -> u32 {
    let c = u32::from(c);
    (c | (c << 16)) & MASK
}

#[inline(always)]
pub(crate) fn pack(c: u32) -> u16 {
    (c | (c >> 16)) as u16
}

/// `a` towards `b` by `w` thirty-seconds.
#[inline(always)]
pub(crate) fn mix1(a: u16, b: u16, w: u32) -> u16 {
    pack(((spread(a) * (32 - w) + spread(b) * w) >> 5) & MASK)
}

/// Premultiplied `c` (already spread) over `d`, clamped against rounding.
#[inline(always)]
pub(crate) fn over(d: u16, c: u32, a: u32) -> u16 {
    let s = (((spread(d) * (32 - a.min(32))) >> 5) & MASK) + c;
    // A channel that rounded one past its top is pulled back to full.
    if s & !MASK == 0 {
        return pack(s);
    }
    let r = ((s >> 11) & 0x3f).min(31);
    let b = (s & 0x3f).min(31);
    let g = ((s >> 21) & 0x7f).min(63);
    (r << 11 | g << 5 | b) as u16
}

/// Hints the `n` pixels at `at` of a picture into the cache.
#[inline(always)]
pub(crate) fn ahead(px: &[u16], at: usize, n: usize) {
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    {
        let mut i = 0;
        while i < n + 15 {
            let p = px.as_ptr().wrapping_add(at + i);
            // SAFETY: a hint; it reads nothing and never faults.
            unsafe {
                std::arch::asm!("pld [{0}]", in(reg) p, options(nostack, preserves_flags, readonly));
            }
            i += 16;
        }
    }
    #[cfg(not(all(feature = "mister", target_arch = "arm")))]
    let _ = (px, at, n);
}

pub(crate) fn copy(dst: &mut [u16], src: &[u16]) {
    let n = dst.len().min(src.len());
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    let done = if vector() && n >= 16 {
        let done = n & !15;
        // SAFETY: `done` pixels lie inside both slices.
        unsafe { zs_copy(dst.as_mut_ptr(), src.as_ptr(), done) };
        done
    } else {
        0
    };
    #[cfg(not(all(feature = "mister", target_arch = "arm")))]
    let done = 0;
    dst[done..n].copy_from_slice(&src[done..n]);
}

/// Picture pixels at byte offsets `at`.
pub(crate) fn gather(dst: &mut [u16], px: &[u16], at: &[u32]) {
    let n = dst.len().min(at.len());
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    let done = if vector() && n >= 8 {
        let done = n & !7;
        let most = (px.len() * 2) as u32;
        assert!(at[..done].iter().all(|a| *a < most));
        // SAFETY: every offset lies inside the picture, checked above.
        unsafe { zs_gather(dst.as_mut_ptr(), px.as_ptr(), at.as_ptr(), done) };
        done
    } else {
        0
    };
    #[cfg(not(all(feature = "mister", target_arch = "arm")))]
    let done = 0;
    for (d, a) in dst[done..n].iter_mut().zip(&at[done..n]) {
        *d = px[*a as usize / 2];
    }
}

/// One row of a picture whose every column has its own height: column `i`
/// shows the picture's row `(y * step[i] + off[i]) >> 16`, kept inside it, at
/// byte offset `u[i]`. The slices run on to a multiple of four.
#[allow(
    clippy::too_many_arguments,
    reason = "one call per row and piece; a struct would be built each time"
)]
pub(crate) fn columns(
    dst: &mut [u16],
    px: &[u16],
    width: usize,
    height: usize,
    y: i32,
    step: &[i32],
    off: &[i32],
    u: &[i32],
) {
    let last = height as i32 - 1;
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    if vector() {
        const MOST: usize = super::raster::WIDEST + 8;
        let n = dst.len();
        let whole = (n + 3) & !3;
        assert!(step.len() >= whole && off.len() >= whole && u.len() >= whole && whole <= MOST);
        assert!(px.len() >= width * height && height > 0);
        assert!(u[..n].iter().all(|u| (*u as usize) < width * 2));
        let mut at = std::mem::MaybeUninit::<[u32; MOST]>::uninit();
        // SAFETY: `whole` offsets are written from slices at least that
        // long, then the first `n` are read. Each is a row inside the
        // picture plus a column inside it, checked above.
        unsafe {
            let p = at.as_mut_ptr().cast::<u32>();
            zs_index(
                p,
                off.as_ptr(),
                step.as_ptr(),
                u.as_ptr(),
                n,
                y,
                width * 2,
                last,
            );
            let at = std::slice::from_raw_parts(p, n);
            let done = n & !7;
            if done > 0 {
                zs_gather(dst.as_mut_ptr(), px.as_ptr(), at.as_ptr(), done);
            }
            for (d, a) in dst[done..].iter_mut().zip(&at[done..]) {
                *d = px[*a as usize / 2];
            }
        }
        return;
    }
    for (i, d) in dst.iter_mut().enumerate() {
        let v = ((y * step[i] + off[i]) >> 16).clamp(0, last) as usize;
        *d = px[v * width + u[i] as usize / 2];
    }
}

/// One pixel into a page. Two threads may put the same one there at once, so
/// it is an atomic write, which costs no more.
///
/// # Safety
/// `dst` is good for writing one pixel.
#[inline(always)]
pub(crate) unsafe fn put(dst: *mut u16, c: u16) {
    // SAFETY: as promised by the caller; a `u16` pointer is aligned for it.
    unsafe { std::sync::atomic::AtomicU16::from_ptr(dst) }
        .store(c, std::sync::atomic::Ordering::Relaxed);
}

/// A finished row out to memory, never read back. Another thread may be
/// writing the same pixels there.
///
/// # Safety
/// `dst` is good for writing as many pixels as `src` has.
pub(crate) unsafe fn store(dst: *mut u16, src: &[u16]) {
    let plain = |part: std::ops::Range<usize>| {
        for i in part {
            // SAFETY: `i` is inside `src`, and the caller promises the rest.
            unsafe { put(dst.add(i), src[i]) };
        }
    };
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    if vector() && src.len() >= 32 {
        // Whole cache lines, so each goes out as one burst.
        let head = dst.align_offset(32).min(src.len());
        plain(0..head);
        let n = (src.len() - head) & !15;
        if n > 0 {
            // SAFETY: `head + n` pixels lie inside both.
            unsafe { zs_store(dst.add(head), src.as_ptr().add(head), n) };
        }
        plain(head + n..src.len());
        return;
    }
    plain(0..src.len());
}

/// `dst` towards `src` by `w` thirty-seconds.
pub(crate) fn blend(dst: &mut [u16], src: &[u16], w: u32) {
    let n = dst.len().min(src.len());
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    let done = if vector() && n >= 8 {
        let done = n & !7;
        let p = dst.as_mut_ptr();
        // SAFETY: `done` pixels lie inside both slices, and each block is
        // read before it is written.
        unsafe { zs_mix(p, p, src.as_ptr(), done, w) };
        done
    } else {
        0
    };
    #[cfg(not(all(feature = "mister", target_arch = "arm")))]
    let done = 0;
    for (d, s) in dst[done..n].iter_mut().zip(&src[done..n]) {
        *d = mix1(*d, *s, w);
    }
}

/// Dims to `w` thirty-seconds.
pub(crate) fn scale(dst: &mut [u16], w: u32) {
    if w >= 32 {
        return;
    }
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    let done = if vector() && dst.len() >= 8 {
        let done = dst.len() & !7;
        // SAFETY: `done` pixels lie inside the slice.
        unsafe { zs_scale(dst.as_mut_ptr(), done, w) };
        done
    } else {
        0
    };
    #[cfg(not(all(feature = "mister", target_arch = "arm")))]
    let done = 0;
    for d in &mut dst[done..] {
        *d = pack(((spread(*d) * w) >> 5) & MASK);
    }
}

/// Eight pixels from each of sixteen rows as eight runs of sixteen: pixel `k`
/// of `rows[j]` becomes `out[k * 16 + j]`.
pub(crate) fn turn(out: &mut [u16; 128], rows: &[&[u16; 8]; 16]) {
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    if vector() {
        for half in 0..2 {
            let ptrs: [*const u16; 8] = std::array::from_fn(|j| rows[half * 8 + j].as_ptr());
            // SAFETY: eight pixels from each row, into eight runs that start
            // `half * 8` into each group of sixteen.
            unsafe { zs_turn(out.as_mut_ptr().add(half * 8), 32, ptrs.as_ptr()) };
        }
        return;
    }
    for (j, row) in rows.iter().enumerate() {
        for (k, p) in row.iter().enumerate() {
            out[k * 16 + j] = *p;
        }
    }
}

/// Sixteen pixels to a sixteen-byte boundary.
///
/// # Safety
/// `dst` is good for writing sixteen pixels.
#[inline(always)]
pub(crate) unsafe fn put16(dst: *mut u16, src: &[u16]) {
    debug_assert!(src.len() >= 16);
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    if vector() && (dst as usize).is_multiple_of(16) {
        // SAFETY: as promised by the caller, and aligned.
        unsafe { zs_store(dst, src.as_ptr(), 16) };
        return;
    }
    for (i, c) in src[..16].iter().enumerate() {
        // SAFETY: as promised by the caller.
        unsafe { put(dst.add(i), *c) };
    }
}

// ------------------------------------------------------------------ resizing

const LOW: u32 = 0x00ff_00ff;

/// One row out of `ws.len()` rows starting at `rows`, weights out of 256.
pub(crate) fn down(rows: &[u32], stride: usize, ws: &[u8], out: &mut [u32]) {
    assert!(rows.len() >= stride * ws.len() && out.len() <= stride);
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    let done = if vector() && out.len() >= 4 {
        let done = out.len() & !3;
        // SAFETY: `done` pixels lie inside every row and the output.
        unsafe {
            zs_down(
                out.as_mut_ptr(),
                rows.as_ptr(),
                stride * 4,
                ws.as_ptr(),
                ws.len(),
                done,
            );
        };
        done
    } else {
        0
    };
    #[cfg(not(all(feature = "mister", target_arch = "arm")))]
    let done = 0;
    for (x, o) in out.iter_mut().enumerate().skip(done) {
        let (mut lo, mut hi) = (0x0080_0080, 0x0080_0080);
        for (j, k) in ws.iter().enumerate() {
            let p = rows[j * stride + x];
            lo += (p & LOW) * u32::from(*k);
            hi += ((p >> 8) & LOW) * u32::from(*k);
        }
        *o = ((lo >> 8) & LOW) | (hi & !LOW);
    }
}

/// One row narrowed: output pixel `i` is `n` pixels from `from[i]` on, by the
/// weights at `i * n`. `wide` is the weights again, each four times over.
pub(crate) fn across(
    row: &[u32],
    out: &mut [u32],
    from: &[u32],
    ws: &[u8],
    wide: &[u64],
    n: usize,
) {
    assert!(from.len() == out.len() && ws.len() == n * out.len());
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    if vector() && n.is_multiple_of(2) && n > 0 && !out.is_empty() {
        assert_eq!(wide.len() * 2, ws.len());
        assert!(from.iter().all(|f| *f as usize + n <= row.len()));
        // SAFETY: every span lies inside the row, checked above.
        unsafe {
            zs_across(
                out.as_mut_ptr(),
                row.as_ptr(),
                from.as_ptr(),
                wide.as_ptr(),
                n,
                out.len(),
            );
        };
        return;
    }
    let _ = wide;
    for ((o, from), w) in out.iter_mut().zip(from).zip(ws.chunks_exact(n)) {
        let (mut a, mut b) = (0x0080_0080, 0x0080_0080);
        for (p, w) in row[*from as usize..][..n].iter().zip(w) {
            a += (p & LOW) * u32::from(*w);
            b += ((p >> 8) & LOW) * u32::from(*w);
        }
        *o = ((a >> 8) & LOW) | (b & !LOW);
    }
}

pub(crate) const DITHER: [[u32; 4]; 4] =
    [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// The factors for red and blue and for green, out of 256.
pub(crate) fn factors(dim: f32) -> (u32, u32) {
    ((249.0 * dim + 0.5) as u32, (253.0 * dim + 0.5) as u32)
}

/// Dims and packs to 565 with a small ordered dither.
#[inline(always)]
pub(crate) fn pack565(p: u32, k: (u32, u32), d: u32) -> u16 {
    let r = ((p & 255) * k.0 + (d << 7)) >> 11;
    let g = (((p >> 8) & 255) * k.1 + (d << 6)) >> 10;
    let b = (((p >> 16) & 255) * k.0 + (d << 7)) >> 11;
    (r << 11 | g << 5 | b) as u16
}

/// A row of 8-bit pixels dimmed and packed to 565, as row `y` of a picture.
pub(crate) fn row565(px: &[u32], out: &mut [u16], y: usize, dim: f32) {
    let k = factors(dim);
    let d = DITHER[y & 3];
    let n = out.len().min(px.len());
    #[cfg(all(feature = "mister", target_arch = "arm"))]
    let done = if vector() && n >= 8 {
        let done = n & !7;
        let dither: [u16; 16] =
            std::array::from_fn(|i| (d[i & 3] << if i < 8 { 7 } else { 6 }) as u16);
        // SAFETY: `done` pixels lie inside both rows.
        unsafe {
            zs_pack(
                out.as_mut_ptr(),
                px.as_ptr(),
                done,
                dither.as_ptr(),
                k.0,
                k.1,
            );
        };
        done
    } else {
        0
    };
    #[cfg(not(all(feature = "mister", target_arch = "arm")))]
    let done = 0;
    for x in done..n {
        out[x] = pack565(px[x], k, d[x & 3]);
    }
}

#[cfg(all(test, feature = "mister", target_arch = "arm"))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(super) static PLAIN: AtomicBool = AtomicBool::new(false);

    /// Numbers with no pattern, the same on every run.
    struct Any(u32);
    impl Any {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            self.next() as usize % n
        }
        fn halves(&mut self, n: usize) -> Vec<u16> {
            (0..n).map(|_| self.next() as u16).collect()
        }
        fn words(&mut self, n: usize) -> Vec<u32> {
            (0..n).map(|_| self.next()).collect()
        }
    }

    /// `f` gives the same with the vector loops as without.
    fn same<T: PartialEq + std::fmt::Debug>(what: &str, f: impl Fn() -> T) {
        PLAIN.store(true, Ordering::Relaxed);
        let plain = f();
        PLAIN.store(false, Ordering::Relaxed);
        assert_eq!(f(), plain, "{what}");
    }

    /// The one test that sets `PLAIN`, so nothing else sees it change.
    #[test]
    fn the_vector_loops_give_the_same_pixels() {
        let mut any = Any(0x2545_f491);
        for round in 0..400 {
            let n = 1 + any.below(90);
            // Rows start anywhere, not only on a vector's boundary.
            let skip = any.below(8);
            let (a, b) = (any.halves(n + skip), any.halves(n + skip));
            let w = any.below(33) as u32;
            same("copy", || {
                let mut out = a.clone();
                copy(&mut out[skip..], &b[skip..]);
                out
            });
            same("store", || {
                let mut out = a.clone();
                // SAFETY: both are `n` pixels long from `skip` on.
                unsafe { store(out[skip..].as_mut_ptr(), &b[skip..]) };
                out
            });
            same("blend", || {
                let mut out = a.clone();
                blend(&mut out[skip..], &b[skip..], w);
                out
            });
            same("scale", || {
                let mut out = a.clone();
                scale(&mut out[skip..], w);
                out
            });
            let at: Vec<u32> = (0..n).map(|_| any.below(b.len()) as u32 * 2).collect();
            same("gather", || {
                let mut out = vec![0; n];
                gather(&mut out, &b, &at);
                out
            });

            let (width, height) = (1 + any.below(60), 1 + any.below(60));
            let picture = any.halves(width * height);
            let padded = (n + 7) & !3;
            let u: Vec<i32> = (0..padded).map(|_| any.below(width) as i32 * 2).collect();
            let signed = |any: &mut Any, most: usize| any.below(2 * most) as i32 - most as i32;
            let step: Vec<i32> = (0..padded).map(|_| signed(&mut any, 200_000)).collect();
            let off: Vec<i32> = (0..padded).map(|_| signed(&mut any, 5_000_000)).collect();
            same("columns", || {
                let mut out = vec![0; n];
                columns(&mut out, &picture, width, height, round, &step, &off, &u);
                out
            });

            let block = any.halves(8 * 16);
            let rows: [&[u16; 8]; 16] =
                std::array::from_fn(|i| block[i * 8..][..8].try_into().unwrap_or(&[0; 8]));
            same("turn", || {
                let mut out = [0; 128];
                turn(&mut out, &rows);
                out
            });

            // Weights add up to 256, as the resizer's do.
            let taps = 2 * (1 + any.below(6));
            let weights = |any: &mut Any| {
                let mut left = 256;
                let mut w: Vec<u8> = (1..taps)
                    .map(|_| {
                        let v = any.below((left / 2).max(1)).min(255);
                        left -= v;
                        v as u8
                    })
                    .collect();
                let last = left.min(255);
                w.push(last as u8);
                w[0] += (left - last) as u8;
                w
            };
            let wide = n + any.below(5);
            let source = any.words(wide * taps);
            let ws = weights(&mut any);
            same("down", || {
                let mut out = vec![0; n];
                down(&source, wide, &ws, &mut out);
                out
            });
            let from: Vec<u32> = (0..n)
                .map(|_| any.below(source.len() - taps + 1) as u32)
                .collect();
            let ws: Vec<u8> = (0..n).flat_map(|_| weights(&mut any)).collect();
            let pairs: Vec<u64> = ws
                .chunks_exact(2)
                .map(|p| (u64::from(p[0]) * 0x0101_0101) | ((u64::from(p[1]) * 0x0101_0101) << 32))
                .collect();
            same("across", || {
                let mut out = vec![0; n];
                across(&source, &mut out, &from, &ws, &pairs, taps);
                out
            });
            same("row565", || {
                let mut out = vec![0; n];
                row565(&source[..n], &mut out, round as usize, 0.68);
                out
            });
        }
    }
}
