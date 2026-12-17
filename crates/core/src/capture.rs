//! Windows.Graphics.Capture + D3D11 readback + BGRA downscale + WIC JPEG encoding.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HGLOBAL, HMODULE, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, IWICBitmapFrameEncode,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_R4};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::{BOOL, GUID, Interface, PWSTR, w};

use crate::probe;
use crate::types::DisplayInfo;

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const FIRST_FRAME_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct BgraImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>, // tightly packed BGRA (width * height * 4)
}

impl BgraImage {
    fn from_rows(width: u32, height: u32, pitch: usize, data: &[u8]) -> Result<Self, String> {
        let row_bytes = width as usize * 4;
        let total = row_bytes * height as usize;
        let mut pixels = vec![0u8; total];
        if pitch == row_bytes {
            pixels.copy_from_slice(&data[..total]);
        } else {
            for y in 0..height as usize {
                let src = &data[y * pitch..y * pitch + row_bytes];
                let dst = &mut pixels[y * row_bytes..(y + 1) * row_bytes];
                dst.copy_from_slice(src);
            }
        }
        Ok(Self { width, height, pixels })
    }
}

/// Zero-copy fused crop + integer nearest-neighbor downscale in a single pass.
/// Avoids cloning a 15MB 2K/4K raw BGRA buffer before shrinking it.
pub fn crop_and_downscale(
    img: &BgraImage,
    origin: [i32; 2],
    roi: Option<[i32; 4]>,
    max_width: u32,
) -> (BgraImage, [i32; 4]) {
    let (x0, y0, cw, ch) = match roi {
        Some(r) => {
            let x0 = (r[0] - origin[0]).clamp(0, img.width as i32) as u32;
            let y0 = (r[1] - origin[1]).clamp(0, img.height as i32) as u32;
            let x1 = (r[0] + r[2] - origin[0]).clamp(x0 as i32, img.width as i32) as u32;
            let y1 = (r[1] + r[3] - origin[1]).clamp(y0 as i32, img.height as i32) as u32;
            (x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
        }
        None => (0, 0, img.width, img.height),
    };
    let region = [origin[0] + x0 as i32, origin[1] + y0 as i32, cw as i32, ch as i32];

    let (new_w, new_h) = if max_width > 0 && cw > max_width {
        let nw = max_width;
        let nh = ((ch as u64 * nw as u64) / cw as u64).max(1) as u32;
        (nw, nh)
    } else {
        (cw, ch)
    };

    // Fast path: full image, no downscale needed.
    if x0 == 0 && y0 == 0 && new_w == img.width && new_h == img.height {
        return (img.clone(), region);
    }

    let mut out = vec![0u8; (new_w * new_h * 4) as usize];
    let src_stride = img.width as usize;

    // Fast path: ROI crop with 1:1 scale (row memcpy).
    if new_w == cw && new_h == ch {
        let row_bytes = cw as usize * 4;
        for y in 0..ch as usize {
            let src_off = ((y0 as usize + y) * src_stride + x0 as usize) * 4;
            let dst_off = y * row_bytes;
            out[dst_off..dst_off + row_bytes].copy_from_slice(&img.pixels[src_off..src_off + row_bytes]);
        }
        return (
            BgraImage {
                width: new_w,
                height: new_h,
                pixels: out,
            },
            region,
        );
    }

    // Fused crop + downscale with precomputed X lookup table (zero float ops in inner loop).
    let x_lut: Vec<usize> = (0..new_w as usize)
        .map(|x| (x0 as usize + (x * cw as usize) / new_w as usize) * 4)
        .collect();
    let src = &img.pixels;
    let dst_row_bytes = new_w as usize * 4;

    for y in 0..new_h as usize {
        let sy = y0 as usize + (y * ch as usize) / new_h as usize;
        let src_row_off = sy * src_stride * 4;
        let dst_row = &mut out[y * dst_row_bytes..(y + 1) * dst_row_bytes];
        for (x, &sx_off) in x_lut.iter().enumerate() {
            let s = src_row_off + sx_off;
            let d = x * 4;
            dst_row[d] = src[s];
            dst_row[d + 1] = src[s + 1];
            dst_row[d + 2] = src[s + 2];
            dst_row[d + 3] = 0xFF;
        }
    }

    (
        BgraImage {
            width: new_w,
            height: new_h,
            pixels: out,
        },
        region,
    )
}

fn to_bgr24(img: &BgraImage) -> (u32, Vec<u8>) {
    // WIC 24bppBGR requires 4-byte aligned stride.
    let stride = (img.width * 3 + 3) & !3;
    let mut out = vec![0u8; (stride * img.height) as usize];
    for y in 0..img.height {
        let src_row = (y * img.width * 4) as usize;
        let dst_row = (y * stride) as usize;
        for x in 0..img.width as usize {
            let s = src_row + x * 4;
            let d = dst_row + x * 3;
            out[d] = img.pixels[s];
            out[d + 1] = img.pixels[s + 1];
            out[d + 2] = img.pixels[s + 2];
        }
    }
    (stride, out)
}

struct JpegEncoder {
    factory: IWICImagingFactory,
}

impl JpegEncoder {
    fn new() -> Result<Self, String> {
        let factory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("wic factory: {e}"))?;
        Ok(Self { factory })
    }

    fn encode(&self, img: &BgraImage, quality: f32) -> Result<Vec<u8>, String> {
        let q = quality.clamp(0.3, 0.95);
        let (stride, rows) = to_bgr24(img);
        unsafe {
            let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).map_err(|e| format!("wic stream: {e}"))?;
            let encoder = self
                .factory
                .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
                .map_err(|e| format!("wic encoder: {e}"))?;
            encoder
                .Initialize(&stream, WICBitmapEncoderNoCache)
                .map_err(|e| format!("wic init: {e}"))?;

            let mut frame: Option<IWICBitmapFrameEncode> = None;
            let mut props: Option<IPropertyBag2> = None;
            encoder
                .CreateNewFrame(&mut frame, &mut props)
                .map_err(|e| format!("wic frame: {e}"))?;
            let frame = frame.ok_or("wic: no frame")?;

            if let Some(props) = &props {
                let name = w!("ImageQuality");
                let bag = PROPBAG2 {
                    pstrName: PWSTR(name.as_ptr() as *mut u16),
                    ..Default::default()
                };
                let value = VARIANT {
                    Anonymous: VARIANT_0 {
                        Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                            vt: VT_R4,
                            Anonymous: VARIANT_0_0_0 { fltVal: q },
                            ..Default::default()
                        }),
                    },
                };
                props.Write(1, &bag, &value).map_err(|e| format!("wic quality: {e}"))?;
            }

            frame.Initialize(props.as_ref()).map_err(|e| format!("wic frame init: {e}"))?;
            frame.SetSize(img.width, img.height).map_err(|e| format!("wic size: {e}"))?;
            let mut format: GUID = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format).map_err(|e| format!("wic format: {e}"))?;
            frame
                .WritePixels(img.height, stride, &rows)
                .map_err(|e| format!("wic pixels: {e}"))?;
            frame.Commit().map_err(|e| format!("wic frame commit: {e}"))?;
            encoder.Commit().map_err(|e| format!("wic commit: {e}"))?;

            let mut stat = STATSTG::default();
            stream.Stat(&mut stat, STATFLAG_NONAME).map_err(|e| format!("wic stat: {e}"))?;
            let len = usize::try_from(stat.cbSize).map_err(|_| "jpeg too large".to_string())?;
            stream.Seek(0, STREAM_SEEK_SET, None).map_err(|e| format!("wic seek: {e}"))?;
            let mut out = vec![0u8; len];
            let mut read = 0u32;
            stream
                .Read(out.as_mut_ptr().cast(), len as u32, Some(&mut read))
                .ok()
                .map_err(|e| format!("wic read: {e}"))?;
            out.truncate(read as usize);
            Ok(out)
        }
    }
}

struct CachedStaging {
    width: u32,
    height: u32,
    format: u32,
    texture: ID3D11Texture2D,
}

struct D3d {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
    staging_cache: std::cell::RefCell<Option<CachedStaging>>,
}

impl D3d {
    fn new() -> Result<Self, String> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| format!("d3d11 create: {e}"))?;
        let device = device.ok_or("d3d11: no device")?;
        let context = context.ok_or("d3d11: no context")?;
        let guard: ID3D11Multithread = context.cast().map_err(|e| format!("d3d11 multithread: {e}"))?;
        unsafe {
            let _ = guard.SetMultithreadProtected(true);
        }
        let dxgi: IDXGIDevice = device.cast().map_err(|e| format!("dxgi cast: {e}"))?;
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|i| i.cast())
            .map_err(|e| format!("winrt d3d: {e}"))?;
        Ok(Self {
            device,
            context,
            winrt,
            staging_cache: std::cell::RefCell::new(None),
        })
    }

    fn read_texture(&self, texture: &ID3D11Texture2D, size: SizeInt32) -> Result<BgraImage, String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            texture.GetDesc(&mut desc);
            let mut cache = self.staging_cache.borrow_mut();
            let need_new = match cache.as_ref() {
                Some(c) => c.width != desc.Width || c.height != desc.Height || c.format != desc.Format.0 as u32,
                None => true,
            };
            if need_new {
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                desc.MiscFlags = 0;
                let mut created: Option<ID3D11Texture2D> = None;
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut created))
                    .map_err(|e| format!("staging texture: {e}"))?;
                let tex = created.ok_or("d3d11: no staging texture")?;
                *cache = Some(CachedStaging {
                    width: desc.Width,
                    height: desc.Height,
                    format: desc.Format.0 as u32,
                    texture: tex,
                });
            }
            let staging = &cache.as_ref().unwrap().texture;
            self.context.CopyResource(staging, texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("map texture: {e}"))?;

            let w = (size.Width.max(1) as u32).min(desc.Width);
            let h = (size.Height.max(1) as u32).min(desc.Height);
            let pitch = mapped.RowPitch as usize;
            let row = w as usize * 4;
            let res = if mapped.pData.is_null() || h == 0 || row == 0 || pitch < row {
                Err("d3d11: invalid mapped texture".into())
            } else {
                let len = pitch * (h as usize - 1) + row;
                let bytes = std::slice::from_raw_parts(mapped.pData as *const u8, len);
                BgraImage::from_rows(w, h, pitch, bytes)
            };
            self.context.Unmap(staging, 0);
            res
        }
    }
}

struct CaptureStream {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    last: Option<BgraImage>,
    generation: u64,
}

impl CaptureStream {
    fn open(d3d: &D3d, item: GraphicsCaptureItem) -> Result<Self, String> {
        let size = item.Size().map_err(|e| format!("wgc item size: {e}"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&d3d.winrt, PIXEL_FORMAT, 2, size)
            .map_err(|e| format!("wgc pool: {e}"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|e| format!("wgc session: {e}"))?;
        session.StartCapture().map_err(|e| format!("wgc start: {e}"))?;
        Ok(Self {
            pool,
            session,
            size,
            last: None,
            generation: 0,
        })
    }

    fn latest(&mut self, d3d: &D3d) -> Result<(&BgraImage, u64, bool), String> {
        let deadline = Instant::now()
            + if self.last.is_none() {
                FIRST_FRAME_WAIT
            } else {
                Duration::ZERO
            };
        let mut changed = false;

        loop {
            let mut newest = None;
            while let Ok(f) = self.pool.TryGetNextFrame() {
                if let Some(old) = newest.replace(f) {
                    let _ = old.Close();
                }
            }
            if let Some(f) = newest {
                let content = f.ContentSize().map_err(|e| format!("wgc content size: {e}"))?;
                if content.Width > 0 && content.Height > 0 {
                    let surface = f.Surface().map_err(|e| format!("wgc surface: {e}"))?;
                    let access: IDirect3DDxgiInterfaceAccess =
                        surface.cast().map_err(|e| format!("wgc dxgi access: {e}"))?;
                    let texture: ID3D11Texture2D =
                        unsafe { access.GetInterface() }.map_err(|e| format!("wgc texture: {e}"))?;
                    let img = d3d.read_texture(&texture, content);
                    let _ = f.Close();
                    if content.Width != self.size.Width || content.Height != self.size.Height {
                        self.pool
                            .Recreate(&d3d.winrt, PIXEL_FORMAT, 2, content)
                            .map_err(|e| format!("wgc recreate: {e}"))?;
                        self.size = content;
                    }
                    self.last = Some(img?);
                    self.generation += 1;
                    changed = true;
                } else {
                    let _ = f.Close();
                }
            }
            if self.last.is_some() || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let img = self
            .last
            .as_ref()
            .ok_or_else(|| "capture: Windows.Graphics.Capture produced no frame".to_string())?;
        Ok((img, self.generation, changed))
    }
    /// Non-blocking check: returns true if Windows queued a new frame since last read.
    fn has_pending_frame(&mut self, d3d: &D3d) -> bool {
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            if let Some(old) = newest.replace(f) {
                let _ = old.Close();
            }
        }
        if let Some(f) = newest {
            if let Ok(content) = f.ContentSize() {
                if content.Width > 0 && content.Height > 0 {
                    if let Ok(surface) = f.Surface() {
                        if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                            if let Ok(texture) = unsafe { access.GetInterface::<ID3D11Texture2D>() } {
                                if let Ok(img) = d3d.read_texture(&texture, content) {
                                    let _ = f.Close();
                                    if content.Width != self.size.Width || content.Height != self.size.Height {
                                        let _ = self.pool.Recreate(&d3d.winrt, PIXEL_FORMAT, 2, content);
                                        self.size = content;
                                    }
                                    self.last = Some(img);
                                    self.generation += 1;
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
            let _ = f.Close();
        }
        false
    }
}

impl Drop for CaptureStream {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[derive(Clone, Copy)]
struct MonitorRecord {
    handle: HMONITOR,
    info: DisplayInfo,
}

unsafe extern "system" fn collect_monitor(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
    let out = unsafe { &mut *(lparam.0 as *mut Vec<(HMONITOR, bool, RECT)>) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
        out.push((m, info.dwFlags & MONITORINFOF_PRIMARY != 0, info.rcMonitor));
    }
    BOOL(1)
}

fn enumerate_monitors() -> Vec<MonitorRecord> {
    let mut found: Vec<(HMONITOR, bool, RECT)> = Vec::new();
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&mut found as *mut _ as isize),
        )
    };
    found.sort_by_key(|(_, primary, r)| (!primary, r.left, r.top));
    found
        .into_iter()
        .enumerate()
        .map(|(idx, (handle, primary, r))| MonitorRecord {
            handle,
            info: DisplayInfo {
                id: idx as u32 + 1,
                left: r.left,
                top: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
                primary,
            },
        })
        .collect()
}

pub struct ScreenCapturer {
    d3d: D3d,
    jpeg: JpegEncoder,
    monitors: Vec<MonitorRecord>,
    /// Open capture streams keyed by `-(display_id)` for monitors, or `hwnd` for windows.
    streams: HashMap<isize, CaptureStream>,
}

impl ScreenCapturer {
    pub fn new() -> Result<Self, String> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err("Windows.Graphics.Capture is not supported on this OS".into());
        }
        let monitors = enumerate_monitors();
        if monitors.is_empty() {
            return Err("no display monitor found".into());
        }
        Ok(Self {
            d3d: D3d::new()?,
            jpeg: JpegEncoder::new()?,
            monitors,
            streams: HashMap::new(),
        })
    }

    fn interop() -> Result<IGraphicsCaptureItemInterop, String> {
        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("wgc interop: {e}"))
    }

    pub fn displays(&mut self) -> Vec<DisplayInfo> {
        let fresh = enumerate_monitors();
        if !fresh.is_empty() {
            self.monitors = fresh;
        }
        self.monitors.iter().map(|m| m.info.clone()).collect()
    }

    pub fn encode_jpeg(&self, img: &BgraImage, quality: f32) -> Result<Vec<u8>, String> {
        self.jpeg.encode(img, quality)
    }

    /// Close all open Windows.Graphics.Capture sessions immediately so Windows removes
    /// the yellow capture border while idle.
    pub fn close_all(&mut self) {
        self.streams.clear();
    }

    pub fn has_active_streams(&self) -> bool {
        !self.streams.is_empty()
    }

    /// Event-driven smart settle: waits up to `max_wait_ms` until the active stream receives a
    /// fresh WGC frame (returns `true` immediately when screen changes, eliminating blind sleeps).
    pub fn wait_for_change(&mut self, stream_key: isize, max_wait_ms: u64) -> bool {
        let Some(stream) = self.streams.get_mut(&stream_key) else {
            std::thread::sleep(Duration::from_millis(max_wait_ms.min(200)));
            return false;
        };
        let deadline = Instant::now() + Duration::from_millis(max_wait_ms);
        while Instant::now() < deadline {
            if stream.has_pending_frame(&self.d3d) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    /// Capture a full monitor (`display` is 1-based), fused crop + downscale.
    /// Returns `(bgra, region, frame_id, changed, stream_key, capture_ms, scale_ms)`.
    pub fn capture_monitor_bgra(
        &mut self,
        display: u32,
        roi: Option<[i32; 4]>,
        max_width: u32,
    ) -> Result<(BgraImage, [i32; 4], u64, bool, isize, u64, u64), String> {
        let t_cap = Instant::now();
        let fresh = enumerate_monitors();
        if !fresh.is_empty() {
            self.monitors = fresh;
        }
        let idx = display.saturating_sub(1) as usize;
        let m = *self
            .monitors
            .get(idx)
            .ok_or_else(|| format!("unknown display {display}"))?;
        let key = -(display as isize);
        if !self.streams.contains_key(&key) {
            let item: GraphicsCaptureItem =
                unsafe { Self::interop()?.CreateForMonitor(m.handle) }.map_err(|e| format!("monitor item: {e}"))?;
            self.streams.insert(key, CaptureStream::open(&self.d3d, item)?);
        }
        let (raw, gen_id, changed) = self.streams.get_mut(&key).unwrap().latest(&self.d3d)?;
        let capture_ms = t_cap.elapsed().as_millis() as u64;

        let t_scale = Instant::now();
        let (scaled, region) = crop_and_downscale(raw, [m.info.left, m.info.top], roi, max_width);
        let scale_ms = t_scale.elapsed().as_millis() as u64;
        Ok((scaled, region, gen_id, changed, key, capture_ms, scale_ms))
    }

    /// Capture a single top-level window by HWND, fused crop + downscale.
    pub fn capture_window_bgra(
        &mut self,
        hwnd_raw: isize,
        rect: [i32; 4],
        roi: Option<[i32; 4]>,
        max_width: u32,
    ) -> Result<(BgraImage, [i32; 4], u64, bool, isize, u64, u64), String> {
        let t_cap = Instant::now();
        if !self.streams.contains_key(&hwnd_raw) {
            let item: GraphicsCaptureItem = unsafe { Self::interop()?.CreateForWindow(probe::hwnd(hwnd_raw)) }
                .map_err(|e| format!("window item: {e}"))?;
            self.streams.insert(hwnd_raw, CaptureStream::open(&self.d3d, item)?);
        }
        let (raw, gen_id, changed) = self.streams.get_mut(&hwnd_raw).unwrap().latest(&self.d3d)?;
        let capture_ms = t_cap.elapsed().as_millis() as u64;

        let t_scale = Instant::now();
        let (scaled, region) = crop_and_downscale(raw, [rect[0], rect[1]], roi, max_width);
        let scale_ms = t_scale.elapsed().as_millis() as u64;
        Ok((scaled, region, gen_id, changed, hwnd_raw, capture_ms, scale_ms))
    }
}
