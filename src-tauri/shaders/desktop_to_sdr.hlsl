// Desktop Duplication frame -> 8-bit sRGB for the encoder.
//
// With HDR on, Windows composes the desktop as linear scRGB in FP16, where
// 1.0 is 80 nits and SDR white sits at the user's "SDR content brightness"
// (often 2.5 to 3.0). The 8-bit copy that the old DuplicateOutput hands back
// clips that at 1.0, which is the washed-out picture HDR hosts used to send.
// This pass puts SDR white back at 1.0, so the desktop, apps and SDR games look
// exactly as they would on an SDR screen. Brighter-than-white HDR highlights
// keep their hue and fade to white instead of shifting colour.
//
// Mode 0: scRGB, linear, BT.709 primaries (FP16 desktops: HDR, or Advanced
//         Color on an SDR screen, where InvWhite is 1).
// Mode 1: HDR10, PQ with BT.2020 primaries (a 10-bit HDR game in fullscreen).
// Mode 2: already sRGB-encoded (10-bit SDR or any other 8-bit layout), only
//         re-quantised.

Texture2D<float4> Desktop : register(t0);

cbuffer Params : register(b0)
{
    float InvWhite; // 1 / SDR white in scRGB units
    uint Mode;
    float2 Unused;
};

void fullscreen(uint id : SV_VertexID, out float4 position : SV_Position)
{
    float2 uv = float2((id << 1) & 2, id & 2);
    position = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

float3 PqToScRgb(float3 e)
{
    float3 p = pow(saturate(e), 1.0 / 78.84375);
    float3 nits = 10000.0 * pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 1.0 / 0.1593017578125);
    return nits / 80.0;
}

static const float3x3 Bt2020ToBt709 = {
     1.6604910, -0.5876411, -0.0728499,
    -0.1245505,  1.1328999, -0.0083494,
    -0.0181508, -0.1005789,  1.1187297,
};

// Colours outside sRGB lose their negative part. A colour brighter than white
// is scaled down to keep its hue, then blended toward white by how far its
// luminance went past white.
float3 FitWhite(float3 c)
{
    c = max(c, 0.0);
    float peak = max(c.r, max(c.g, c.b));
    if (peak <= 1.0)
        return c;
    float luma = dot(c, float3(0.2126, 0.7152, 0.0722));
    float toward_white = luma > 1.0 ? 1.0 - 1.0 / luma : 0.0;
    return lerp(c / peak, 1.0, toward_white);
}

float3 SrgbEncode(float3 l)
{
    float3 low = l * 12.92;
    float3 high = 1.055 * pow(l, 1.0 / 2.4) - 0.055;
    return float3(l.r <= 0.0031308 ? low.r : high.r,
                  l.g <= 0.0031308 ? low.g : high.g,
                  l.b <= 0.0031308 ? low.b : high.b);
}

float4 to_sdr(float4 position : SV_Position) : SV_Target
{
    float3 c = Desktop.Load(int3(position.xy, 0)).rgb;
    if (Mode == 2)
        return float4(saturate(c), 1.0);
    if (Mode == 1)
        c = mul(Bt2020ToBt709, PqToScRgb(c));
    return float4(SrgbEncode(FitWhite(c * InvWhite)), 1.0);
}
