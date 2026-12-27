// The mouse pointer over the captured picture. Each frame pixel takes the pointer pixel under its
// middle, exactly like `composite_region` in cursor.rs, which draws the pointers that invert.

Texture2D<float4> Shape : register(t0);

cbuffer Params : register(b0)
{
    float2 Scale;  // frame pixels per desktop pixel
    float2 Origin; // the pointer's top left corner on the desktop
    float2 Size;
    float2 Unused;
};

void fullscreen(uint id : SV_VertexID, out float4 position : SV_Position)
{
    float2 uv = float2((id << 1) & 2, id & 2);
    position = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

float4 pointer(float4 position : SV_Position) : SV_Target
{
    float2 at = floor(position.xy / Scale - Origin);
    if (any(at < 0) || any(at >= Size))
        discard;
    return Shape.Load(int3(at, 0));
}
