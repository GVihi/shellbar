//! Direct2D + DirectWrite + WIC plumbing.
//!
//! `Gfx` owns the factories, the window render target and the fonts. Drawing happens through a
//! `Canvas`, a short-lived view handed to a closure between BeginDraw and EndDraw, with small
//! helpers (filled/stroked shapes, glow, text, icons) so `render.rs` reads like a scene
//! description instead of API calls.
//!
//! The render target uses 96 DPI, so one Direct2D unit is exactly one physical pixel and all
//! layout code can think in pixels. DPI scaling is done by multiplying sizes with `scale`.
//!
//! Direct2D picks GPU rendering when it can and falls back to a software rasteriser on its own
//! (which is what you will get in most VMs). For a 44px bar both are fast enough.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::core::{w, IUnknown, Result, BOOL, PCWSTR};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::HICON;

use crate::geom::Rect;
use crate::palette;

/// Every text style the bar uses. Rebuilt when the DPI changes.
pub struct Fonts {
    pub title: IDWriteTextFormat,
    pub tag: IDWriteTextFormat,
    pub tag_center: IDWriteTextFormat,
    pub value: IDWriteTextFormat,
    pub time: IDWriteTextFormat,
    pub logo: IDWriteTextFormat,
}

/// Device-dependent resources: they die with the render target and are rebuilt together.
struct Target {
    rt: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
    edge: ID2D1LinearGradientBrush,
    scan: ID2D1LinearGradientBrush,
}

struct IconEntry {
    icon: isize,
    bitmap: Option<ID2D1Bitmap>,
}

/// How many app icons may be fetched from the shell in one frame. Fetching can take a few
/// milliseconds each, so a long list fills in over a handful of frames instead of freezing one.
const APP_ICON_LOADS_PER_FRAME: u32 = 3;

pub struct Gfx {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    mono: PCWSTR,
    target: Option<Target>,
    fonts: Fonts,
    /// Icon bitmaps keyed by window handle; re-made when the window's HICON changes.
    icons: RefCell<HashMap<isize, IconEntry>>,
    /// App icons (start menu) keyed by app id. `None` means "asked, the app has no icon", so we
    /// don't ask again. Device-dependent, so it is emptied together with the render target.
    app_icons: RefCell<HashMap<String, Option<ID2D1Bitmap>>>,
    /// App icon loads still allowed in the current frame.
    app_icon_budget: Cell<u32>,
    /// Set when the last frame skipped an icon because the budget ran out: draw again soon.
    app_icons_pending: Cell<bool>,
}

impl Gfx {
    pub fn new(dpi: u32) -> Result<Gfx> {
        unsafe {
            // WIC is COM. S_FALSE ("already initialised") is fine, so the result is ignored.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(
                &CLSID_WICImagingFactory,
                None::<&IUnknown>,
                CLSCTX_INPROC_SERVER,
            )?;

            let mono = if has_family(&dwrite, w!("Cascadia Mono")) {
                w!("Cascadia Mono")
            } else {
                w!("Consolas")
            };
            let fonts = build_fonts(&dwrite, mono, dpi as f32 / 96.0)?;

            Ok(Gfx {
                d2d,
                dwrite,
                wic,
                mono,
                target: None,
                fonts,
                icons: RefCell::new(HashMap::new()),
                app_icons: RefCell::new(HashMap::new()),
                app_icon_budget: Cell::new(APP_ICON_LOADS_PER_FRAME),
                app_icons_pending: Cell::new(false),
            })
        }
    }

    /// True if the last frame left some app icons unloaded (see `APP_ICON_LOADS_PER_FRAME`). The
    /// caller should keep its frame timer running so the next frame loads more.
    pub fn app_icons_pending(&self) -> bool {
        self.app_icons_pending.get()
    }

    pub fn set_dpi(&mut self, dpi: u32) -> Result<()> {
        self.fonts = unsafe { build_fonts(&self.dwrite, self.mono, dpi as f32 / 96.0)? };
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(target) = &self.target {
            let size = D2D_SIZE_U {
                width: width.max(1),
                height: height.max(1),
            };
            if unsafe { target.rt.Resize(&size) }.is_err() {
                self.target = None;
            }
        }
    }

    /// Forget cached icons of windows that no longer have a button.
    pub fn prune_icons(&mut self, live: &[isize]) {
        self.icons.get_mut().retain(|key, _| live.contains(key));
    }

    /// Draw one frame. `master` is a global opacity (used for the fade-in), `scale` the DPI factor.
    pub unsafe fn frame(
        &mut self,
        hwnd: HWND,
        width: u32,
        height: u32,
        master: f32,
        scale: f32,
        draw: impl FnOnce(&Canvas<'_>),
    ) -> Result<()> {
        if self.target.is_none() {
            self.target = Some(self.create_target(hwnd, width, height)?);
            self.icons.get_mut().clear();
            self.app_icons.get_mut().clear();
        }
        let Some(target) = self.target.as_ref() else {
            return Ok(());
        };

        self.app_icon_budget.set(APP_ICON_LOADS_PER_FRAME);
        self.app_icons_pending.set(false);

        let canvas = Canvas {
            rt: &target.rt,
            brush: &target.brush,
            edge_brush: &target.edge,
            scan_brush: &target.scan,
            d2d: &self.d2d,
            wic: &self.wic,
            icons: &self.icons,
            app_icons: &self.app_icons,
            app_icon_budget: &self.app_icon_budget,
            app_icons_pending: &self.app_icons_pending,
            fonts: &self.fonts,
            master,
            scale,
        };
        target.rt.BeginDraw();
        draw(&canvas);
        let result = target.rt.EndDraw(None, None);

        // The GPU device can vanish (driver reset, remote session switch...). Rebuild next frame.
        if let Err(error) = &result {
            if error.code() == D2DERR_RECREATE_TARGET {
                self.target = None;
                return Ok(());
            }
        }
        result
    }

    unsafe fn create_target(&self, hwnd: HWND, width: u32, height: u32) -> Result<Target> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_UNKNOWN,
                alphaMode: D2D1_ALPHA_MODE_UNKNOWN,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: width.max(1),
                height: height.max(1),
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = self.d2d.CreateHwndRenderTarget(&props, &hwnd_props)?;
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

        let brush = rt.CreateSolidColorBrush(&palette::CYAN, None)?;
        let edge = gradient(
            &rt,
            &[
                stop(0.0, palette::MAGENTA),
                stop(0.4, palette::CYAN),
                stop(0.75, palette::CYAN),
                stop(1.0, palette::MAGENTA),
            ],
        )?;
        let flare = palette::mix(palette::CYAN, palette::TEXT, 0.7);
        let scan = gradient(
            &rt,
            &[
                stop(0.0, palette::with_alpha(palette::CYAN, 0.0)),
                stop(0.5, flare),
                stop(1.0, palette::with_alpha(palette::CYAN, 0.0)),
            ],
        )?;

        Ok(Target {
            rt,
            brush,
            edge,
            scan,
        })
    }
}

fn stop(position: f32, color: D2D1_COLOR_F) -> D2D1_GRADIENT_STOP {
    D2D1_GRADIENT_STOP { position, color }
}

/// A horizontal linear gradient; the endpoints are moved per draw call by the `Canvas`.
unsafe fn gradient(
    rt: &ID2D1HwndRenderTarget,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<ID2D1LinearGradientBrush> {
    let collection =
        rt.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2::new(0.0, 0.0),
        endPoint: Vector2::new(1.0, 0.0),
    };
    rt.CreateLinearGradientBrush(&props, None, &collection)
}

unsafe fn has_family(dwrite: &IDWriteFactory, name: PCWSTR) -> bool {
    let mut collection: Option<IDWriteFontCollection> = None;
    if dwrite
        .GetSystemFontCollection(&mut collection, false)
        .is_err()
    {
        return false;
    }
    let Some(collection) = collection else {
        return false;
    };
    let mut index = 0u32;
    let mut exists = BOOL(0);
    collection
        .FindFamilyName(name, &mut index, &mut exists)
        .is_ok()
        && exists.as_bool()
}

unsafe fn make_format(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    size: f32,
    weight: i32,
    align: DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat> {
    let format = dwrite.CreateTextFormat(
        family,
        None::<&IDWriteFontCollection>,
        DWRITE_FONT_WEIGHT(weight),
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!("en-us"),
    )?;
    format.SetTextAlignment(align)?;
    format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;

    // Text that doesn't fit is cut with an ellipsis instead of overflowing the button.
    let ellipsis = dwrite.CreateEllipsisTrimmingSign(&format)?;
    let trimming = DWRITE_TRIMMING {
        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        delimiter: 0,
        delimiterCount: 0,
    };
    format.SetTrimming(&trimming, &ellipsis)?;
    Ok(format)
}

unsafe fn build_fonts(dwrite: &IDWriteFactory, mono: PCWSTR, s: f32) -> Result<Fonts> {
    let ui = w!("Segoe UI");
    Ok(Fonts {
        title: make_format(dwrite, ui, 12.5 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        tag: make_format(dwrite, mono, 9.5 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING)?,
        tag_center: make_format(dwrite, mono, 9.5 * s, 600, DWRITE_TEXT_ALIGNMENT_CENTER)?,
        value: make_format(dwrite, mono, 13.0 * s, 700, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
        time: make_format(dwrite, mono, 16.5 * s, 700, DWRITE_TEXT_ALIGNMENT_CENTER)?,
        logo: make_format(dwrite, mono, 15.0 * s, 700, DWRITE_TEXT_ALIGNMENT_CENTER)?,
    })
}

// ---------------------------------------------------------------------------------------------
// Canvas
// ---------------------------------------------------------------------------------------------

pub struct Canvas<'a> {
    rt: &'a ID2D1HwndRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    edge_brush: &'a ID2D1LinearGradientBrush,
    scan_brush: &'a ID2D1LinearGradientBrush,
    d2d: &'a ID2D1Factory,
    wic: &'a IWICImagingFactory,
    icons: &'a RefCell<HashMap<isize, IconEntry>>,
    app_icons: &'a RefCell<HashMap<String, Option<ID2D1Bitmap>>>,
    app_icon_budget: &'a Cell<u32>,
    app_icons_pending: &'a Cell<bool>,
    pub fonts: &'a Fonts,
    /// Global opacity multiplier applied to everything drawn.
    master: f32,
    /// DPI scale factor (1.0 at 96 DPI).
    pub scale: f32,
}

impl Canvas<'_> {
    pub unsafe fn clear(&self, color: D2D1_COLOR_F) {
        self.rt.Clear(Some(&color as *const D2D1_COLOR_F));
    }

    /// The shared solid brush, set to `color` at `opacity`. Use it immediately.
    unsafe fn solid(&self, color: D2D1_COLOR_F, opacity: f32) -> &ID2D1SolidColorBrush {
        let c = D2D1_COLOR_F {
            a: color.a * opacity.clamp(0.0, 1.0) * self.master,
            ..color
        };
        self.brush.SetColor(&c);
        self.brush
    }

    pub unsafe fn fill_rect(&self, r: Rect, color: D2D1_COLOR_F, opacity: f32) {
        self.rt.FillRectangle(&r.d2d(), self.solid(color, opacity));
    }

    #[allow(clippy::too_many_arguments)]
    pub unsafe fn line(
        &self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        color: D2D1_COLOR_F,
        opacity: f32,
    ) {
        self.rt.DrawLine(
            Vector2::new(x1, y1),
            Vector2::new(x2, y2),
            self.solid(color, opacity),
            width,
            None::<&ID2D1StrokeStyle>,
        );
    }

    pub unsafe fn text(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        r: Rect,
        color: D2D1_COLOR_F,
        opacity: f32,
    ) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        self.rt.DrawText(
            &wide,
            format,
            &r.d2d(),
            self.solid(color, opacity),
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    /// Rectangle with the top-left and bottom-right corners cut diagonally: the cyberpunk look.
    pub unsafe fn chamfer(&self, r: Rect, cut_tl: f32, cut_br: f32) -> Option<ID2D1PathGeometry> {
        let points = [
            Vector2::new(r.l + cut_tl, r.t),
            Vector2::new(r.r, r.t),
            Vector2::new(r.r, r.b - cut_br),
            Vector2::new(r.r - cut_br, r.b),
            Vector2::new(r.l, r.b),
            Vector2::new(r.l, r.t + cut_tl),
        ];
        let geometry = self.d2d.CreatePathGeometry().ok()?;
        let sink = geometry.Open().ok()?;
        sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&points[1..]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
        Some(geometry)
    }

    pub unsafe fn fill_geo(&self, geometry: &ID2D1PathGeometry, color: D2D1_COLOR_F, opacity: f32) {
        self.rt
            .FillGeometry(geometry, self.solid(color, opacity), None::<&ID2D1Brush>);
    }

    pub unsafe fn stroke_geo(
        &self,
        geometry: &ID2D1PathGeometry,
        color: D2D1_COLOR_F,
        opacity: f32,
        width: f32,
    ) {
        self.rt.DrawGeometry(
            geometry,
            self.solid(color, opacity),
            width,
            None::<&ID2D1StrokeStyle>,
        );
    }

    /// Soft neon halo around an outline, faked with a few wide, faint strokes (cheap, no effects).
    pub unsafe fn glow_geo(
        &self,
        geometry: &ID2D1PathGeometry,
        color: D2D1_COLOR_F,
        intensity: f32,
        width: f32,
    ) {
        if intensity <= 0.01 {
            return;
        }
        for (extra, strength) in [(8.0, 0.05), (5.0, 0.09), (2.6, 0.16)] {
            self.stroke_geo(
                geometry,
                color,
                strength * intensity,
                width + extra * self.scale,
            );
        }
    }

    pub unsafe fn push_clip(&self, r: Rect) {
        self.rt
            .PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    pub unsafe fn pop_clip(&self) {
        self.rt.PopAxisAlignedClip();
    }

    /// Fill `r` with the magenta-cyan-magenta neon gradient, stretched from `span_l` to `span_r`.
    pub unsafe fn fill_edge(&self, r: Rect, span_l: f32, span_r: f32, opacity: f32) {
        self.edge_brush.SetStartPoint(Vector2::new(span_l, 0.0));
        self.edge_brush.SetEndPoint(Vector2::new(span_r, 0.0));
        self.edge_brush
            .SetOpacity((opacity * self.master).clamp(0.0, 1.0));
        self.rt.FillRectangle(&r.d2d(), self.edge_brush);
    }

    /// A bright streak centred on `center`, `half` pixels to each side, fading to nothing.
    pub unsafe fn fill_scan(&self, r: Rect, center: f32, half: f32, opacity: f32) {
        self.scan_brush
            .SetStartPoint(Vector2::new(center - half, 0.0));
        self.scan_brush
            .SetEndPoint(Vector2::new(center + half, 0.0));
        self.scan_brush
            .SetOpacity((opacity * self.master).clamp(0.0, 1.0));
        self.rt.FillRectangle(&r.d2d(), self.scan_brush);
    }

    /// Draw a window's icon, converting and caching it as a Direct2D bitmap on first use.
    pub unsafe fn icon(&self, hwnd: HWND, icon: HICON, dest: Rect, opacity: f32) {
        let key = hwnd.0 as isize;
        let handle = icon.0 as isize;
        let mut cache = self.icons.borrow_mut();

        let stale = cache.get(&key).is_none_or(|entry| entry.icon != handle);
        if stale {
            let bitmap = self.make_icon_bitmap(icon);
            cache.insert(
                key,
                IconEntry {
                    icon: handle,
                    bitmap,
                },
            );
        }

        if let Some(IconEntry {
            bitmap: Some(bitmap),
            ..
        }) = cache.get(&key)
        {
            let dest = dest.d2d();
            self.rt.DrawBitmap(
                bitmap,
                Some(&dest as *const D2D_RECT_F),
                (opacity * self.master).clamp(0.0, 1.0),
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }

    /// Draw an app's icon into `dest`. `key` identifies the app (its id); `load` is only called
    /// when the icon is not cached yet and returns a GDI bitmap that this function takes over
    /// (it deletes it after converting).
    ///
    /// Returns `false` when nothing was drawn - the icon is still waiting for its turn (loads are
    /// rationed per frame), or the app has none - so the caller can draw a fallback. When icons
    /// are still waiting, `Gfx::app_icons_pending` turns true.
    pub unsafe fn app_icon(
        &self,
        key: &str,
        dest: Rect,
        opacity: f32,
        load: impl FnOnce() -> Option<HBITMAP>,
    ) -> bool {
        let known = self.app_icons.borrow().contains_key(key);
        if !known {
            let budget = self.app_icon_budget.get();
            if budget == 0 {
                self.app_icons_pending.set(true);
                return false;
            }
            self.app_icon_budget.set(budget - 1);

            let bitmap = load().and_then(|hbitmap| {
                let converted = self.make_hbitmap_bitmap(hbitmap);
                let _ = DeleteObject(hbitmap.into());
                converted
            });
            self.app_icons.borrow_mut().insert(key.to_string(), bitmap);
        }

        let cache = self.app_icons.borrow();
        let Some(Some(bitmap)) = cache.get(key) else {
            return false;
        };
        let dest = dest.d2d();
        self.rt.DrawBitmap(
            bitmap,
            Some(&dest as *const D2D_RECT_F),
            (opacity * self.master).clamp(0.0, 1.0),
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
        true
    }

    unsafe fn make_icon_bitmap(&self, icon: HICON) -> Option<ID2D1Bitmap> {
        let source = self.wic.CreateBitmapFromHICON(icon).ok()?;
        self.make_d2d_bitmap(&source)
    }

    /// Like `make_icon_bitmap`, for a 32-bit GDI bitmap with (premultiplied) alpha, such as the
    /// ones `IShellItemImageFactory::GetImage` returns.
    unsafe fn make_hbitmap_bitmap(&self, hbitmap: HBITMAP) -> Option<ID2D1Bitmap> {
        let source = self
            .wic
            .CreateBitmapFromHBITMAP(hbitmap, HPALETTE::default(), WICBitmapUseAlpha)
            .ok()?;
        self.make_d2d_bitmap(&source)
    }

    /// WIC bitmap -> Direct2D bitmap, converted to the premultiplied BGRA format D2D wants.
    unsafe fn make_d2d_bitmap(&self, source: &IWICBitmap) -> Option<ID2D1Bitmap> {
        let converter = self.wic.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        self.rt.CreateBitmapFromWicBitmap(&converter, None).ok()
    }
}
