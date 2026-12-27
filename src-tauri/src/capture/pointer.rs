// Draws the mouse pointer on the graphics card. Reading the picture back to draw it on the
// processor makes the encoder wait for everything the card still has to do.

use super::hdr::{bytecode, compile};
use crate::cursor::PointerShape;
use std::sync::Arc;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows_core::{Interface, s};

const SOURCE: &str = include_str!("../../shaders/pointer.hlsl");

/// Capture and encoder share one context from two threads. While this lives, no other thread's
/// calls get in between a set of drawing calls.
pub(super) struct Alone(Option<ID3D11Multithread>);

impl Alone {
    pub(super) fn with(context: &ID3D11DeviceContext) -> Self {
        let lock = context.cast::<ID3D11Multithread>().ok();
        if let Some(lock) = &lock {
            unsafe { lock.Enter() };
        }
        Self(lock)
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        if let Some(lock) = &self.0 {
            unsafe { lock.Leave() };
        }
    }
}

pub(super) struct PointerPass {
    vertex: Option<ID3D11VertexShader>,
    pixel: Option<ID3D11PixelShader>,
    blend: Option<ID3D11BlendState>,
    scissors: Option<ID3D11RasterizerState>,
    params: Option<ID3D11Buffer>,
    target: Option<ID3D11RenderTargetView>,
    /// The pointer last drawn; its picture is `None` when it inverts what is below it.
    shape: Option<(Arc<PointerShape>, Option<ID3D11ShaderResourceView>)>,
}

impl PointerPass {
    pub(super) fn new(device: &ID3D11Device, picture: &ID3D11Texture2D) -> Result<Self, String> {
        let vertex = compile(SOURCE, s!("fullscreen"), s!("vs_5_0"))?;
        let pixel = compile(SOURCE, s!("pointer"), s!("ps_5_0"))?;
        let mut pass = Self { vertex: None, pixel: None, blend: None, scissors: None, params: None, target: None, shape: None };
        let mut blend = D3D11_BLEND_DESC::default();
        blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ZERO,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let scissors = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            ScissorEnable: true.into(),
            ..Default::default()
        };
        let params = D3D11_BUFFER_DESC {
            ByteWidth: 32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        unsafe {
            device.CreateVertexShader(bytecode(&vertex), None, Some(&mut pass.vertex))
                .and_then(|()| device.CreatePixelShader(bytecode(&pixel), None, Some(&mut pass.pixel)))
                .and_then(|()| device.CreateBlendState(&blend, Some(&mut pass.blend)))
                .and_then(|()| device.CreateRasterizerState(&scissors, Some(&mut pass.scissors)))
                .and_then(|()| device.CreateBuffer(&params, None, Some(&mut pass.params)))
                .and_then(|()| device.CreateRenderTargetView(picture, None, Some(&mut pass.target)))
                .map_err(|e| format!("pointer drawing: {e}"))?;
        }
        Ok(pass)
    }

    /// Draws `shape` inside `rect` of the picture. False when this pointer inverts the picture,
    /// which blending can't do.
    pub(super) fn draw(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        shape: &Arc<PointerShape>,
        rect: (u32, u32, u32, u32),
        position: (i32, i32),
        frame: (u32, u32),
        desktop: (u32, u32),
    ) -> Result<bool, String> {
        if self.shape.as_ref().is_none_or(|(drawn, _)| !Arc::ptr_eq(drawn, shape)) {
            let picture = shape.without_inverting().map(|pixels| upload(device, shape, &pixels)).transpose()?;
            self.shape = Some((shape.clone(), picture));
        }
        let (Some((_, Some(picture))), Some(params)) = (&self.shape, &self.params) else {
            return Ok(false);
        };
        let values = [
            frame.0 as f32 / desktop.0 as f32,
            frame.1 as f32 / desktop.1 as f32,
            (position.0 - shape.hotspot_x) as f32,
            (position.1 - shape.hotspot_y) as f32,
            shape.width as f32,
            shape.visible_height() as f32,
            0.0,
            0.0,
        ];
        let _alone = Alone::with(context);
        unsafe {
            context.UpdateSubresource(params, 0, None, values.as_ptr().cast(), 0, 0);
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(self.vertex.as_ref(), None);
            context.PSSetShader(self.pixel.as_ref(), None);
            context.PSSetShaderResources(0, Some(&[Some(picture.clone())]));
            context.PSSetConstantBuffers(0, Some(std::slice::from_ref(&self.params)));
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: frame.0 as f32,
                Height: frame.1 as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            context.RSSetScissorRects(Some(&[RECT { left: rect.0 as i32, top: rect.1 as i32, right: rect.2 as i32, bottom: rect.3 as i32 }]));
            context.RSSetState(self.scissors.as_ref());
            context.OMSetBlendState(self.blend.as_ref(), None, u32::MAX);
            context.OMSetRenderTargets(Some(std::slice::from_ref(&self.target)), None::<&ID3D11DepthStencilView>);
            context.Draw(3, 0);
            // The HDR pass on this context expects the defaults.
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.OMSetBlendState(None, None, u32::MAX);
            context.RSSetState(None);
            context.PSSetShaderResources(0, Some(&[None]));
            context.PSSetConstantBuffers(0, Some(&[None]));
            context.PSSetShader(None, None);
            context.VSSetShader(None, None);
        }
        Ok(true)
    }
}

fn upload(device: &ID3D11Device, shape: &PointerShape, pixels: &[u8]) -> Result<ID3D11ShaderResourceView, String> {
    let (width, height) = (shape.width, shape.visible_height());
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: width * 4, SysMemSlicePitch: 0 };
    let (mut texture, mut view) = (None, None);
    unsafe {
        device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)).map_err(|e| format!("pointer picture: {e}"))?;
        let texture = texture.ok_or("no pointer picture")?;
        device.CreateShaderResourceView(&texture, None, Some(&mut view)).map_err(|e| format!("pointer picture: {e}"))?;
    }
    view.ok_or_else(|| "no pointer picture".into())
}
