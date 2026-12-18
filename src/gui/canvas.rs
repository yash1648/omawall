//! CPU ARGB8888 canvas and double-buffered Wayland SHM pool.

use super::font::{GLYPH_W, glyph};
#[cfg(target_os = "linux")]
use anyhow::{Context, Result, ensure};
#[cfg(target_os = "linux")]
use std::{
    ffi::CString,
    os::fd::{AsFd, FromRawFd, OwnedFd},
    ptr::NonNull,
};
#[cfg(target_os = "linux")]
use wayland_client::{
    QueueHandle,
    protocol::{wl_buffer::WlBuffer, wl_shm, wl_shm_pool::WlShmPool},
};

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
}

pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self {
            width: w,
            height: h,
            pixels: vec![0; (w as usize) * (h as usize)],
        }
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.width != w || self.height != h {
            self.width = w;
            self.height = h;
            self.pixels.resize((w as usize) * (h as usize), 0);
        }
    }

    pub fn clear(&mut self, color: u32) {
        self.pixels.fill(color);
    }

    pub fn fill_rect(&mut self, r: Rect, color: u32) {
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(self.width);
        let y1 = (r.y + r.h).min(self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let w = self.width as usize;
        for y in y0..y1 {
            let row = (y as usize) * w;
            self.pixels[row + x0 as usize..row + x1 as usize].fill(color);
        }
    }

    pub fn fill_gradient_v(&mut self, r: Rect, top: u32, bot: u32) {
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(self.width);
        let y1 = (r.y + r.h).min(self.height);
        if x0 >= x1 || y0 >= y1 || r.h <= 0 {
            return;
        }
        let w = self.width as usize;
        for y in y0..y1 {
            let t = ((y - r.y) * 255) / r.h.max(1);
            let c = blend(top, bot, t as u32);
            let row = (y as usize) * w;
            self.pixels[row + x0 as usize..row + x1 as usize].fill(c);
        }
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, r: i32, color: u32) {
        let x0 = (cx - r - 1).max(0);
        let y0 = (cy - r - 1).max(0);
        let x1 = (cx + r + 2).min(self.width);
        let y1 = (cy + r + 2).min(self.height);
        let rf = r as f32;
        let w = self.width as usize;
        for y in y0..y1 {
            let dy = (y - cy) as f32;
            let row = (y as usize) * w;
            for x in x0..x1 {
                let dx = (x - cx) as f32;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (rf + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (cov * 255.0) as u32;
                    let idx = row + x as usize;
                    self.pixels[idx] = blend(self.pixels[idx], color, a);
                }
            }
        }
    }

    pub fn fill_rounded_rect(&mut self, r: Rect, radius: i32, color: u32) {
        let rad = radius.clamp(0, r.w.min(r.h) / 2);
        if rad == 0 {
            self.fill_rect(r, color);
            return;
        }
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(self.width);
        let y1 = (r.y + r.h).min(self.height);
        let rf = rad as f32;
        let src_a = (color >> 24) & 0xff;
        let w = self.width as usize;
        for y in y0..y1 {
            let dy = if y < r.y + rad {
                (r.y + rad - y) as f32
            } else if y >= r.y + r.h - rad {
                (y - (r.y + r.h - rad - 1)) as f32
            } else {
                0.0
            };
            let row = (y as usize) * w;
            if dy == 0.0 && src_a == 255 {
                self.pixels[row + x0 as usize..row + x1 as usize].fill(color);
            } else {
                for x in x0..x1 {
                    let dx = if x < r.x + rad {
                        (r.x + rad - x) as f32
                    } else if x >= r.x + r.w - rad {
                        (x - (r.x + r.w - rad - 1)) as f32
                    } else {
                        0.0
                    };
                    let cov = if dx == 0.0 && dy == 0.0 {
                        1.0
                    } else {
                        let dist = (dx * dx + dy * dy).sqrt();
                        (rf + 0.5 - dist).clamp(0.0, 1.0)
                    };
                    if cov > 0.0 {
                        let a = ((cov * (src_a as f32)) as u32).min(255);
                        let idx = row + x as usize;
                        self.pixels[idx] = if a == 255 {
                            color
                        } else {
                            blend(self.pixels[idx], color, a)
                        };
                    }
                }
            }
        }
    }

    pub fn stroke_rounded_rect(&mut self, r: Rect, radius: i32, color: u32) {
        let rad = radius.clamp(0, r.w.min(r.h) / 2);
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(self.width);
        let y1 = (r.y + r.h).min(self.height);
        let rf = rad as f32;
        let w = self.width as usize;
        for y in y0..y1 {
            let dy = if y < r.y + rad {
                (r.y + rad - y) as f32
            } else if y >= r.y + r.h - rad {
                (y - (r.y + r.h - rad - 1)) as f32
            } else {
                0.0
            };
            let on_edge_y = y == r.y || y == r.y + r.h - 1;
            let row = (y as usize) * w;
            for x in x0..x1 {
                let dx = if x < r.x + rad {
                    (r.x + rad - x) as f32
                } else if x >= r.x + r.w - rad {
                    (x - (r.x + r.w - rad - 1)) as f32
                } else {
                    0.0
                };
                if dx == 0.0 && dy == 0.0 {
                    if on_edge_y || x == r.x || x == r.x + r.w - 1 {
                        self.pixels[row + x as usize] = color;
                    }
                } else {
                    let dist = (dx * dx + dy * dy).sqrt();
                    let cov = (1.0 - (dist - (rf - 0.5)).abs()).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let idx = row + x as usize;
                        self.pixels[idx] = blend(self.pixels[idx], color, (cov * 255.0) as u32);
                    }
                }
            }
        }
    }

    pub fn blit_argb_rounded(
        &mut self,
        dst: Rect,
        src_w: i32,
        src_h: i32,
        src: &[u32],
        radius: i32,
        inset_outline: u32,
    ) {
        if src_w <= 0 || src_h <= 0 || src.len() < (src_w as usize) * (src_h as usize) {
            return;
        }
        let copy_w = dst.w.min(src_w);
        let copy_h = dst.h.min(src_h);
        let rad = radius.clamp(0, copy_w.min(copy_h) / 2);
        let rf = rad as f32;
        let out_a = (inset_outline >> 24) & 0xff;
        for sy in 0..copy_h {
            let dy = dst.y + sy;
            if dy < 0 || dy >= self.height {
                continue;
            }
            let cdy = if sy < rad {
                (rad - sy) as f32
            } else if sy >= copy_h - rad {
                (sy - (copy_h - rad - 1)) as f32
            } else {
                0.0
            };
            let on_edge_y = sy == 0 || sy == copy_h - 1;
            let dst_row = (dy as usize) * (self.width as usize);
            let src_row = (sy as usize) * (src_w as usize);
            for sx in 0..copy_w {
                let dx = dst.x + sx;
                if dx < 0 || dx >= self.width {
                    continue;
                }
                let cdx = if sx < rad {
                    (rad - sx) as f32
                } else if sx >= copy_w - rad {
                    (sx - (copy_w - rad - 1)) as f32
                } else {
                    0.0
                };
                let mut px = src[src_row + sx as usize];
                if out_a > 0
                    && (on_edge_y || sx == 0 || sx == copy_w - 1)
                    && cdx == 0.0
                    && cdy == 0.0
                {
                    px = blend(px, inset_outline, out_a);
                }
                let cov = if cdx == 0.0 && cdy == 0.0 {
                    1.0
                } else {
                    let dist = (cdx * cdx + cdy * cdy).sqrt();
                    if out_a > 0 && (dist - (rf - 0.5)).abs() < 0.8 {
                        px = blend(px, inset_outline, out_a);
                    }
                    (rf + 0.5 - dist).clamp(0.0, 1.0)
                };
                if cov > 0.0 {
                    let idx = dst_row + dx as usize;
                    self.pixels[idx] = if cov >= 0.999 {
                        px
                    } else {
                        blend(self.pixels[idx], px, (cov * 255.0) as u32)
                    };
                }
            }
        }
    }

    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, color: u32, scale: i32) {
        self.draw_text_clipped(x, y, self.width - x, text, color, scale);
    }

    pub fn draw_text_clipped(
        &mut self,
        x: i32,
        y: i32,
        max_w: i32,
        text: &str,
        color: u32,
        scale: i32,
    ) {
        let s = scale.max(1);
        let adv = GLYPH_W * s;
        if max_w < adv {
            return;
        }
        let mut cx = x;
        let max_x = x + max_w;
        let w = self.width;
        let h = self.height;
        for ch in text.chars() {
            if cx + adv > max_x {
                break;
            }
            let bits = glyph(ch);
            for (row_idx, &row_bits) in bits.iter().enumerate() {
                if row_bits == 0 {
                    continue;
                }
                for col_idx in 0..8 {
                    if (row_bits & (0x80 >> col_idx)) != 0 {
                        let px = cx + col_idx * s;
                        let py = y + (row_idx as i32) * s;
                        for sy in 0..s {
                            let yy = py + sy;
                            if yy < 0 || yy >= h {
                                continue;
                            }
                            let base = (yy as usize) * (w as usize);
                            for sx in 0..s {
                                let xx = px + sx;
                                if xx >= 0 && xx < w {
                                    self.pixels[base + xx as usize] = color;
                                }
                            }
                        }
                    }
                }
            }
            cx += adv;
        }
    }
}

#[cfg(target_os = "linux")]
pub struct ShmSlot {
    pub buffer: WlBuffer,
    pub busy: bool,
    offset: usize,
}

#[cfg(target_os = "linux")]
pub struct ShmBuffers {
    _fd: OwnedFd,
    ptr: NonNull<u8>,
    len: usize,
    pool: WlShmPool,
    pub slots: [ShmSlot; 2],
    pub width: i32,
    pub height: i32,
}

#[cfg(target_os = "linux")]
impl ShmBuffers {
    pub fn create<D>(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<D>,
        width: i32,
        height: i32,
    ) -> Result<Self>
    where
        D: wayland_client::Dispatch<WlShmPool, ()>
            + wayland_client::Dispatch<WlBuffer, usize>
            + 'static,
    {
        let w = width.max(1);
        let h = height.max(1);
        let stride = w * 4;
        let frame_bytes = (stride as usize) * (h as usize);
        let total = frame_bytes * 2;
        let name = CString::new("omawall-gui").unwrap();
        // SAFETY: valid C string and MFD_CLOEXEC flag.
        let raw_fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
        ensure!(raw_fd >= 0, "memfd_create failed");
        // SAFETY: raw_fd is a newly created valid fd owned here.
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        // SAFETY: fd is a valid memfd; total fits in off_t.
        ensure!(
            unsafe { libc::ftruncate(raw_fd, total as libc::off_t) } == 0,
            "ftruncate failed"
        );
        // SAFETY: mapping `total` bytes of our own memfd with PROT_READ|PROT_WRITE.
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                total,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                raw_fd,
                0,
            )
        };
        ensure!(mapped != libc::MAP_FAILED, "mmap failed");
        let ptr = NonNull::new(mapped.cast::<u8>()).context("null mmap")?;
        let pool = shm.create_pool(fd.as_fd(), total as i32, qh, ());
        let b0 = pool.create_buffer(0, w, h, stride, wl_shm::Format::Argb8888, qh, 0);
        let b1 = pool.create_buffer(
            frame_bytes as i32,
            w,
            h,
            stride,
            wl_shm::Format::Argb8888,
            qh,
            1,
        );
        Ok(Self {
            _fd: fd,
            ptr,
            len: total,
            pool,
            slots: [
                ShmSlot {
                    buffer: b0,
                    busy: false,
                    offset: 0,
                },
                ShmSlot {
                    buffer: b1,
                    busy: false,
                    offset: frame_bytes,
                },
            ],
            width: w,
            height: h,
        })
    }

    pub fn write_and_pick(&mut self, canvas: &Canvas) -> Option<&WlBuffer> {
        let idx = self.slots.iter().position(|s| !s.busy)?;
        let slot = &mut self.slots[idx];
        let bytes = canvas.pixels.len() * 4;
        if slot.offset + bytes > self.len {
            return None;
        }
        // SAFETY: ptr is valid for `self.len` bytes; src and dst do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(
                canvas.pixels.as_ptr().cast::<u8>(),
                self.ptr.as_ptr().add(slot.offset),
                bytes,
            );
        }
        slot.busy = true;
        Some(&slot.buffer)
    }
}

#[cfg(target_os = "linux")]
impl Drop for ShmBuffers {
    fn drop(&mut self) {
        for slot in &self.slots {
            slot.buffer.destroy();
        }
        self.pool.destroy();
        // SAFETY: ptr and len match the mmap call in ShmBuffers::create.
        unsafe {
            libc::munmap(self.ptr.as_ptr().cast(), self.len);
        }
    }
}

#[inline]
fn blend(bg: u32, fg: u32, a: u32) -> u32 {
    if a == 0 {
        return bg;
    }
    if a >= 255 {
        return fg | 0xff00_0000;
    }
    let inv = 255 - a;
    let r = ((((bg >> 16) & 0xff) * inv) + (((fg >> 16) & 0xff) * a)) / 255;
    let g = ((((bg >> 8) & 0xff) * inv) + (((fg >> 8) & 0xff) * a)) / 255;
    let b = (((bg & 0xff) * inv) + ((fg & 0xff) * a)) / 255;
    0xff00_0000 | (r << 16) | (g << 8) | b
}
