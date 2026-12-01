use std::mem::ManuallyDrop;

use windows::core::{w, Interface, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1LinearGradientBrush, ID2D1RadialGradientBrush, ID2D1RenderTarget,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory5, IDWriteFontCollection1, IDWriteInMemoryFontFileLoader,
    IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use crate::spring::PillAnimator;

/// Bundled Outfit variable font (embedded directly into the binary).
static OUTFIT_FONT_BYTES: &[u8] = include_bytes!("../assets/Outfit.ttf");

/// Logical canvas dimensions in DIPs (tight around pill + soft shadow/glow halo).
pub const CANVAS_W: f32 = 188.0;
pub const CANVAS_H: f32 = 60.0;

pub const PILL_W_OFF: f32 = 76.0;
pub const PILL_W_ON: f32 = 142.0;
pub const PILL_H_OFF: f32 = 30.0;
pub const PILL_H_ON: f32 = 32.0;

pub struct Renderer {
    _d3d_device: ID3D11Device,
    _d2d_factory: ID2D1Factory1,
    _d2d_device: ID2D1Device,
    d2d_ctx: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain1,
    _dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    _dwrite_factory: IDWriteFactory5,
    _font_loader: Option<IDWriteInMemoryFontFileLoader>,
    _font_collection: Option<IDWriteFontCollection1>,
    fn_format: IDWriteTextFormat,
    badge_format: IDWriteTextFormat,
    target_bitmap: Option<ID2D1Bitmap1>,
    dpi: f32,
}

impl Renderer {
    pub fn new(hwnd: HWND, dpi: f32) -> Result<Self> {
        unsafe {
            // 1. Direct3D 11 device (Hardware with WARP software fallback)
            let mut d3d_device: Option<ID3D11Device> = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            if D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            )
            .is_err()
            {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    None,
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    None,
                )?;
            }
            let d3d_device = d3d_device.unwrap();
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;
            let dxgi_adapter = dxgi_device.GetAdapter()?;
            let dxgi_factory: IDXGIFactory2 = dxgi_adapter.GetParent()?;

            // 2. Direct2D 1.1 device & context
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let d2d_ctx = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d_ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            d2d_ctx.SetDpi(dpi, dpi);

            // 3. Flip-model DirectComposition swap chain with premultiplied alpha
            let (pw, ph) = physical_size(dpi);
            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: pw,
                Height: ph,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swap_chain = dxgi_factory.CreateSwapChainForComposition(&d3d_device, &sc_desc, None)?;

            // 4. Bind swap chain to HWND via DirectComposition
            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let dcomp_target = dcomp_device.CreateTargetForHwnd(hwnd, true)?;
            let dcomp_visual = dcomp_device.CreateVisual()?;
            dcomp_visual.SetContent(&swap_chain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            dcomp_device.Commit()?;

            // 5. DirectWrite + embedded Outfit font
            let dwrite_factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (font_loader, font_collection, family_name) =
                load_embedded_outfit(&dwrite_factory);

            let fn_format = dwrite_factory.CreateTextFormat(
                family_name,
                font_collection.as_ref().map(|c| c.cast().unwrap()).as_ref(),
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.5,
                w!("en-US"),
            )?;
            fn_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            fn_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;

            let badge_format = dwrite_factory.CreateTextFormat(
                family_name,
                font_collection.as_ref().map(|c| c.cast().unwrap()).as_ref(),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                10.5,
                w!("en-US"),
            )?;
            badge_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            badge_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;

            let mut renderer = Self {
                _d3d_device: d3d_device,
                _d2d_factory: d2d_factory,
                _d2d_device: d2d_device,
                d2d_ctx,
                swap_chain,
                _dcomp_device: dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                _dwrite_factory: dwrite_factory,
                _font_loader: font_loader,
                _font_collection: font_collection,
                fn_format,
                badge_format,
                target_bitmap: None,
                dpi,
            };
            renderer.bind_backbuffer()?;
            Ok(renderer)
        }
    }

    pub fn resize_for_dpi(&mut self, new_dpi: f32) -> Result<()> {
        if (self.dpi - new_dpi).abs() < 0.1 {
            return Ok(());
        }
        self.dpi = new_dpi;
        unsafe {
            self.d2d_ctx.SetTarget(None);
            self.target_bitmap = None;
            let (pw, ph) = physical_size(new_dpi);
            self.swap_chain
                .ResizeBuffers(2, pw, ph, DXGI_FORMAT_B8G8R8A8_UNORM, Default::default())?;
            self.d2d_ctx.SetDpi(new_dpi, new_dpi);
            self.bind_backbuffer()?;
        }
        Ok(())
    }

    fn bind_backbuffer(&mut self) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = self.swap_chain.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let bitmap = self
                .d2d_ctx
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.d2d_ctx.SetTarget(&bitmap);
            self.target_bitmap = Some(bitmap);
            Ok(())
        }
    }

    /// Computes current pill bounds in DIPs for both rendering and hit-testing.
    pub fn pill_rect(anim: &PillAnimator) -> D2D_RECT_F {
        let t = anim.active.value;
        let hover = anim.hover.value.clamp(0.0, 1.0);
        let press = anim.press.value.clamp(0.0, 1.0);

        let scale = 1.0 + hover * 0.025 - press * 0.035;
        let w = (lerp(PILL_W_OFF, PILL_W_ON, t) * scale).clamp(64.0, CANVAS_W - 12.0);
        let h = (lerp(PILL_H_OFF, PILL_H_ON, t) * scale).clamp(24.0, CANVAS_H - 12.0);

        let cx = CANVAS_W * 0.5;
        let cy = CANVAS_H * 0.5;
        D2D_RECT_F {
            left: cx - w * 0.5,
            top: cy - h * 0.5,
            right: cx + w * 0.5,
            bottom: cy + h * 0.5,
        }
    }

    pub fn render(&self, anim: &PillAnimator) {
        let t_raw = anim.active.value;
        let t = t_raw.clamp(0.0, 1.0);
        let hover = anim.hover.value.clamp(0.0, 1.0);
        let rect = Self::pill_rect(anim);
        let h = rect.bottom - rect.top;
        let radius = h * 0.5;

        unsafe {
            self.d2d_ctx.BeginDraw();
            self.d2d_ctx.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));

            // 1. Soft multi-layer drop shadow beneath pill
            for &(spread, y_off, alpha) in &[(6.0f32, 3.0f32, 0.06f32), (3.0, 2.0, 0.14), (1.0, 1.2, 0.22)] {
                let sh_rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: rect.left - spread,
                        top: rect.top - spread * 0.5 + y_off,
                        right: rect.right + spread,
                        bottom: rect.bottom + spread * 0.7 + y_off,
                    },
                    radiusX: radius + spread,
                    radiusY: radius + spread,
                };
                if let Ok(b) = self.d2d_ctx.CreateSolidColorBrush(&rgba(0.0, 0.0, 0.0, alpha), None) {
                    self.d2d_ctx.FillRoundedRectangle(&sh_rect, &b);
                }
            }

            // 2. Oyen warm amber outer glow halo when FN is ON
            if t > 0.01 {
                for &(spread, alpha) in &[(7.5f32, 0.09f32), (4.0, 0.16), (1.8, 0.22)] {
                    let glow_rect = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: rect.left - spread,
                            top: rect.top - spread * 0.75,
                            right: rect.right + spread,
                            bottom: rect.bottom + spread * 0.75,
                        },
                        radiusX: radius + spread,
                        radiusY: radius + spread,
                    };
                    if let Ok(b) = self
                        .d2d_ctx
                        .CreateSolidColorBrush(&rgba(1.0, 0.58, 0.08, alpha * t), None)
                    {
                        self.d2d_ctx.FillRoundedRectangle(&glow_rect, &b);
                    }
                }
            }

            // 3. Main Pill Dark body (matte obsidian -> subtle warm obsidian when active)
            let pill_rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            let bg_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(
                        lerp(0.065, 0.115, t),
                        lerp(0.067, 0.082, t),
                        lerp(0.085, 0.060, t),
                        lerp(0.93, 0.97, t),
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(
                        lerp(0.042, 0.055, t),
                        lerp(0.044, 0.048, t),
                        lerp(0.058, 0.052, t),
                        lerp(0.94, 0.98, t),
                    ),
                },
            ];
            if let Ok(bg_brush) = create_linear_gradient(
                &self.d2d_ctx,
                D2D_POINT_2F { x: rect.left, y: rect.top },
                D2D_POINT_2F { x: rect.left, y: rect.bottom },
                &bg_stops,
            ) {
                self.d2d_ctx.FillRoundedRectangle(&pill_rr, &bg_brush);
            }

            // 4. Warm Oyen internal ambient spotlight around the active dot
            let dot_cx = rect.left + lerp(19.0, 18.0, t);
            let dot_cy = (rect.top + rect.bottom) * 0.5;
            if t > 0.01 {
                let rad_stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(1.0, 0.60, 0.10, 0.24 * t),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(1.0, 0.55, 0.08, 0.0),
                    },
                ];
                if let Ok(rad_brush) = create_radial_gradient(
                    &self.d2d_ctx,
                    D2D_POINT_2F { x: dot_cx, y: dot_cy },
                    44.0,
                    22.0,
                    &rad_stops,
                ) {
                    self.d2d_ctx.FillRoundedRectangle(&pill_rr, &rad_brush);
                }
            }

            // 5. Subtle top inner specular highlight sheen (gives Dynamic Island tactile depth)
            let sheen_rect = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: rect.left + 1.0,
                    top: rect.top + 1.0,
                    right: rect.right - 1.0,
                    bottom: rect.top + h * 0.52,
                },
                radiusX: (radius - 1.0).max(2.0),
                radiusY: (radius - 1.0).max(2.0),
            };
            let sheen_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(1.0, 1.0, 1.0, 0.065 + hover * 0.035),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(1.0, 1.0, 1.0, 0.0),
                },
            ];
            if let Ok(sheen_brush) = create_linear_gradient(
                &self.d2d_ctx,
                D2D_POINT_2F { x: rect.left, y: rect.top + 1.0 },
                D2D_POINT_2F { x: rect.left, y: rect.top + h * 0.52 },
                &sheen_stops,
            ) {
                self.d2d_ctx.FillRoundedRectangle(&sheen_rect, &sheen_brush);
            }

            // 6. Crisp pill outline border (cool subtle white -> glowing Oyen amber)
            let border_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: rect.left + 0.5,
                    top: rect.top + 0.5,
                    right: rect.right - 0.5,
                    bottom: rect.bottom - 0.5,
                },
                radiusX: (radius - 0.5).max(1.0),
                radiusY: (radius - 0.5).max(1.0),
            };
            let border_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: rgba(
                        lerp(1.0, 1.0, t),
                        lerp(1.0, 0.68, t),
                        lerp(1.0, 0.22, t),
                        lerp(0.14 + hover * 0.12, 0.85, t),
                    ),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: rgba(
                        lerp(1.0, 0.96, t),
                        lerp(1.0, 0.48, t),
                        lerp(1.0, 0.08, t),
                        lerp(0.06 + hover * 0.08, 0.36 + hover * 0.14, t),
                    ),
                },
            ];
            if let Ok(border_brush) = create_linear_gradient(
                &self.d2d_ctx,
                D2D_POINT_2F { x: rect.left, y: rect.top },
                D2D_POINT_2F { x: rect.right, y: rect.bottom },
                &border_stops,
            ) {
                self.d2d_ctx.DrawRoundedRectangle(&border_rr, &border_brush, 1.05, None);
            }

            // 7. Status indicator dot + glow + one-shot activation pulse ring
            if anim.pulse_running {
                let p = anim.pulse.clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - p).powi(3);
                let ring_r = 4.0 + ease * 11.0;
                let ring_alpha = (1.0 - p) * 0.72;
                if let Ok(ring_brush) = self
                    .d2d_ctx
                    .CreateSolidColorBrush(&rgba(1.0, 0.66, 0.16, ring_alpha), None)
                {
                    let ring = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: dot_cx, y: dot_cy },
                        radiusX: ring_r,
                        radiusY: ring_r,
                    };
                    self.d2d_ctx.DrawEllipse(&ring, &ring_brush, 1.3, None);
                }
            }

            if t > 0.01 {
                if let Ok(halo_brush) = self
                    .d2d_ctx
                    .CreateSolidColorBrush(&rgba(1.0, 0.62, 0.11, 0.30 * t), None)
                {
                    let halo = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: dot_cx, y: dot_cy },
                        radiusX: 7.5,
                        radiusY: 7.5,
                    };
                    self.d2d_ctx.FillEllipse(&halo, &halo_brush);
                }
            }

            let dot_r = lerp(3.4, 4.1, t);
            let dot_color = rgba(
                lerp(0.38, 1.0, t),
                lerp(0.41, 0.65, t),
                lerp(0.48, 0.14, t),
                1.0,
            );
            if let Ok(dot_brush) = self.d2d_ctx.CreateSolidColorBrush(&dot_color, None) {
                let dot = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: dot_cx, y: dot_cy },
                    radiusX: dot_r,
                    radiusY: dot_r,
                };
                self.d2d_ctx.FillEllipse(&dot, &dot_brush);
            }

            // 8. "FN" primary label (Outfit Bold)
            let fn_left = dot_cx + 8.0;
            let fn_rect = D2D_RECT_F {
                left: fn_left,
                top: rect.top - 0.5,
                right: fn_left + 26.0,
                bottom: rect.bottom - 0.5,
            };
            let fn_color = rgba(
                lerp(0.58 + hover * 0.12, 1.0, t),
                lerp(0.61 + hover * 0.12, 0.97, t),
                lerp(0.68 + hover * 0.10, 0.93, t),
                1.0,
            );
            if let Ok(fn_brush) = self.d2d_ctx.CreateSolidColorBrush(&fn_color, None) {
                let label: Vec<u16> = "FN".encode_utf16().collect();
                self.d2d_ctx.DrawText(
                    &label,
                    &self.fn_format,
                    &fn_rect,
                    &fn_brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 9. Expanding "F1–F12" Oyen chip badge (smoothly fades & slides in when FN ON)
            let badge_alpha = ((t - 0.25) / 0.75).clamp(0.0, 1.0);
            if badge_alpha > 0.01 {
                let slide = (1.0 - badge_alpha) * 6.0;
                let chip_w = 56.0;
                let chip_h = 19.0;
                let chip_left = rect.right - chip_w - 8.5 + slide;
                let chip_top = dot_cy - chip_h * 0.5;
                let chip_rect = D2D_RECT_F {
                    left: chip_left,
                    top: chip_top,
                    right: chip_left + chip_w,
                    bottom: chip_top + chip_h,
                };
                let chip_rr = D2D1_ROUNDED_RECT {
                    rect: chip_rect,
                    radiusX: chip_h * 0.5,
                    radiusY: chip_h * 0.5,
                };

                if let Ok(chip_bg) = self
                    .d2d_ctx
                    .CreateSolidColorBrush(&rgba(1.0, 0.62, 0.11, 0.18 * badge_alpha), None)
                {
                    self.d2d_ctx.FillRoundedRectangle(&chip_rr, &chip_bg);
                }
                if let Ok(chip_border) = self
                    .d2d_ctx
                    .CreateSolidColorBrush(&rgba(1.0, 0.66, 0.18, 0.38 * badge_alpha), None)
                {
                    self.d2d_ctx
                        .DrawRoundedRectangle(&chip_rr, &chip_border, 0.8, None);
                }
                if let Ok(chip_text) = self
                    .d2d_ctx
                    .CreateSolidColorBrush(&rgba(1.0, 0.76, 0.34, badge_alpha), None)
                {
                    let badge: Vec<u16> = "F1–F12".encode_utf16().collect();
                    let text_rect = D2D_RECT_F {
                        left: chip_rect.left,
                        top: chip_rect.top - 0.5,
                        right: chip_rect.right,
                        bottom: chip_rect.bottom - 0.5,
                    };
                    self.d2d_ctx.DrawText(
                        &badge,
                        &self.badge_format,
                        &text_rect,
                        &chip_text,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            let _ = self.d2d_ctx.EndDraw(None, None);
            let _ = self.swap_chain.Present(1, DXGI_PRESENT(0));
        }
    }
}

fn load_embedded_outfit(
    factory: &IDWriteFactory5,
) -> (
    Option<IDWriteInMemoryFontFileLoader>,
    Option<IDWriteFontCollection1>,
    windows::core::PCWSTR,
) {
    unsafe {
        let result: Result<(IDWriteInMemoryFontFileLoader, IDWriteFontCollection1)> = (|| {
            let loader = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&loader)?;
            let font_file = loader.CreateInMemoryFontFileReference(
                factory,
                OUTFIT_FONT_BYTES.as_ptr() as *const _,
                OUTFIT_FONT_BYTES.len() as u32,
                None,
            )?;
            let builder = factory.CreateFontSetBuilder()?;
            builder.AddFontFile(&font_file)?;
            let font_set = builder.CreateFontSet()?;
            let collection = factory.CreateFontCollectionFromFontSet(&font_set)?;
            Ok((loader, collection))
        })();

        match result {
            Ok((loader, col)) => (Some(loader), Some(col), w!("Outfit")),
            Err(_) => (None, None, w!("Segoe UI")),
        }
    }
}

unsafe fn create_linear_gradient(
    ctx: &ID2D1DeviceContext,
    start: D2D_POINT_2F,
    end: D2D_POINT_2F,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<ID2D1LinearGradientBrush> {
    let stop_col = ID2D1RenderTarget::CreateGradientStopCollection(
        ctx,
        stops,
        D2D1_GAMMA_2_2,
        D2D1_EXTEND_MODE_CLAMP,
    )?;
    ctx.CreateLinearGradientBrush(
        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: start,
            endPoint: end,
        },
        None,
        &stop_col,
    )
}

unsafe fn create_radial_gradient(
    ctx: &ID2D1DeviceContext,
    center: D2D_POINT_2F,
    rx: f32,
    ry: f32,
    stops: &[D2D1_GRADIENT_STOP],
) -> Result<ID2D1RadialGradientBrush> {
    let stop_col = ID2D1RenderTarget::CreateGradientStopCollection(
        ctx,
        stops,
        D2D1_GAMMA_2_2,
        D2D1_EXTEND_MODE_CLAMP,
    )?;
    ctx.CreateRadialGradientBrush(
        &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center,
            gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
            radiusX: rx,
            radiusY: ry,
        },
        None,
        &stop_col,
    )
}

pub fn physical_size(dpi: f32) -> (u32, u32) {
    let scale = dpi / 96.0;
    (
        (CANVAS_W * scale).round().max(1.0) as u32,
        (CANVAS_H * scale).round().max(1.0) as u32,
    )
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
