// HDR, 10-bit and wide-colour desktops for Desktop Duplication.
//
// The old `IDXGIOutput1::DuplicateOutput` always hands back 8-bit BGRA, and on
// an HDR desktop Windows makes that copy by clipping the FP16 scRGB image at
// 1.0. Everything brighter than 80 nits turns white, so HDR hosts streamed a
// washed-out picture. `IDXGIOutput5::DuplicateOutput1` returns the desktop in
// the format it really has; frames that are not 8-bit BGRA go through a small
// pixel shader (shaders/desktop_to_sdr.hlsl) that puts SDR white back where an
// SDR screen has it. The rest of the pipeline keeps getting 8-bit BGRA.

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{IDXGIOutput1, IDXGIOutput5, IDXGIOutputDuplication};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_core::{Interface, PCSTR, s};

const SOURCE: &str = include_str!("../../shaders/desktop_to_sdr.hlsl");

/// Every desktop format Desktop Duplication may hand back without a lossy
/// conversion. 8-bit BGRA must be on the list, and is what SDR desktops use.
const FORMATS: [DXGI_FORMAT; 3] = [
    DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_B8G8R8A8_UNORM,
];

/// Starts Desktop Duplication in the desktop's own format where Windows
/// allows it (Windows 10 1703 and later), and otherwise the old 8-bit way.
/// The flag says which one it got.
pub(crate) fn duplicate(
    output1: &IDXGIOutput1,
    device: &ID3D11Device,
) -> windows_core::Result<(IDXGIOutputDuplication, bool)> {
    if let Ok(output5) = output1.cast::<IDXGIOutput5>() {
        // DuplicateOutput1 refuses threads that are not per-monitor DPI aware
        // (v2). Capture restarts on its own thread, so set it for this call.
        let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let result = unsafe { output5.DuplicateOutput1(device, 0, &FORMATS) };
        if !previous.is_invalid() {
            unsafe { SetThreadDpiAwarenessContext(previous) };
        }
        match result {
            Ok(duplication) => return Ok((duplication, true)),
            Err(error) => {
                tracing::info!(%error, "DuplicateOutput1 refused, capturing in 8-bit");
            }
        }
    }
    unsafe { output1.DuplicateOutput(device) }.map(|duplication| (duplication, false))
}

/// How the pixels of a frame are to be read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Picture {
    /// 8-bit BGRA: used as is.
    Bgra,
    /// Linear scRGB. `white` is SDR white in scRGB units: the SDR content
    /// brightness on an HDR screen, 1.0 on an SDR screen with Advanced Color.
    ScRgb { white: f32 },
    /// HDR10: PQ with BT.2020 primaries.
    Hdr10 { white: f32 },
    /// Already sRGB-encoded, only deeper than 8 bits.
    Sdr,
}

impl Picture {
    pub(crate) fn of(format: DXGI_FORMAT, display: DisplayState) -> Self {
        let white = display.white;
        match format {
            DXGI_FORMAT_B8G8R8A8_UNORM => Self::Bgra,
            DXGI_FORMAT_R16G16B16A16_FLOAT if display.hdr => Self::ScRgb { white },
            DXGI_FORMAT_R16G16B16A16_FLOAT => Self::ScRgb { white: 1.0 },
            DXGI_FORMAT_R10G10B10A2_UNORM if display.hdr => Self::Hdr10 { white },
            _ => Self::Sdr,
        }
    }

    fn params(self) -> [u32; 4] {
        let (white, mode) = match self {
            Self::ScRgb { white } => (white, 0),
            Self::Hdr10 { white } => (white, 1),
            Self::Bgra | Self::Sdr => (1.0, 2),
        };
        [(1.0 / white.max(0.01)).to_bits(), mode, 0, 0]
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Bgra => "8-bit".into(),
            Self::ScRgb { white } => format!("HDR (FP16, SDR white {:.0} nits)", white * 80.0),
            Self::Hdr10 { white } => format!("HDR10 (SDR white {:.0} nits)", white * 80.0),
            Self::Sdr => "10-bit SDR".into(),
        }
    }
}

/// What Windows says about a screen: whether HDR is on, and where SDR white is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DisplayState {
    pub hdr: bool,
    /// SDR white in scRGB units (1.0 is 80 nits).
    pub white: f32,
}

impl Default for DisplayState {
    fn default() -> Self {
        Self { hdr: false, white: 1.0 }
    }
}

/// Reads the HDR switch and the SDR content brightness of the screen with
/// this GDI name (`DXGI_OUTPUT_DESC::DeviceName`). Display Config is always
/// current, unlike a DXGI output's description, which is a snapshot.
pub(crate) fn display_state(gdi_name: &[u16]) -> Option<DisplayState> {
    let name_len = gdi_name.iter().position(|&c| c == 0).unwrap_or(gdi_name.len());
    let gdi_name = &gdi_name[..name_len];
    let (mut path_count, mut mode_count) = (0u32, 0u32);
    unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count) }
        .ok()
        .ok()?;
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    }
    .ok()
    .ok()?;
    paths.truncate(path_count as usize);
    for path in paths {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header = header(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size_of_val(&source),
            path.sourceInfo.adapterId,
            path.sourceInfo.id,
        );
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != 0 {
            continue;
        }
        let source_len = source.viewGdiDeviceName.iter().position(|&c| c == 0).unwrap_or(32);
        if source.viewGdiDeviceName[..source_len] != *gdi_name {
            continue;
        }
        let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
        color.header = header(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size_of_val(&color),
            path.targetInfo.adapterId,
            path.targetInfo.id,
        );
        // Bit 1 is advancedColorEnabled, bit 2 wideColorEnforced: Advanced
        // Color that is not forced wide-gamut SDR is HDR.
        let bits = if unsafe { DisplayConfigGetDeviceInfo(&mut color.header) } == 0 {
            unsafe { color.Anonymous.value }
        } else {
            0
        };
        let hdr = bits & 0b10 != 0 && bits & 0b100 == 0;
        let mut level = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
        level.header = header(
            DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            size_of_val(&level),
            path.targetInfo.adapterId,
            path.targetInfo.id,
        );
        let white = if hdr && unsafe { DisplayConfigGetDeviceInfo(&mut level.header) } == 0 {
            // 1000 is 80 nits, scRGB 1.0.
            level.SDRWhiteLevel as f32 / 1000.0
        } else {
            if hdr {
                tracing::warn!("HDR screen without a readable SDR white level, assuming 80 nits");
            }
            1.0
        };
        return Some(DisplayState { hdr, white: white.clamp(0.5, 20.0) });
    }
    None
}

fn header(
    kind: windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_TYPE,
    size: usize,
    adapter_id: windows::Win32::Foundation::LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size as u32, adapterId: adapter_id, id }
}

/// Turns a non-BGRA desktop frame into 8-bit sRGB BGRA on the GPU.
pub(crate) struct ToSdr {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    params: Option<ID3D11Buffer>,
    params_now: [u32; 4],
    output: ID3D11Texture2D,
    target: Option<ID3D11RenderTargetView>,
    /// A readable copy, for desktop textures made without the shader-resource flag.
    copy: Option<ID3D11Texture2D>,
    pub(crate) size: (u32, u32),
}

impl ToSdr {
    pub(crate) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self, String> {
        let vertex = compile(SOURCE, s!("fullscreen"), s!("vs_5_0"))?;
        let pixel = compile(SOURCE, s!("to_sdr"), s!("ps_5_0"))?;
        let (mut vs, mut ps, mut params, mut output, mut target) = (None, None, None, None, None);
        unsafe {
            device
                .CreateVertexShader(bytecode(&vertex), None, Some(&mut vs))
                .map_err(|e| format!("HDR vertex shader: {e}"))?;
            device
                .CreatePixelShader(bytecode(&pixel), None, Some(&mut ps))
                .map_err(|e| format!("HDR pixel shader: {e}"))?;
            device
                .CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: 16,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut params),
                )
                .map_err(|e| format!("HDR parameters: {e}"))?;
            device
                .CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0)
                            as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut output),
                )
                .map_err(|e| format!("HDR output texture: {e}"))?;
            let output = output.as_ref().ok_or("No HDR output texture")?;
            device
                .CreateRenderTargetView(output, None, Some(&mut target))
                .map_err(|e| format!("HDR render target: {e}"))?;
        }
        Ok(Self {
            vertex: vs.ok_or("No HDR vertex shader")?,
            pixel: ps.ok_or("No HDR pixel shader")?,
            params,
            params_now: [u32::MAX; 4],
            output: output.ok_or("No HDR output texture")?,
            target,
            copy: None,
            size: (width, height),
        })
    }

    /// Draws `source` (any format the shader can read) into the BGRA output.
    pub(crate) fn convert(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
        picture: Picture,
    ) -> Result<&ID3D11Texture2D, String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut desc) };
        let readable = if desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0 {
            source.clone()
        } else {
            let fits = self.copy.as_ref().is_some_and(|copy| {
                let mut have = D3D11_TEXTURE2D_DESC::default();
                unsafe { copy.GetDesc(&mut have) };
                (have.Width, have.Height, have.Format) == (desc.Width, desc.Height, desc.Format)
            });
            if !fits {
                let mut copy = None;
                unsafe {
                    device.CreateTexture2D(
                        &D3D11_TEXTURE2D_DESC {
                            Width: desc.Width,
                            Height: desc.Height,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: desc.Format,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Usage: D3D11_USAGE_DEFAULT,
                            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                            ..Default::default()
                        },
                        None,
                        Some(&mut copy),
                    )
                }
                .map_err(|e| format!("HDR copy texture: {e}"))?;
                self.copy = copy;
            }
            let copy = self.copy.clone().ok_or("No HDR copy texture")?;
            unsafe { context.CopyResource(&copy, source) };
            copy
        };
        let mut view: Option<ID3D11ShaderResourceView> = None;
        unsafe { device.CreateShaderResourceView(&readable, None, Some(&mut view)) }
            .map_err(|e| format!("HDR shader view: {e}"))?;
        let params = picture.params();
        let _alone = super::pointer::Alone::with(context);
        unsafe {
            if params != self.params_now {
                if let Some(buffer) = &self.params {
                    context.UpdateSubresource(buffer, 0, None, params.as_ptr().cast(), 0, 0);
                }
                self.params_now = params;
            }
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.pixel, None);
            context.PSSetShaderResources(0, Some(&[view]));
            context.PSSetConstantBuffers(0, Some(std::slice::from_ref(&self.params)));
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.size.0 as f32,
                Height: self.size.1 as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            context.OMSetRenderTargets(Some(std::slice::from_ref(&self.target)), None::<&ID3D11DepthStencilView>);
            context.Draw(3, 0);
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.PSSetShaderResources(0, Some(&[None]));
            context.PSSetConstantBuffers(0, Some(&[None]));
            context.PSSetShader(None, None);
            context.VSSetShader(None, None);
        }
        Ok(&self.output)
    }
}

pub(super) fn compile(source: &str, entry: PCSTR, profile: PCSTR) -> Result<ID3DBlob, String> {
    let mut code = None;
    let mut errors = None;
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            None,
            None,
            None::<&ID3DInclude>,
            entry,
            profile,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(error) = result {
        let detail = errors
            .map(|blob| String::from_utf8_lossy(bytecode(&blob)).into_owned())
            .unwrap_or_default();
        return Err(format!("Shader compilation: {error} {detail}"));
    }
    code.ok_or_else(|| "No shader bytecode".into())
}

pub(super) fn bytecode(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

/// The shader's arithmetic on the CPU, to check the GPU against.
#[cfg(test)]
pub(crate) fn reference(rgb: [f32; 3], picture: Picture) -> [u8; 3] {
    let quantise = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (white, pq) = match picture {
        Picture::Bgra | Picture::Sdr => return rgb.map(quantise),
        Picture::ScRgb { white } => (white, false),
        Picture::Hdr10 { white } => (white, true),
    };
    let mut c = rgb;
    if pq {
        let lin = rgb.map(|e| {
            let p = e.clamp(0.0, 1.0).powf(1.0 / 78.843_75);
            10000.0 * ((p - 0.835_937_5).max(0.0) / (18.851_562_5 - 18.6875 * p)).powf(1.0 / 0.159_301_76) / 80.0
        });
        let m = [
            [1.660_491, -0.587_641_1, -0.072_849_9],
            [-0.124_550_5, 1.132_899_9, -0.008_349_4],
            [-0.018_150_8, -0.100_578_9, 1.118_729_7],
        ];
        c = m.map(|row| row[0] * lin[0] + row[1] * lin[1] + row[2] * lin[2]);
    }
    let mut c = c.map(|v| (v / white).max(0.0));
    let peak = c[0].max(c[1]).max(c[2]);
    if peak > 1.0 {
        let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let t = if luma > 1.0 { 1.0 - 1.0 / luma } else { 0.0 };
        c = c.map(|v| v / peak + (1.0 - v / peak) * t);
    }
    c.map(|l| {
        quantise(if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_USAGE_STAGING,
        D3D11CreateDevice,
    };

    /// Windows' software GPU, present on every Windows, so CI runs this.
    fn warp() -> (ID3D11Device, ID3D11DeviceContext) {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .unwrap();
        (device.unwrap(), context.unwrap())
    }

    fn half(v: f32) -> u16 {
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        if v == 0.0 {
            return sign;
        }
        let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        assert!((1..31).contains(&exponent), "{v} is outside the test's half range");
        assert_eq!(bits & 0x1fff, 0, "{v} is not exact in half precision");
        sign | ((exponent as u16) << 10) | ((bits >> 13) & 0x3ff) as u16
    }

    fn pq_code(nits: f32) -> f32 {
        let y = (nits / 10000.0).powf(0.159_301_76);
        ((0.835_937_5 + 18.851_562_5 * y) / (1.0 + 18.6875 * y)).powf(78.843_75)
    }

    /// Runs the pass on one row of pixels and returns them as RGB.
    fn run(format: DXGI_FORMAT, row: &[u8], width: u32, picture: Picture, bind: u32) -> Vec<[u8; 3]> {
        let (device, context) = warp();
        let mut source = None;
        unsafe {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: 1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: bind,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: row.as_ptr().cast(),
                    SysMemPitch: row.len() as u32,
                    SysMemSlicePitch: 0,
                }),
                Some(&mut source),
            )
        }
        .unwrap();
        let mut pass = ToSdr::new(&device, width, 1).unwrap();
        let output = pass.convert(&device, &context, &source.unwrap(), picture).unwrap().clone();
        let mut staging = None;
        unsafe {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: 1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut staging),
            )
        }
        .unwrap();
        let staging = staging.unwrap();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context.CopyResource(&staging, &output);
            context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let bgra = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), width as usize * 4).to_vec();
            context.Unmap(&staging, 0);
            bgra.chunks(4).map(|p| [p[2], p[1], p[0]]).collect()
        }
    }

    fn close(gpu: &[[u8; 3]], expected: &[[u8; 3]]) {
        for (n, (g, e)) in gpu.iter().zip(expected).enumerate() {
            let worst = (0..3).map(|c| g[c].abs_diff(e[c])).max().unwrap();
            assert!(worst <= 1, "pixel {n}: GPU {g:?}, expected {e:?}");
        }
    }

    #[test]
    fn hdr_desktops_keep_their_sdr_colours() {
        // SDR content brightness of 200 nits: SDR white is scRGB 2.5.
        let picture = Picture::ScRgb { white: 2.5 };
        let pixels: [[f32; 3]; 7] = [
            [2.5, 2.5, 2.5],   // SDR white
            [0.0, 0.0, 0.0],   // black
            [0.5, 0.5, 0.5],   // a grey
            [5.0, 1.25, 0.0],  // an orange twice as bright as SDR white
            [-0.125, 1.0, 0.25], // a colour outside sRGB
            [10.0, 10.0, 10.0], // an HDR highlight
            [0.0625, 0.21875, 2.0], // a dark blue
        ];
        let row: Vec<u8> = pixels
            .iter()
            .flat_map(|p| [half(p[0]), half(p[1]), half(p[2]), half(1.0)])
            .flat_map(u16::to_le_bytes)
            .collect();
        let gpu = run(DXGI_FORMAT_R16G16B16A16_FLOAT, &row, 7, picture, D3D11_BIND_SHADER_RESOURCE.0 as u32);
        let expected: Vec<_> = pixels.iter().map(|&p| reference(p, picture)).collect();
        eprintln!("GPU {gpu:?}");
        close(&gpu, &expected);
        assert_eq!(gpu[0], [255, 255, 255], "SDR white must stay white, not clip early");
        assert_eq!(gpu[1], [0, 0, 0]);
        // Clipping at scRGB 1.0, as an 8-bit copy of an HDR desktop does, makes this grey 188.
        assert!(gpu[2].iter().all(|&v| v.abs_diff(124) <= 1), "grey came out {:?}", gpu[2]);
        assert!(gpu[3][0] == 255 && gpu[3][1] < 200 && gpu[3][2] < 120, "the orange turned {:?}", gpu[3]);
        assert_eq!(gpu[5], [255, 255, 255]);
    }

    #[test]
    fn hdr10_and_10_bit_sdr_frames_are_read_right() {
        let pack = |r: u32, g: u32, b: u32| (r | g << 10 | b << 20 | 3 << 30).to_le_bytes();
        let white = 203.0 / 80.0;
        let code = |nits: f32| (pq_code(nits) * 1023.0).round() as u32;
        let hdr10 = [
            (code(203.0), code(203.0), code(203.0)),
            (code(50.0), code(50.0), code(50.0)),
            (code(1000.0), code(100.0), code(10.0)),
            (0, 0, 0),
        ];
        let row: Vec<u8> = hdr10.iter().flat_map(|&(r, g, b)| pack(r, g, b)).collect();
        let picture = Picture::Hdr10 { white };
        let gpu = run(DXGI_FORMAT_R10G10B10A2_UNORM, &row, 4, picture, D3D11_BIND_SHADER_RESOURCE.0 as u32);
        let expected: Vec<_> = hdr10
            .iter()
            .map(|&(r, g, b)| reference([r, g, b].map(|v| v as f32 / 1023.0), picture))
            .collect();
        eprintln!("HDR10 GPU {gpu:?}");
        close(&gpu, &expected);
        assert!(gpu[0].iter().all(|&v| v >= 253), "reference white came out {:?}", gpu[0]);
        assert_eq!(gpu[3], [0, 0, 0]);

        // A 10-bit SDR desktop is already sRGB: only rounded to 8 bits. The
        // desktop texture here also lacks the shader-resource flag, which the
        // pass must work around with a copy.
        let sdr = [(1023, 512, 0), (0, 1023, 256)];
        let row: Vec<u8> = sdr.iter().flat_map(|&(r, g, b)| pack(r, g, b)).collect();
        let gpu = run(DXGI_FORMAT_R10G10B10A2_UNORM, &row, 2, Picture::Sdr, D3D11_BIND_RENDER_TARGET.0 as u32);
        eprintln!("10-bit SDR GPU {gpu:?}");
        close(&gpu, &[[255, 128, 0], [0, 255, 64]]);
    }

    #[test]
    fn each_desktop_format_picks_its_reading() {
        let hdr = DisplayState { hdr: true, white: 3.0 };
        let sdr = DisplayState::default();
        assert_eq!(Picture::of(DXGI_FORMAT_B8G8R8A8_UNORM, hdr), Picture::Bgra);
        assert_eq!(Picture::of(DXGI_FORMAT_R16G16B16A16_FLOAT, hdr), Picture::ScRgb { white: 3.0 });
        // Advanced Color on an SDR screen: scRGB 1.0 is its white.
        assert_eq!(Picture::of(DXGI_FORMAT_R16G16B16A16_FLOAT, sdr), Picture::ScRgb { white: 1.0 });
        assert_eq!(Picture::of(DXGI_FORMAT_R10G10B10A2_UNORM, hdr), Picture::Hdr10 { white: 3.0 });
        assert_eq!(Picture::of(DXGI_FORMAT_R10G10B10A2_UNORM, sdr), Picture::Sdr);
    }
}
