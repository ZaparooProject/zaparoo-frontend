// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Vblank-latch presenter: guaranteed tear-free page flips on the HDMI
// scaler path. Renders RGB565 into cached RAM, copies the stale
// region into one of two hidden write-combined slots provided by the
// `zaparoo_scanout` kernel module, then posts the slot's
// physical address through the menu core's latch protocol (io_uio
// command 0x57); the FPGA latches the new base at vblank, so scanout
// never observes a partial frame.
//
// Engaged only after Main acknowledges an inherited slot/proxy request.
// Main proxies complete UIO transactions while the slot lease is live. Both
// the module and the latch-capable menu RBF are probed at open();
// any missing piece falls back to the fb0 presenter, loudly.
//
// Written against the module's UAPI header and latch-protocol.json.

use super::fb0::{query_fb, FBIO_WAITFORVSYNC};
use super::scanout::{open_device, Damage, Layout, SLOT_COUNT};
use super::transition::{CachedSlide, PresenterFades};
use super::uio::Uio;
use super::Presenter;
use crate::latch_protocol::{
    self, parse_caps, parse_receipt, SetCommand, CMD_CAPS, CMD_RECEIPT, CMD_SET,
    DISPOSITION_ACCEPTED, LIMIT_MAX_HEIGHT, LIMIT_MAX_STRIDE_BYTES, LIMIT_MAX_WIDTH,
};
use slint::platform::software_renderer::{Rgb565Pixel, SoftwareRenderer};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

const MODE_ENABLE: u16 = 0x8000;
/// Scaler filter enable (`route_flt`, the stock fbuf's `FB_FLT` bit):
/// without it the ascal upscales nearest-neighbor and any non-integer
/// scale renders jagged. Integer upscaling keeps nearest-neighbor sampling.
const MODE_FILTER: u16 = 0x4000;
const MODE_FMT_RGB565: u16 = 0x0014;
/// The default scheme's `bg-deep` (`#050608`) as RGB565, the inter-page gap
/// until the frontend publishes the live ground.
const TRANSITION_BACKGROUND: Rgb565Pixel = Rgb565Pixel(0x0021);

struct SlotMappings {
    ptrs: [*mut u8; SLOT_COUNT],
    len: usize,
}

impl Drop for SlotMappings {
    fn drop(&mut self) {
        for ptr in self.ptrs {
            if !ptr.is_null() {
                // SAFETY: each initialized entry owns exactly len mapped bytes.
                unsafe {
                    libc::munmap(ptr.cast(), self.len);
                }
            }
        }
    }
}

pub struct LatchPresenter {
    uio: Uio,
    // Fields drop in this order after route disable: unmap, close the slot
    // owner, then release Main's slot lease. Failed setup uses the same RAII.
    maps: SlotMappings,
    _slots_file: File,
    _lease: super::lease::Lease,
    slot_phys: [u32; SLOT_COUNT],
    /// Canonical Slint render target (RGB565, `width` px stride), sized
    /// for the largest geometry; low-res renders use a prefix slice.
    frame: Vec<Rgb565Pixel>,
    /// Cached page motion and the presentation-only frame it shows.
    slide: CachedSlide<Rgb565Pixel>,
    cached_transitions_available: bool,
    /// Cover art fading in on grid tiles, mixed in as rows are published.
    fades: PresenterFades<Rgb565Pixel>,
    width: u32,
    height: u32,
    /// Scaler raster the posted frame is stretched onto. Main reports it;
    /// without that it is the probed output, which is wrong for a
    /// pixel-repeated mode.
    out_width: u32,
    out_height: u32,
    /// Dynamic resolution pair: motion res (exact half of output,
    /// integer 2x nearest upscale) and sharpest settled geometry that
    /// fits latch slots. None when output is small enough to stay at
    /// one geometry.
    res_modes: Option<((u32, u32), (u32, u32))>,
    /// The geometry the UI is laid out against: the sharp half of the
    /// pair, or the one fixed geometry.
    layout: (u32, u32),
    /// Which geometry the DRS and picture modes select.
    mode: GeometryMode,
    /// Damage accumulated per slot since that slot was last filled.
    stale: [Damage; SLOT_COUNT],
    next_slot: usize,
    sequence: u16,
    /// /dev/fb0 kept open for `FBIO_WAITFORVSYNC` pacing; the menu core
    /// keeps generating video timing regardless of which base the
    /// scaler scans.
    fb0: File,
    vsync_supported: bool,
    post_failures: u64,
    posts: u64,
    last_copy: Duration,
}

// SAFETY: the mapping is only touched from the render thread that
// owns the presenter; the type is moved, never shared.
unsafe impl Send for LatchPresenter {}

/// Kernel-module half of `open()`: device node, layout ioctl, and one
/// mapping PER SLOT. The module's mmap handler accepts only exact
/// `map_bytes`-sized shared mappings whose file offset selects the
/// slot (slot0 at offset 0, slot1 at its `mmap_offset_bytes`); a
/// single combined mapping does not exist.
fn open_slots() -> Result<(File, Layout, SlotMappings), slint::PlatformError> {
    let err = slint::PlatformError::Other;
    let (slots_file, layout) = open_device()?;
    let mut maps = SlotMappings {
        ptrs: [std::ptr::null_mut(); SLOT_COUNT],
        len: layout.map_bytes as usize,
    };
    for (i, map) in maps.ptrs.iter_mut().enumerate() {
        // SAFETY: mapping one slot exactly as the module's handler
        // requires; write-combine attributes applied module-side.
        let p = unsafe {
            libc::mmap64(
                std::ptr::null_mut(),
                layout.map_bytes as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                slots_file.as_raw_fd(),
                i64::from(layout.slots[i][1]),
            )
        };
        if p == libc::MAP_FAILED {
            return Err(err(format!(
                "mmap scanout slot {i}: {}",
                std::io::Error::last_os_error()
            )));
        }
        *map = p.cast();
    }
    Ok((slots_file, layout, maps))
}

/// Render at the largest clean fraction of the output that fits the
/// latch limits: native when it fits, else 2/3 (1080p -> 1280x720,
/// a gentler 1.5x upscale than the original half-res), else 1/2,
/// else 1/3. Fractions must divide the output exactly so the raster
/// stays integer.
fn geometry_fits(caps: &latch_protocol::Caps, width: u32, height: u32) -> bool {
    let max_w = u32::from(caps.max_width.min(LIMIT_MAX_WIDTH));
    let max_h = u32::from(caps.max_height.min(LIMIT_MAX_HEIGHT));
    let max_stride = u32::from(caps.max_stride_bytes.min(LIMIT_MAX_STRIDE_BYTES));
    width <= max_w && height <= max_h && width * 2 <= max_stride
}

fn choose_geometry(
    caps: &latch_protocol::Caps,
    out_w: u32,
    out_h: u32,
) -> Result<(u32, u32), slint::PlatformError> {
    for (num, den) in [(1_u32, 1_u32), (2, 3), (1, 2), (1, 3)] {
        if (out_w * num).is_multiple_of(den) && (out_h * num).is_multiple_of(den) {
            let (w, h) = (out_w * num / den, out_h * num / den);
            if geometry_fits(caps, w, h) {
                return Ok((w, h));
            }
        }
    }
    Err(slint::PlatformError::Other(format!(
        "no latch-compatible geometry for {out_w}x{out_h} output"
    )))
}

fn dynamic_resolution_pair(
    settled: (u32, u32),
    output: (u32, u32),
) -> Option<((u32, u32), (u32, u32))> {
    let motion = (output.0 / 2, output.1 / 2);
    (output.0.is_multiple_of(2)
        && output.1.is_multiple_of(2)
        && output.0 > 1300
        && motion.0 <= settled.0
        && motion.1 <= settled.1
        && motion != settled)
        .then_some((motion, settled))
}

/// The latch presenter's geometry selection.
#[derive(Clone, Copy, Debug, Default)]
struct GeometryMode {
    /// The pair's sharp geometry (only with a DRS pair).
    high: bool,
    /// Picture mode: half the selected geometry, for the screensaver's
    /// full-screen styles. The scaler stretches the smaller frame.
    picture: bool,
}

/// Picture mode's geometry: half of `base` on each axis, never below
/// one pixel.
fn picture_geometry(base: (u32, u32)) -> (u32, u32) {
    ((base.0 / 2).max(1), (base.1 / 2).max(1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolutionPolicy {
    Adaptive,
    Fixed(u32, u32),
}

fn select_geometry(
    caps: &latch_protocol::Caps,
    output: (u32, u32),
    policy: ResolutionPolicy,
) -> Result<(u32, u32), slint::PlatformError> {
    if output.0 == 0 || output.1 == 0 || output.0 > 4096 || output.1 > 4096 {
        return Err(slint::PlatformError::Other(
            "HDMI timing exceeds latch destination bounds".into(),
        ));
    }
    let sharpest = choose_geometry(caps, output.0, output.1)?;
    match policy {
        ResolutionPolicy::Adaptive => Ok(sharpest),
        ResolutionPolicy::Fixed(width, height)
            if geometry_fits(caps, width, height)
                && width <= output.0
                && height <= output.1
                && u64::from(width) * u64::from(output.1)
                    == u64::from(height) * u64::from(output.0) =>
        {
            Ok((width, height))
        }
        ResolutionPolicy::Fixed(width, height) => Err(slint::PlatformError::Other(format!(
            "fixed latch geometry {width}x{height} is incompatible with {}x{} output",
            output.0, output.1
        ))),
    }
}

/// The destination words are 12 bits wide in the RTL.
fn destination_raster(reported: (u32, u32)) -> Result<(u32, u32), slint::PlatformError> {
    if (1..=4096).contains(&reported.0) && (1..=4096).contains(&reported.1) {
        Ok(reported)
    } else {
        Err(slint::PlatformError::Other(format!(
            "Main reported an unusable scaler raster {}x{}",
            reported.0, reported.1
        )))
    }
}

impl LatchPresenter {
    #[allow(
        clippy::too_many_lines,
        reason = "initialization follows the module, RTL capability, geometry, and buffer validation sequence"
    )]
    pub fn open(
        resolution_policy: ResolutionPolicy,
        allow_cached_transitions: bool,
    ) -> Result<Self, slint::PlatformError> {
        let err = slint::PlatformError::Other;

        let output = super::video_mode::output_size()
            .ok_or_else(|| err("HDMI output timing was not verified".into()))?;
        // No scanout traffic before Main grants slots and the transaction proxy.
        let lease = super::lease::acquire().map_err(|e| err(format!("scanout lease: {e}")))?;
        let (slots_file, layout, maps) = open_slots()?;

        // A verified lease removes the concurrent CAPS/startup race.
        let mut uio = Uio::open(&lease).map_err(|e| err(format!("uio proxy: {e}")))?;
        let mut caps_words = [0_u16; 6];
        uio.transact(CMD_CAPS, &mut caps_words)
            .map_err(|e| err(format!("latch caps probe: {e}")))?;
        let caps = parse_caps(&caps_words)
            .map_err(|e| err(format!("no compatible latch in loaded menu core: {e:?}")))?;
        if caps.version != latch_protocol::PROTOCOL_VERSION {
            return Err(err(format!(
                "latch protocol version {} (need {})",
                caps.version,
                latch_protocol::PROTOCOL_VERSION
            )));
        }

        // fb0 is the render raster, not HDMI timing. Keep its fd for pacing.
        let fb0 = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/fb0")
            .map_err(|e| err(format!("open /dev/fb0: {e}")))?;
        let (var, _fix) = query_fb(fb0.as_raw_fd())?;
        let (width, height) = select_geometry(&caps, output, resolution_policy)?;
        let raster = if super::lease::raster_query() {
            let reported = uio
                .raster()
                .map_err(|e| err(format!("scaler raster query: {e}")))?;
            destination_raster(reported)?
        } else {
            output
        };
        let frame_bytes = width * 2 * height;
        if frame_bytes > layout.slot_capacity_bytes {
            return Err(err(format!(
                "frame {frame_bytes} B exceeds slot capacity {} B",
                layout.slot_capacity_bytes
            )));
        }
        let _ = super::OUTPUT_SIZE.set((width, height));

        // Adaptive mode uses an exact half-output motion raster and
        // returns to the sharpest supported settled geometry.
        let res_modes = match resolution_policy {
            ResolutionPolicy::Adaptive => dynamic_resolution_pair((width, height), output),
            ResolutionPolicy::Fixed(_, _) => None,
        };
        let settled = (width, height);
        let (width, height) = res_modes.map_or(settled, |(low, _)| low);
        let cached_transitions_available = allow_cached_transitions && res_modes.is_none();

        tracing::info!(
            width,
            height,
            output_w = output.0,
            output_h = output.1,
            raster_w = raster.0,
            raster_h = raster.1,
            framebuffer_w = var.xres,
            framebuffer_h = var.yres,
            drs = res_modes.is_some(),
            cached_transitions = cached_transitions_available,
            slot0 = format!("{:#010x}", layout.slots[0][0]),
            slot1 = format!("{:#010x}", layout.slots[1][0]),
            caps_flags = caps.flags,
            "latch presenter ready (vblank-latched flips)"
        );

        let frame_capacity = settled.0 * settled.1;
        super::transition::set_available(cached_transitions_available);
        Ok(Self {
            uio,
            maps,
            _slots_file: slots_file,
            _lease: lease,
            slot_phys: [layout.slots[0][0], layout.slots[1][0]],
            frame: vec![Rgb565Pixel::default(); frame_capacity as usize],
            slide: CachedSlide::new(frame_capacity as usize, TRANSITION_BACKGROUND),
            cached_transitions_available,
            // Dynamic resolution resizes the frame under the grids' own
            // geometry, so it keeps the Slint fade's cut instead.
            fades: PresenterFades::new(res_modes.is_none()),
            width,
            height,
            out_width: raster.0,
            out_height: raster.1,
            res_modes,
            layout: res_modes.map_or(settled, |(_, high)| high),
            mode: GeometryMode::default(),
            // Both slots start unwritten: first two frames copy fully.
            stale: [
                Damage {
                    x0: 0,
                    y0: 0,
                    x1: width,
                    y1: height,
                },
                Damage {
                    x0: 0,
                    y0: 0,
                    x1: width,
                    y1: height,
                },
            ],
            next_slot: 0,
            sequence: 0,
            fb0,
            vsync_supported: true,
            post_failures: 0,
            posts: 0,
            last_copy: Duration::ZERO,
        })
    }

    #[allow(
        clippy::cast_ptr_alignment,
        reason = "slot offsets are page-aligned and every row offset is a multiple of 2 bytes, the Rgb565Pixel alignment"
    )]
    fn copy_to_slot(&mut self, slot: usize, damage: Damage, transition_frame: bool) {
        if damage.is_empty() {
            return;
        }
        let x0 = damage.x0.min(self.width) as usize;
        let x1 = damage.x1.min(self.width) as usize;
        let y0 = damage.y0.min(self.height) as usize;
        let y1 = damage.y1.min(self.height) as usize;
        let width = self.width as usize;
        let row_px = x1 - x0;
        if row_px == 0 {
            return;
        }
        let source = if transition_frame {
            self.slide.frame()
        } else {
            &self.frame
        };
        let base = self.maps.ptrs[slot];
        for y in y0..y1 {
            let src = &source[y * width + x0..y * width + x1];
            // SAFETY: the slot mapping is map_bytes >= slot capacity
            // >= width*height*2; x/y are clamped above.
            unsafe {
                let dst = base.add((y * width + x0) * 2).cast::<Rgb565Pixel>();
                std::ptr::copy_nonoverlapping(src.as_ptr(), dst, row_px);
            }
            // Fading covers overwrite their stretch of the row just copied.
            let row = &source[y * width..(y + 1) * width];
            self.fades.mixed_segments(y, x0, x1, row, |x, mixed| {
                // SAFETY: each stretch lies inside the span copied above.
                unsafe {
                    let dst = base.add((y * width + x) * 2).cast::<Rgb565Pixel>();
                    std::ptr::copy_nonoverlapping(mixed.as_ptr(), dst, mixed.len());
                }
            });
        }
    }

    fn full_damage(&self) -> Damage {
        Damage {
            x0: 0,
            y0: 0,
            x1: self.width,
            y1: self.height,
        }
    }

    fn begin_cached_transition(&mut self) {
        let width = self.width as usize;
        let height = self.height as usize;
        self.slide
            .begin(&self.frame[..width * height], width, height);
    }

    fn compose_cached_transition(&mut self) -> Option<(Damage, bool)> {
        let width = self.width as usize;
        let height = self.height as usize;
        self.slide
            .compose(&self.frame[..width * height], width, height)
    }

    fn publish(&mut self, damage: Damage, transition_frame: bool) {
        use crate::showcase::presenter as showcase;
        let damage = showcase::returned(0).map_or(damage, |band| damage.union(band.into()));
        if !transition_frame {
            if let Some(band) = showcase::band(0) {
                self.publish_around(damage, band.into());
                return;
            }
        }
        let slot = self.next_slot;
        // The slot last showed the frame from two presents ago: copy
        // everything that changed since then, not just this frame's
        // damage.
        let to_copy = self.stale[slot].union(damage);
        let copy_start = Instant::now();
        self.copy_to_slot(slot, to_copy, transition_frame);
        self.last_copy = copy_start.elapsed();
        self.stale[slot] = Damage::EMPTY;
        self.stale[1 - slot] = self.stale[1 - slot].union(damage);

        // Order the slot stores ahead of the uio post: the FPGA may
        // start scanning the slot the moment the flip lands.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);

        self.post(slot);
        self.next_slot = 1 - slot;
    }

    /// The same with a view painting `band` itself, straight into the slot.
    #[allow(clippy::cast_ptr_alignment, reason = "slots are page-aligned")]
    fn publish_around(&mut self, damage: Damage, band: Damage) {
        let slot = self.next_slot;
        let copy_start = Instant::now();
        // The band's own debts are kept by the view.
        for part in self.stale[slot].union(damage).split(band).1 {
            self.copy_to_slot(slot, part, false);
        }
        self.last_copy = copy_start.elapsed();
        self.stale[slot] = Damage::EMPTY;
        self.stale[1 - slot] = self.stale[1 - slot].union(damage);
        let (page, stride) = (self.maps.ptrs[slot].cast::<u16>(), self.width as usize);
        // SAFETY: the slot holds the whole frame, `width` pixels a row, and
        // is not on screen until `show` posts it.
        unsafe {
            crate::showcase::presenter::paint(0, slot, page, stride, || {
                std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
                self.post(slot);
            });
        }
        self.next_slot = 1 - slot;
    }

    fn finish_cached_transition(&mut self) {
        self.slide.finish();
    }

    fn post(&mut self, slot: usize) {
        self.sequence = self.sequence.wrapping_add(1);
        // Destination is the OUTPUT window the scaler stretches the
        // frame onto (like the stock fbuf's HMIN/HMAX/VMIN/VMAX), not
        // source coordinates: full raster = fullscreen upscale. The
        // scaler filter only helps NON-integer scales; an exact
        // integer ratio wants nearest so every logical pixel stays a
        // crisp NxN block (the DRS motion res is an exact half).
        let scaling = self.width != self.out_width || self.height != self.out_height;
        let integer_scale = self.out_width.is_multiple_of(self.width)
            && self.out_height.is_multiple_of(self.height);
        let filter = scaling && !integer_scale;
        let cmd = SetCommand {
            mode: MODE_ENABLE | MODE_FMT_RGB565 | if filter { MODE_FILTER } else { 0 },
            base: self.slot_phys[slot],
            width: self.width as u16,
            height: self.height as u16,
            destination_left: 0,
            destination_right: (self.out_width - 1) as u16,
            destination_top: 0,
            destination_bottom: (self.out_height - 1) as u16,
            stride: (self.width * 2) as u16,
            sequence: self.sequence,
        };
        let mut words = cmd.words();
        let posted = self.uio.transact(CMD_SET, &mut words);
        self.posts += 1;

        let outcome = posted.map(|()| {
            let mut receipt_words = [0_u16; 11];
            self.uio
                .transact(CMD_RECEIPT, &mut receipt_words)
                .map(|()| parse_receipt(&receipt_words))
        });
        let accepted = matches!(
            &outcome,
            Ok(Ok(Ok(r))) if r.disposition == DISPOSITION_ACCEPTED
        );
        if accepted {
            return;
        }

        self.post_failures += 1;
        // First failure and every 300th (5 s at 60 Hz): enough to
        // diagnose without turning the log into the bottleneck.
        if self.post_failures == 1 || self.post_failures.is_multiple_of(300) {
            match outcome {
                Ok(Ok(Ok(r))) => tracing::warn!(
                    disposition = r.disposition,
                    reason = latch_protocol::reject_reason_name(r.reject_reason),
                    failures = self.post_failures,
                    posts = self.posts,
                    "latch post rejected"
                ),
                Ok(Ok(Err(e))) => tracing::warn!(
                    error = ?e,
                    failures = self.post_failures,
                    "latch receipt unreadable"
                ),
                Ok(Err(e)) | Err(e) => tracing::warn!(
                    error = %e,
                    failures = self.post_failures,
                    "latch post transport error"
                ),
            }
        }
    }

    /// Switch to the geometry the DRS and picture modes select. True
    /// when the size changed.
    fn apply_geometry(&mut self) -> bool {
        let base = match self.res_modes {
            Some((low, high)) => {
                if self.mode.high {
                    high
                } else {
                    low
                }
            }
            None => self.layout,
        };
        let (w, h) = if self.mode.picture {
            picture_geometry(base)
        } else {
            base
        };
        if (w, h) == (self.width, self.height) {
            return false;
        }
        self.width = w;
        self.height = h;
        self.fades.clear();
        // Slot contents are the other geometry's pixels now: both
        // need a full rewrite before their next post.
        let full = Damage {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        };
        self.stale = [full, full];
        true
    }
}

impl Presenter for LatchPresenter {
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn window_scale_factor(&self) -> f32 {
        self.width as f32 / self.layout.0 as f32
    }

    fn last_copy(&self) -> Duration {
        self.last_copy
    }

    fn supports_res_modes(&self) -> bool {
        self.res_modes.is_some()
    }

    fn set_res_mode(&mut self, high: bool) {
        if self.res_modes.is_none() {
            return;
        }
        self.mode.high = high;
        self.apply_geometry();
    }

    fn set_picture_mode(&mut self, on: bool) -> bool {
        self.mode.picture = on;
        self.apply_geometry()
    }

    fn wait_vsync(&mut self) {
        if self.vsync_supported {
            let mut arg: u32 = 0;
            // SAFETY: FBIO_WAITFORVSYNC reads a u32 argument; blocks
            // until the next vertical blank.
            let rc = unsafe { libc::ioctl(self.fb0.as_raw_fd(), FBIO_WAITFORVSYNC, &raw mut arg) };
            if rc == 0 {
                return;
            }
            self.vsync_supported = false;
            tracing::warn!("FBIO_WAITFORVSYNC unsupported; falling back to sleep pacing");
        }
        std::thread::sleep(Duration::from_micros(16_667));
    }

    fn render_and_present(&mut self, renderer: &SoftwareRenderer) -> Duration {
        let start = Instant::now();
        let width = self.width as usize;
        let height = self.height as usize;
        let frame_len = width * height;

        // An interrupted animation may have left either output slot on a
        // partial page. Republish the complete canonical frame, even when
        // Slint itself only dirtied a cursor or a small modal.
        let cancelled = super::transition::take_cancelled();
        if cancelled {
            self.slide.abandon();
            self.fades.clear();
        }
        // A request arrives before destination properties render. Preserve
        // outgoing pixels first, then let Slint build its canonical endpoint.
        self.begin_cached_transition();
        self.fades.before_render(
            &self.frame[..frame_len],
            width,
            height,
            self.slide.is_active(),
        );
        let region = super::transition::render_with_backdrop(
            renderer,
            &mut self.slide,
            &mut self.frame[..frame_len],
            width,
            height,
        );
        self.fades.rendered(&self.frame[..frame_len], &region);
        crate::showcase::presenter::absorb(
            0,
            &self.frame[..frame_len],
            width,
            &super::scanout::drawn(&region),
        );

        let origin = region.bounding_box_origin();
        let size = region.bounding_box_size();
        let slint_damage = Damage {
            x0: origin.x.max(0) as u32,
            y0: origin.y.max(0) as u32,
            x1: origin.x.max(0) as u32 + size.width,
            y1: origin.y.max(0) as u32 + size.height,
        };
        let slint_damage = slint_damage.union(super::transition::bounds(self.fades.step()));
        let (damage, transition_frame, finished) = self
            .compose_cached_transition()
            .map_or((slint_damage, false, false), |(damage, done)| {
                (damage, true, done)
            });
        self.publish(
            if cancelled {
                self.full_damage()
            } else {
                damage
            },
            transition_frame,
        );
        if finished {
            self.finish_cached_transition();
        }

        let busy = start.elapsed();
        self.wait_vsync();
        busy
    }

    fn present_cached_transition(&mut self) -> Option<Duration> {
        if super::transition::take_cancelled() {
            self.slide.abandon();
            self.fades.clear();
            let start = Instant::now();
            self.publish(self.full_damage(), false);
            let busy = start.elapsed();
            self.wait_vsync();
            return Some(busy);
        }
        if !self.slide.is_active() {
            return None;
        }
        let start = Instant::now();
        let (damage, finished) = self.compose_cached_transition()?;
        self.publish(damage, true);
        if finished {
            self.finish_cached_transition();
        }
        let busy = start.elapsed();
        self.wait_vsync();
        Some(busy)
    }

    fn present_showcase(&mut self) -> Option<Duration> {
        use crate::showcase::presenter as showcase;
        if self.slide.is_active() {
            return None;
        }
        let start = Instant::now();
        if showcase::wants_ground(0) {
            let width = self.width as usize;
            let frame = &self.frame[..width * self.height as usize];
            showcase::absorb(0, frame, width, &[]);
        }
        // With the view at rest, the page not on screen takes in what the
        // last frame changed. A new background is most of a refresh to copy,
        // which the first frame of the next step has no time for.
        let behind = showcase::band(0).is_some() && !self.stale[self.next_slot].is_empty();
        if !behind && !showcase::pending(0) {
            return None;
        }
        self.publish(Damage::EMPTY, false);
        let busy = start.elapsed();
        self.wait_vsync();
        Some(busy)
    }

    fn present_cover_fades(&mut self) -> Option<Duration> {
        if !self.fades.is_active() {
            return None;
        }
        let start = Instant::now();
        let damage = super::transition::bounds(self.fades.step());
        self.publish(damage, false);
        let busy = start.elapsed();
        self.wait_vsync();
        Some(busy)
    }
}

impl Drop for LatchPresenter {
    fn drop(&mut self) {
        if self.cached_transitions_available {
            super::transition::set_available(false);
        }
        // All-zero set = route disable (the RTL accepts the disable
        // form only when every field is zero); scanout returns to the
        // stock framebuffer path before Main resumes.
        let mut words = SetCommand {
            mode: 0,
            base: 0,
            width: 0,
            height: 0,
            destination_left: 0,
            destination_right: 0,
            destination_top: 0,
            destination_bottom: 0,
            stride: 0,
            sequence: 0,
        }
        .words();
        if let Err(e) = self.uio.transact(CMD_SET, &mut words) {
            tracing::warn!(error = %e, "latch disable post failed on shutdown");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::scanout::expected_layout;
    use super::{
        destination_raster, dynamic_resolution_pair, picture_geometry, select_geometry,
        ResolutionPolicy,
    };

    #[test]
    fn pixel_repeated_raster_is_accepted_and_empty_or_oversized_is_not() {
        assert!(matches!(destination_raster((1280, 1440)), Ok((1280, 1440))));
        assert!(destination_raster((0, 1440)).is_err());
        assert!(destination_raster((1280, 4097)).is_err());
    }

    #[test]
    fn automatic_render_size_is_not_hdmi_timing() -> Result<(), Box<dyn std::error::Error>> {
        let caps = super::parse_caps(&[4, 0x1ff, 1920, 1080, 3840, 0x2984])
            .map_err(|error| format!("qualified Menu CAPS golden: {error:?}"))?;
        for (output, render) in [
            ((1920, 1080), (960, 540)),
            ((2560, 1440), (1280, 720)),
            ((3840, 2160), (1280, 720)),
        ] {
            assert_eq!(
                select_geometry(&caps, output, ResolutionPolicy::Fixed(render.0, render.1))?,
                render
            );
        }
        assert!(select_geometry(&caps, (1920, 1080), ResolutionPolicy::Fixed(640, 480)).is_err());
        assert!(select_geometry(&caps, (7680, 4320), ResolutionPolicy::Fixed(1280, 720)).is_err());
        Ok(())
    }

    #[test]
    fn namespaced_layout_matches_qualified_kernel_abi() {
        let layout = expected_layout();
        assert_eq!(layout.slots, [[0x2300_0000, 0], [0x2340_0000, 8_294_400]]);
        assert_eq!(layout.map_bytes % 4096, 0);
        assert!(layout.map_bytes >= layout.max_stride_bytes * layout.max_height);
        assert!(layout.slots[0][0] + layout.map_bytes <= layout.slots[1][0]);
    }

    #[test]
    fn enables_motion_pair_when_1080p_settles_at_720p() {
        assert_eq!(
            dynamic_resolution_pair((1280, 720), (1920, 1080)),
            Some(((960, 540), (1280, 720)))
        );
    }

    #[test]
    fn skips_pair_for_small_or_identical_geometry() {
        assert_eq!(dynamic_resolution_pair((1280, 720), (1280, 720)), None);
        assert_eq!(dynamic_resolution_pair((1280, 720), (2560, 1440)), None);
    }

    #[test]
    fn picture_mode_halves_the_selected_geometry() {
        assert_eq!(picture_geometry((960, 540)), (480, 270));
        assert_eq!(picture_geometry((1280, 720)), (640, 360));
        assert_eq!(picture_geometry((1, 1)), (1, 1));
    }
}
